//! Raw-layer integration: objects, revisions, trailer, page tree and diagnostics as the
//! query API exposes them, checked against the generated fixtures' expected facts.

use pdfxray_core::{BoxKind, BoxSource, Document, NodeId, ObjRef, PageBox, Rect, TreeKind};
use pretty_assertions::assert_eq;

#[expect(
    clippy::unwrap_used,
    reason = "test helper: a missing fixture must fail the test loudly"
)]
fn fixture(name: &str) -> Document {
    Document::open(pdfxray_fixtures::pdf_path(name)).unwrap()
}

fn obj(n: u32) -> ObjRef {
    ObjRef::new(n, 0)
}

#[test]
fn page_boxes_carry_values_and_provenance() {
    let doc = fixture("page-boxes");
    let own = BoxSource::Own;

    let p0 = doc.page(0).unwrap();
    assert_eq!(
        p0.boxes,
        vec![
            PageBox {
                kind: BoxKind::Media,
                rect: Rect::new(0.0, 0.0, 400.0, 300.0),
                source: own
            },
            PageBox {
                kind: BoxKind::Crop,
                rect: Rect::new(10.0, 10.0, 390.0, 290.0),
                source: own
            },
            PageBox {
                kind: BoxKind::Bleed,
                rect: Rect::new(20.0, 20.0, 380.0, 280.0),
                source: own
            },
            PageBox {
                kind: BoxKind::Trim,
                rect: Rect::new(30.0, 30.0, 370.0, 270.0),
                source: own
            },
            PageBox {
                kind: BoxKind::Art,
                rect: Rect::new(40.0, 40.0, 360.0, 260.0),
                source: own
            },
        ]
    );
    assert_eq!(
        (p0.obj, p0.rotate, p0.display_size()),
        (Some(obj(3)), 90, (280.0, 380.0))
    );

    let p1 = doc.page(1).unwrap();
    assert_eq!(
        p1.page_box(BoxKind::Media).map(|b| b.source),
        Some(BoxSource::Inherited(obj(2)))
    );
    assert_eq!(
        p1.page_box(BoxKind::Crop).map(|b| b.source),
        Some(BoxSource::Default(BoxKind::Media))
    );
    assert_eq!(p1.media_box, Rect::new(0.0, 0.0, 300.0, 400.0));

    let p2 = doc.page(2).unwrap();
    assert_eq!((p2.user_unit, p2.display_size()), (2.0, (400.0, 400.0)));
}

#[test]
fn box_outside_mediabox_is_a_diagnostic_linked_to_its_page() {
    let doc = fixture("page-boxes");

    let diags: Vec<_> = doc
        .info()
        .diagnostics
        .into_iter()
        .filter(|d| d.code == "box-outside-mediabox")
        .collect();
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].object, Some(obj(5)));
    assert!(
        diags[0]
            .message
            .starts_with("TrimBox of Page 3 [150 150 250 250]"),
        "{}",
        diags[0].message
    );

    let trim = doc
        .node(&NodeId::PageBox {
            page: 2,
            kind: BoxKind::Trim,
        })
        .unwrap();
    assert_eq!(
        trim.get("Geometry", "Warning"),
        Some("extends outside the MediaBox")
    );
}

#[test]
fn inherited_box_props_link_to_the_pages_node() {
    let doc = fixture("page-boxes");

    let media = doc
        .node(&NodeId::PageBox {
            page: 1,
            kind: BoxKind::Media,
        })
        .unwrap();
    let row = media.groups[0]
        .rows
        .iter()
        .find(|r| r.key == "Inherited from")
        .unwrap();
    assert_eq!(
        (row.value.as_str(), row.link.clone()),
        ("2 0 R", Some(NodeId::Object(obj(2))))
    );
}

#[test]
fn broken_xref_offsets_are_reported_on_their_objects() {
    let doc = fixture("broken-xref-offsets");

    let info = doc.info();
    let diags: Vec<(&str, Option<ObjRef>)> = info.diagnostics.iter().map(|d| (d.code, d.object)).collect();
    assert_eq!(
        diags,
        vec![
            ("xref-offset-wrong", Some(obj(3))),
            ("xref-offset-wrong", Some(obj(4)))
        ]
    );

    let props = doc.node(&NodeId::Object(obj(3))).unwrap();
    let linked: Vec<_> = props
        .groups
        .iter()
        .find(|g| g.name == "Diagnostics")
        .unwrap()
        .rows
        .iter()
        .map(|r| r.link.clone())
        .collect();
    assert_eq!(linked, vec![Some(NodeId::Diagnostic(0))]);
    // Smoke: the object still renders as found, not as repaired.
    assert_eq!(doc.page_count(), 1);
}

#[test]
fn objects_tree_lists_trailer_revisions_and_objects() {
    let doc = fixture("incremental-update");

    let tree = doc.tree(TreeKind::Objects);
    let labels: Vec<&str> = tree.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["Trailer", "Revisions", "Objects"]);
    let revisions: Vec<&str> = tree[1].children.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(revisions, ["Revision 1", "Revision 2"]);
    let objs: Vec<String> = tree[2].children.iter().map(|n| n.id.to_string()).collect();
    assert_eq!(
        objs,
        ["obj:1:0", "obj:2:0", "obj:3:0", "obj:4:0", "obj:5:0", "obj:6:0"]
    );

    let second = doc.node(&NodeId::Revision(1)).unwrap();
    assert_eq!(second.get("Cross-reference", "/Prev"), Some("410"));
    assert_eq!(doc.info().revision_count, 2);
}

#[test]
fn object_props_show_value_links_stream_and_referrers() {
    let doc = fixture("minimal-one-page");
    let page = doc.page(0).unwrap().obj.unwrap();

    let props = doc.node(&NodeId::Object(page)).unwrap();
    assert_eq!(props.get("Object", "Type"), Some("dictionary"));
    assert_eq!(props.get("Value", "/Type"), Some("/Page"));
    let referrers: Vec<_> = props
        .groups
        .iter()
        .find(|g| g.name == "Referenced by")
        .unwrap()
        .rows
        .iter()
        .map(|r| r.link.clone())
        .collect();
    assert_eq!(referrers, vec![Some(NodeId::Object(obj(2)))]);

    let contents = props.groups[1]
        .rows
        .iter()
        .find(|r| r.key == "/Contents")
        .and_then(|r| r.link.clone())
        .unwrap();
    let stream = doc.node(&contents).unwrap();
    assert_eq!(stream.get("Stream", "Filters"), Some("none"));
    assert!(
        stream
            .get("Stream", "Preview")
            .is_some_and(|p| p.contains("(Hello pdfxray) Tj"))
    );
}

#[test]
fn trailer_props_link_root() {
    let doc = fixture("minimal-one-page");

    let trailer = doc.node(&NodeId::Trailer).unwrap();
    let root = trailer.groups[0].rows.iter().find(|r| r.key == "/Root").unwrap();
    assert_eq!(root.link, Some(NodeId::Object(obj(1))));
}

#[test]
fn encrypted_file_shows_structure_without_engine() {
    let doc = fixture("encrypted-stub");

    let trailer = doc.node(&NodeId::Trailer).unwrap();
    assert!(
        trailer
            .get("Encryption", "Encrypt")
            .is_some_and(|e| e.contains("/Filter /Standard"))
    );
    assert_eq!(doc.page(0).map(|p| p.obj.is_some()), Some(true));
}

#[test]
fn the_objects_tree_numbers_its_groups_revisions_first() {
    let doc = fixture("incremental-update");

    let tree = doc.tree(TreeKind::Objects);

    let ids: Vec<NodeId> = tree.iter().map(|n| n.id.clone()).collect();
    assert_eq!(ids, [NodeId::Trailer, NodeId::Group(0), NodeId::Group(1)]);
    // Smoke: the groups are the ones labelled so.
    let labels: Vec<&str> = tree.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["Trailer", "Revisions", "Objects"]);
}

#[test]
fn revision_props_are_titled_from_one_like_the_tree() {
    // incremental-update has two revisions, indices 0 and 1.
    let doc = fixture("incremental-update");

    let titles: Vec<Option<String>> = (0..3)
        .map(|i| doc.node(&NodeId::Revision(i)).map(|p| p.title))
        .collect();

    assert_eq!(
        titles,
        [Some("Revision 1".to_owned()), Some("Revision 2".to_owned()), None]
    );
    // Smoke: the tree rows carry the same names.
    let rows: Vec<String> = doc.tree(TreeKind::Objects)[1]
        .children
        .iter()
        .map(|n| n.label.clone())
        .collect();
    assert_eq!(rows, ["Revision 1", "Revision 2"]);
}

/// A document from `objects` (number, body), with object 1 as the catalog.
#[expect(
    clippy::unwrap_used,
    reason = "test helper: a document the test cannot build must fail the test loudly"
)]
fn built(objects: &[(u32, String)]) -> Document {
    use pdfxray_fixtures::writer::{PdfVersion, PdfWriter, Trailer};
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    for (num, body) in objects {
        w.object(*num, body);
    }
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("built.pdf", w.into_output().unwrap().bytes).unwrap()
}

/// The codes of `doc`'s diagnostics about the page tree.
fn page_tree_codes(doc: &Document) -> Vec<&'static str> {
    doc.info()
        .diagnostics
        .iter()
        .map(|d| d.code)
        .filter(|c| c.starts_with("page-tree"))
        .collect()
}

#[test]
fn the_diagnostics_tree_numbers_each_diagnostic_from_zero_and_shows_its_bytes() {
    use pdfxray_core::{PropGroup, Props, TreeNode};
    // `broken-xref-offsets` records two wrong xref offsets, for objects 3 and 4.
    let doc = fixture("broken-xref-offsets");
    let facts = pdfxray_fixtures::find("broken-xref-offsets")
        .unwrap()
        .build()
        .unwrap()
        .expected;
    let messages: Vec<String> = facts
        .defects
        .iter()
        .map(|d| match d {
            pdfxray_fixtures::Defect::XrefOffsetWrong {
                obj: num,
                recorded,
                actual,
            } => pdfxray_raw::RawDiagnosticKind::XrefOffsetWrong {
                obj: obj(*num),
                recorded: *recorded,
                actual: Some(*actual),
            }
            .to_string(),
            other => panic!("unexpected defect {other:?}"),
        })
        .collect();

    let tree = doc.tree(TreeKind::Diagnostics);
    let second = doc.node(&NodeId::Diagnostic(1)).unwrap();

    assert_eq!(
        tree,
        [TreeNode::leaf(NodeId::Group(300), "File structure")
            .with_detail("2 issues")
            .with_children(vec![
                TreeNode::leaf(NodeId::Diagnostic(0), "xref-offset-wrong").with_detail(&messages[0]),
                TreeNode::leaf(NodeId::Diagnostic(1), "xref-offset-wrong").with_detail(&messages[1]),
            ])]
    );
    let span = doc.info().diagnostics[1].span;
    assert!(span[0] < span[1], "the diagnostic covers some bytes: {span:?}");
    assert_eq!(
        second,
        Props {
            id: NodeId::Diagnostic(1),
            title: "xref-offset-wrong".to_owned(),
            kind: "diagnostic",
            groups: vec![
                PropGroup::new("Diagnostic")
                    .row("Code", "xref-offset-wrong")
                    .row("Severity", "Warning")
                    .row("Message", &messages[1])
                    .row("Bytes", format!("{}..{}", span[0], span[1]))
            ],
        }
    );
    // Smoke: there is no third diagnostic, and a file without problems has no diagnostics group.
    assert_eq!(doc.node(&NodeId::Diagnostic(2)), None);
    assert_eq!(fixture("minimal-one-page").tree(TreeKind::Diagnostics), []);
}

#[test]
fn an_encrypted_file_numbers_its_pages_from_zero_without_the_engine() {
    // `encrypted-stub`: one page, object 3; the engine refuses the encrypted file, so the pages
    // come from the raw page tree alone.
    let doc = fixture("encrypted-stub");

    let rows: Vec<(NodeId, String)> = doc
        .tree(TreeKind::Pages)
        .into_iter()
        .map(|n| (n.id, n.label))
        .collect();

    assert_eq!(doc.engine_error(), Some(pdfxray_core::EngineError::Encrypted));
    assert_eq!(rows, [(NodeId::Page(0), "Page 1".to_owned())]);
    assert_eq!(doc.page(0).map(|p| (p.index, p.obj)), Some((0, Some(obj(3)))));
    // Smoke: the page's own inspector says the same.
    assert_eq!(
        doc.node(&NodeId::Page(0)).map(|p| (p.id, p.title)),
        Some((NodeId::Page(0), "Page 1".to_owned()))
    );
}

#[test]
fn page_and_box_props_list_their_objects_and_warn_only_about_boxes_outside_the_media_box() {
    use pdfxray_core::{PropGroup, Props};
    // Page 3 inherits /Resources from the pages node 2. Its CropBox defaults to the MediaBox
    // [0 0 100 100]; its TrimBox [50 50 150 150] sticks out of it.
    let doc = built(&[
        (1, "<< /Type /Catalog /Pages 2 0 R >>".into()),
        (
            2,
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /Resources << >> >>".into(),
        ),
        (
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /TrimBox [50 50 150 150] >>".into(),
        ),
    ]);
    let crop = NodeId::PageBox {
        page: 0,
        kind: BoxKind::Crop,
    };

    let page = doc.node(&NodeId::Page(0)).unwrap();
    let crop_props = doc.node(&crop).unwrap();

    let names: Vec<&str> = page.groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["Geometry", "Objects"]);
    assert_eq!(
        page.groups[1],
        PropGroup::new("Objects")
            .link("Page object", "3 0 R", NodeId::Object(obj(3)))
            .link("Resources from", "2 0 R", NodeId::Object(obj(2)))
    );
    assert_eq!(
        crop_props,
        Props {
            id: crop,
            title: "CropBox".to_owned(),
            kind: "page-box",
            groups: vec![
                PropGroup::new("Geometry")
                    .row("Rect", "[0 0 100 100]")
                    .row("Width", "100 pt")
                    .row("Height", "100 pt")
                    .link(
                        "Default",
                        "absent; equals MediaBox",
                        NodeId::PageBox {
                            page: 0,
                            kind: BoxKind::Media
                        }
                    )
                    .link("Page", "Page 1", NodeId::Page(0))
            ],
        }
    );
    // Smoke: the TrimBox, which leaves the MediaBox, does carry the warning.
    let trim = doc
        .node(&NodeId::PageBox {
            page: 0,
            kind: BoxKind::Trim,
        })
        .unwrap();
    assert_eq!(
        trim.get("Geometry", "Warning"),
        Some("extends outside the MediaBox")
    );
}

#[test]
fn a_pages_node_without_type_is_still_followed_through_its_kids() {
    // Node 2 has /Kids but no /Type: it is a pages node all the same, and page 3 is its kid.
    let doc = built(&[
        (1, "<< /Type /Catalog /Pages 2 0 R >>".into()),
        (2, "<< /Kids [3 0 R] /Count 1 >>".into()),
        (
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".into(),
        ),
    ]);

    assert_eq!(
        doc.page(0).map(|p| (p.obj, p.media_box)),
        Some((Some(obj(3)), Rect::new(0.0, 0.0, 100.0, 100.0)))
    );
    assert_eq!(page_tree_codes(&doc), Vec::<&str>::new());
    // Smoke: a `/Type /Pages` node with no /Kids holds no page; it is not read as one.
    let empty = built(&[
        (1, "<< /Type /Catalog /Pages 2 0 R >>".into()),
        (2, "<< /Type /Pages /Count 0 /MediaBox [0 0 100 100] >>".into()),
    ]);
    assert_eq!(empty.page_count(), 0);
}

/// A page tree of `levels` nested pages nodes (2, then 100, 101 ...) whose innermost one holds
/// page 3, so the page sits at depth `levels` (the root pages node is depth 0).
fn nested(levels: u32) -> Document {
    let mut objects = vec![(1, "<< /Type /Catalog /Pages 2 0 R >>".to_owned())];
    let node = |level: u32| if level == 0 { 2 } else { 99 + level };
    for level in 0..levels {
        let kid = if level + 1 == levels { 3 } else { node(level + 1) };
        let parent = if level == 0 {
            String::new()
        } else {
            format!("/Parent {} 0 R ", node(level - 1))
        };
        objects.push((
            node(level),
            format!("<< /Type /Pages {parent}/Kids [{kid} 0 R] /Count 1 >>"),
        ));
    }
    objects.push((
        3,
        format!(
            "<< /Type /Page /Parent {} 0 R /MediaBox [0 0 100 100] >>",
            node(levels - 1)
        ),
    ));
    built(&objects)
}

#[test]
fn a_page_64_levels_deep_is_read_and_one_level_deeper_is_too_deep() {
    // MAX_DEPTH is 64: the page tree is followed down to depth 64 and no further.
    let deepest = nested(64);

    assert_eq!(
        (page_tree_codes(&deepest), deepest.page(0).and_then(|p| p.obj)),
        (Vec::<&str>::new(), Some(obj(3)))
    );
    // Smoke: at depth 65 the walk stops and says so.
    assert_eq!(page_tree_codes(&nested(65)), ["page-tree-too-deep"]);
}

#[test]
fn a_user_unit_of_zero_is_ignored() {
    // /UserUnit must be positive; 0 falls back to the default 1.
    let page = |unit: &str| {
        built(&[
            (1, "<< /Type /Catalog /Pages 2 0 R >>".into()),
            (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into()),
            (
                3,
                format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /UserUnit {unit} >>"),
            ),
        ])
    };

    let zero = page("0");

    assert_eq!(
        zero.page(0).map(|p| (p.user_unit, p.display_size())),
        Some((1.0, (100.0, 50.0)))
    );
    // Smoke: a positive unit is taken as written.
    assert_eq!(
        page("0.5").page(0).map(|p| (p.user_unit, p.display_size())),
        Some((0.5, (50.0, 25.0)))
    );
}
