//! Stream data: the end-of-line after `stream`, the declared `/Length`, and where the data really
//! ends.

use super::{LengthLookup, LengthSource, Parser, skip_whitespace};
use crate::numeric::u64_from_usize;
use crate::object::{Dict, Object, Stream};
use crate::{ObjRef, RawDiagnosticKind, Span};

/// Reads the stream body after the `stream` keyword. Returns the stream and the end offset.
pub(super) fn read_stream(
    parser: &mut Parser<'_>,
    dict: Dict,
    keyword: Span,
    r: ObjRef,
    lengths: &dyn LengthSource,
) -> (Stream, usize) {
    let src = parser.lex.source();
    let (start, wrong_eol) = data_start(src, keyword.end);
    if let Some(span) = wrong_eol {
        parser.report(RawDiagnosticKind::StreamKeywordEol, span);
    }
    let length = declared_length(&dict, lengths);
    let declared = length.value();

    let located = locate_stream_end(src, start, declared);
    let data = Span::new(start, located.data_end);
    let actual = u64_from_usize(data.len());
    if length != Declared::Unresolved && declared.is_none_or(|n| u64::try_from(n).ok() != Some(actual)) {
        parser.report(
            RawDiagnosticKind::StreamLengthWrong {
                obj: r,
                declared,
                actual,
            },
            Span::new(start, located.data_end),
        );
    }
    let end = if let Some(span) = located.endstream {
        parser.lex.set_pos(span.end);
        span.end
    } else {
        parser.report(
            RawDiagnosticKind::MissingEndstream,
            Span::new(located.data_end, located.data_end),
        );
        parser.lex.set_pos(located.data_end);
        located.data_end
    };
    (
        Stream {
            dict,
            data,
            declared_length: declared,
        },
        end,
    )
}

/// Where the data starts after the `stream` keyword that ends at `keyword_end`, and the span of
/// the end-of-line marker when it is wrong.
///
/// `stream` must be followed by CRLF or LF. Otherwise spaces and tabs, then one CR, LF or CRLF,
/// are taken as the marker; without any of them the data starts right after the keyword.
fn data_start(src: &[u8], keyword_end: usize) -> (usize, Option<Span>) {
    let p = keyword_end;
    match (src.get(p), src.get(p + 1)) {
        (Some(b'\r'), Some(b'\n')) => return (p + 2, None),
        (Some(b'\n'), _) => return (p + 1, None),
        _ => {}
    }
    let mut q = p;
    while matches!(src.get(q), Some(b' ' | b'\t')) {
        q += 1;
    }
    let start = match (src.get(q), src.get(q + 1)) {
        (Some(b'\r'), Some(b'\n')) => q + 2,
        (Some(b'\r' | b'\n'), _) => q + 1,
        _ => p,
    };
    (start, Some(Span::new(p, start)))
}

/// The `/Length` of a stream, as far as it can be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Declared {
    /// An integer, direct or through a reference.
    Value(i64),
    /// Missing, or not an integer.
    Absent,
    /// A reference that cannot be resolved (yet). The length is not checked.
    Unresolved,
}

impl Declared {
    fn value(self) -> Option<i64> {
        match self {
            Self::Value(n) => Some(n),
            Self::Absent | Self::Unresolved => None,
        }
    }
}

fn declared_length(dict: &Dict, lengths: &dyn LengthSource) -> Declared {
    match dict.get(b"Length").map(|v| &v.value) {
        Some(Object::Int(n)) => Declared::Value(*n),
        Some(Object::Ref(len_ref)) => match lengths.length_of(*len_ref) {
            LengthLookup::Known(n) => Declared::Value(n),
            LengthLookup::Unresolved => Declared::Unresolved,
        },
        _ => Declared::Absent,
    }
}

struct StreamEnd {
    data_end: usize,
    endstream: Option<Span>,
}

const ENDSTREAM: &[u8] = b"endstream";

/// Finds where stream data ends: at `declared` bytes when `endstream` follows there, otherwise
/// at the first `endstream` (minus one end-of-line marker).
fn locate_stream_end(src: &[u8], data_start: usize, declared: Option<i64>) -> StreamEnd {
    let declared_end = declared
        .and_then(|n| usize::try_from(n).ok())
        .and_then(|len| data_start.checked_add(len))
        .filter(|&e| e <= src.len());
    if let Some(end) = declared_end {
        let after = skip_whitespace(src, end);
        if src.get(after..).is_some_and(|rest| rest.starts_with(ENDSTREAM)) {
            return StreamEnd {
                data_end: end,
                endstream: Some(Span::new(after, after + ENDSTREAM.len())),
            };
        }
    }
    let rest = src.get(data_start..).unwrap_or_default();
    if let Some(found) = memchr::memmem::find(rest, ENDSTREAM) {
        let keyword = data_start + found;
        let mut end = keyword;
        if end > data_start && src.get(end - 1) == Some(&b'\n') {
            end -= 1;
        }
        if end > data_start && src.get(end - 1) == Some(&b'\r') {
            end -= 1;
        }
        return StreamEnd {
            data_end: end,
            endstream: Some(Span::new(keyword, keyword + ENDSTREAM.len())),
        };
    }
    // No `endstream`: trust the declared length if it fits, else stop at `endobj`, else at the end.
    if let Some(end) = declared_end {
        return StreamEnd {
            data_end: end,
            endstream: None,
        };
    }
    let end = memchr::memmem::find(rest, b"endobj").map_or(src.len(), |f| data_start + f);
    StreamEnd {
        data_end: end,
        endstream: None,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::super::test_util::{as_stream, indirect};
    use super::super::{NoLengths, parse_indirect};
    use super::*;
    use crate::RawDiagnostic;

    #[test]
    fn stream_with_correct_length() {
        let src = b"5 0 obj\n<< /Length 5 >>\nstream\nhello\nendstream\nendobj\n";
        let (parsed, diags) = indirect(src);

        let s = as_stream(&parsed.value);
        assert_eq!(s.data, Span::new(31, 36));
        assert_eq!(s.declared_length, Some(5));
        assert_eq!(s.data.slice(src), Some(&b"hello"[..]));
        assert_eq!(diags, vec![]);
        assert_eq!(parsed.span.end, src.len() - 1);
    }

    #[test]
    fn stream_with_wrong_length_uses_the_actual_one() {
        let src = b"5 0 obj\n<< /Length 99 >>\nstream\r\nhello\r\nendstream\nendobj";
        let (parsed, diags) = indirect(src);

        let s = as_stream(&parsed.value);
        assert_eq!(s.data.slice(src), Some(&b"hello"[..]));
        assert_eq!(s.declared_length, Some(99));
        assert_eq!(
            diags,
            vec![RawDiagnostic {
                kind: RawDiagnosticKind::StreamLengthWrong {
                    obj: ObjRef::new(5, 0),
                    declared: Some(99),
                    actual: 5
                },
                span: s.data
            }]
        );
    }

    #[test]
    fn stream_without_length_or_endstream_or_endobj() {
        let src = b"5 0 obj\n<< >>\nstream\nabc";
        let (parsed, diags) = indirect(src);

        let s = as_stream(&parsed.value);
        assert_eq!(s.data.slice(src), Some(&b"abc"[..]));
        let kinds: Vec<_> = diags.iter().map(|d| d.kind.code()).collect();
        assert_eq!(
            kinds,
            vec!["stream-length-wrong", "missing-endstream", "missing-endobj"]
        );
    }

    #[test]
    fn stream_keyword_followed_by_lone_cr_is_reported() {
        let src = b"5 0 obj\n<< /Length 2 >>\nstream\rab\nendstream\nendobj";
        let (parsed, diags) = indirect(src);

        let s = as_stream(&parsed.value);
        assert_eq!(s.data.slice(src), Some(&b"ab"[..]));
        assert_eq!(
            diags,
            vec![RawDiagnostic {
                kind: RawDiagnosticKind::StreamKeywordEol,
                span: Span::new(30, 31)
            }]
        );
    }

    struct FixedLength(i64);

    impl LengthSource for FixedLength {
        fn length_of(&self, _: ObjRef) -> LengthLookup {
            LengthLookup::Known(self.0)
        }
    }

    #[test]
    fn indirect_length_is_checked_against_the_data() {
        let src = b"5 0 obj\n<< /Length 9 0 R >>\nstream\nabcde\nendstream\nendobj";
        let mut sink = Vec::new();
        let parsed = parse_indirect(src, 0, &FixedLength(5), &mut sink).unwrap();

        let s = as_stream(&parsed.value);
        assert_eq!(
            (s.declared_length, s.data.slice(src)),
            (Some(5), Some(&b"abcde"[..]))
        );
        assert_eq!(sink, vec![]);

        let mut sink = Vec::new();
        parse_indirect(src, 0, &FixedLength(2), &mut sink).unwrap();
        assert_eq!(
            sink.iter().map(|d| d.kind.clone()).collect::<Vec<_>>(),
            vec![RawDiagnosticKind::StreamLengthWrong {
                obj: ObjRef::new(5, 0),
                declared: Some(2),
                actual: 5
            }]
        );
        // An unresolvable length is not reported: the end is found by scanning.
        let mut sink = Vec::new();
        parse_indirect(src, 0, &NoLengths, &mut sink).unwrap();
        assert_eq!(sink, vec![]);
    }

    #[test]
    fn stream_data_may_contain_the_word_endstream_when_length_says_so() {
        let src = b"5 0 obj\n<< /Length 15 >>\nstream\nab endstream cd\nendstream\nendobj";
        let (parsed, diags) = indirect(src);

        let s = as_stream(&parsed.value);
        assert_eq!(s.data.slice(src), Some(&b"ab endstream cd"[..]));
        assert_eq!(diags, vec![]);
    }

    #[test]
    fn crlf_before_endstream_is_not_data() {
        let src = b"5 0 obj\n<< /Length 1 >>\nstream\r\nab\r\nendstream\r\nendobj\r\n";
        let (parsed, _) = indirect(src);

        let s = as_stream(&parsed.value);
        assert_eq!(s.data.slice(src), Some(&b"ab"[..]));
        assert_eq!(parsed.span.end, src.len() - 2);
    }

    /// The stream's data span and every diagnostic of the object in `src`.
    fn data_and_diags(src: &[u8]) -> (Span, Vec<RawDiagnostic>) {
        let (parsed, diags) = indirect(src);
        (as_stream(&parsed.value).data, diags)
    }

    fn at(kind: RawDiagnosticKind, start: usize, end: usize) -> RawDiagnostic {
        RawDiagnostic {
            kind,
            span: Span::new(start, end),
        }
    }

    fn length_wrong(declared: Option<i64>, actual: u64) -> RawDiagnosticKind {
        RawDiagnosticKind::StreamLengthWrong {
            obj: ObjRef::new(5, 0),
            declared,
            actual,
        }
    }

    #[test]
    fn stream_with_spaces_before_its_eol_is_reported() {
        // `stream` ends at 30; then two spaces and LF, or one space and CRLF; the data `ab` is at
        // 33..35 in both, and the diagnostic covers what sits between `stream` and the data.
        let cases: [&[u8]; 2] = [
            b"5 0 obj\n<< /Length 2 >>\nstream  \nab\nendstream\nendobj",
            b"5 0 obj\n<< /Length 2 >>\nstream \r\nab\nendstream\nendobj",
        ];
        for src in cases {
            assert_eq!(
                data_and_diags(src),
                (
                    Span::new(33, 35),
                    vec![at(RawDiagnosticKind::StreamKeywordEol, 30, 33)]
                ),
                "{}",
                String::from_utf8_lossy(src)
            );
        }
        // Smoke: CRLF right after `stream` is correct and starts the data after it.
        assert_eq!(
            data_and_diags(b"5 0 obj\n<< /Length 2 >>\nstream\r\nab\nendstream\nendobj"),
            (Span::new(32, 34), vec![])
        );
    }

    #[test]
    fn a_declared_length_that_reaches_the_end_of_the_file_is_trusted() {
        // No `endstream`; /Length 8 covers `abendobj`, which ends exactly at the end of the file.
        let src = b"5 0 obj\n<< /Length 8 >>\nstream\nabendobj";

        assert_eq!(
            data_and_diags(src),
            (
                Span::new(31, 39),
                vec![
                    at(RawDiagnosticKind::MissingEndstream, 39, 39),
                    at(RawDiagnosticKind::MissingEndobj, 39, 39),
                ]
            )
        );
        // Smoke: one byte more than the file holds is not trusted; the data stops at `endobj`.
        assert_eq!(
            data_and_diags(b"5 0 obj\n<< /Length 9 >>\nstream\nabendobj"),
            (
                Span::new(31, 33),
                vec![
                    at(length_wrong(Some(9), 2), 31, 33),
                    at(RawDiagnosticKind::MissingEndstream, 33, 33),
                ]
            )
        );
    }

    #[test]
    fn empty_stream_data_right_before_endstream() {
        // No /Length; `endstream` follows the LF after `stream` at once (data starts at 21).
        let src = b"5 0 obj\n<< >>\nstream\nendstream\nendobj";

        assert_eq!(
            data_and_diags(src),
            (Span::new(21, 21), vec![at(length_wrong(None, 0), 21, 21)])
        );
        // Smoke: one data byte and its LF before `endstream` give one byte of data.
        assert_eq!(
            data_and_diags(b"5 0 obj\n<< >>\nstream\nx\nendstream\nendobj"),
            (Span::new(21, 22), vec![at(length_wrong(None, 1), 21, 22)])
        );
    }

    #[test]
    fn empty_stream_data_after_a_lone_cr() {
        // No /Length; `stream` is followed by a lone CR (20) and then `endstream` (21).
        let src = b"5 0 obj\n<< >>\nstream\rendstream\nendobj";

        assert_eq!(
            data_and_diags(src),
            (
                Span::new(21, 21),
                vec![
                    at(RawDiagnosticKind::StreamKeywordEol, 20, 21),
                    at(length_wrong(None, 0), 21, 21),
                ]
            )
        );
        // Smoke: a CR that belongs to the data's end-of-line is not data either.
        assert_eq!(
            data_and_diags(b"5 0 obj\n<< >>\nstream\nx\rendstream\nendobj"),
            (Span::new(21, 22), vec![at(length_wrong(None, 1), 21, 22)])
        );
    }

    #[test]
    fn stream_without_length_or_endstream_stops_at_endobj() {
        // No /Length and no `endstream`: the data runs from 21 to `endobj` at 25, LF included.
        let src = b"5 0 obj\n<< >>\nstream\nabc\nendobj";

        assert_eq!(
            data_and_diags(src),
            (
                Span::new(21, 25),
                vec![
                    at(length_wrong(None, 4), 21, 25),
                    at(RawDiagnosticKind::MissingEndstream, 25, 25),
                ]
            )
        );
        // Smoke: without `endobj` either, the data runs to the end of the file.
        assert_eq!(
            data_and_diags(b"5 0 obj\n<< >>\nstream\nabc"),
            (
                Span::new(21, 24),
                vec![
                    at(length_wrong(None, 3), 21, 24),
                    at(RawDiagnosticKind::MissingEndstream, 24, 24),
                    at(RawDiagnosticKind::MissingEndobj, 24, 24),
                ]
            )
        );
    }
}
