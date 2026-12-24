//! The `pub(crate)` helpers the tags module builds on: per-page MCIDs, their boxes and text.

#![allow(clippy::unwrap_used)]

use pretty_assertions::assert_eq;

use crate::test_support::fixture;
use crate::{ObjRef, Rect};

#[test]
fn mcids_on_page_are_sorted_and_unique() {
    let tagged = fixture("tagged-simple");
    let untagged = fixture("untagged-content");
    let none = fixture("minimal-one-page");

    assert_eq!(tagged.mcids_on_page(0), [0, 1]);
    // Facts list [0, 1, 1, 2]: the duplicate collapses.
    assert_eq!(untagged.mcids_on_page(0), [0, 1, 2]);
    assert_eq!(none.mcids_on_page(0), Vec::<i32>::new());
    assert_eq!(tagged.mcids_on_page(9), Vec::<i32>::new());
}

#[test]
fn mc_text_and_bbox_follow_the_sequences() {
    let doc = fixture("tagged-simple");

    assert_eq!(doc.mc_text_in(0, 0, None), "Heading");
    assert_eq!(doc.mc_text_in(0, 1, None), "Body paragraph");
    assert_eq!(doc.mc_text_in(0, 7, None), "");
    assert_eq!(doc.mc_text_in(3, 0, None), "");
    let heading = doc.mc_bbox(0, 0).unwrap();
    assert_eq!(
        (
            heading.x0,
            heading.y0,
            (heading.x1 * 1000.0).round() / 1000.0,
            heading.y1
        ),
        (20.0, 144.72, 109.376, 167.232)
    );
    assert_eq!(doc.mc_bbox(0, 7), None);
    assert!(doc.mc_bbox(0, 1).unwrap().y1 < heading.y0);
}

#[test]
fn duplicate_mcids_aggregate_in_paint_order() {
    let doc = fixture("untagged-content");

    assert_eq!(doc.mc_text_in(0, 1, None), "Tagged twoTagged again");
    assert_eq!(doc.mc_text_in(0, 2, None), "Nested");
    let both = doc.mc_bbox(0, 1).unwrap();
    assert_eq!((both.y0, both.y1), (57.36, 108.616));
    assert!(both.contains_rect(&Rect::new(20.0, 60.0, 30.0, 70.0)));
}

#[test]
fn stream_scoped_variants_separate_page_and_forms() {
    let doc = fixture("form-xobject-nesting");
    let form_a = Some(ObjRef::new(6, 0));
    let form_b = Some(ObjRef::new(7, 0));

    assert_eq!(doc.mc_text_in(0, 0, None), "Page text");
    assert_eq!(doc.mc_text_in(0, 0, form_a), "Form A");
    assert_eq!(doc.mc_text_in(0, 0, form_b), "Form B");
    assert_eq!(doc.mc_text_in(0, 0, Some(ObjRef::new(99, 0))), "");
    let page = doc.mc_bbox_in(0, 0, None).unwrap();
    let a = doc.mc_bbox_in(0, 0, form_a).unwrap();
    let all = doc.mc_bbox(0, 0).unwrap();
    assert!(all.contains_rect(&page) && all.contains_rect(&a));
    assert!(page.y0 > a.y1, "page text {page:?} is above form A {a:?}");
    assert_eq!(doc.mc_bbox_in(0, 0, Some(ObjRef::new(99, 0))), None);
}

/// A one-page document (100 x 100 pt) with `content`, `/F1` Helvetica with a `/ToUnicode` map
/// and `/F2` Helvetica without one.
fn one_page(content: &str) -> crate::Document {
    use pdfxray_fixtures::writer::{PdfVersion, PdfWriter, Trailer};

    let cmap = concat!(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n",
        "/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n",
        "/CMapName /Adobe-Identity-UCS def /CMapType 2 def\n",
        "1 begincodespacerange <00> <FF> endcodespacerange\n",
        "2 beginbfchar <41> <0041> <42> <0042> endbfchar\n",
        "endcmap CMapName currentdict /CMap defineresource pop end end",
    );
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> /Contents 4 0 R >>",
    );
    w.stream(4, "", content.as_bytes());
    w.object(
        5,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 7 0 R >>",
    );
    w.object(6, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    w.stream(7, "", cmap.as_bytes());
    w.finish_table(&Trailer::new(1)).unwrap();
    crate::Document::from_bytes("one-page.pdf", w.into_output().unwrap().bytes).unwrap()
}

#[test]
fn char_codes_without_a_font_take_the_fewest_bytes_that_hold_them() {
    let code = |value| super::char_code_of(value, true, None);

    assert_eq!(
        super::char_code_of(0, false, None),
        super::CharCode {
            value: 0,
            hex: "00".to_owned(),
            bytes: 1,
            known: false,
        },
        "an unknown code is 0, one byte"
    );
    assert_eq!(
        [0x41, 0x100, 0x1_0000, 0x100_0000].map(|v| {
            let c = code(v);
            (c.hex, c.bytes)
        }),
        [
            ("41".to_owned(), 1),
            ("0100".to_owned(), 2),
            ("010000".to_owned(), 3),
            ("01000000".to_owned(), 4),
        ]
    );
    // Smoke: the largest one-byte code still fits in one byte.
    assert_eq!((code(0xFF).hex, code(0xFF).bytes), ("FF".to_owned(), 1));
}

#[test]
fn a_text_of_exactly_the_limit_is_shown_whole() {
    assert_eq!(super::tree::truncate("Heading", 7), "Heading");
    // Smoke: one character more is cut to the limit, the ellipsis included.
    assert_eq!(super::tree::truncate("Headings", 7), "Headin\u{2026}");
}

#[test]
fn content_hits_list_only_what_the_layer_shows() {
    // A 20 x 20 fill (op 3) tagged MCID 0, inside artifact 0.
    let doc = one_page("/Artifact BMC /P << /MCID 0 >> BDC 10 10 20 20 re f EMC EMC");
    let at = crate::Point::new(20.0, 20.0);
    let fill = crate::NodeId::Op { page: 0, ix: 3 };
    let tagged = crate::NodeId::MarkedContent { page: 0, mcid: 0 };
    let artifact = crate::NodeId::Artifact { page: 0, seq: 0 };

    let hits = |layer| doc.content_hits(0, at, layer);

    assert_eq!(hits(crate::LayerMode::Tags), std::slice::from_ref(&tagged));
    assert_eq!(hits(crate::LayerMode::Artifacts), std::slice::from_ref(&artifact));
    assert_eq!(hits(crate::LayerMode::Content), std::slice::from_ref(&fill));
    // Smoke: every layer together lists the operator, then the sequences innermost first.
    assert_eq!(hits(crate::LayerMode::All), [fill, tagged, artifact]);
}

#[test]
fn text_runs_and_mc_facts_call_only_hidden_glyphs_invisible() {
    // MCID 0 shows "A" in fill mode (op 4), MCID 1 "B" in mode 3 (op 12), MCID 2 only a path.
    let doc = one_page(concat!(
        "/P << /MCID 0 >> BDC BT /F2 10 Tf 10 50 Td (A) Tj ET EMC ",
        "/P << /MCID 1 >> BDC BT /F2 10 Tf 3 Tr 10 30 Td (B) Tj ET EMC ",
        "/Figure << /MCID 2 >> BDC 10 10 5 5 re f EMC",
    ));
    let facts = |mcid| doc.mc_facts(0, mcid, None).unwrap();

    let runs = doc.text_runs(0);

    assert_eq!(
        runs,
        [
            super::runs::TextRun {
                kind: super::RunKind::Tagged(0, None),
                first_op: 4,
                text: "A".to_owned(),
                invisible: false,
            },
            super::runs::TextRun {
                kind: super::RunKind::Tagged(1, None),
                first_op: 12,
                text: "B".to_owned(),
                invisible: true,
            },
        ]
    );
    assert_eq!(
        facts(2),
        super::runs::McFacts {
            first_op: Some(15),
            ..super::runs::McFacts::default()
        },
        "a sequence without glyphs has nothing invisible"
    );
    // Smoke: the hidden glyph makes its sequence invisible, the shown one does not.
    assert_eq!((facts(0).invisible, facts(1).invisible), (false, true));
}

#[test]
fn each_operator_reads_where_the_unicode_of_its_own_font_comes_from() {
    // One sequence, three operators: "A" in /F1 (ToUnicode), "B" in /F2 (encoding), "AB" in /F1.
    let doc = one_page(
        "/P << /MCID 0 >> BDC BT /F1 10 Tf 10 50 Td (A) Tj /F2 10 Tf (B) Tj /F1 10 Tf (AB) Tj ET EMC",
    );
    let mut seen = Vec::new();

    doc.mc_glyphs_each(0, 0, None, &mut super::FontCache::default(), &mut |g| {
        seen.push((g.text.map(str::to_owned), g.code, g.source));
    });

    let fact = |text: &str, source| (Some(text.to_owned()), u32::from(text.as_bytes()[0]), source);
    assert_eq!(
        seen,
        [
            fact("A", crate::UnicodeSource::ToUnicode),
            fact("B", crate::UnicodeSource::Encoding),
            fact("A", crate::UnicodeSource::ToUnicode),
            fact("B", crate::UnicodeSource::ToUnicode),
        ]
    );
    // Smoke: an MCID the page does not have hands over nothing.
    let mut none = 0;
    doc.mc_glyphs_each(0, 9, None, &mut super::FontCache::default(), &mut |_| none += 1);
    assert_eq!(none, 0);
}
