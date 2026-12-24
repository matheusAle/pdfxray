//! Malformed and unusual structure trees, built in memory: every defect must surface as a
//! diagnostic (and a badge), and nothing may loop, overflow or panic.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers fail loudly on unexpected input"
)]

use std::fmt::Write as _;

use pdfxray_core::{Document, LayerMode, NodeId, ObjRef, Point, Severity, TreeKind, TreeNode};
use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};
use pretty_assertions::assert_eq;

const MARKED: &str = "/MarkInfo << /Marked true >>";
const ROOT_WITH_PT: &str = "<< /Type /StructTreeRoot /K 7 0 R /ParentTree 20 0 R >>";

/// A one-page document: catalog 1, pages 2, page 3, content 4, font 5, then `objects`
/// (the structure tree root must be object 6).
fn build(catalog_extra: &str, page_extra: &str, mcids: &[i32], objects: &[(u32, String)]) -> Document {
    let mut content = String::new();
    for n in mcids {
        let y = 180 - 20 * n;
        let _ = writeln!(
            content,
            "/P << /MCID {n} >> BDC BT /F1 12 Tf 20 {y} Td (text {n}) Tj ET EMC"
        );
    }
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(
        1,
        format!("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R {catalog_extra} >>"),
    );
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] {page_extra} \
             /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>"
        ),
    );
    w.stream(4, "", content.as_bytes());
    w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let mut sorted: Vec<_> = objects.iter().collect();
    sorted.sort_by_key(|(n, _)| *n);
    for (n, body) in sorted {
        w.object(*n, body);
    }
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("edge.pdf", w.into_output().unwrap().bytes).unwrap()
}

fn s(n: u32, body: &str) -> (u32, String) {
    (n, body.to_owned())
}

fn elem(n: u32) -> NodeId {
    NodeId::StructElem(ObjRef::new(n, 0))
}

fn mc(mcid: i32) -> NodeId {
    NodeId::MarkedContent { page: 0, mcid }
}

fn codes(doc: &Document) -> Vec<(&'static str, Severity, Option<u32>)> {
    doc.info()
        .diagnostics
        .iter()
        .map(|d| (d.code, d.severity, d.object.map(|o| o.num)))
        .collect()
}

fn root(doc: &Document) -> TreeNode {
    doc.tree(TreeKind::Tags).remove(0)
}

fn outline(node: &TreeNode, depth: usize, out: &mut Vec<String>) {
    out.push(format!("{}{}", "  ".repeat(depth), node.id));
    for c in &node.children {
        outline(c, depth + 1, out);
    }
}

fn outline_of(doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    outline(&root(doc), 0, &mut out);
    out
}

fn badges(node: &TreeNode, id: &NodeId) -> Vec<String> {
    node.find(id)
        .unwrap()
        .badges
        .iter()
        .map(|b| b.code.clone())
        .collect()
}

#[test]
fn direct_struct_elements_fold_into_their_nearest_indirect_ancestor() {
    let doc = build(
        MARKED,
        "/StructParents 0",
        &[0, 1],
        &[
            s(6, ROOT_WITH_PT),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /K [<< /S /Span /Pg 3 0 R /K 0 >> 8 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /P /P 7 0 R /Pg 3 0 R /K 1 >>"),
            s(20, "<< /Nums [0 [7 0 R 8 0 R]] >>"),
        ],
    );

    assert_eq!(
        outline_of(&doc),
        [
            "group:100",
            "  struct:7:0",
            "    mc:0:0",
            "    struct:8:0",
            "      mc:0:1",
        ]
    );
    assert_eq!(codes(&doc), [("struct-elem-direct", Severity::Warning, Some(7))]);
    assert!(
        doc.info().diagnostics[0]
            .message
            .starts_with("structure element /Span is a direct object")
    );
    assert_eq!(badges(&root(&doc), &elem(7)), ["struct-elem-direct"]);
    // The folded element's MCID is owned by the indirect ancestor, in hits and in the ParentTree.
    let (_, folded) = doc.bbox(&mc(0)).unwrap();
    let at = Point::new(folded.x0.midpoint(folded.x1), folded.y0.midpoint(folded.y1));
    assert_eq!(
        doc.hit(0, at, LayerMode::Tags),
        vec![mc(0), elem(7), NodeId::Page(0)]
    );
}

#[test]
fn a_cycle_through_k_is_reported_once_and_cut() {
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(7, "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R] >>"),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R /K [7 0 R] >>"),
        ],
    );

    assert_eq!(codes(&doc), [("struct-elem-cycle", Severity::Error, Some(7))]);
    assert_eq!(outline_of(&doc), ["group:100", "  struct:7:0", "    struct:8:0"]);
    assert_eq!(badges(&root(&doc), &elem(7)), ["struct-elem-cycle"]);
    assert_eq!(doc.breadcrumb(&elem(8)), vec![NodeId::Document, elem(7), elem(8)]);
}

#[test]
fn an_element_with_two_parents_is_shown_once() {
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R 9 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R /K [9 0 R] >>"),
            s(9, "<< /Type /StructElem /S /Sect /P 8 0 R >>"),
        ],
    );

    assert_eq!(
        codes(&doc),
        [("struct-elem-multiple-parents", Severity::Error, Some(9))]
    );
    assert_eq!(
        outline_of(&doc),
        ["group:100", "  struct:7:0", "    struct:8:0", "      struct:9:0"]
    );
}

#[test]
fn an_mcid_referenced_by_two_elements_is_flagged_on_the_second() {
    let doc = build(
        MARKED,
        "/StructParents 0",
        &[0],
        &[
            s(6, ROOT_WITH_PT),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R 9 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /P /P 7 0 R /Pg 3 0 R /K 0 >>"),
            s(9, "<< /Type /StructElem /S /P /P 7 0 R /Pg 3 0 R /K 0 >>"),
            s(20, "<< /Nums [0 [8 0 R]] >>"),
        ],
    );

    assert_eq!(codes(&doc), [("mcid-referenced-twice", Severity::Error, Some(9))]);
    assert_eq!(
        doc.info().diagnostics[0].message,
        "MCID 0 on page 1 is referenced by both 8 0 R and 9 0 R"
    );
    // The first element in document order owns the content.
    let (_, b) = doc.bbox(&mc(0)).unwrap();
    let at = Point::new(b.x0 + 1.0, b.y0 + 1.0);
    assert_eq!(doc.hit(0, at, LayerMode::Tags)[..2], [mc(0), elem(8)]);
}

#[test]
fn marked_content_without_any_page_is_reported_and_left_out_of_the_tree() {
    let doc = build(
        MARKED,
        "/StructParents 0",
        &[0],
        &[
            s(6, ROOT_WITH_PT),
            s(7, "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R] >>"),
            s(8, "<< /Type /StructElem /S /P /P 7 0 R /K 0 >>"),
            s(20, "<< /Nums [0 [8 0 R]] >>"),
        ],
    );

    assert_eq!(
        codes(&doc),
        [
            ("pg-missing", Severity::Warning, Some(8)),
            ("mcid-not-in-structure", Severity::Error, Some(3)),
        ]
    );
    assert_eq!(outline_of(&doc), ["group:100", "  struct:7:0", "    struct:8:0"]);
    let p = doc.node(&elem(8)).unwrap();
    assert_eq!(p.get("Content", "MCID"), Some("0 · page unknown"));
    assert_eq!(p.get("Structure", "Children"), Some("1 MCID"));
}

#[test]
fn a_pg_that_is_not_a_page_is_reported() {
    let doc = build(
        MARKED,
        "/StructParents 0",
        &[0],
        &[
            s(6, ROOT_WITH_PT),
            s(7, "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R] >>"),
            s(8, "<< /Type /StructElem /S /P /P 7 0 R /Pg 5 0 R /K 0 >>"),
            s(20, "<< /Nums [0 [8 0 R]] >>"),
        ],
    );

    let got = codes(&doc);

    assert_eq!(got[0], ("pg-not-a-page", Severity::Warning, Some(8)));
    assert!(got.contains(&("pg-missing", Severity::Warning, Some(8))));
    assert_eq!(got.len(), 3, "{got:?}");
}

#[test]
fn an_annotation_without_struct_parent_is_reported() {
    let doc = build(
        MARKED,
        "/StructParents 0 /Annots [21 0 R]",
        &[],
        &[
            s(6, ROOT_WITH_PT),
            s(
                7,
                "<< /Type /StructElem /S /Link /P 6 0 R /K [<< /Type /OBJR /Obj 21 0 R /Pg 3 0 R >>] >>",
            ),
            s(20, "<< /Nums [] >>"),
            s(
                21,
                "<< /Type /Annot /Subtype /Link /Rect [10 10 50 30] /P 3 0 R >>",
            ),
        ],
    );

    assert_eq!(
        codes(&doc),
        [("struct-parent-missing", Severity::Warning, Some(21))]
    );
    let r = root(&doc);
    assert_eq!(badges(&r, &elem(7)), ["struct-parent-missing"]);
    assert_eq!(
        r.find(&NodeId::Object(ObjRef::new(21, 0)))
            .unwrap()
            .detail
            .as_deref(),
        Some("Link")
    );
    // No content: the box falls back to the annotation's /Rect on the OBJR's page.
    let (page, rect) = doc.bbox(&elem(7)).unwrap();
    assert_eq!(
        (page, (rect.x0, rect.y0, rect.x1, rect.y1)),
        (0, (10.0, 10.0, 50.0, 30.0))
    );
}

#[test]
fn a_page_without_struct_parents_cannot_be_mapped() {
    let doc = build(
        MARKED,
        "",
        &[0],
        &[
            s(6, ROOT_WITH_PT),
            s(7, "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 0 >>"),
            s(20, "<< /Nums [] >>"),
        ],
    );

    assert_eq!(
        codes(&doc),
        [("struct-parent-missing", Severity::Warning, Some(3))]
    );
}

#[test]
fn a_tree_without_parent_tree_is_reported_on_the_root() {
    let doc = build(
        MARKED,
        "/StructParents 0",
        &[0],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(7, "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 0 >>"),
        ],
    );

    assert_eq!(codes(&doc), [("parent-tree-missing", Severity::Error, Some(6))]);
    assert_eq!(root(&doc).badges[0].code, "parent-tree-missing");
}

#[test]
fn struct_parents_pointing_nowhere_and_stale_parent_tree_slots_are_mismatches() {
    let doc = build(
        MARKED,
        "/StructParents 4",
        &[0],
        &[
            s(6, ROOT_WITH_PT),
            s(7, "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 0 >>"),
            s(20, "<< /Nums [0 [7 0 R]] >>"),
        ],
    );
    let stale = build(
        MARKED,
        "/StructParents 0",
        &[0],
        &[
            s(6, ROOT_WITH_PT),
            s(7, "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 0 >>"),
            s(8, "<< /Type /StructElem /S /P /P 6 0 R >>"),
            s(20, "<< /Nums [0 [7 0 R 8 0 R]] >>"),
        ],
    );

    assert_eq!(
        codes(&doc),
        [("struct-parent-missing", Severity::Warning, Some(3))]
    );
    assert_eq!(
        codes(&stale),
        [("parent-tree-mismatch", Severity::Error, Some(8))]
    );
    assert_eq!(
        stale.info().diagnostics[0].message,
        "ParentTree key 0 names 8 0 R for MCID 1 on page 1, but no element references that MCID in /K"
    );
}

#[test]
fn deep_nesting_stops_at_the_limit_without_overflowing_the_stack() {
    let mut objects = vec![s(6, "<< /Type /StructTreeRoot /K 7 0 R >>")];
    for n in 7..320_u32 {
        let parent = if n == 7 { 6 } else { n - 1 };
        objects.push((
            n,
            format!(
                "<< /Type /StructElem /S /Div /P {parent} 0 R /K [{} 0 R] >>",
                n + 1
            ),
        ));
    }
    objects.push((320, "<< /Type /StructElem /S /Div /P 319 0 R >>".to_owned()));

    let doc = build(MARKED, "", &[], &objects);

    assert_eq!(
        codes(&doc),
        [("struct-tree-too-deep", Severity::Error, Some(206))]
    );
    let r = root(&doc);
    assert_eq!(r.detail.as_deref(), Some("200 elements, /Marked true"));
    assert_eq!(r.len(), 201);
    assert_eq!(doc.breadcrumb(&elem(206)).len(), 201);
}

#[test]
fn mark_info_flags_show_on_the_root() {
    let doc = build(
        "/MarkInfo << /Marked true /Suspects true /UserProperties true >>",
        "",
        &[],
        &[s(6, "<< /Type /StructTreeRoot >>")],
    );

    assert_eq!(
        root(&doc).detail.as_deref(),
        Some("0 elements, /Marked true, /Suspects true, /UserProperties true")
    );
    assert_eq!(codes(&doc), []);
}

#[test]
fn mark_info_and_struct_tree_root_must_agree() {
    let unmarked = build(
        "/MarkInfo << /Marked false >>",
        "",
        &[],
        &[s(6, "<< /Type /StructTreeRoot >>")],
    );
    let missing = build("", "", &[], &[s(6, "<< /Type /StructTreeRoot >>")]);
    let no_root = {
        let mut w = PdfWriter::new(PdfVersion::V1_7);
        w.object(
            1,
            "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> >>",
        );
        w.object(2, "<< /Type /Pages /Kids [] /Count 0 >>");
        w.finish_table(&Trailer::new(1)).unwrap();
        Document::from_bytes("noroot.pdf", w.into_output().unwrap().bytes).unwrap()
    };

    assert_eq!(
        codes(&unmarked),
        [("marked-false-but-tagged", Severity::Warning, Some(1))]
    );
    assert!(
        unmarked.info().diagnostics[0]
            .message
            .ends_with("/Marked is false")
    );
    assert_eq!(
        codes(&missing),
        [("marked-false-but-tagged", Severity::Warning, Some(1))]
    );
    assert!(
        missing.info().diagnostics[0]
            .message
            .ends_with("/Marked is missing")
    );
    assert_eq!(
        codes(&no_root),
        [("marked-true-no-struct-tree", Severity::Warning, Some(1))]
    );
    assert_eq!(no_root.tree(TreeKind::Tags), Vec::<TreeNode>::new());
    assert_eq!(root(&unmarked).badges[0].code, "marked-false-but-tagged");
    assert_eq!(
        root(&unmarked).detail.as_deref(),
        Some("0 elements, /Marked false")
    );
}

#[test]
fn unmapped_custom_types_are_reported_once_per_type() {
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(
                6,
                "<< /Type /StructTreeRoot /K 7 0 R /RoleMap << /Half /Weird >> >>",
            ),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R 9 0 R 10 0 R 11 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Weird /P 7 0 R >>"),
            s(9, "<< /Type /StructElem /S /Weird /P 7 0 R >>"),
            s(10, "<< /Type /StructElem /S /Half /P 7 0 R >>"),
            s(11, "<< /Type /StructElem /P 7 0 R >>"),
        ],
    );

    assert_eq!(
        codes(&doc),
        [
            ("struct-elem-no-type", Severity::Error, Some(11)),
            ("non-standard-type", Severity::Warning, Some(8)),
            ("non-standard-type", Severity::Warning, Some(10)),
            ("non-standard-type", Severity::Warning, Some(11)),
        ]
    );
    let info = doc.info();
    let messages: Vec<_> = info.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(
        messages[1],
        "structure type /Weird is not a standard type and the role map does not reach one (2 elements)"
    );
    assert_eq!(
        messages[2],
        "structure type /Half maps only as far as Half → Weird, which is not a standard type and the role map does not reach one (1 element)"
    );
    let r = root(&doc);
    assert_eq!(badges(&r, &elem(8)), ["non-standard-type"]);
    assert_eq!(badges(&r, &elem(9)), ["non-standard-type"]);
    assert_eq!(r.find(&elem(11)).unwrap().label, "(no type)");
    assert_eq!(
        doc.node(&elem(10)).unwrap().get("Element", "Standard type"),
        Some("none (not mapped to a standard type)")
    );
    // The diagnostic is linked from both elements that share it.
    let links = |n: u32| {
        doc.node(&elem(n))
            .unwrap()
            .groups
            .iter()
            .find(|g| g.name == "Diagnostics")
            .map(|g| g.rows.iter().filter_map(|r| r.link.clone()).collect::<Vec<_>>())
    };
    assert_eq!(links(8), Some(vec![NodeId::Diagnostic(1)]));
    assert_eq!(links(9), links(8));
}

#[test]
fn id_tree_problems_are_reported() {
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(
                6,
                "<< /Type /StructTreeRoot /K 7 0 R /IDTree << /Names [(a) 8 0 R (b) 8 0 R (z) 99 0 R] >> >>",
            ),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R 9 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R /ID (a) >>"),
            s(9, "<< /Type /StructElem /S /Sect /P 7 0 R /ID (a) >>"),
        ],
    );

    assert_eq!(
        codes(&doc),
        [
            ("duplicate-element-id", Severity::Error, Some(9)),
            ("id-tree-mismatch", Severity::Warning, Some(8)),
            // 99 0 R does not exist, so there is no object to point at.
            ("id-tree-mismatch", Severity::Warning, None),
        ]
    );
    assert!(
        doc.info().diagnostics[1]
            .message
            .contains("(b) to 8 0 R, whose own /ID differs")
    );
}

#[test]
fn unusable_k_entries_class_names_and_parent_links_are_diagnostics() {
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(
                6,
                "<< /Type /StructTreeRoot /K 7 0 R /ClassMap << /Known << /O /Layout >> >> >>",
            ),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /C [/Known /Unknown] /K [(text) 12 0 R 8 0 R 99 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Sect /P 6 0 R >>"),
            s(12, "[1 2 3]"),
        ],
    );

    assert_eq!(
        codes(&doc),
        [
            ("class-not-found", Severity::Warning, Some(7)),
            ("struct-kid-invalid", Severity::Warning, Some(7)),
            ("struct-kid-invalid", Severity::Warning, Some(7)),
            ("struct-elem-parent-mismatch", Severity::Warning, Some(8)),
            ("struct-kid-invalid", Severity::Warning, Some(7)),
        ]
    );
    let p = doc.node(&elem(7)).unwrap();
    assert_eq!(p.get("Attributes", "Classes"), Some("Known, Unknown"));
    assert_eq!(
        p.get("Attributes", "Layout"),
        Some("(no entries) (from class Known)")
    );
}

#[test]
fn noisy_values_never_panic_the_inspector() {
    let doc = build(
        MARKED,
        "/StructParents 0",
        &[0],
        &[
            s(
                6,
                "<< /Type /StructTreeRoot /K 7 0 R /ParentTree 20 0 R /RoleMap 5 \
                 /Namespaces [7 0 R 7 0 R null 30 0 R] /ClassMap [1] /IDTree 6 0 R >>",
            ),
            s(
                7,
                "<< /Type /StructElem /S /A /NS 30 0 R /P 6 0 R /Pg 3 0 R /Lang <FEFF00650073> \
                 /A [<< /O /Table /Span -1 /K << /N (nested) >> >> 7 << /O /Layout >> 2] /K [0 -1 99999999999] \
                 /Alt <FEFFD800> /Ref [7 0 R 1 0 R] /AF 5 >>",
            ),
            s(20, "<< /Kids [20 0 R] /Nums [0 [7 0 R] bad (x) 7 0 R] >>"),
            s(
                30,
                "<< /Type /Namespace /NS (urn:x) /RoleMapNS << /A [/B 30 0 R] /B [/A 30 0 R] /C /D >> >>",
            ),
        ],
    );

    let p = doc.node(&elem(7)).unwrap();

    assert_eq!(p.get("Element", "Lang"), Some("es"));
    assert_eq!(p.get("Element", "Alt"), Some("\u{FFFD}"));
    assert_eq!(p.get("Attributes", "Table: Span"), Some("-1"));
    assert_eq!(p.get("Attributes", "Table: revision"), Some("7"));
    assert_eq!(p.get("Attributes", "Layout: revision"), Some("2"));
    assert_eq!(p.get("Element", "Namespace"), Some("urn:x"));
    assert_eq!(p.get("Element", "Role chain"), Some("A → B → A"));
    assert_eq!(
        p.get("Element", "Standard type"),
        Some("none (role map cycle: A → B)")
    );
    assert_eq!(doc.tree(TreeKind::Tags).len(), 1);
}

/// Like `build`, with `content` written out as the page's content stream instead of one tagged
/// paragraph per MCID.
fn build_with_content(page_extra: &str, content: &str, objects: &[(u32, String)]) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(
        1,
        format!("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R {MARKED} >>"),
    );
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] {page_extra} \
             /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>"
        ),
    );
    w.stream(4, "", content.as_bytes());
    w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let mut sorted: Vec<_> = objects.iter().collect();
    sorted.sort_by_key(|(n, _)| *n);
    for (n, body) in sorted {
        w.object(*n, body);
    }
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("edge.pdf", w.into_output().unwrap().bytes).unwrap()
}

/// `levels` nested tree nodes from object `first` on: each holds the next in `/Kids`, and the
/// last holds `leaf` (a `/Nums` or `/Names` entry). The first node is at depth 0.
fn nested_tree(first: u32, levels: u32, leaf: &str) -> Vec<(u32, String)> {
    let last = first + levels - 1;
    let mut nodes: Vec<(u32, String)> = (first..last)
        .map(|n| (n, format!("<< /Kids [{} 0 R] >>", n + 1)))
        .collect();
    nodes.push((last, format!("<< {leaf} >>")));
    nodes
}

#[test]
fn the_first_element_of_the_tree_is_checked_against_the_id_tree_too() {
    // Element 7 is the first element read; its /ID is not in the /IDTree. Element 8's is.
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(
                6,
                "<< /Type /StructTreeRoot /K 7 0 R /IDTree << /Names [(b) 8 0 R] >> >>",
            ),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /ID (a) /K [8 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R /ID (b) >>"),
        ],
    );

    let info = doc.info();
    let got: Vec<_> = info
        .diagnostics
        .iter()
        .map(|d| (d.code, d.object.map(|o| o.num), d.message.as_str()))
        .collect();

    assert_eq!(
        got,
        [(
            "id-tree-mismatch",
            Some(7),
            "/ID (a) of 7 0 R is not listed in the /IDTree"
        )]
    );
    // Smoke: the first element's /ID also counts for duplicates.
    let duplicate = build(
        MARKED,
        "",
        &[],
        &[
            s(
                6,
                "<< /Type /StructTreeRoot /K 7 0 R /IDTree << /Names [(a) 7 0 R] >> >>",
            ),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /ID (a) /K [8 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R /ID (a) >>"),
        ],
    );
    // (Element 8's /ID is a key of the /IDTree, so only the duplicate is reported.)
    assert_eq!(
        codes(&duplicate),
        [("duplicate-element-id", Severity::Error, Some(8))]
    );
}

#[test]
fn an_untagged_run_that_ends_the_page_covers_its_operators_up_to_the_last() {
    // Ops: 0 BT, 1 Tf, 2 Td, 3 BMC /Span (no MCID, so not tagged), 4 Tj, 5 Tj, 6 EMC, 7 ET. The
    // two shows are one run, and nothing tagged follows them to close it.
    let doc = build_with_content(
        "",
        "BT /F1 12 Tf 20 150 Td /Span BMC (one) Tj (two) Tj EMC ET",
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(7, "<< /Type /StructElem /S /Document /P 6 0 R >>"),
        ],
    );

    let info = doc.info();
    let got: Vec<_> = info
        .diagnostics
        .iter()
        .map(|d| (d.code, d.object.map(|o| o.num), d.message.as_str()))
        .collect();

    assert_eq!(
        got,
        [(
            "untagged-content",
            Some(3),
            "operators 4..6 on page 1 paint outside any tagged or artifact marked-content sequence"
        )]
    );
    // Smoke: the same shows inside an artifact are not untagged.
    let artifact = build_with_content(
        "",
        "BT /F1 12 Tf 20 150 Td /Artifact BMC (one) Tj (two) Tj EMC ET",
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(7, "<< /Type /StructElem /S /Document /P 6 0 R >>"),
        ],
    );
    assert_eq!(codes(&artifact), []);
}

#[test]
fn the_parent_tree_is_read_down_to_thirty_two_levels_and_no_further() {
    // Page /StructParents 0 maps MCID 0 to element 7 through a number tree whose only leaf is
    // 32 /Kids levels below the root node (object 20, depth 0); then 33 levels below.
    let objects = |levels: u32| {
        let mut objects = vec![
            s(6, ROOT_WITH_PT),
            s(7, "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 0 >>"),
        ];
        objects.extend(nested_tree(20, levels, "/Nums [0 [7 0 R]]"));
        objects
    };

    let at_32 = build(MARKED, "/StructParents 0", &[0], &objects(33));
    let at_33 = build(MARKED, "/StructParents 0", &[0], &objects(34));

    assert_eq!(codes(&at_32), []);
    // Smoke: one level deeper the leaf is not read, so the page's key has no entry.
    assert_eq!(
        at_33
            .info()
            .diagnostics
            .iter()
            .map(|d| (d.code, d.object.map(|o| o.num), d.message.clone()))
            .collect::<Vec<_>>(),
        [(
            "struct-parent-missing",
            Some(3),
            "/StructParents 0 of page 1 has no entry in the ParentTree".to_owned()
        )]
    );
}

#[test]
fn the_id_tree_is_read_down_to_thirty_two_levels_and_no_further() {
    // Element 7 has /ID (a); the /IDTree's only leaf is 32 /Kids levels below its root node
    // (object 30, depth 0); then 33 levels below.
    let objects = |levels: u32| {
        let mut objects = vec![
            s(6, "<< /Type /StructTreeRoot /K 7 0 R /IDTree 30 0 R >>"),
            s(7, "<< /Type /StructElem /S /Sect /P 6 0 R /ID (a) >>"),
        ];
        objects.extend(nested_tree(30, levels, "/Names [(a) 7 0 R]"));
        objects
    };

    let at_32 = build(MARKED, "", &[], &objects(33));
    let at_33 = build(MARKED, "", &[], &objects(34));

    assert_eq!(codes(&at_32), []);
    // Smoke: one level deeper the leaf is not read, so the /ID is not listed.
    assert_eq!(codes(&at_33), [("id-tree-mismatch", Severity::Warning, Some(7))]);
}

#[test]
fn direct_elements_count_towards_the_nesting_limit() {
    // Indirect elements 7 to `last` nest one in the other (7 at depth 0). The last one holds a
    // direct element that holds another direct element. With `last` = 205 the inner direct
    // element sits at depth 200, the limit; with 204 it sits at 199.
    let doc = |last: u32| {
        let mut objects = vec![s(6, "<< /Type /StructTreeRoot /K 7 0 R >>")];
        for n in 7..last {
            let parent = if n == 7 { 6 } else { n - 1 };
            objects.push((
                n,
                format!(
                    "<< /Type /StructElem /S /Div /P {parent} 0 R /K [{} 0 R] >>",
                    n + 1
                ),
            ));
        }
        objects.push((
            last,
            format!(
                "<< /Type /StructElem /S /Div /P {} 0 R /K [<< /S /Span /K [<< /S /Span >>] >>] >>",
                last - 1
            ),
        ));
        build(MARKED, "", &[], &objects)
    };

    let at_limit = doc(205);
    let below = doc(204);

    assert_eq!(
        codes(&at_limit),
        [
            ("struct-elem-direct", Severity::Warning, Some(205)),
            ("struct-elem-direct", Severity::Warning, Some(205)),
            ("struct-tree-too-deep", Severity::Error, Some(205)),
        ]
    );
    // Smoke: one level up, both direct elements are folded and nothing is too deep.
    assert_eq!(
        codes(&below),
        [
            ("struct-elem-direct", Severity::Warning, Some(204)),
            ("struct-elem-direct", Severity::Warning, Some(204)),
        ]
    );
}

#[test]
fn content_references_are_told_from_elements_by_type_then_by_mcid_or_obj() {
    // Element 8 has /S but no /Type, and a stray /MCID key: it is still an element.
    let untyped_elem = build(
        MARKED,
        "/StructParents 0",
        &[0],
        &[
            s(6, ROOT_WITH_PT),
            s(7, "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R] >>"),
            s(8, "<< /S /P /P 7 0 R /Pg 3 0 R /MCID 0 /K 0 >>"),
            s(20, "<< /Nums [0 [8 0 R]] >>"),
        ],
    );
    // An object reference written without /Type, recognised by its /Obj.
    let untyped_objr = build(
        MARKED,
        "/Annots [21 0 R]",
        &[],
        &[
            s(6, ROOT_WITH_PT),
            s(
                7,
                "<< /Type /StructElem /S /Link /P 6 0 R /K [<< /Obj 21 0 R /Pg 3 0 R >>] >>",
            ),
            s(20, "<< /Nums [0 7 0 R] >>"),
            s(
                21,
                "<< /Type /Annot /Subtype /Link /Rect [10 10 50 30] /P 3 0 R /StructParent 0 >>",
            ),
        ],
    );
    // A direct dictionary with neither /Type, /S, /MCID nor /Obj is a direct element.
    let bare = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /K [<< /Lang (en) >>] >>",
            ),
        ],
    );

    assert_eq!(
        outline_of(&untyped_elem),
        ["group:100", "  struct:7:0", "    struct:8:0", "      mc:0:0"]
    );
    assert_eq!(codes(&untyped_elem), []);
    assert_eq!(
        outline_of(&untyped_objr),
        ["group:100", "  struct:7:0", "    obj:21:0"]
    );
    assert_eq!(codes(&untyped_objr), []);
    assert_eq!(codes(&bare), [("struct-elem-direct", Severity::Warning, Some(7))]);
    // Smoke: the bare dictionary was folded, not read as an unusable reference.
    assert_eq!(
        bare.info().diagnostics[0].message,
        "structure element / is a direct object, but elements must be indirect; its content is \
         folded into the nearest indirect ancestor"
    );
}

#[test]
fn a_value_behind_thirty_one_references_is_read_and_one_more_is_not() {
    // Element 7's /Alt is 40 0 R; objects 40, 41, … each hold a reference to the next, and the
    // last holds the text. Reaching it takes 31 hops (text in 70), then 32 (text in 71).
    let doc = |text_at: u32| {
        let mut objects = vec![
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(7, "<< /Type /StructElem /S /Figure /P 6 0 R /Alt 40 0 R >>"),
        ];
        for n in 40..text_at {
            objects.push((n, format!("{} 0 R", n + 1)));
        }
        objects.push((text_at, "(chart)".to_owned()));
        build(MARKED, "", &[], &objects)
    };

    let near = doc(70);
    let far = doc(71);

    assert_eq!(near.node(&elem(7)).unwrap().get("Element", "Alt"), Some("chart"));
    assert_eq!(codes(&near), []);
    // Smoke: one hop more is not followed, so the figure has no alternate text.
    assert_eq!(far.node(&elem(7)).unwrap().get("Element", "Alt"), None);
    assert_eq!(codes(&far), [("figure-alt-missing", Severity::Error, Some(7))]);
}

fn messages(doc: &Document) -> Vec<(&'static str, Severity, Option<u32>, String)> {
    doc.info()
        .diagnostics
        .iter()
        .map(|d| (d.code, d.severity, d.object.map(|o| o.num), d.message.clone()))
        .collect()
}

#[test]
fn an_alt_counts_every_element_with_content_below_it_at_any_depth() {
    // Div 7 (/Alt) holds P 8 (MCID 0), which holds Span 9 (MCID 1): two elements with content.
    let objects = |div_alt: &str, p_alt: &str| {
        vec![
            s(6, ROOT_WITH_PT),
            (
                7,
                format!("<< /Type /StructElem /S /Div /P 6 0 R {div_alt} /K [8 0 R] >>"),
            ),
            (
                8,
                format!("<< /Type /StructElem /S /P /P 7 0 R /Pg 3 0 R {p_alt} /K [0 9 0 R] >>"),
            ),
            s(9, "<< /Type /StructElem /S /Span /P 8 0 R /Pg 3 0 R /K 1 >>"),
            s(20, "<< /Nums [0 [8 0 R 9 0 R]] >>"),
        ]
    };

    let on_div = build(MARKED, "/StructParents 0", &[0, 1], &objects("/Alt (Chart)", ""));
    let on_p = build(MARKED, "/StructParents 0", &[0, 1], &objects("", "/Alt (Note)"));

    assert_eq!(
        messages(&on_div),
        [(
            "alt-hides-content",
            Severity::Error,
            Some(7),
            "Div 7 0 R has /Alt, so Acrobat-based screen readers say that and skip the 2 element(s) \
             with content below it"
                .to_owned()
        )]
    );
    // Smoke: on the paragraph, below the root, it hides the one Span and is a warning.
    assert_eq!(
        messages(&on_p),
        [(
            "alt-hides-content",
            Severity::Warning,
            Some(8),
            "P 8 0 R has /Alt, so Acrobat-based screen readers say that and skip the 1 element(s) \
             with content below it"
                .to_owned()
        )]
    );
}

#[test]
fn an_alt_over_children_without_content_hides_nothing() {
    // Div 7 (/Alt) holds Sect 8, which holds nothing.
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(
                7,
                "<< /Type /StructElem /S /Div /P 6 0 R /Alt (Chart) /K [8 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R >>"),
        ],
    );

    assert_eq!(codes(&doc), []);
    // Smoke: the /Alt itself is read.
    assert_eq!(doc.node(&elem(7)).unwrap().get("Element", "Alt"), Some("Chart"));
}

#[test]
fn a_private_element_without_content_hides_nothing() {
    // Private 7 holds nothing; then the same element holds MCID 0.
    let empty = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(7, "<< /Type /StructElem /S /Private /P 6 0 R >>"),
        ],
    );
    let holding = build(
        MARKED,
        "/StructParents 0",
        &[0],
        &[
            s(6, ROOT_WITH_PT),
            s(7, "<< /Type /StructElem /S /Private /P 6 0 R /Pg 3 0 R /K 0 >>"),
            s(20, "<< /Nums [0 [7 0 R]] >>"),
        ],
    );

    assert_eq!(codes(&empty), []);
    // Smoke: with content it is reported.
    assert_eq!(
        codes(&holding),
        [("private-hides-content", Severity::Warning, Some(7))]
    );
}

#[test]
fn a_role_that_needs_several_hops_is_reported_once_with_every_element_counted() {
    // Elements 8 and 9 are /Custom, which maps to /Mid, which maps to /P: two hops.
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(
                6,
                "<< /Type /StructTreeRoot /K 7 0 R /RoleMap << /Custom /Mid /Mid /P >> >>",
            ),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R 9 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Custom /P 7 0 R >>"),
            s(9, "<< /Type /StructElem /S /Custom /P 7 0 R >>"),
        ],
    );

    assert_eq!(
        messages(&doc),
        [(
            "rolemap-multi-hop",
            Severity::Warning,
            Some(8),
            "role Custom needs 2 role map hops (Custom → Mid → P); pdf.js and PDFium follow only \
             one, so those viewers see a generic element (2 element(s))"
                .to_owned()
        )]
    );
    // Smoke: the badge is on the first element only.
    assert_eq!(badges(&root(&doc), &elem(8)), ["rolemap-multi-hop"]);
    assert_eq!(badges(&root(&doc), &elem(9)), Vec::<String>::new());
}

#[test]
fn an_element_shows_one_badge_per_diagnostic_code() {
    // Element 7's /K holds two strings: two unusable entries, one code.
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(7, "<< /Type /StructElem /S /Sect /P 6 0 R /K [(a) (b)] >>"),
        ],
    );

    let node = root(&doc).find(&elem(7)).unwrap().clone();

    assert_eq!(
        node.badges
            .iter()
            .map(|b| (b.code.as_str(), b.severity))
            .collect::<Vec<_>>(),
        [("struct-kid-invalid", Severity::Warning)]
    );
    // Smoke: both diagnostics are listed.
    assert_eq!(
        codes(&doc),
        [
            ("struct-kid-invalid", Severity::Warning, Some(7)),
            ("struct-kid-invalid", Severity::Warning, Some(7)),
        ]
    );
}

#[test]
fn a_row_without_text_shows_its_children_count_alone_and_an_empty_row_shows_nothing() {
    // Document 7 holds Sect 8 (empty) and P 9 (MCID 0, "text 0").
    let doc = build(
        MARKED,
        "/StructParents 0",
        &[0],
        &[
            s(6, ROOT_WITH_PT),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R 9 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R >>"),
            s(9, "<< /Type /StructElem /S /P /P 7 0 R /Pg 3 0 R /K 0 >>"),
            s(20, "<< /Nums [0 [9 0 R]] >>"),
        ],
    );

    let r = root(&doc);
    let detail = |n: u32| r.find(&elem(n)).unwrap().detail.clone();

    assert_eq!(detail(8), None);
    assert_eq!(detail(7).as_deref(), Some("\"text 0\" · 2 elements"));
    // Smoke: a row with text and content shows both, separated.
    assert_eq!(detail(9).as_deref(), Some("\"text 0\" · 1 MCID"));
    let sect_only = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(7, "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R] >>"),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R >>"),
        ],
    );
    assert_eq!(
        root(&sect_only).find(&elem(7)).unwrap().detail.as_deref(),
        Some("1 element")
    );
}

#[test]
fn the_content_group_lists_the_page_and_the_mcids_and_is_left_out_when_there_are_none() {
    // Sect 8 has a /Pg and no kids; Sect 9 has neither; P 10 has no page, holds MCID 0 and then
    // Span 11.
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R 9 0 R 10 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R /Pg 3 0 R >>"),
            s(9, "<< /Type /StructElem /S /Sect /P 7 0 R >>"),
            s(10, "<< /Type /StructElem /S /P /P 7 0 R /K [0 11 0 R] >>"),
            s(11, "<< /Type /StructElem /S /Span /P 10 0 R >>"),
        ],
    );

    let content = |n: u32| {
        doc.node(&elem(n))
            .unwrap()
            .groups
            .iter()
            .find(|g| g.name == "Content")
            .map(|g| {
                g.rows
                    .iter()
                    .map(|r| (r.key.clone(), r.value.clone()))
                    .collect::<Vec<_>>()
            })
    };

    assert_eq!(content(8), Some(vec![("Page".to_owned(), "Page 1".to_owned())]));
    assert_eq!(content(9), None);
    assert_eq!(
        content(10),
        Some(vec![("MCID".to_owned(), "0 · page unknown".to_owned())])
    );
    // Smoke: the Span without page or kids has no content group either.
    assert_eq!(content(11), None);
}

#[test]
fn an_element_whose_kids_are_only_elements_without_text_has_no_content_group() {
    // Document 7 has no /Pg and holds Sect 8, which has neither a page nor kids: no page, no
    // MCID, no object and no text to show.
    let doc = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(7, "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R] >>"),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R >>"),
        ],
    );
    let groups = |n: u32| {
        doc.node(&elem(n))
            .unwrap()
            .groups
            .iter()
            .map(|g| g.name.clone())
            .collect::<Vec<_>>()
    };

    assert!(
        !groups(7).contains(&"Content".to_owned()),
        "Document 7 groups: {:?}",
        groups(7)
    );
    // Smoke: given a page, the same Document shows it in a Content group.
    let paged = build(
        MARKED,
        "",
        &[],
        &[
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            s(
                7,
                "<< /Type /StructElem /S /Document /P 6 0 R /Pg 3 0 R /K [8 0 R] >>",
            ),
            s(8, "<< /Type /StructElem /S /Sect /P 7 0 R >>"),
        ],
    );
    let content = paged
        .node(&elem(7))
        .unwrap()
        .groups
        .iter()
        .find(|g| g.name == "Content")
        .map(|g| {
            g.rows
                .iter()
                .map(|r| (r.key.clone(), r.value.clone()))
                .collect::<Vec<_>>()
        });
    assert_eq!(content, Some(vec![("Page".to_owned(), "Page 1".to_owned())]));
}

#[test]
fn fifty_children_are_all_linked_and_more_are_summarised() {
    // Document 7 holds `n` empty Sects, objects 8 onwards.
    let doc = |n: u32| {
        let kids: Vec<String> = (8..8 + n).map(|k| format!("{k} 0 R")).collect();
        let mut objects = vec![
            s(6, "<< /Type /StructTreeRoot /K 7 0 R >>"),
            (
                7,
                format!(
                    "<< /Type /StructElem /S /Document /P 6 0 R /K [{}] >>",
                    kids.join(" ")
                ),
            ),
        ];
        objects.extend((8..8 + n).map(|k| (k, "<< /Type /StructElem /S /Sect /P 7 0 R >>".to_owned())));
        build(MARKED, "", &[], &objects)
    };
    let keys = |doc: &Document| {
        doc.node(&elem(7))
            .unwrap()
            .groups
            .iter()
            .find(|g| g.name == "Structure")
            .unwrap()
            .rows
            .iter()
            .map(|r| r.key.clone())
            .collect::<Vec<_>>()
    };
    let mut fifty: Vec<String> = ["Parent", "Depth", "Children"].map(str::to_owned).into();
    fifty.extend((1..=50).map(|n| format!("Child {n}")));

    let at_fifty = doc(50);
    let at_fifty_one = doc(51);

    assert_eq!(keys(&at_fifty), fifty);
    // Smoke: the fifty-first child is not linked but counted.
    let mut more = fifty.clone();
    more.push("More children".to_owned());
    assert_eq!(keys(&at_fifty_one), more);
    assert_eq!(
        at_fifty_one
            .node(&elem(7))
            .unwrap()
            .get("Structure", "More children"),
        Some("1 not listed")
    );
}
