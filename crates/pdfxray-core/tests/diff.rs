//! The pairing on generated documents whose difference is known by construction.

#![allow(clippy::unwrap_used, reason = "test helpers fail loudly on unexpected input")]

mod common;

use std::fmt::Write as _;

use pdfxray_core::Document;
use pdfxray_core::diff::{self, DocKeys, Field, FieldChange, Note, PageMatch, RowChange, Status, Summary};
use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};
use pretty_assertions::assert_eq;

fn synthetic(pages: u32) -> Document {
    Document::from_bytes(format!("synthetic-{pages}.pdf"), common::synthetic_pdf(pages)).unwrap()
}

fn page_pairs(pages: &[PageMatch]) -> Vec<(Option<u32>, Option<u32>)> {
    pages.iter().map(|m| (m.a, m.b)).collect()
}

#[test]
fn an_appended_page_is_added_and_every_other_element_is_unchanged() {
    let (a, b) = (synthetic(2), synthetic(3));
    let p = diff::pair(&a, &b);
    let per_page = usize::try_from(common::ELEMS_PER_PAGE).unwrap();
    assert_eq!(
        p.summary(),
        Summary {
            same: 2 * per_page + 1,
            added: per_page,
            ..Summary::default()
        }
    );
    // Every added element is on the new page, and the pages correspond by what is on them.
    assert!(
        p.pairs
            .iter()
            .filter(|x| x.status == Status::Added)
            .all(|x| x.page_b == Some(2) && x.a.is_none())
    );
    assert_eq!(
        page_pairs(&p.pages),
        vec![(Some(0), Some(0)), (Some(1), Some(1)), (None, Some(2))]
    );
    // Page 0's evidence: its own elements and the `Document` element, which is placed there.
    assert_eq!((p.pages[0].pairs, p.pages[1].pairs), (per_page + 1, per_page));
    assert_eq!(p.offset, None);
    // Seen from B, the same page is removed.
    let back = diff::pair(&b, &a);
    assert_eq!((back.summary().removed, back.summary().added), (per_page, 0));
}

#[test]
fn prebuilt_keys_give_the_same_pairing() {
    let (a, b) = (synthetic(1), synthetic(2));
    let (ka, kb) = (DocKeys::build(&a), DocKeys::build(&b));
    assert_eq!(ka.len(), usize::try_from(common::ELEMS_PER_PAGE).unwrap() + 1);
    assert!(!kb.is_empty());
    assert_eq!(diff::pair_keyed(&a, &ka, &b, &kb), diff::pair(&a, &b));
}

// ---- Small tagged documents written here -----------------------------------------------------

/// One structure element of a [`tagged`] document.
#[derive(Debug, Clone, Copy)]
struct El {
    role: &'static str,
    /// The parent, by index in the list; `None` for a child of the `Document` element.
    parent: Option<usize>,
    /// What it paints itself: page, text, and where its baseline starts (Helvetica 10 pt).
    paints: Option<(u32, &'static str, i32, i32)>,
    /// More entries of its dictionary.
    extra: &'static str,
}

/// A paragraph under the `Document` element painting `text` at `(x, y)` on `page`.
fn para(page: u32, text: &'static str, x: i32, y: i32) -> El {
    El {
        role: "P",
        parent: None,
        paints: Some((page, text, x, y)),
        extra: "",
    }
}

/// How a [`tagged`] document is written besides its elements.
#[derive(Debug, Clone, Copy, Default)]
struct Setup {
    /// Extra catalog entries.
    catalog: &'static str,
    /// Content each page starts with.
    head: &'static str,
    /// Content page 0 ends with, after its elements' text.
    tail_page_0: &'static str,
}

/// A tagged document of `pages` pages of 200 × 200 pt: a `Document` element holding `els`
/// (listed parents first). Each element that paints shows its text in its own marked content.
fn tagged(name: &str, pages: u32, els: &[El], setup: Setup) -> Document {
    let page_obj = |p: u32| 10 + 2 * p;
    let el_obj = |i: usize| 100 + u32::try_from(i).unwrap();
    let refs = |objs: Vec<u32>| {
        objs.iter().fold(String::new(), |mut s, o| {
            let _ = write!(s, "{o} 0 R ");
            s
        })
    };
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(
        1,
        format!(
            "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 4 0 R /MarkInfo << /Marked true >> {} >>",
            setup.catalog
        ),
    );
    let kids = refs((0..pages).map(page_obj).collect());
    w.object(2, format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>"));
    w.object(3, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    w.object(
        4,
        format!("<< /Type /StructTreeRoot /K 5 0 R /ParentTree 6 0 R /ParentTreeNextKey {pages} >>"),
    );
    let top = refs(
        (0..els.len())
            .filter(|&i| els[i].parent.is_none())
            .map(el_obj)
            .collect(),
    );
    w.object(
        5,
        format!("<< /Type /StructElem /S /Document /P 4 0 R /K [{top}] >>"),
    );
    // Per page: its content and the element painting each MCID.
    let mut content: Vec<String> = (0..pages).map(|_| format!("{}\n", setup.head)).collect();
    let mut owners: Vec<Vec<u32>> = vec![Vec::new(); usize::try_from(pages).unwrap()];
    for (i, el) in els.iter().enumerate() {
        let parent = el.parent.map_or(5, el_obj);
        let children = refs(
            (0..els.len())
                .filter(|&c| els[c].parent == Some(i))
                .map(el_obj)
                .collect(),
        );
        let kids = match el.paints {
            Some((page, text, x, y)) => {
                let slot = usize::try_from(page).unwrap();
                let mcid = owners[slot].len();
                owners[slot].push(el_obj(i));
                let _ = writeln!(
                    content[slot],
                    "/P << /MCID {mcid} >> BDC BT /F1 10 Tf {x} {y} Td ({text}) Tj ET EMC"
                );
                format!("/Pg {} 0 R /K {mcid}", page_obj(page))
            }
            None if children.is_empty() => String::new(),
            None => format!("/K [{children}]"),
        };
        w.object(
            el_obj(i),
            format!(
                "<< /Type /StructElem /S /{} /P {parent} 0 R {} {kids} >>",
                el.role, el.extra
            ),
        );
    }
    content[0].push_str(setup.tail_page_0);
    let mut nums = String::new();
    for (p, owners) in owners.iter().enumerate() {
        let _ = write!(nums, "{p} [{}] ", refs(owners.clone()));
    }
    w.object(6, format!("<< /Nums [{nums}] >>"));
    for p in 0..pages {
        w.object(
            page_obj(p),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /StructParents {p} \
                 /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
                page_obj(p) + 1
            ),
        );
        w.stream(
            page_obj(p) + 1,
            "",
            content[usize::try_from(p).unwrap()].as_bytes(),
        );
    }
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes(name, w.into_output().unwrap().bytes).unwrap()
}

/// `(role, text, status)` of every pair, in pairing order.
fn statuses(p: &diff::Pairing) -> Vec<(&str, &str, Status)> {
    p.pairs
        .iter()
        .map(|x| (x.role.as_str(), x.text.as_str(), x.status))
        .collect()
}

#[test]
fn a_page_whose_capture_is_degraded_marks_its_side_and_the_pairs_on_it() {
    // Two pages; page 0 ends with a malformed operator (`re` with three operands), after its
    // text. B adds a paragraph to page 0.
    let broken = Setup {
        tail_page_0: "0 0 10 re f",
        ..Setup::default()
    };
    let a_els = [para(0, "Alpha", 20, 150), para(1, "Beta", 20, 150)];
    let b_els = [
        para(0, "Alpha", 20, 150),
        para(0, "Gamma", 20, 120),
        para(1, "Beta", 20, 150),
    ];
    let (a, b) = (
        tagged("a.pdf", 2, &a_els, broken),
        tagged("b.pdf", 2, &b_els, broken),
    );
    let p = diff::pair(&a, &b);
    assert_eq!(
        (p.sides.a.degraded_pages.clone(), p.sides.b.degraded_pages.clone()),
        (vec![0], vec![0])
    );
    // The `Document` element's subtree has content on page 0, so it is degraded too.
    let degraded: Vec<_> = p
        .pairs
        .iter()
        .map(|x| {
            (
                x.text.as_str(),
                x.status,
                x.confidence.degraded_a,
                x.confidence.degraded_b,
            )
        })
        .collect();
    assert_eq!(
        degraded,
        vec![
            ("Alpha Beta", Status::Same, true, true),
            ("Alpha", Status::Same, true, true),
            ("Gamma", Status::Added, false, true),
            ("Beta", Status::Same, false, false),
        ]
    );
    // Smoke: written without the malformed operator, nothing is degraded.
    let (a, b) = (
        tagged("a.pdf", 2, &a_els, Setup::default()),
        tagged("b.pdf", 2, &b_els, Setup::default()),
    );
    let p = diff::pair(&a, &b);
    assert_eq!(
        (p.sides.a.degraded_pages.clone(), p.sides.b.degraded_pages.clone()),
        (vec![], vec![])
    );
    assert!(
        p.pairs
            .iter()
            .all(|x| !x.confidence.degraded_a && !x.confidence.degraded_b),
        "{:#?}",
        p.pairs
    );
}

#[test]
fn a_container_whose_child_moved_is_not_moved_itself() {
    // A Sect holds two paragraphs; in B the second moved 30 pt down, which grows the Sect's
    // box (the union of its children's).
    let sect = El {
        role: "Sect",
        parent: None,
        paints: None,
        extra: "",
    };
    let child = |text, y| El {
        parent: Some(0),
        ..para(0, text, 20, y)
    };
    let a = tagged(
        "a.pdf",
        1,
        &[sect, child("One", 150), child("Two", 130)],
        Setup::default(),
    );
    let b = tagged(
        "b.pdf",
        1,
        &[sect, child("One", 150), child("Two", 100)],
        Setup::default(),
    );
    let p = diff::pair(&a, &b);
    assert_eq!(
        statuses(&p),
        vec![
            ("Document", "One Two", Status::Same),
            ("Sect", "One Two", Status::Same),
            ("P", "One", Status::Same),
            ("P", "Two", Status::Moved),
        ]
    );
    let moved = &p.pairs[3];
    assert_eq!(
        (
            moved.delta,
            moved.changed.iter().map(|c| c.field).collect::<Vec<_>>()
        ),
        (Some((0.0, -30.0)), vec![Field::Bbox])
    );
    // Smoke: seen from B, the same pairs, the same statuses.
    assert_eq!(statuses(&diff::pair(&b, &a)), statuses(&p));
}

#[test]
fn a_changed_catalog_language_shows_on_no_element() {
    // The same two paragraphs; only the catalog's /Lang differs, which every element inherits.
    let els = [para(0, "Hello", 20, 150), para(0, "World", 20, 130)];
    let lang = |catalog| Setup {
        catalog,
        ..Setup::default()
    };
    let a = tagged("a.pdf", 1, &els, lang("/Lang (en-US)"));
    let b = tagged("b.pdf", 1, &els, lang("/Lang (fr-FR)"));
    let p = diff::pair(&a, &b);
    assert_eq!(
        p.summary(),
        Summary {
            same: 3,
            ..Summary::default()
        }
    );
    assert!(p.pairs.iter().all(|x| x.rows.is_empty()), "{:#?}", p.pairs);
    // Smoke: an element's own /Lang does show, on that element.
    let own = [
        para(0, "Hello", 20, 150),
        El {
            extra: "/Lang (de)",
            ..para(0, "World", 20, 130)
        },
    ];
    let p = diff::pair(&a, &tagged("b.pdf", 1, &own, lang("/Lang (en-US)")));
    let changed: Vec<_> = p
        .pairs
        .iter()
        .filter(|x| x.status != Status::Same)
        .map(|x| (x.text.as_str(), x.changed.clone(), x.rows.clone()))
        .collect();
    assert_eq!(
        changed,
        vec![(
            "World",
            vec![FieldChange {
                field: Field::Lang,
                a: None,
                b: Some("de".to_owned())
            }],
            vec![RowChange {
                group: "Element".to_owned(),
                key: "Lang".to_owned(),
                a: None,
                b: Some("de".to_owned())
            }]
        )]
    );
}

#[test]
fn a_global_shift_leaves_an_attribute_array_that_is_not_a_box_unchanged() {
    // Three paragraphs; the second has a Layout /Padding of four numbers, the third a Layout
    // /BBox. B paints everything 2 pt right and 2 pt down, its /BBox moved with it.
    let padded = El {
        extra: "/A << /O /Layout /Padding [1 2 3 4] >>",
        ..para(0, "Two", 20, 150)
    };
    let boxed = |extra| El {
        extra,
        ..para(0, "Three", 20, 130)
    };
    let a_els = [
        para(0, "One", 20, 170),
        padded,
        boxed("/A << /O /Layout /BBox [20 128 60 140] >>"),
    ];
    let b_els = [
        para(0, "One", 20, 170),
        padded,
        boxed("/A << /O /Layout /BBox [22 126 62 138] >>"),
    ];
    let shifted = Setup {
        head: "1 0 0 1 2 -2 cm",
        ..Setup::default()
    };
    let (a, b) = (
        tagged("a.pdf", 1, &a_els, Setup::default()),
        tagged("b.pdf", 1, &b_els, shifted),
    );
    let p = diff::pair(&a, &b);
    assert_eq!(p.offset.map(|o| (o.dx, o.dy)), Some((2.0, -2.0)));
    assert_eq!(
        p.summary(),
        Summary {
            same: 4,
            ..Summary::default()
        }
    );
    // Smoke: the /Padding row is there on both sides, and the same.
    let rows = b.node(p.pairs[2].b.as_ref().unwrap()).unwrap();
    assert_eq!(rows.get("Attributes", "Layout: Padding"), Some("[1 2 3 4]"));
}

#[test]
fn an_edited_word_is_a_text_change_of_its_own_paragraph() {
    // "Hello" becomes "Hallo": the same width in Helvetica, so the box does not change.
    let a = tagged(
        "a.pdf",
        1,
        &[para(0, "Hello", 20, 150), para(0, "World", 20, 130)],
        Setup::default(),
    );
    let b = tagged(
        "b.pdf",
        1,
        &[para(0, "Hallo", 20, 150), para(0, "World", 20, 130)],
        Setup::default(),
    );
    let p = diff::pair(&a, &b);
    assert_eq!(
        statuses(&p),
        vec![
            ("Document", "Hello World", Status::Same),
            ("P", "Hello", Status::Modified),
            ("P", "World", Status::Same),
        ]
    );
    let edited = &p.pairs[1];
    assert_eq!(
        (edited.changed.clone(), edited.rows.clone()),
        (
            vec![FieldChange {
                field: Field::Text,
                a: Some("Hello".to_owned()),
                b: Some("Hallo".to_owned())
            }],
            vec![RowChange {
                group: "Content".to_owned(),
                key: "Text".to_owned(),
                a: Some("Hello".to_owned()),
                b: Some("Hallo".to_owned())
            }]
        )
    );
    // Smoke: the `Document` element's text changed too, but none of it is its own.
    assert_eq!(
        (p.pairs[0].changed.clone(), p.pairs[0].rows.clone()),
        (vec![], vec![])
    );
}

#[test]
fn a_page_pair_is_unchanged_only_under_the_same_index() {
    // B inserts a page between A's two; no page paints anything outside the tree.
    let a = tagged(
        "a.pdf",
        2,
        &[para(0, "One", 20, 150), para(1, "Two", 20, 150)],
        Setup::default(),
    );
    let b_els = [
        para(0, "One", 20, 150),
        para(1, "New", 20, 150),
        para(2, "Two", 20, 150),
    ];
    let b = tagged("b.pdf", 3, &b_els, Setup::default());
    let p = diff::pair(&a, &b);
    let unchanged: Vec<_> = p.pages.iter().map(|m| ((m.a, m.b), m.is_unchanged())).collect();
    assert_eq!(
        unchanged,
        vec![
            ((Some(0), Some(0)), true),
            ((None, Some(1)), false),
            ((Some(1), Some(2)), false),
        ]
    );
    assert!(
        p.pages
            .iter()
            .all(|m| m.residue.only_a == 0 && m.residue.only_b == 0)
    );
    // Smoke: a document against itself has every page unchanged.
    assert!(diff::pair(&a, &a).pages.iter().all(PageMatch::is_unchanged));
}

#[test]
fn a_gap_too_large_to_align_is_noted_once() {
    // 1025 paragraphs on each side that paint nothing: no text, no box, so every one of them
    // keys alike and none anchors. 1025 × 1025 cells exceed the bounded alignment's limit.
    let empty = El {
        role: "P",
        parent: None,
        paints: None,
        extra: "",
    };
    let doc = |n: usize| tagged("empty.pdf", 1, &vec![empty; n], Setup::default());
    let big = doc(1025);
    let p = diff::pair(&big, &big);
    assert_eq!(p.notes, vec![Note::UnboundedGaps { count: 1 }]);
    assert_eq!(
        p.summary(),
        Summary {
            same: 1,
            removed: 1025,
            added: 1025,
            ..Summary::default()
        }
    );
    // Smoke: 1024 on each side is exactly the limit; they pair, with nothing to note.
    let fits = doc(1024);
    let p = diff::pair(&fits, &fits);
    assert_eq!(p.notes, vec![]);
    assert_eq!(
        p.summary(),
        Summary {
            same: 1025,
            ..Summary::default()
        }
    );
}
