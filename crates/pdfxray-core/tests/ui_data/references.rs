//! Object references.

use pretty_assertions::assert_eq;

use super::*;

#[test]
fn the_content_stream_of_the_minimal_page_is_used_by_the_page_and_uses_its_font() {
    let doc = open("minimal-one-page");

    let stream = doc.object_refs(r(4));
    let font = doc.object_refs(r(5));
    let page = doc.object_refs(r(3));

    assert_eq!(stream.used_by, vec![(r(3), "/Contents".to_owned())]);
    assert_eq!(stream.uses.len(), 1);
    let f1 = &stream.uses[0];
    assert_eq!(
        (f1.name.as_str(), f1.obj, f1.kind, f1.summary.as_str()),
        ("F1", Some(r(5)), ResKind::Font, "Helvetica · 13 glyphs")
    );
    assert_eq!(font.used_by, vec![(r(3), "/Resources/Font/F1".to_owned())]);
    assert_eq!(font.uses, vec![], "a font runs no operators");
    assert_eq!(page.used_by, vec![(r(2), "/Kids[0]".to_owned())]);
    assert_eq!(
        page.uses, stream.uses,
        "the page's own operators are the stream's"
    );
    assert_eq!(doc.object_refs(r(99)).used_by, vec![]);
    assert_eq!(doc.object_refs(r(99)).uses, vec![]);
}

#[test]
fn inherited_resources_resolve_through_the_pages_node_and_forms_with_their_own() {
    let doc = open("resources-inheritance");

    let page1 = doc.object_refs(r(6));
    let form = doc.object_refs(r(12));
    let font = doc.object_refs(r(9));

    let used: Vec<(&str, Option<ObjRef>, ResKind)> = page1
        .uses
        .iter()
        .map(|u| (u.name.as_str(), u.obj, u.kind))
        .collect();
    assert_eq!(
        used,
        [
            ("F1", Some(r(9)), ResKind::Font),
            ("F2", Some(r(10)), ResKind::Font),
            ("Fm1", Some(r(12)), ResKind::XObject),
            ("Fm2", Some(r(13)), ResKind::XObject),
            ("GS1", Some(r(15)), ResKind::ExtGState),
        ]
    );
    assert_eq!(page1.uses[0].summary, "Helvetica · 32 glyphs");
    assert_eq!(page1.uses[2].summary, "form XObject");
    assert_eq!(page1.uses[4].summary, "ExtGState · fill alpha 0.5");
    assert_eq!(page1.used_by, vec![(r(3), "/Contents".to_owned())]);
    // Page 2's own font F1 is a different object; the page nodes inherit /Resources from /Pages.
    assert_eq!(
        doc.object_refs(r(7))
            .uses
            .iter()
            .map(|u| u.obj)
            .collect::<Vec<_>>(),
        [Some(r(14))]
    );
    assert_eq!(
        font.used_by,
        vec![
            (r(2), "/Resources/Font/F1".to_owned()),
            (r(12), "/Resources/Font/F1".to_owned())
        ],
        "the Pages node and the form's own resources both name it"
    );
    assert_eq!(form.uses.len(), 1);
    assert_eq!((form.uses[0].name.as_str(), form.uses[0].obj), ("F1", Some(r(9))));
    assert_eq!(
        doc.object_refs(r(2)).used_by.len(),
        4,
        "the catalog and three kids point at /Pages"
    );
}

#[test]
fn used_resources_count_glyphs_for_fonts_only_and_name_extgstate_settings() {
    // /F1 shows one glyph, /F2 is selected but shows none; an image; four graphics states:
    // equal alphas, alphas 1e-9 apart, /SMask /None and a soft mask.
    let doc = single_page(
        "/MediaBox [0 0 100 100] /Resources << /Font << /F1 5 0 R /F2 6 0 R >> /XObject << /Im1 7 0 R >> \
         /ExtGState << /GS1 8 0 R /GS2 9 0 R /GS3 10 0 R /GS4 11 0 R >> >>",
        "BT /F1 12 Tf 10 10 Td (A) Tj /F2 12 Tf ET /Im1 Do /GS1 gs /GS2 gs /GS3 gs /GS4 gs",
        |w| {
            w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
            w.object(6, "<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>");
            w.stream(
                7,
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
                &[0; 4],
            );
            w.object(8, "<< /Type /ExtGState /ca 0.5 /CA 0.5 >>");
            w.object(9, "<< /Type /ExtGState /ca 0.000000001 /CA 0 >>");
            w.object(10, "<< /Type /ExtGState /SMask /None >>");
            w.object(11, "<< /Type /ExtGState /SMask << /S /Alpha >> >>");
        },
    );

    let uses = doc.object_refs(r(4)).uses;

    let resource = |name: &str, obj: u32, kind: ResKind, summary: &str| pdfxray_core::UsedResource {
        name: name.to_owned(),
        obj: Some(r(obj)),
        kind,
        summary: summary.to_owned(),
    };
    assert_eq!(
        uses,
        [
            resource("F1", 5, ResKind::Font, "Helvetica · 1 glyphs"),
            resource("F2", 6, ResKind::Font, "Times-Roman"),
            resource("Im1", 7, ResKind::XObject, "image 2×2"),
            resource("GS1", 8, ResKind::ExtGState, "ExtGState · alpha 0.5"),
            resource(
                "GS2",
                9,
                ResKind::ExtGState,
                "ExtGState · fill alpha 0 · stroke alpha 0"
            ),
            resource("GS3", 10, ResKind::ExtGState, "SMask"),
            resource("GS4", 11, ResKind::ExtGState, "ExtGState · soft mask"),
        ]
    );
    // Smoke: the page runs the same operators as its only content stream.
    assert_eq!(doc.object_refs(r(3)).uses, uses);
}

#[test]
fn references_are_found_24_levels_deep_and_no_deeper() {
    // Object 9 is referred to from inside 24 and 25 nested arrays (objects 5, 6) and 24 and 25
    // nested dictionaries (objects 7, 8).
    let arrays = |levels: usize| format!("{}9 0 R{}", "[".repeat(levels), "]".repeat(levels));
    let dicts = |levels: usize| format!("{}9 0 R{}", "<< /A ".repeat(levels), " >>".repeat(levels));
    let doc = single_page("/MediaBox [0 0 100 100]", "", |w| {
        w.object(5, arrays(24));
        w.object(6, arrays(25));
        w.object(7, dicts(24));
        w.object(8, dicts(25));
        w.object(9, "<< /Type /Thing >>");
    });

    let refs = doc.object_refs(r(9));

    assert_eq!(
        refs.used_by,
        vec![(r(5), "[0]".repeat(24)), (r(7), "/A".repeat(24))]
    );
    // Smoke: a dictionary runs no operators.
    assert_eq!(refs.uses, vec![]);
}
