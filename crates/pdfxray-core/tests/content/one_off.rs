//! Content nodes of one-page documents built in the test, where every operator index and box
//! follows from the content written.

use pdfxray_core::PropGroup;
use pretty_assertions::assert_eq;

use super::*;

/// A one-page document (100 x 100 pt) with `content`, `/F1` Helvetica and the Form `XObject`
/// `/Fm` (object 6, box 0 0 100 100) holding `form`.
fn page_with(content: &str, form: &str) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 5 0 R >> /XObject << /Fm 6 0 R >> >> /Contents 4 0 R >>",
    );
    w.stream(4, "", content.as_bytes());
    w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    w.stream(
        6,
        "/Type /XObject /Subtype /Form /BBox [0 0 100 100]",
        form.as_bytes(),
    );
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("one-off.pdf", w.into_output().unwrap().bytes).unwrap()
}

fn op(ix: u32) -> NodeId {
    NodeId::Op { page: 0, ix }
}

fn group<'p>(p: &'p Props, name: &str) -> &'p PropGroup {
    p.groups
        .iter()
        .find(|g| g.name == name)
        .unwrap_or_else(|| panic!("{} has no {name} group", p.id))
}

fn group_names(p: &Props) -> Vec<&str> {
    p.groups.iter().map(|g| g.name.as_str()).collect()
}

/// MCID 1 (ops 1 to 4, a 10 x 10 fill) nested in MCID 0 (ops 0 to 7), which goes on with a
/// second fill (ops 5 and 6) after the inner sequence closed.
const NESTED: &str = "/P << /MCID 0 >> BDC /Span << /MCID 1 >> BDC 0 0 10 10 re f EMC 20 20 10 10 re f EMC";

#[test]
fn an_operator_after_a_nested_sequence_closes_is_still_inside_the_outer_one() {
    let doc = page_with(NESTED, "");
    let path = |id: NodeId| doc.breadcrumb(&id);

    assert_eq!(path(op(5)), [NodeId::Document, NodeId::Page(0), mc(0), op(5)]);
    assert_eq!(
        path(mc(1)),
        [NodeId::Document, NodeId::Page(0), mc(0), mc(1)],
        "a nested MCID sits under the one around it"
    );
    // Smoke: inside both, the fill is under both; the outer sequence is under the page only.
    assert_eq!(
        path(op(3)),
        [NodeId::Document, NodeId::Page(0), mc(0), mc(1), op(3)]
    );
    assert_eq!(path(mc(0)), [NodeId::Document, NodeId::Page(0), mc(0)]);
}

#[test]
fn a_sequence_left_open_in_a_form_ends_with_the_form() {
    // Page: `Do` (op 0), then a fill (ops 4 and 5). The form opens MCID 0 (op 1) and never
    // closes it; its fill is ops 2 and 3.
    let doc = page_with("/Fm Do 0 0 5 5 re f", "/P << /MCID 0 >> BDC 0 0 10 10 re f");

    let in_form = doc.breadcrumb(&op(2));
    let after_form = doc.breadcrumb(&op(4));

    assert_eq!(in_form, [NodeId::Document, NodeId::Page(0), mc(0), op(2)]);
    assert_eq!(
        after_form,
        [NodeId::Document, NodeId::Page(0), op(4)],
        "the page's own fill is outside the form's sequence"
    );
    // Smoke: the form's sequence is the page's MCID 0, and it never closed.
    assert_eq!(
        props(&doc, &mc(0)).get("Marked content", "End operator"),
        Some("unclosed")
    );
}

#[test]
fn marked_content_props_list_only_the_rows_and_groups_that_apply() {
    let doc = page_with(NESTED, "");

    let inner = props(&doc, &mc(1));
    let outer = props(&doc, &mc(0));

    assert_eq!(
        inner.groups,
        [
            PropGroup::new("Marked content")
                .row("Tag", "Span")
                .row("MCID", "1")
                .link("Begin operator", "BDC (op 1)", op(1))
                .link("End operator", "EMC (op 4)", op(4))
                .row("Bounding box", "[0 0 10 10]")
                .row("Glyphs", "0")
                .row("Text", ""),
            PropGroup::new("Properties").row("/MCID", "1"),
            PropGroup::new("Enclosed by").link("Marked content", "P MCID 0", mc(0)),
        ],
        "one occurrence in one stream: no occurrence or stream counts"
    );
    // Smoke: the outer sequence is enclosed by nothing, so it has no such group.
    assert_eq!(group_names(&outer), ["Marked content", "Properties"]);
}

#[test]
fn repeated_mcids_number_their_occurrences_from_one_and_count_their_streams() {
    // MCID 3 on the page (ops 0 to 3), then `Do` (op 4) and MCID 3 again in the form (ops 5 to 8).
    let doc = page_with(
        "/P << /MCID 3 >> BDC 0 0 10 10 re f EMC /Fm Do",
        "/P << /MCID 3 >> BDC 20 20 10 10 re f EMC",
    );

    let both = props(&doc, &mc(3));

    assert_eq!(
        group(&both, "Occurrences"),
        &PropGroup::new("Occurrences")
            .link("#1", "P (op 0)", op(0))
            .link("#2", "P (op 5)", op(5))
    );
    let main: Vec<(&str, &str)> = group(&both, "Marked content")
        .rows
        .iter()
        .map(|r| (r.key.as_str(), r.value.as_str()))
        .collect();
    assert_eq!(
        main,
        [
            ("Tag", "P"),
            ("MCID", "3"),
            ("Occurrences", "2"),
            ("Content streams", "2"),
            ("Begin operator", "BDC (op 0)"),
            ("End operator", "EMC (op 3)"),
            ("Bounding box", "[0 0 30 30]"),
            ("Glyphs", "0"),
            ("Text", ""),
        ]
    );
    // Smoke: a single occurrence has no occurrence list.
    let single = page_with(NESTED, "");
    assert_eq!(
        props(&single, &mc(1))
            .groups
            .iter()
            .find(|g| g.name == "Occurrences"),
        None
    );
}

#[test]
fn artifact_props_show_attached_edges_only_when_the_artifact_has_some() {
    // Artifact 0 (ops 0 to 3) is attached to the top and left edges; artifact 1 (ops 4 to 7) is
    // a bare `BMC`.
    let doc = page_with(
        "/Artifact << /Type /Pagination /Attached [/Top /Left] >> BDC 0 0 10 10 re f EMC /Artifact BMC 20 20 10 10 re f EMC",
        "",
    );

    let bare = props(&doc, &artifact(1));
    let attached = props(&doc, &artifact(0));

    assert_eq!(
        group(&bare, "Artifact"),
        &PropGroup::new("Artifact")
            .row("Tag", "Artifact")
            .row("Sequence", "1")
            .link("Begin operator", "BMC (op 4)", op(4))
            .link("End operator", "EMC (op 7)", op(7))
            .row("Bounding box", "[20 20 30 30]")
            .row("Glyphs", "0")
            .row("Text", "")
    );
    // Smoke: the attached artifact names its edges.
    assert_eq!(value(&attached, "Artifact", "Attached"), "Top Left");
}

#[test]
fn an_operator_lists_only_the_capture_notes_about_itself() {
    // `Q` (op 0, bytes 0..1) has no `q` to restore; `0 0 10 10 re` (op 1, bytes 2..14) is fine.
    let doc = page_with("Q 0 0 10 10 re f", "");

    let unmatched = props(&doc, &op(0));
    let path = props(&doc, &op(1));

    assert_eq!(
        group(&unmatched, "Operator"),
        &PropGroup::new("Operator")
            .row("Operator", "Q")
            .row("Operands", "")
            .row("Execution index", "0")
            .row("Stream", "Page content #0")
            .row("Local index", "0")
            .row("Byte span", "0..1")
            .row("Note", "`Q` without a matching `q` in this stream ignored")
    );
    // Smoke: the next operator carries no note.
    assert_eq!(
        group(&path, "Operator"),
        &PropGroup::new("Operator")
            .row("Operator", "re")
            .row("Operands", "0 0 10 10")
            .row("Execution index", "1")
            .row("Stream", "Page content #0")
            .row("Local index", "1")
            .row("Byte span", "2..14")
    );
}

#[test]
fn the_effective_size_is_the_font_size_along_the_text_y_axis_on_the_page() {
    // Tm's y axis (0.6, 0.8) is a unit vector; the CTM `3 4 -4 3` turns it and scales it by 5.
    // So 10 pt lands as 50 pt. The `Tj` is op 4.
    let doc = page_with("3 4 -4 3 0 0 cm BT /F1 10 Tf 1 0 0.6 0.8 0 0 Tm (A) Tj ET", "");

    let shown = props(&doc, &op(4));
    let glyph_props = props(&doc, &glyph(4, 0));

    assert_eq!(value(&shown, "Text state", "Effective size"), "50");
    assert_eq!(value(&glyph_props, "Text state", "Effective size"), "50");
    // Smoke: without a CTM, a Tm that stretches y by 3 gives 30 pt.
    let plain = page_with("BT /F1 10 Tf 2 0 0 3 0 0 Tm (A) Tj ET", "");
    assert_eq!(
        value(&props(&plain, &op(3)), "Text state", "Effective size"),
        "30"
    );
}

#[test]
fn a_text_operator_links_up_to_fifty_glyphs_and_counts_the_rest() {
    // One `Tj` (op 3) of 50 `a`s, then one of 51.
    let show = |n: usize| page_with(&format!("BT /F1 10 Tf 0 50 Td ({}) Tj ET", "a".repeat(n)), "");
    let links = |count: u32| {
        (0..count).fold(PropGroup::new("Painted glyphs"), |g, i| {
            g.link(format!("#{i}"), "a", glyph(3, i))
        })
    };

    let fifty = props(&show(50), &op(3));
    let fifty_one = props(&show(51), &op(3));

    assert_eq!(group(&fifty, "Painted glyphs"), &links(50));
    // Smoke: one glyph more is counted, not linked.
    assert_eq!(
        group(&fifty_one, "Painted glyphs"),
        &links(50).row("More", "1 more glyphs")
    );
}

#[test]
fn a_glyph_shows_its_char_code_in_decimal_and_hex() {
    // `<0141>` in Helvetica: codes 1 and 0x41, glyphs 0 and 1 of the `Tj` (op 3).
    let doc = page_with("BT /F1 10 Tf 10 10 Td <0141> Tj ET", "");

    let code = |n: u32| value(&props(&doc, &glyph(3, n)), "Glyph", "Char code").to_owned();

    assert_eq!([code(0), code(1)], ["1 (0x1)", "65 (0x41)"]);
    // Smoke: only the mapped code has text.
    assert_eq!(value(&props(&doc, &glyph(3, 1)), "Glyph", "Unicode"), "A");
}

#[test]
fn a_code_zero_on_an_exact_page_is_a_real_code() {
    // `<0041>` in Helvetica on a page captured exactly: code 0 is read from the string, as the
    // glyph panel says, so the inspector shows it too.
    let doc = page_with("BT /F1 10 Tf 10 10 Td <0041> Tj ET", "");

    let code = |n: u32| value(&props(&doc, &glyph(3, n)), "Glyph", "Char code").to_owned();

    assert_eq!([code(0), code(1)], ["0 (0x0)", "65 (0x41)"]);
    // Smoke: the glyph panel agrees that code 0 is known.
    let info = doc.glyph_info(&glyph(3, 0)).expect("glyph info");
    assert_eq!((info.char_code.value, info.char_code.known), (0, true));
}

#[test]
fn the_artifacts_layer_does_not_list_tagged_content_inside_an_artifact() {
    // A 20 x 20 fill (op 3) tagged MCID 0, inside artifact 0.
    let doc = page_with("/Artifact BMC /P << /MCID 0 >> BDC 10 10 20 20 re f EMC EMC", "");
    let at = Point::new(20.0, 20.0);

    let artifacts = doc.hit(0, at, LayerMode::Artifacts);

    assert_eq!(artifacts, [artifact(0), NodeId::Page(0)]);
    // Smoke: the tags layer lists the MCID and not the artifact.
    assert_eq!(doc.hit(0, at, LayerMode::Tags), [mc(0), NodeId::Page(0)]);
}
