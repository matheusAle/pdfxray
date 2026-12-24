//! Finding `num gen obj` headers by scanning the raw bytes.

use std::collections::HashMap;

use memchr::memmem;

use crate::lexer::ends_keyword;
use crate::numeric::u64_from_usize;
use crate::object::{is_delimiter, is_whitespace};

/// One `num gen obj` header found in the file body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScanHeader {
    pub num: u32,
    pub generation: u32,
    /// Offset of the first digit of `num`.
    pub offset: usize,
    /// Offset just after `obj`.
    pub end: usize,
}

/// Every object header in the file, in file order.
#[derive(Debug, Default)]
pub(crate) struct ObjectScan {
    headers: Vec<ScanHeader>,
    by_num: HashMap<u32, Vec<usize>>,
}

impl ObjectScan {
    pub(crate) fn new(bytes: &[u8]) -> Self {
        let mut headers = Vec::new();
        for at in memmem::find_iter(bytes, b"obj") {
            if let Some(h) = header_ending_at(bytes, at) {
                headers.push(h);
            }
        }
        let mut by_num: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, h) in headers.iter().enumerate() {
            by_num.entry(h.num).or_default().push(i);
        }
        Self { headers, by_num }
    }

    pub(crate) fn headers(&self) -> &[ScanHeader] {
        &self.headers
    }

    /// The offset of the header for `num` closest to `recorded`, preferring the same generation.
    pub(crate) fn nearest(&self, num: u32, generation: u32, recorded: u64) -> Option<usize> {
        let candidates = self.by_num.get(&num)?;
        let distance = |h: &ScanHeader| u64_from_usize(h.offset).abs_diff(recorded);
        let best = |same_generation: bool| {
            candidates
                .iter()
                .map(|&i| &self.headers[i])
                .filter(|h| !same_generation || h.generation == generation)
                .min_by_key(|h| (distance(h), h.offset))
                .map(|h| h.offset)
        };
        best(true).or_else(|| best(false))
    }
}

/// Checks whether the `obj` at `at` ends a `num gen obj` header.
fn header_ending_at(bytes: &[u8], at: usize) -> Option<ScanHeader> {
    let end = at + 3;
    if !ends_keyword(bytes.get(end).copied()) {
        return None;
    }
    let (generation, p) = u32_before(bytes, whitespace_before(bytes, at)?)?;
    let (num, p) = u32_before(bytes, whitespace_before(bytes, p)?)?;
    if p > 0 && !is_whitespace(bytes[p - 1]) && !is_delimiter(bytes[p - 1]) {
        return None;
    }
    Some(ScanHeader {
        num,
        generation,
        offset: p,
        end,
    })
}

/// Start of the white space that ends at `p`, or `None` when the byte before `p` is not white
/// space.
fn whitespace_before(bytes: &[u8], p: usize) -> Option<usize> {
    let mut start = p;
    while start > 0 && is_whitespace(bytes[start - 1]) {
        start -= 1;
    }
    (start < p).then_some(start)
}

/// The number whose digits end at `p`, and where the digits start. `None` when there are no
/// digits or the number does not fit in a `u32`.
fn u32_before(bytes: &[u8], p: usize) -> Option<(u32, usize)> {
    let mut start = p;
    while start > 0 && bytes[start - 1].is_ascii_digit() {
        start -= 1;
    }
    Some((parse_u32(&bytes[start..p])?, start))
}

fn parse_u32(digits: &[u8]) -> Option<u32> {
    if digits.is_empty() {
        return None;
    }
    digits.iter().try_fold(0u32, |acc, d| {
        acc.checked_mul(10)?.checked_add(u32::from(d - b'0'))
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn finds_headers_but_not_endobj_or_prose() {
        let src = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n12 3 obj\nnull\nendobj\n5 0 object\nx1 0 obj\n";
        let scan = ObjectScan::new(src);

        assert_eq!(
            scan.headers().to_vec(),
            vec![
                ScanHeader {
                    num: 1,
                    generation: 0,
                    offset: 9,
                    end: 16
                },
                ScanHeader {
                    num: 12,
                    generation: 3,
                    offset: 29,
                    end: 37
                },
            ]
        );
    }

    #[test]
    fn nearest_prefers_generation_then_distance() {
        let src = b"1 0 obj\nendobj\n1 0 obj\nendobj\n1 1 obj\nendobj\n";
        let scan = ObjectScan::new(src);

        assert_eq!(scan.nearest(1, 0, 20), Some(15));
        assert_eq!(scan.nearest(1, 0, 0), Some(0));
        assert_eq!(scan.nearest(1, 1, 0), Some(30));
        assert_eq!(scan.nearest(1, 7, 31), Some(30));
        assert_eq!(scan.nearest(9, 0, 0), None);
    }

    #[test]
    fn headers_are_read_up_to_the_first_byte_and_after_delimiters() {
        let header = |num, generation, offset, end| ScanHeader {
            num,
            generation,
            offset,
            end,
        };
        // Each input with the headers it holds: `obj` at byte 0, a header missing its number at
        // byte 0 (bare and after one space), a two-digit generation, a header glued to a letter,
        // and one right after the `>` delimiter.
        let cases: [(&[u8], Vec<ScanHeader>); 6] = [
            (b"obj 1 0 obj\n", vec![header(1, 0, 4, 11)]),
            (b"0 obj\n", vec![]),
            (b" 0 obj\n", vec![]),
            (b"1 12 obj\n", vec![header(1, 12, 0, 8)]),
            (b"x1 0 obj\n", vec![]),
            (b">1 0 obj\n", vec![header(1, 0, 1, 8)]),
        ];
        for (src, expected) in cases {
            assert_eq!(
                ObjectScan::new(src).headers().to_vec(),
                expected,
                "{}",
                String::from_utf8_lossy(src)
            );
        }
        // Smoke: a header after leading white space starts at its first digit.
        assert_eq!(
            ObjectScan::new(b"\n\t1 0 obj\n").headers().to_vec(),
            vec![header(1, 0, 2, 9)]
        );
    }
}
