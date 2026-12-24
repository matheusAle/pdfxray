//! Hand-built files with one deliberate defect each: the diagnostic must say what the file claims
//! versus what is there, and parsing must keep going.
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation
)]

mod support;

use std::io::Write;
use std::sync::Arc;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use pdfxray_raw::{
    ContainerKind, DecodeIssue, Decoded, EntryState, FreeListProblem, Name, ObjLocation, ObjRef, Object,
    RawDiagnostic, RawDiagnosticKind, RawDocument, RawError, Severity, Span, StartXref, XrefKind,
};
use pretty_assertions::assert_eq;
use support::{Builder, HEADER, base, codes, find, parse, rfind};

fn diag(kind: RawDiagnosticKind, start: usize, end: usize) -> RawDiagnostic {
    RawDiagnostic::new(kind, Span::new(start, end))
}

#[test]
fn a_well_formed_file_has_no_diagnostics() {
    let (b, xref) = base();
    let doc = parse(&b.buf);

    assert_eq!(doc.diagnostics(), vec![]);
    assert_eq!(doc.revisions().len(), 1);
    let rev = &doc.revisions()[0];
    assert_eq!(rev.xref.kind, XrefKind::Table);
    assert_eq!(rev.xref.span.start, xref);
    assert_eq!(rev.startxref.map(|s| s.offset), Some(xref as u64));
    assert_eq!(
        rev.startxref,
        Some(StartXref {
            offset: xref as u64,
            span: Span::new(rev.startxref.unwrap().span.start, rev.eof.unwrap().start - 1)
        })
    );
    assert_eq!(rev.eof.map(Span::len), Some(5));
    assert_eq!(
        doc.object_refs(),
        vec![ObjRef::new(1, 0), ObjRef::new(2, 0), ObjRef::new(3, 0)]
    );
    // Smoke: the bytes round-trip and the header is where it should be.
    assert_eq!(doc.bytes(), &b.buf[..]);
    assert_eq!(doc.header().span, Span::new(0, 8));
}

#[test]
fn objects_carry_exact_spans_and_locations() {
    let (b, _) = base();
    let doc = parse(&b.buf);
    let page = doc.object(ObjRef::new(3, 0)).unwrap();
    let at = b.offsets[&3];

    assert_eq!(page.r, ObjRef::new(3, 0));
    assert_eq!(page.location, ObjLocation::Direct { offset: at as u64 });
    assert_eq!(page.revision, 0);
    assert_eq!(page.span.start, at);
    assert_eq!(
        page.span.slice(doc.bytes()).unwrap(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>\nendobj"
    );
    assert_eq!(
        page.value.span.slice(doc.bytes()).unwrap(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>"
    );
    assert_eq!(
        page.value.value.to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>"
    );
    assert!(doc.object(ObjRef::new(99, 0)).is_none());
}

#[test]
fn a_different_generation_is_not_the_object() {
    let (b, _) = base();
    let doc = parse(&b.buf);

    assert_eq!(doc.object(ObjRef::new(3, 1)), None);
    assert!(doc.object(ObjRef::new(3, 0)).is_some());
}

#[test]
fn no_header_is_the_only_fatal_error() {
    assert_eq!(
        RawDocument::parse(Arc::new(b"hello world".to_vec())).unwrap_err(),
        RawError::MissingHeader
    );
    assert_eq!(
        RawDocument::parse(Arc::new(Vec::new())).unwrap_err(),
        RawError::MissingHeader
    );
    // Smoke: a header alone is enough to get a document, with rebuilt (empty) xref data.
    let doc = parse(b"%PDF-1.4\n");
    assert_eq!(doc.revisions().len(), 1);
    assert_eq!(doc.object_refs(), vec![]);
}

#[test]
fn header_after_junk_is_reported_and_offsets_stay_absolute() {
    let (b, _) = base();
    let mut bytes = b"junk\n".to_vec();
    bytes.extend_from_slice(&b.buf);
    let doc = parse(&bytes);

    assert_eq!(doc.header().span, Span::new(5, 13));
    let kinds: Vec<_> = doc.diagnostics().iter().map(|d| d.kind.clone()).collect();
    assert_eq!(kinds[0], RawDiagnosticKind::HeaderNotAtStart { offset: 5 });
    // The file's offsets are now 5 bytes off and are reported, not shifted.
    assert!(codes(&doc).contains(&"xref-offset-wrong") || codes(&doc).contains(&"startxref-wrong"));
}

#[test]
fn wrong_xref_offset_is_reported_and_the_real_object_is_returned() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog /Pages 2 0 R >>");
    b.object(2, 0, "<< /Type /Pages /Kids [] /Count 0 >>");
    let wrong = (b.offsets[&2] + 7) as u64;
    let xref = b.table(3, &[(2, wrong)]);
    b.trailer("/Size 3 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let entry_start = xref + "xref\n0 3\n".len() + 2 * 20;
    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::XrefOffsetWrong {
                obj: ObjRef::new(2, 0),
                recorded: wrong,
                actual: Some(b.offsets[&2] as u64),
            },
            entry_start,
            entry_start + 18,
        )]
    );
    let found = doc.object(ObjRef::new(2, 0)).unwrap();
    assert_eq!(
        found.location,
        ObjLocation::Direct {
            offset: b.offsets[&2] as u64
        }
    );
    assert_eq!(
        found.value.value.to_string(),
        "<< /Type /Pages /Kids [] /Count 0 >>"
    );
    // The xref entry itself still says what the file says.
    assert_eq!(
        doc.revisions()[0].xref.entries[2].state,
        EntryState::InUse { offset: wrong }
    );
}

#[test]
fn offset_pointing_at_nothing_has_no_actual() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let xref = b.table(3, &[(2, 99_999)]);
    b.trailer("/Size 3 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let kinds: Vec<_> = doc.diagnostics().iter().map(|d| d.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![RawDiagnosticKind::XrefOffsetWrong {
            obj: ObjRef::new(2, 0),
            recorded: 99_999,
            actual: None
        }]
    );
    assert_eq!(doc.diagnostics()[0].severity(), Severity::Error);
    assert_eq!(doc.object(ObjRef::new(2, 0)), None);
    assert!(doc.object(ObjRef::new(1, 0)).is_some());
}

#[test]
fn xref_pointing_at_another_object_reports_the_mismatch() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.object(2, 0, "<< /Marker /Two >>");
    let xref = b.table(3, &[(2, b.offsets[&1] as u64)]);
    b.trailer("/Size 3 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let kinds: Vec<_> = doc.diagnostics().iter().map(|d| d.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![
            RawDiagnosticKind::ObjectNumberMismatch {
                expected: ObjRef::new(2, 0),
                found: ObjRef::new(1, 0)
            },
            RawDiagnosticKind::XrefOffsetWrong {
                obj: ObjRef::new(2, 0),
                recorded: b.offsets[&1] as u64,
                actual: Some(b.offsets[&2] as u64)
            },
        ]
    );
    assert_eq!(
        doc.object(ObjRef::new(2, 0)).unwrap().value.value.to_string(),
        "<< /Marker /Two >>"
    );
}

#[test]
fn generation_mismatch_at_the_recorded_offset_is_reported() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.object(2, 3, "null");
    let xref = b.table(3, &[]);
    b.trailer("/Size 3 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let kinds: Vec<_> = doc.diagnostics().iter().map(|d| d.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![RawDiagnosticKind::ObjectNumberMismatch {
            expected: ObjRef::new(2, 0),
            found: ObjRef::new(2, 3)
        }]
    );
    // The xref says generation 0, so asking for generation 3 finds nothing.
    assert_eq!(doc.object(ObjRef::new(2, 3)), None);
    assert_eq!(doc.object(ObjRef::new(2, 0)).unwrap().r, ObjRef::new(2, 3));
}

#[test]
fn wrong_startxref_is_reported_with_the_real_section() {
    let (b, xref) = base();
    let mut bytes = b.buf.clone();
    let at = rfind(&bytes, b"startxref");
    let wrong = xref - 3;
    bytes.truncate(at);
    bytes.extend_from_slice(format!("startxref\n{wrong}\n%%EOF\n").as_bytes());
    let doc = parse(&bytes);

    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::StartxrefWrong {
                recorded: wrong as u64,
                actual: Some(xref as u64)
            },
            at,
            at + "startxref\n".len() + wrong.to_string().len()
        )]
    );
    assert_eq!(doc.object_refs().len(), 3);
}

#[test]
fn startxref_pointing_at_white_space_before_xref_is_reported() {
    let mut b = Builder::new();
    b.object(1, 0, "<< >>");
    b.raw(b"\n");
    let xref = b.table(2, &[]);
    b.trailer("/Size 2 /Root 1 0 R");
    b.startxref(xref as u64 - 1);
    let doc = parse(&b.buf);

    let kinds: Vec<_> = doc.diagnostics().iter().map(|d| d.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![RawDiagnosticKind::StartxrefWrong {
            recorded: xref as u64 - 1,
            actual: Some(xref as u64)
        }]
    );
}

#[test]
fn missing_startxref_rebuilds_from_the_xref_sections_found() {
    let (b, xref) = base();
    let cut = rfind(&b.buf, b"startxref");
    let doc = parse(&b.buf[..cut]);

    let kinds: Vec<_> = doc.diagnostics().iter().map(|d| d.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![
            RawDiagnosticKind::StartxrefMissing,
            RawDiagnosticKind::XrefRebuilt {
                sections: 1,
                objects: 4
            },
        ]
    );
    assert_eq!(doc.revisions()[0].xref.span.start, xref);
    assert_eq!(doc.revisions()[0].startxref, None);
    assert_eq!(
        doc.object_refs(),
        vec![ObjRef::new(1, 0), ObjRef::new(2, 0), ObjRef::new(3, 0)]
    );
}

#[test]
fn a_file_without_any_xref_is_rebuilt_from_object_headers() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.object(2, 0, "<< /A 1 >>");
    b.raw(b"trailer\n<< /Size 3 /Root 1 0 R >>\n");
    let doc = parse(&b.buf);

    let kinds: Vec<_> = doc.diagnostics().iter().map(|d| d.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![
            RawDiagnosticKind::StartxrefMissing,
            RawDiagnosticKind::XrefRebuilt {
                sections: 0,
                objects: 2
            },
        ]
    );
    assert_eq!(
        doc.object(ObjRef::new(2, 0)).unwrap().value.value.to_string(),
        "<< /A 1 >>"
    );
    assert_eq!(doc.trailer().and_then(|t| t.get_int(b"Size")), Some(3));
    // The rebuilt section is not anywhere in the file: its span is empty, at 0.
    assert_eq!(doc.revisions()[0].xref.span, Span::new(0, 0));
}

#[test]
fn wrong_stream_length_uses_the_real_data() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let start = b.buf.len();
    b.raw(b"2 0 obj\n<< /Length 3 >>\nstream\nHello World\nendstream\nendobj\n");
    b.offsets.insert(2, start);
    let xref = b.table(3, &[]);
    b.trailer("/Size 3 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let stream = doc.object(ObjRef::new(2, 0)).unwrap();
    let Object::Stream(s) = &stream.value.value else {
        panic!("not a stream: {:?}", stream.value)
    };
    assert_eq!(s.data.slice(doc.bytes()).unwrap(), b"Hello World");
    assert_eq!(s.declared_length, Some(3));
    let data_start = start + "2 0 obj\n<< /Length 3 >>\nstream\n".len();
    assert_eq!(s.data, Span::new(data_start, data_start + 11));
    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::StreamLengthWrong {
                obj: ObjRef::new(2, 0),
                declared: Some(3),
                actual: 11
            },
            data_start,
            data_start + 11
        )]
    );
}

#[test]
fn indirect_length_is_resolved_and_checked() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let start = b.buf.len();
    b.raw(b"2 0 obj\n<< /Length 3 0 R >>\nstream\nabcde\nendstream\nendobj\n");
    b.offsets.insert(2, start);
    b.object(3, 0, "5");
    let xref = b.table(4, &[]);
    b.trailer("/Size 4 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let Object::Stream(s) = doc.object(ObjRef::new(2, 0)).unwrap().value.value else {
        panic!("not a stream")
    };
    assert_eq!(s.declared_length, Some(5));
    assert_eq!(s.data.slice(doc.bytes()).unwrap(), b"abcde");
    assert_eq!(doc.diagnostics(), vec![]);
}

#[test]
fn missing_endstream_and_endobj_are_reported() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let start = b.buf.len();
    b.raw(b"2 0 obj\n<< /Length 4 >>\nstream\nabcd\n");
    b.offsets.insert(2, start);
    let tail = b.buf.len();
    b.raw(b"3 0 obj\n<< /K 1 >>\n");
    b.offsets.insert(3, tail);
    let xref = b.table(4, &[]);
    b.trailer("/Size 4 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let data_end = start + "2 0 obj\n<< /Length 4 >>\nstream\nabcd\n".len();
    assert_eq!(
        doc.diagnostics(),
        vec![
            diag(RawDiagnosticKind::MissingEndstream, data_end - 1, data_end - 1),
            diag(RawDiagnosticKind::MissingEndobj, data_end, data_end),
            diag(RawDiagnosticKind::MissingEndobj, xref, xref),
        ]
    );
    let Object::Stream(s) = doc.object(ObjRef::new(2, 0)).unwrap().value.value else {
        panic!("not a stream")
    };
    assert_eq!(s.data.slice(doc.bytes()).unwrap(), b"abcd");
}

#[test]
fn duplicate_dictionary_keys_are_kept_and_reported() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog /Lang (en) /Lang (de) >>");
    let xref = b.table(2, &[]);
    b.trailer("/Size 2 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let obj = doc.object(ObjRef::new(1, 0)).unwrap();
    let dict = obj.value.value.as_dict().unwrap();
    assert_eq!(dict.len(), 3);
    assert_eq!(dict.get(b"Lang").unwrap().value.to_string(), "(en)");
    assert_eq!(
        dict.get_all(b"Lang")
            .map(|v| v.value.to_string())
            .collect::<Vec<_>>(),
        ["(en)", "(de)"]
    );
    let key_at = obj.value.span.start + "<< /Type /Catalog /Lang (en) ".len();
    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::DuplicateDictKey {
                key: Name::new("Lang")
            },
            key_at,
            key_at + 5
        )]
    );
}

#[test]
fn data_after_the_last_eof_is_reported() {
    let (b, _) = base();
    let mut bytes = b.buf.clone();
    let end = bytes.len();
    bytes.extend_from_slice(b"\n\ngarbage!");
    let doc = parse(&bytes);

    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::TrailingData { len: 8 },
            end + 2,
            end + 10
        )]
    );
    // Trailing white space alone is fine.
    let mut quiet = b.buf.clone();
    quiet.extend_from_slice(b"\r\n \n");
    assert_eq!(parse(&quiet).diagnostics(), vec![]);
}

#[test]
fn missing_eof_is_reported() {
    let (b, _) = base();
    let cut = b.buf.len() - "%%EOF\n".len();
    let doc = parse(&b.buf[..cut]);

    assert_eq!(codes(&doc), vec!["missing-eof"]);
    assert_eq!(doc.revisions()[0].eof, None);
}

#[test]
fn objects_in_no_xref_section_are_reported() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let lost = b.buf.len();
    b.raw(b"7 0 obj\n(lost)\nendobj\n");
    let xref = b.table(2, &[]);
    b.trailer("/Size 8 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::UnreferencedObject {
                obj: ObjRef::new(7, 0)
            },
            lost,
            lost + 7
        )]
    );
    assert_eq!(doc.object(ObjRef::new(7, 0)), None);
}

#[test]
fn object_like_text_inside_stream_data_is_not_an_object() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.stream(2, "", b"5 0 obj\n(inside a stream)\nendobj");
    let xref = b.table(3, &[]);
    b.trailer("/Size 3 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    assert_eq!(doc.diagnostics(), vec![]);
}

#[test]
fn trailer_problems_are_reported() {
    let mut b = Builder::new();
    b.object(1, 0, "<< >>");
    let xref = b.table(3, &[]);
    b.trailer("/Size 2 /Root 7");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let size_at = b.buf.windows(8).position(|w| w == b"/Size 2 ").unwrap() + "/Size ".len();
    let root_at = b.buf.windows(7).position(|w| w == b"/Root 7").unwrap() + "/Root ".len();
    assert_eq!(
        doc.diagnostics(),
        vec![
            diag(
                RawDiagnosticKind::TrailerSizeInconsistent { size: 2, required: 3 },
                size_at,
                size_at + 1
            ),
            diag(
                RawDiagnosticKind::TrailerKeyInvalid { key: "Root" },
                root_at,
                root_at + 1
            ),
        ]
    );
}

#[test]
fn free_list_problems_are_reported() {
    let table = |entries: &str, count: usize| {
        let mut b = Builder::new();
        b.object(1, 0, "<< >>");
        let xref = b.buf.len();
        b.raw(format!("xref\n0 {count}\n{entries}").as_bytes());
        b.trailer(&format!("/Size {count} /Root 1 0 R"));
        b.startxref(xref as u64);
        (parse(&b.buf), xref)
    };
    let one = format!("{:010} 00000 n \n", HEADER.len());

    // Entry 0 in use.
    let (doc, xref) = table(&format!("0000000000 00000 n \n{one}"), 2);
    let head = xref + "xref\n0 2\n".len();
    assert_eq!(
        doc.diagnostics()
            .iter()
            .filter(|d| d.code() == "free-list-broken")
            .cloned()
            .collect::<Vec<_>>(),
        vec![diag(
            RawDiagnosticKind::FreeListBroken {
                obj: 0,
                problem: FreeListProblem::HeadNotFree
            },
            head,
            head + 18
        )]
    );
    // 0 -> 1 where 1 is in use.
    let (doc, xref) = table(&format!("0000000001 65535 f \n{one}"), 2);
    let head = xref + "xref\n0 2\n".len();
    assert_eq!(
        doc.diagnostics()
            .iter()
            .filter(|d| d.code() == "free-list-broken")
            .cloned()
            .collect::<Vec<_>>(),
        vec![diag(
            RawDiagnosticKind::FreeListBroken {
                obj: 0,
                problem: FreeListProblem::NextInUse
            },
            head,
            head + 18
        )]
    );
    // 0 -> 2 -> 2 (loop), with 1 in use.
    let (doc, xref) = table(&format!("0000000002 65535 f \n{one}0000000002 00001 f \n"), 3);
    let looped = xref + "xref\n0 3\n".len() + 40;
    assert_eq!(
        doc.diagnostics()
            .iter()
            .filter(|d| d.code() == "free-list-broken")
            .cloned()
            .collect::<Vec<_>>(),
        vec![diag(
            RawDiagnosticKind::FreeListBroken {
                obj: 2,
                problem: FreeListProblem::Loop
            },
            looped,
            looped + 18
        )]
    );
}

#[test]
fn incremental_updates_form_revisions_oldest_first() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.object(2, 0, "(old)");
    let first = b.table(3, &[]);
    b.trailer("/Size 3 /Root 1 0 R");
    b.startxref(first as u64);
    let new = b.object(2, 0, "(new)");
    let second = b.buf.len();
    b.raw(format!("xref\n0 1\n0000000000 65535 f \n2 1\n{new:010} 00000 n \n").as_bytes());
    b.trailer(&format!("/Size 3 /Root 1 0 R /Prev {first}"));
    b.startxref(second as u64);
    let doc = parse(&b.buf);

    assert_eq!(doc.diagnostics(), vec![]);
    assert_eq!(
        doc.revisions()
            .iter()
            .map(|r| (r.index, r.xref.span.start))
            .collect::<Vec<_>>(),
        [(0, first), (1, second)]
    );
    assert_eq!(
        doc.object(ObjRef::new(2, 0)).unwrap().value.value.to_string(),
        "(new)"
    );
    assert_eq!(
        doc.object_in_revision(ObjRef::new(2, 0), 0)
            .unwrap()
            .value
            .value
            .to_string(),
        "(old)"
    );
    assert_eq!(doc.object(ObjRef::new(2, 0)).unwrap().revision, 1);
    assert_eq!(doc.object(ObjRef::new(1, 0)).unwrap().revision, 0);
    assert_eq!(doc.object_in_revision(ObjRef::new(2, 0), 2), None);
    assert_eq!(doc.object_in_revision(ObjRef::new(2, 0), 5), None);
    assert_eq!(doc.trailer().and_then(|t| t.get_int(b"Prev")), Some(first as i64));
}

#[test]
fn a_prev_chain_that_loops_stops_with_a_diagnostic() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let at = b.buf.len();
    b.raw(b"xref\n0 2\n0000000000 65535 f \n");
    b.raw(format!("{:010} 00000 n \n", b.offsets[&1]).as_bytes());
    b.trailer(&format!("/Size 2 /Root 1 0 R /Prev {at}"));
    b.startxref(at as u64);
    let doc = parse(&b.buf);

    let prev_at = b.buf.windows(6).position(|w| w == b"/Prev ").unwrap() + "/Prev ".len();
    assert_eq!(doc.revisions().len(), 1);
    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::PrevCycle { offset: at as u64 },
            prev_at,
            prev_at + at.to_string().len()
        )]
    );
}

#[test]
fn a_prev_pointing_at_nothing_is_reported() {
    // /Prev 5 points into the header; /Prev -1 is no offset at all and is reported as 0.
    for (prev, offset) in [("5", 5), ("-1", 0)] {
        let mut b = Builder::new();
        b.object(1, 0, "<< /Type /Catalog >>");
        let at = b.table(2, &[]);
        b.trailer(&format!("/Size 2 /Root 1 0 R /Prev {prev}"));
        b.startxref(at as u64);
        let doc = parse(&b.buf);

        let prev_at = find(&b.buf, b"/Prev ") + "/Prev ".len();
        assert_eq!(
            doc.diagnostics(),
            vec![diag(
                RawDiagnosticKind::XrefSectionInvalid { offset },
                prev_at,
                prev_at + prev.len()
            )],
            "/Prev {prev}"
        );
        // Smoke: the section that holds the bad /Prev is still the one revision.
        assert_eq!(
            doc.revisions()
                .iter()
                .map(|r| r.xref.span.start)
                .collect::<Vec<_>>(),
            [at]
        );
    }
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

#[test]
fn decode_stream_applies_the_filter_chain() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.stream(2, "/Filter /FlateDecode", &zlib(b"q 1 0 0 1 0 0 cm Q"));
    let xref = b.table(3, &[]);
    b.trailer("/Size 3 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let obj = doc.object(ObjRef::new(2, 0)).unwrap();
    let decoded = doc.decode_stream(obj.value.value.as_stream().unwrap()).unwrap();
    assert_eq!(decoded.bytes, b"q 1 0 0 1 0 0 cm Q");
    assert_eq!(decoded.filters, vec![Name::new("FlateDecode")]);
    assert!(decoded.complete);
    assert_eq!(doc.diagnostics(), vec![]);
}

#[test]
fn indirect_filter_names_are_resolved_when_decoding() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.object(3, 0, "/ASCIIHexDecode");
    b.stream(2, "/Filter 3 0 R", b"48 69>");
    let xref = b.table(4, &[]);
    b.trailer("/Size 4 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let obj = doc.object(ObjRef::new(2, 0)).unwrap();
    assert_eq!(
        doc.decode_stream(obj.value.value.as_stream().unwrap())
            .unwrap()
            .bytes,
        b"Hi"
    );
}

#[test]
fn resolve_follows_chains_and_survives_cycles() {
    let mut b = Builder::new();
    b.object(1, 0, "2 0 R");
    b.object(2, 0, "3 0 R");
    b.object(3, 0, "42");
    b.object(4, 0, "5 0 R");
    b.object(5, 0, "4 0 R");
    let xref = b.table(6, &[]);
    b.trailer("/Size 6 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    assert_eq!(
        doc.resolve(&Object::Ref(ObjRef::new(1, 0))).into_owned(),
        Object::Int(42)
    );
    assert_eq!(
        doc.resolve(&Object::Ref(ObjRef::new(4, 0))).into_owned(),
        Object::Null
    );
    assert_eq!(
        doc.resolve(&Object::Ref(ObjRef::new(77, 0))).into_owned(),
        Object::Null
    );
    assert_eq!(doc.resolve(&Object::Int(5)).into_owned(), Object::Int(5));

    // Objects 1 to 32 each point at the next one; object 33 is 42.
    let mut b = Builder::new();
    for n in 1..33 {
        b.object(n, 0, &format!("{} 0 R", n + 1));
    }
    b.object(33, 0, "42");
    let xref = b.table(34, &[]);
    b.trailer("/Size 34 /Root 1 0 R");
    b.startxref(xref as u64);
    let long = parse(&b.buf);
    // From object 2, 42 is reached on the 32nd object read: the most that is followed.
    assert_eq!(
        long.resolve(&Object::Ref(ObjRef::new(2, 0))).into_owned(),
        Object::Int(42)
    );
    // Smoke: from object 1 it would take a 33rd read, so the chain gives null.
    assert_eq!(
        long.resolve(&Object::Ref(ObjRef::new(1, 0))).into_owned(),
        Object::Null
    );
}

#[test]
fn encrypted_documents_expose_the_dictionary_and_do_not_decode() {
    // Streams 3 (no /Type) and 4 (/Type /XObject) are encrypted; stream 5 is a /Type /XRef stream,
    // which ISO 32000-2 §7.6.1 leaves unencrypted.
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.object(2, 0, "<< /Filter /Standard /V 1 /R 2 /P -4 >>");
    b.stream(3, "/Filter /FlateDecode", &zlib(b"secret"));
    b.stream(4, "/Type /XObject /Filter /FlateDecode", &zlib(b"secret"));
    b.stream(5, "/Type /XRef /Filter /FlateDecode", &zlib(b"secret"));
    let xref = b.table(6, &[]);
    b.trailer("/Size 6 /Root 1 0 R /Encrypt 2 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    assert_eq!(
        doc.encryption().unwrap().to_string(),
        "<< /Filter /Standard /V 1 /R 2 /P -4 >>"
    );
    let decode = |num| {
        let obj = doc.object(ObjRef::new(num, 0)).unwrap();
        doc.decode_stream(obj.value.value.as_stream().unwrap()).unwrap()
    };
    let stored = Decoded {
        bytes: zlib(b"secret"),
        filters: vec![Name::new("FlateDecode")],
        complete: false,
        applied: 0,
        issues: vec![DecodeIssue::Encrypted],
    };
    assert_eq!(decode(3), stored);
    assert_eq!(decode(4), stored);
    assert_eq!(doc.diagnostics(), vec![]);
    // Smoke: the cross-reference stream is decoded.
    assert_eq!(
        decode(5),
        Decoded {
            bytes: b"secret".to_vec(),
            filters: vec![Name::new("FlateDecode")],
            complete: true,
            applied: 1,
            issues: vec![],
        }
    );
}

#[test]
fn a_direct_encrypt_dictionary_is_returned_too() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let xref = b.table(2, &[]);
    b.trailer("/Size 2 /Root 1 0 R /Encrypt << /Filter /Standard /V 4 >>");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    assert_eq!(
        doc.encryption().unwrap().to_string(),
        "<< /Filter /Standard /V 4 >>"
    );
}

/// The members of the default object stream: object 2 (the page tree) and object 3 (a page).
const PAGES: &str = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>";
const PAGE: &str = "<< /Type /Page /Parent 2 0 R >>";
/// Xref stream rows (`/W [1 2 1]`) for objects 2 and 3: compressed in stream 5, indexes 0 and 1.
const ROWS: [u8; 8] = [2, 0, 5, 0, 2, 0, 5, 1];

/// A hybrid file and where its parts are.
struct Hybrid {
    bytes: Vec<u8>,
    /// The classic table, from `xref` to the end of its trailer.
    table: Span,
    /// The data of object stream 5.
    objstm_data: Span,
}

/// An object stream body holding `two` (object 2) then `three` (object 3), and its `/First`.
fn members(two: &str, three: &str) -> (String, usize) {
    let header = format!("2 0 3 {} ", two.len() + 1);
    (format!("{header}{two}\n{three}"), header.len())
}

/// Table + xref stream + object stream, all unfiltered, with the default members and rows.
fn hybrid() -> Hybrid {
    let (body, first) = members(PAGES, PAGE);
    hybrid_with(&body, 2, first, &ROWS)
}

/// Table + xref stream 6 + object stream 5 (`body`, `/N n`, `/First first`), all unfiltered.
/// `rows` are the xref stream's entries for objects 2 and 3.
fn hybrid_with(body: &str, n: usize, first: usize, rows: &[u8]) -> Hybrid {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog /Pages 2 0 R >>");
    let data = b.stream(
        5,
        &format!("/Type /ObjStm /N {n} /First {first}"),
        body.as_bytes(),
    );
    let xs = b.buf.len();
    b.stream(6, "/Type /XRef /W [1 2 1] /Index [2 2] /Size 7", rows);
    b.offsets.insert(6, xs);
    // Table: 2 and 3 are free in the table; the stream supplies them.
    let at = b.buf.len();
    let (o1, o5, o6) = (b.offsets[&1], b.offsets[&5], b.offsets[&6]);
    b.raw(format!(
        "xref\n0 7\n0000000000 65535 f \n{o1:010} 00000 n \n0000000000 00000 f \n0000000000 00000 f \n0000000000 00000 f \n{o5:010} 00000 n \n{o6:010} 00000 n \n"
    ).as_bytes());
    b.trailer(&format!("/Size 7 /Root 1 0 R /XRefStm {xs}"));
    let table_end = b.buf.len() - 1;
    b.startxref(at as u64);
    Hybrid {
        bytes: b.buf,
        table: Span::new(at, table_end),
        objstm_data: Span::new(data, data + body.len()),
    }
}

#[test]
fn hybrid_files_merge_the_xref_stream_entries() {
    let h = hybrid();
    let doc = parse(&h.bytes);

    assert_eq!(doc.diagnostics(), vec![]);
    assert_eq!(doc.revisions().len(), 1);
    assert_eq!(doc.revisions()[0].xref.span, h.table);
    assert_eq!(
        doc.object_refs(),
        (1..=3)
            .chain(5..=6)
            .map(|n| ObjRef::new(n, 0))
            .collect::<Vec<_>>()
    );
    let pages = doc.object(ObjRef::new(2, 0)).unwrap();
    assert_eq!(
        pages.location,
        ObjLocation::InObjectStream {
            stream: ObjRef::new(5, 0),
            index: 0
        }
    );
    assert_eq!(
        pages.value.value.to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"
    );
    // Spans of compressed objects index into the decoded object stream.
    assert_eq!(
        pages.span.slice(doc.object_stream_data(&pages).unwrap()).unwrap(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>"
    );
    let page = doc.object(ObjRef::new(3, 0)).unwrap();
    assert_eq!(
        page.location,
        ObjLocation::InObjectStream {
            stream: ObjRef::new(5, 0),
            index: 1
        }
    );
    assert_eq!(page.value.value.to_string(), "<< /Type /Page /Parent 2 0 R >>");
}

#[test]
fn object_stream_index_mismatch_is_reported() {
    // The xref stream swaps the indexes of objects 2 and 3.
    let (body, first) = members(PAGES, PAGE);
    let h = hybrid_with(&body, 2, first, &[2, 0, 5, 1, 2, 0, 5, 0]);
    let doc = parse(&h.bytes);

    let mismatch = |index, expected, found| {
        diag(
            RawDiagnosticKind::ObjStmEntryMismatch {
                stream: ObjRef::new(5, 0),
                index,
                expected,
                found,
            },
            h.table.start,
            h.table.end,
        )
    };
    assert_eq!(
        doc.diagnostics(),
        vec![mismatch(1, 2, Some(3)), mismatch(0, 3, Some(2))]
    );
    // Smoke: the members are still found by object number.
    assert_eq!(
        doc.object(ObjRef::new(3, 0)).unwrap().value.value.to_string(),
        "<< /Type /Page /Parent 2 0 R >>"
    );
}

#[test]
fn an_unreadable_member_is_reported_after_its_index_is_corrected() {
    // Both rows say index 0; member 1 (object 3) is a lone `]`.
    let (body, first) = members(PAGES, "]");
    let h = hybrid_with(&body, 2, first, &[2, 0, 5, 0, 2, 0, 5, 0]);
    let doc = parse(&h.bytes);

    assert_eq!(
        doc.diagnostics(),
        vec![
            diag(
                RawDiagnosticKind::ObjStmMemberMalformed {
                    stream: ObjRef::new(5, 0),
                    index: 1
                },
                h.objstm_data.start,
                h.objstm_data.end
            ),
            diag(
                RawDiagnosticKind::ObjStmEntryMismatch {
                    stream: ObjRef::new(5, 0),
                    index: 0,
                    expected: 3,
                    found: Some(2)
                },
                h.table.start,
                h.table.end
            ),
        ]
    );
    // Smoke: object 2, at the index its row names, is read normally.
    assert_eq!(
        doc.object(ObjRef::new(2, 0)).unwrap().value.value.to_string(),
        PAGES
    );
}

#[test]
fn an_object_stream_member_may_nest_to_the_limit() {
    // Object 2 is 96 nested empty arrays (the limit).
    let nested = format!("{}{}", "[".repeat(96), "]".repeat(96));
    let (body, first) = members(&nested, PAGE);
    let h = hybrid_with(&body, 2, first, &ROWS);
    let doc = parse(&h.bytes);

    assert_eq!(doc.diagnostics(), vec![]);
    assert_eq!(
        doc.object(ObjRef::new(2, 0)).unwrap().value.value.to_string(),
        nested
    );
    // Smoke: one level more is too deep, reported on the object stream's data.
    let deeper = format!("{}{}", "[".repeat(97), "]".repeat(97));
    let (body, first) = members(&deeper, PAGE);
    let h = hybrid_with(&body, 2, first, &ROWS);
    assert_eq!(
        parse(&h.bytes).diagnostics(),
        vec![diag(
            RawDiagnosticKind::NestingTooDeep,
            h.objstm_data.start,
            h.objstm_data.end
        )]
    );
}

#[test]
fn compressed_entries_naming_a_missing_object_stream_are_reported() {
    // Both rows name object stream 8, which the file does not have.
    let (body, first) = members(PAGES, PAGE);
    let h = hybrid_with(&body, 2, first, &[2, 0, 8, 0, 2, 0, 8, 1]);
    let doc = parse(&h.bytes);

    let missing = |num| {
        diag(
            RawDiagnosticKind::ObjStmContainerMissing {
                obj: ObjRef::new(num, 0),
                stream: 8,
            },
            h.table.start,
            h.table.end,
        )
    };
    assert_eq!(doc.diagnostics(), vec![missing(2), missing(3)]);
    // Smoke: the objects cannot be read, the table's own object still can.
    assert_eq!(doc.object(ObjRef::new(2, 0)), None);
    assert!(doc.object(ObjRef::new(1, 0)).is_some());
}

#[test]
fn an_object_stream_header_shorter_than_n_is_reported() {
    // /N 2 /First 3, but the header `2 0` holds one pair and there are no member bytes.
    let short_header = |h: &Hybrid| {
        let on_data = |kind| diag(kind, h.objstm_data.start, h.objstm_data.end);
        vec![
            on_data(RawDiagnosticKind::ObjStmMalformed {
                stream: ObjRef::new(5, 0),
                detail: "header has fewer number pairs than /N",
            }),
            on_data(RawDiagnosticKind::ObjStmMemberMalformed {
                stream: ObjRef::new(5, 0),
                index: 0,
            }),
            diag(
                RawDiagnosticKind::ObjStmEntryMismatch {
                    stream: ObjRef::new(5, 0),
                    index: 1,
                    expected: 3,
                    found: None,
                },
                h.table.start,
                h.table.end,
            ),
        ]
    };
    let h = hybrid_with("2 0", 2, 3, &ROWS);

    assert_eq!(parse(&h.bytes).diagnostics(), short_header(&h));
    // Smoke: a seven-byte header whose second pair is a keyword is reported the same way.
    let longer = hybrid_with("2 0 x  ", 2, 7, &ROWS);
    assert_eq!(parse(&longer.bytes).diagnostics(), short_header(&longer));
}

#[test]
fn unterminated_containers_in_objects_are_reported_with_spans() {
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog /K [1 2");
    let xref = b.table(2, &[]);
    b.trailer("/Size 2 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let kinds: Vec<_> = doc.diagnostics().iter().map(|d| d.kind.clone()).collect();
    assert!(kinds.contains(&RawDiagnosticKind::UnterminatedContainer {
        container: ContainerKind::Array
    }));
    assert!(kinds.contains(&RawDiagnosticKind::UnterminatedContainer {
        container: ContainerKind::Dict
    }));
    // Smoke: whatever was readable is still available.
    assert_eq!(
        doc.object(ObjRef::new(1, 0))
            .unwrap()
            .value
            .value
            .as_dict()
            .unwrap()
            .get_name(b"Type"),
        Some(&Name::new("Catalog"))
    );
}

#[test]
fn diagnostics_display_their_code_span_and_message() {
    // Five bytes of junk before the header shift every offset the file records by five.
    let (b, _) = base();
    let mut bytes = b"junk\n".to_vec();
    bytes.extend_from_slice(&b.buf);
    let doc = parse(&bytes);

    assert_eq!(
        doc.diagnostics()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        vec![
            "header-not-at-start at 5..13: the %PDF- header starts at byte 5 instead of byte 0",
            "xref-offset-wrong at 224..242: xref records object 1 0 R at offset 15 but it starts at 20",
            "xref-offset-wrong at 244..262: xref records object 2 0 R at offset 64 but it starts at 69",
            "xref-offset-wrong at 264..282: xref records object 3 0 R at offset 121 but it starts at 126",
            "startxref-wrong at 318..331: startxref records 190 but the newest xref section starts at 195",
        ]
    );
    // Smoke: without the junk, the same file has nothing to report.
    assert_eq!(parse(&b.buf).diagnostics(), vec![]);
}

#[test]
fn an_xref_keyword_at_byte_zero_is_not_a_section_but_one_at_byte_one_is() {
    // `xref` at byte 0, then the header at 5, object 1 and a trailer; no startxref.
    let mut a = b"xref\n".to_vec();
    a.extend_from_slice(HEADER);
    a.extend_from_slice(b"1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< /Size 2 /Root 1 0 R >>\n");
    let end = a.len();

    assert_eq!(
        parse(&a).diagnostics(),
        vec![
            diag(RawDiagnosticKind::HeaderNotAtStart { offset: 5 }, 5, 13),
            diag(RawDiagnosticKind::StartxrefMissing, end, end),
            diag(
                RawDiagnosticKind::XrefRebuilt {
                    sections: 0,
                    objects: 1
                },
                end,
                end
            ),
        ]
    );
    // Smoke: a whole table after one newline is found by the rebuild, so object 1 (which it does
    // not list) is unreferenced.
    let mut b = b"\nxref\n0 1\n0000000000 65535 f \ntrailer\n<< /Size 2 /Root 1 0 R >>\n".to_vec();
    let h = b.len();
    b.extend_from_slice(HEADER);
    let o1 = b.len();
    b.extend_from_slice(b"1 0 obj\n<< /Type /Catalog >>\nendobj\n");
    let end = b.len();
    assert_eq!(
        parse(&b).diagnostics(),
        vec![
            diag(RawDiagnosticKind::HeaderNotAtStart { offset: h }, h, h + 8),
            diag(
                RawDiagnosticKind::UnreferencedObject {
                    obj: ObjRef::new(1, 0)
                },
                o1,
                o1 + 7
            ),
            diag(RawDiagnosticKind::StartxrefMissing, end, end),
            diag(
                RawDiagnosticKind::XrefRebuilt {
                    sections: 1,
                    objects: 1
                },
                end,
                end
            ),
        ]
    );
}

#[test]
fn a_negative_xrefstm_is_reported_as_offset_zero() {
    // The base file with `/XRefStm -1` in its trailer.
    let xrefstm = |value: &str| {
        let mut b = Builder::new();
        b.object(1, 0, "<< /Type /Catalog /Pages 2 0 R >>");
        b.object(2, 0, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        b.object(3, 0, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>");
        let xref = b.table(4, &[]);
        b.trailer(&format!("/Size 4 /Root 1 0 R /XRefStm {value}"));
        b.startxref(xref as u64);
        let at = find(&b.buf, b"/XRefStm ") + "/XRefStm ".len();
        (parse(&b.buf), at)
    };
    let (doc, at) = xrefstm("-1");

    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::XrefSectionInvalid { offset: 0 },
            at,
            at + 2
        )]
    );
    // Smoke: an offset that names no xref stream is reported as written.
    let (doc, at) = xrefstm("5");
    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::XrefSectionInvalid { offset: 5 },
            at,
            at + 1
        )]
    );
}

#[test]
fn at_most_ten_thousand_revisions_are_followed() {
    // 10 001 tables, each listing object 1, each with /Prev to the one before and its own
    // startxref and %%EOF.
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let mut starts: Vec<usize> = Vec::new();
    for _ in 0..10_001 {
        let at = b.table(2, &[]);
        match starts.last() {
            None => b.trailer("/Size 2 /Root 1 0 R"),
            Some(prev) => b.trailer(&format!("/Size 2 /Root 1 0 R /Prev {prev}")),
        };
        b.startxref(at as u64);
        starts.push(at);
    }
    let doc = parse(&b.buf);

    // The newest 10 000 are kept, oldest first; the oldest table is dropped without a diagnostic.
    assert_eq!(
        doc.revisions()
            .iter()
            .map(|r| (r.index, r.xref.span.start))
            .collect::<Vec<_>>(),
        starts[1..].iter().copied().enumerate().collect::<Vec<_>>()
    );
    assert_eq!(doc.diagnostics(), vec![]);
    // Smoke: object 1 is read from the newest revision.
    assert_eq!(doc.object(ObjRef::new(1, 0)).unwrap().revision, 9_999);
}

#[test]
fn a_prev_pointing_at_nothing_falls_back_to_an_older_unvisited_section() {
    // Section A (with its startxref), section B with /Prev 99999 (past the end of the file),
    // section C that nothing points at, then the final startxref naming B.
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let a = b.table(2, &[]);
    b.trailer("/Size 2 /Root 1 0 R");
    b.startxref(a as u64);
    let sb = b.table(2, &[]);
    b.trailer("/Size 2 /Root 1 0 R /Prev 99999");
    let c = b.table(2, &[]);
    b.trailer("/Size 2 /Root 1 0 R");
    b.startxref(sb as u64);
    let doc = parse(&b.buf);

    assert!(c > sb && sb > a, "C {c} is after B {sb}, which is after A {a}");
    // A is older than B and closer to nothing else: it is taken, not C, which comes after B.
    assert_eq!(
        doc.revisions()
            .iter()
            .map(|r| (r.index, r.xref.span.start))
            .collect::<Vec<_>>(),
        [(0, a), (1, sb)]
    );
    let prev_at = find(&b.buf, b"99999");
    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::XrefSectionOffsetWrong {
                recorded: 99_999,
                actual: a as u64
            },
            prev_at,
            prev_at + 5
        )]
    );
    // Smoke: A keeps its own startxref.
    assert_eq!(doc.revisions()[0].startxref.map(|s| s.offset), Some(a as u64));
}

#[test]
fn a_rebuilt_trailer_may_nest_to_the_limit() {
    // No xref; the trailer holds 95 nested arrays (96 levels with the dictionary) before /Size.
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.raw(
        format!(
            "trailer\n<< /A {}{} /Size 2 /Root 1 0 R >>\n",
            "[".repeat(95),
            "]".repeat(95)
        )
        .as_bytes(),
    );
    let end = b.buf.len();
    let doc = parse(&b.buf);

    assert_eq!(
        doc.trailer()
            .unwrap()
            .keys()
            .map(Name::to_string_lossy)
            .collect::<Vec<_>>(),
        ["A", "Size", "Root"]
    );
    assert_eq!(
        doc.diagnostics(),
        vec![
            diag(RawDiagnosticKind::StartxrefMissing, end, end),
            diag(
                RawDiagnosticKind::XrefRebuilt {
                    sections: 0,
                    objects: 1
                },
                end,
                end
            ),
        ]
    );
    // Smoke: /Root is read after the nested arrays.
    assert_eq!(
        doc.trailer().unwrap().get(b"Root").map(|v| &v.value),
        Some(&Object::Ref(ObjRef::new(1, 0)))
    );
}

#[test]
fn a_wrong_startxref_with_no_xref_anywhere_is_reported_once() {
    // Object 1 and a trailer, no xref section; startxref says 9999, past the end of the file.
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    b.raw(b"trailer\n<< /Size 2 /Root 1 0 R >>\n");
    let sx = b.buf.len();
    b.startxref(9999);
    let end = b.buf.len();
    let doc = parse(&b.buf);

    let sx_span = Span::new(sx, sx + "startxref\n9999".len());
    assert_eq!(
        doc.diagnostics(),
        vec![
            diag(
                RawDiagnosticKind::StartxrefWrong {
                    recorded: 9999,
                    actual: None
                },
                sx_span.start,
                sx_span.end
            ),
            diag(
                RawDiagnosticKind::XrefRebuilt {
                    sections: 0,
                    objects: 1
                },
                end,
                end
            ),
        ]
    );
    // Smoke: the rebuilt revision still records the startxref and %%EOF that close the file.
    assert_eq!(
        doc.revisions()[0].startxref,
        Some(StartXref {
            offset: 9999,
            span: sx_span
        })
    );
    assert_eq!(doc.revisions()[0].eof, Some(Span::new(end - 6, end - 1)));
}

#[test]
fn the_last_of_two_startxrefs_closes_the_newest_revision() {
    // The base file, then a second `startxref` naming the same table and a second %%EOF.
    let (mut b, xref) = base();
    let first = rfind(&b.buf, b"startxref");
    let second = b.buf.len();
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    let span_at = |at: usize| Span::new(at, at + "startxref\n".len() + xref.to_string().len());
    assert_eq!(
        doc.revisions()[0].startxref,
        Some(StartXref {
            offset: xref as u64,
            span: span_at(second)
        })
    );
    assert_eq!(doc.diagnostics(), vec![]);
    // Smoke: without the second one, the first closes it.
    let (base_only, _) = base();
    assert_eq!(
        parse(&base_only.buf).revisions()[0].startxref,
        Some(StartXref {
            offset: xref as u64,
            span: span_at(first)
        })
    );
}

#[test]
fn a_startxref_of_zero_after_an_older_revision_is_accepted() {
    // Two revisions; the older one is closed by `startxref 0`, as the first-page trailer of a
    // linearized file is (ISO 32000-2 Annex F).
    let older = |closing: u64| {
        let mut b = Builder::new();
        b.object(1, 0, "<< /Type /Catalog >>");
        b.object(2, 0, "(old)");
        let first = b.table(3, &[]);
        b.trailer("/Size 3 /Root 1 0 R");
        let sx = b.buf.len();
        b.startxref(closing);
        let new = b.object(2, 0, "(new)");
        let second = b.buf.len();
        b.raw(format!("xref\n0 1\n0000000000 65535 f \n2 1\n{new:010} 00000 n \n").as_bytes());
        b.trailer(&format!("/Size 3 /Root 1 0 R /Prev {first}"));
        b.startxref(second as u64);
        (parse(&b.buf), first, sx)
    };
    let (doc, ..) = older(0);

    assert_eq!(doc.diagnostics(), vec![]);
    // Smoke: any other offset that names no section is wrong.
    let (doc, first, sx) = older(7);
    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::StartxrefWrong {
                recorded: 7,
                actual: Some(first as u64)
            },
            sx,
            sx + "startxref\n7".len()
        )]
    );
}

#[test]
fn an_empty_table_needs_a_size_of_zero_only() {
    // Object 1, then a table with no entries and `/Size 0`.
    let empty_table = |size: &str| {
        let mut b = Builder::new();
        let o1 = b.object(1, 0, "<< /Type /Catalog >>");
        let at = b.buf.len();
        b.raw(b"xref\n0 0\n");
        b.trailer(&format!("/Size {size} /Root 1 0 R"));
        b.startxref(at as u64);
        let size_at = find(&b.buf, b"/Size ") + "/Size ".len();
        (parse(&b.buf), o1, size_at)
    };
    let (doc, o1, _) = empty_table("0");

    let unreferenced = diag(
        RawDiagnosticKind::UnreferencedObject {
            obj: ObjRef::new(1, 0),
        },
        o1,
        o1 + 7,
    );
    assert_eq!(doc.diagnostics(), vec![unreferenced.clone()]);
    // Smoke: a negative /Size is inconsistent even with no entries.
    let (doc, _, size_at) = empty_table("-1");
    assert_eq!(
        doc.diagnostics(),
        vec![
            unreferenced,
            diag(
                RawDiagnosticKind::TrailerSizeInconsistent {
                    size: -1,
                    required: 0
                },
                size_at,
                size_at + 2
            ),
        ]
    );
}

#[test]
fn only_the_newest_trailer_needs_a_root() {
    // One revision whose trailer has /Size only.
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let xref = b.table(2, &[]);
    b.trailer("/Size 2");
    let trailer_end = b.buf.len() - 1;
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::TrailerKeyMissing { key: "Root" },
            xref,
            trailer_end
        )]
    );
    // Smoke: the same trailer in an older revision, under a newest one with /Root, is fine.
    let second = b.buf.len();
    b.raw(b"xref\n0 1\n0000000000 65535 f \n");
    b.trailer(&format!("/Size 2 /Root 1 0 R /Prev {xref}"));
    b.startxref(second as u64);
    assert_eq!(parse(&b.buf).diagnostics(), vec![]);
}

#[test]
fn an_object_starting_where_stream_data_ends_is_not_inside_the_stream() {
    // Stream 2 declares 4 bytes (`abc` and LF) and has no `endstream`; object 7 starts right
    // after those 4 bytes, at h, and no xref entry lists it.
    let mut b = Builder::new();
    b.object(1, 0, "<< /Type /Catalog >>");
    let two = b.buf.len();
    b.raw(b"2 0 obj\n<< /Length 4 >>\nstream\nabc\n");
    b.offsets.insert(2, two);
    let h = b.buf.len();
    b.raw(b"7 0 obj (x) endobj\n");
    let xref = b.table(3, &[]);
    b.trailer("/Size 3 /Root 1 0 R");
    b.startxref(xref as u64);
    let doc = parse(&b.buf);

    assert_eq!(
        doc.diagnostics(),
        vec![
            diag(RawDiagnosticKind::MissingEndstream, h, h),
            diag(RawDiagnosticKind::MissingEndobj, h, h),
            diag(
                RawDiagnosticKind::UnreferencedObject {
                    obj: ObjRef::new(7, 0)
                },
                h,
                h + 7
            ),
        ]
    );
    // Smoke: with /Length 5 the data covers the `7`, and the header is inside the stream.
    let mut longer = b.buf.clone();
    longer[two + "2 0 obj\n<< /Length ".len()] = b'5';
    assert_eq!(
        parse(&longer).diagnostics(),
        vec![
            diag(RawDiagnosticKind::MissingEndstream, h + 1, h + 1),
            diag(RawDiagnosticKind::MissingEndobj, h + 2, h + 2),
        ]
    );
}

#[test]
fn an_object_listed_twice_in_one_table_is_reported() {
    // Subsection `0 2` lists object 1, then subsection `1 1` lists it again at the same offset.
    let table = |second: &str| {
        let mut b = Builder::new();
        let o1 = b.object(1, 0, "<< /Type /Catalog >>");
        let at = b.buf.len();
        b.raw(format!("xref\n0 2\n0000000000 65535 f \n{o1:010} 00000 n \n1 1\n{second}").as_bytes());
        b.trailer("/Size 2 /Root 1 0 R");
        b.startxref(at as u64);
        (parse(&b.buf), o1, at)
    };
    let o1 = table("").1;
    let (doc, _, at) = table(&format!("{o1:010} 00000 n \n"));

    assert_eq!(
        doc.diagnostics(),
        vec![diag(
            RawDiagnosticKind::XrefDuplicateEntry { num: 1 },
            at + 53,
            at + 71
        )]
    );
    // Smoke: a free entry listed after the in-use one does not hide it and is not reported.
    let (doc, ..) = table("0000000000 00000 f \n");
    assert_eq!(doc.diagnostics(), vec![]);
    assert!(doc.object(ObjRef::new(1, 0)).is_some());
}
