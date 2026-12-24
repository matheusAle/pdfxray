//! Indirect objects: the `num gen obj` header, the body, an optional stream and `endobj`.

use super::stream::read_stream;
use super::{Parser, Stop, StrayKeyword, skip_whitespace};
use crate::lexer::{TokenKind, ends_keyword};
use crate::object::{Object, Spanned};
use crate::{ObjRef, RawDiagnostic, RawDiagnosticKind, Span};

/// Result of looking up an indirect `/Length`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LengthLookup {
    /// The value of the length object.
    Known(i64),
    /// The length object cannot be read (yet); the stream end is found by scanning, silently.
    Unresolved,
}

/// Resolves `/Length 12 0 R` while parsing a stream.
pub(crate) trait LengthSource {
    fn length_of(&self, r: ObjRef) -> LengthLookup;
}

/// A [`LengthSource`] that resolves nothing.
pub(crate) struct NoLengths;

impl LengthSource for NoLengths {
    fn length_of(&self, _: ObjRef) -> LengthLookup {
        LengthLookup::Unresolved
    }
}

/// Reads `num gen obj` at exactly `pos` (no leading white space).
///
/// Returns the number, the generation (unclamped) and the offset just after `obj`.
pub(crate) fn read_obj_header(src: &[u8], pos: usize) -> Option<(u32, u32, usize)> {
    let (num, p) = read_digits(src, pos)?;
    let p = skip_whitespace(src, p);
    let (generation, p) = read_digits(src, p)?;
    let after_ws = skip_whitespace(src, p);
    if after_ws == p {
        return None;
    }
    let end = after_ws.checked_add(3)?;
    if src.get(after_ws..end)? == b"obj" && ends_keyword(src.get(end).copied()) {
        Some((num, generation, end))
    } else {
        None
    }
}

fn read_digits(src: &[u8], pos: usize) -> Option<(u32, usize)> {
    let mut p = pos;
    let mut value: u32 = 0;
    while let Some(d) = src.get(p).filter(|b| b.is_ascii_digit()) {
        value = value.checked_mul(10)?.checked_add(u32::from(d - b'0'))?;
        p += 1;
    }
    (p > pos).then_some((value, p))
}

/// A parsed indirect object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedObject {
    /// Object number and generation from the header.
    pub num: u32,
    pub generation: u32,
    pub value: Spanned<Object>,
    /// From `num` to the end of `endobj` (or the last byte read when `endobj` is missing).
    pub span: Span,
}

/// Reads the value after the header at `body`. When there is none, the value is a `null` that
/// spans the white space up to the next token.
///
/// A stray keyword is the body and is consumed, as arrays and dictionaries do, so the `endobj`
/// after it is found. A structural one belongs to what follows: it is left unread, and reported
/// unless it is the `endobj` of an empty body.
fn body_value(parser: &mut Parser<'_>, body: usize) -> Spanned<Object> {
    let stop = match parser.value(0) {
        Ok(value) => return value,
        Err(stop) => stop,
    };
    let next = if stop == Stop::Keyword {
        match parser.stray_keyword() {
            StrayKeyword::Structural(t) => {
                let span = Span::new(body, t.span.start.max(body));
                if parser.lex.text(t.span) == b"endobj" {
                    parser.report(RawDiagnosticKind::EmptyObjectBody, span);
                } else {
                    parser.unexpected_keyword(t.span);
                }
                t.span.start
            }
            StrayKeyword::Skipped(span) => span.start,
        }
    } else {
        parser.peek().span.start
    };
    Spanned::new(Object::Null, Span::new(body, next.max(body)))
}

/// Parses `num gen obj ... endobj` at exactly `offset`. Diagnostics go to `sink`.
///
/// A `/Length` that `lengths` cannot resolve raises no diagnostic: the end is found by scanning.
pub(crate) fn parse_indirect(
    src: &[u8],
    offset: usize,
    lengths: &dyn LengthSource,
    sink: &mut Vec<RawDiagnostic>,
) -> Option<ParsedObject> {
    let (num, generation, body) = read_obj_header(src, offset)?;
    let r = ObjRef::new(num, u16::try_from(generation).unwrap_or(u16::MAX));
    let mut parser = Parser::new(src, body);
    let mut value = body_value(&mut parser, body);
    attach_stream(&mut parser, &mut value, r, lengths);
    let end = close_endobj(&mut parser, value.span.end.max(offset));
    sink.extend(parser.take_diagnostics());
    Some(ParsedObject {
        num,
        generation,
        value,
        span: Span::new(offset, end.max(offset)),
    })
}

/// When `value` is a dictionary followed by `stream`, reads the stream data and turns `value`
/// into the stream.
fn attach_stream(
    parser: &mut Parser<'_>,
    value: &mut Spanned<Object>,
    r: ObjRef,
    lengths: &dyn LengthSource,
) {
    if !matches!(value.value, Object::Dict(_)) {
        return;
    }
    let t = parser.peek();
    if t.kind != TokenKind::Keyword || parser.lex.text(t.span) != b"stream" {
        return;
    }
    parser.lex.next_significant();
    if let Object::Dict(dict) = std::mem::take(&mut value.value) {
        let (stream, end) = read_stream(parser, dict, t.span, r, lengths);
        *value = Spanned::new(Object::Stream(stream), Span::new(value.span.start, end));
    }
}

/// Reads the `endobj` that closes the object and returns where the object ends.
///
/// When `endobj` is missing, it is reported where reading stopped, which is left unread, and the
/// object ends at `fallback_end`.
fn close_endobj(parser: &mut Parser<'_>, fallback_end: usize) -> usize {
    let at = parser.lex.pos();
    let t = parser.lex.next_significant();
    if t.kind == TokenKind::Keyword && parser.lex.text(t.span) == b"endobj" {
        return t.span.end;
    }
    parser.lex.set_pos(at);
    // At the end of the data, the `Eof` token is empty and starts at the end.
    let stopped_at = t.span.start;
    parser.report(
        RawDiagnosticKind::MissingEndobj,
        Span::new(stopped_at, stopped_at),
    );
    fallback_end
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::super::test_util::indirect;
    use super::*;

    #[test]
    fn indirect_object_without_defects() {
        let src = b"4 0 obj\n<< /K 1 >>\nendobj\n";
        let (parsed, diags) = indirect(src);

        assert_eq!((parsed.num, parsed.generation), (4, 0));
        assert_eq!(parsed.span, Span::new(0, 25));
        assert_eq!(parsed.value.span, Span::new(8, 18));
        assert_eq!(diags, vec![]);
    }

    #[test]
    fn missing_endobj_is_reported_at_the_next_token() {
        let src = b"1 0 obj\n42\n2 0 obj\n43\nendobj";
        let (parsed, diags) = indirect(src);

        assert_eq!(parsed.value.value, Object::Int(42));
        assert_eq!(parsed.span, Span::new(0, 10));
        assert_eq!(
            diags,
            vec![RawDiagnostic {
                kind: RawDiagnosticKind::MissingEndobj,
                span: Span::new(11, 11)
            }]
        );
    }

    #[test]
    fn empty_object_body_is_null() {
        let (parsed, diags) = indirect(b"1 0 obj endobj");

        assert_eq!(parsed.value.value, Object::Null);
        assert_eq!(
            diags.iter().map(|d| d.kind.code()).collect::<Vec<_>>(),
            vec!["empty-object-body"]
        );
    }

    #[test]
    fn headers_must_be_exact() {
        assert_eq!(read_obj_header(b"12 3 obj<<", 0), Some((12, 3, 8)));
        assert_eq!(read_obj_header(b" 12 3 obj", 0), None);
        assert_eq!(read_obj_header(b" 5 obj", 0), None);
        assert_eq!(read_obj_header(b"12 3 object", 0), None);
        assert_eq!(read_obj_header(b"12 3obj", 0), None);
        assert_eq!(read_obj_header(b"99999999999 0 obj", 0), None);
    }

    #[test]
    fn an_object_body_may_nest_to_the_limit() {
        // `1 0 obj`, then 96 nested empty arrays (the limit) on one line, then `endobj`.
        let src = format!("1 0 obj\n{}{}\nendobj", "[".repeat(96), "]".repeat(96));
        let (parsed, diags) = indirect(src.as_bytes());

        // Array `i` (0 outermost) opens at 8 + i and closes at 199 - i.
        let nested = (0..96).rev().fold(None, |inner: Option<Spanned<Object>>, i| {
            Some(Spanned::new(
                Object::Array(inner.into_iter().collect()),
                Span::new(8 + i, 200 - i),
            ))
        });
        assert_eq!(
            parsed,
            ParsedObject {
                num: 1,
                generation: 0,
                value: nested.unwrap(),
                span: Span::new(0, 207),
            }
        );
        assert_eq!(diags, vec![]);
        // Smoke: one level more is too deep, and reading stops right after that bracket.
        let deeper = format!("1 0 obj\n{}{}\nendobj", "[".repeat(97), "]".repeat(97));
        assert_eq!(
            indirect(deeper.as_bytes()).1,
            vec![
                RawDiagnostic {
                    kind: RawDiagnosticKind::NestingTooDeep,
                    span: Span::new(104, 105)
                },
                RawDiagnostic {
                    kind: RawDiagnosticKind::MissingEndobj,
                    span: Span::new(105, 105)
                },
            ]
        );
    }

    #[test]
    fn a_structural_keyword_as_the_body_is_unexpected_and_ends_the_object() {
        // `trailer` where the value belongs, and no `endobj` anywhere.
        let (parsed, diags) = indirect(b"1 0 obj trailer");

        assert_eq!(
            parsed,
            ParsedObject {
                num: 1,
                generation: 0,
                value: Spanned::new(Object::Null, Span::new(7, 8)),
                span: Span::new(0, 8),
            }
        );
        assert_eq!(
            diags,
            vec![
                RawDiagnostic {
                    kind: RawDiagnosticKind::UnexpectedKeyword {
                        text: "trailer".to_owned()
                    },
                    span: Span::new(8, 15)
                },
                RawDiagnostic {
                    kind: RawDiagnosticKind::MissingEndobj,
                    span: Span::new(8, 8)
                },
            ]
        );
        // Smoke: `endobj` right after the header is an empty body, not an unexpected keyword.
        assert_eq!(
            indirect(b"1 0 obj endobj").1,
            vec![RawDiagnostic {
                kind: RawDiagnosticKind::EmptyObjectBody,
                span: Span::new(7, 8)
            }]
        );
    }

    #[test]
    fn a_stray_keyword_before_endobj_does_not_hide_endobj() {
        // `foo` where the value belongs, then `endobj`: the object is closed, only `foo` is wrong
        // (ISO 32000-2 §7.3.10: the value is bracketed by `obj` and `endobj`).
        let (parsed, diags) = indirect(b"1 0 obj foo endobj");

        assert_eq!(
            (parsed, diags),
            (
                ParsedObject {
                    num: 1,
                    generation: 0,
                    value: Spanned::new(Object::Null, Span::new(7, 8)),
                    span: Span::new(0, 18),
                },
                vec![RawDiagnostic {
                    kind: RawDiagnosticKind::UnexpectedKeyword {
                        text: "foo".to_owned()
                    },
                    span: Span::new(8, 11)
                }]
            )
        );
        // Smoke: without `endobj` the object is still reported open, at the end of the data.
        assert_eq!(
            indirect(b"1 0 obj foo").1,
            vec![
                RawDiagnostic {
                    kind: RawDiagnosticKind::UnexpectedKeyword {
                        text: "foo".to_owned()
                    },
                    span: Span::new(8, 11)
                },
                RawDiagnostic {
                    kind: RawDiagnosticKind::MissingEndobj,
                    span: Span::new(11, 11)
                },
            ]
        );
    }
    #[test]
    fn a_malformed_token_after_the_value_is_reported_once() {
        // `<< >>` then an unterminated string where `stream` or `endobj` belongs: the parser
        // looks for `stream`, then for `endobj`, and the string's defect is reported once.
        let (parsed, diags) = indirect(b"1 0 obj << >> (abc");

        assert_eq!(
            (parsed.value, parsed.span, diags),
            (
                Spanned::new(Object::Dict(crate::Dict::default()), Span::new(8, 13)),
                Span::new(0, 13),
                vec![
                    RawDiagnostic {
                        kind: RawDiagnosticKind::UnterminatedString,
                        span: Span::new(14, 18)
                    },
                    RawDiagnostic {
                        kind: RawDiagnosticKind::MissingEndobj,
                        span: Span::new(14, 14)
                    },
                ]
            )
        );
        // Smoke: after a value that is not a dictionary, nothing looks for `stream`, and the
        // same string is reported once too.
        let (_, diags) = indirect(b"1 0 obj 5 (abc");
        assert_eq!(
            diags,
            vec![
                RawDiagnostic {
                    kind: RawDiagnosticKind::UnterminatedString,
                    span: Span::new(10, 14)
                },
                RawDiagnostic {
                    kind: RawDiagnosticKind::MissingEndobj,
                    span: Span::new(10, 10)
                },
            ]
        );
    }

    #[test]
    fn only_one_stray_keyword_is_the_body() {
        // `foo bar` where the value belongs: the body is one token, so `foo` is the stray body and
        // `bar` stands where `endobj` must be. The object ends with its body.
        let (parsed, diags) = indirect(b"1 0 obj foo bar endobj");

        assert_eq!(
            (parsed, diags),
            (
                ParsedObject {
                    num: 1,
                    generation: 0,
                    value: Spanned::new(Object::Null, Span::new(7, 8)),
                    span: Span::new(0, 8),
                },
                vec![
                    RawDiagnostic {
                        kind: RawDiagnosticKind::UnexpectedKeyword {
                            text: "foo".to_owned()
                        },
                        span: Span::new(8, 11)
                    },
                    RawDiagnostic {
                        kind: RawDiagnosticKind::MissingEndobj,
                        span: Span::new(12, 12)
                    },
                ]
            )
        );
        // Smoke: two numbers are read the same way, one value then a missing `endobj`.
        let (parsed, diags) = indirect(b"1 0 obj 5 6 endobj");
        assert_eq!(
            (parsed.value, parsed.span, diags),
            (
                Spanned::new(Object::Int(5), Span::new(8, 9)),
                Span::new(0, 9),
                vec![RawDiagnostic {
                    kind: RawDiagnosticKind::MissingEndobj,
                    span: Span::new(10, 10)
                }]
            )
        );
    }
}
