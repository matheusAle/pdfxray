//! The Objects entry: the object view (decoded and raw), history, the References drawer, the
//! diagnostic cards and the revision timeline.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{
    Region, app, buttons_in, click_rail, click_title_chip, open_fixture, texts_in, the, title_chip,
};
use egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pdfxray_app::{DrawerTab, ObjectMode, PdfxrayApp};
use pdfxray_core::{Document, NodeId, ObjRef, explain};
use pretty_assertions::assert_eq;

fn obj(n: u32) -> NodeId {
    NodeId::Object(ObjRef::new(n, 0))
}

/// Opens `fixture`, switches to the Objects entry and selects object `n` in the navigator.
fn objects_at(fixture: &str, n: u32) -> Harness<'static, PdfxrayApp> {
    let mut harness = app();
    open_fixture(&mut harness, fixture);
    click_rail(&mut harness, "Objects");
    select(&mut harness, n);
    harness
}

fn select(harness: &mut Harness<'_, PdfxrayApp>, n: u32) {
    the(harness, Region::Navigator, Role::Button, &format!("{n} 0 obj")).click();
    harness.run_steps(3);
}

fn center(harness: &Harness<'_, PdfxrayApp>) -> Vec<String> {
    texts_in(harness, Region::Center, Role::Label)
}

/// The title line of the inspector: the label right before the id line.
fn title_of_inspector(harness: &Harness<'_, PdfxrayApp>) -> String {
    let labels = texts_in(harness, Region::Inspector, Role::Label);
    let at = labels
        .iter()
        .position(|t| t.starts_with("obj:"))
        .expect("an id line");
    labels[at - 1].clone()
}

fn doc<'h>(harness: &'h Harness<'_, PdfxrayApp>) -> &'h Document {
    &harness.state().state.document.as_ref().unwrap().doc
}

#[test]
fn the_objects_entry_shows_the_object_view_and_the_references_drawer() {
    let mut harness = app();
    open_fixture(&mut harness, "minimal-one-page");

    click_rail(&mut harness, "Objects");

    let state = &harness.state().state;
    assert_eq!(state.drawer.tab, DrawerTab::References);
    assert!(harness.query_by_label("Page 1 canvas").is_none());
    assert!(center(&harness).contains(&"Pick an object in the navigator to see it here.".to_owned()));
    let tabs: Vec<String> = texts_in(&harness, Region::Drawer, Role::Button);
    assert_eq!(&tabs[..3], ["References", "Diagnostics", "Hit stack"]);
    let navigator = texts_in(&harness, Region::Navigator, Role::Label);
    for text in [
        "Objects",
        "5 objects · 1 rev",
        "DOCUMENT",
        "RESOURCES · PAGE 1",
        "ALL OBJECTS",
    ] {
        assert!(navigator.contains(&text.to_owned()), "{text} in {navigator:?}");
    }
}

#[test]
fn a_content_stream_shows_its_instructions_with_a_plain_language_note_each() {
    let harness = objects_at("text-state", 4);

    let center = center(&harness);

    assert!(center.contains(&"4 0 obj".to_owned()), "{center:?}");
    assert!(
        center.contains(&"Page 1’s drawing instructions · 67 operators".to_owned()),
        "{center:?}"
    );
    assert!(
        center.contains(&"FlateDecode · 315 B → 541 B".to_owned()),
        "{center:?}"
    );
    assert!(center.contains(&"Page 1 /Contents".to_owned()), "{center:?}");
    // The first instructions, as numbered lines: operands, operator, and the note.
    let captured = doc(&harness).captured(0).unwrap();
    let first: Vec<(String, String)> = captured
        .ops
        .iter()
        .take(4)
        .map(|op| (op.operator.clone(), explain::operator(&op.operator, &op.operands)))
        .collect();
    assert_eq!(
        first,
        [
            ("BT".to_owned(), "begin text".to_owned()),
            ("Tf".to_owned(), "font F1 at 12 pt".to_owned()),
            ("Td".to_owned(), "move to x 20, y 270".to_owned()),
            (
                "Tj".to_owned(),
                explain::operator_with_text("Tj", &["(Plain Tj)".to_owned()], Some("Plain Tj"))
            )
        ]
    );
    let at = center
        .iter()
        .position(|t| t == "#0")
        .expect("the first instruction");
    assert_eq!(center[at..at + 4], ["#0", "BT", "begin text", "#1"]);
    assert!(center.contains(&"font F1 at 12 pt".to_owned()));
    assert!(center.contains(&"move to x 20, y 270".to_owned()));
    assert!(center.contains(&"draw “Plain Tj”".to_owned()), "{center:?}");
    // Smoke: the dictionary is there too, with its line numbers.
    assert!(center.contains(&"/Filter ".to_owned()) || center.iter().any(|t| t.starts_with("/Filter")));
}

#[test]
fn the_explain_switch_hides_and_shows_the_notes() {
    let mut harness = objects_at("text-state", 4);
    assert!(harness.state().state.objects.explain);
    assert!(center(&harness).contains(&"begin text".to_owned()));

    the(&harness, Region::Center, Role::Switch, "Explain").click();
    harness.run_steps(3);

    assert!(!harness.state().state.objects.explain);
    let hidden = center(&harness);
    assert!(!hidden.contains(&"begin text".to_owned()), "{hidden:?}");
    assert!(!hidden.contains(&"font F1 at 12 pt".to_owned()));
    // The instructions themselves stay.
    assert!(hidden.contains(&"BT".to_owned()));
    assert!(hidden.contains(&"/F1 12".to_owned()), "{hidden:?}");

    the(&harness, Region::Center, Role::Switch, "Explain").click();
    harness.run_steps(3);
    assert!(center(&harness).contains(&"begin text".to_owned()));
}

#[test]
fn clicking_a_reference_navigates_and_back_and_forward_walk_the_history() {
    let mut harness = objects_at("minimal-one-page", 3);
    assert_eq!(harness.state().state.history.visited(), [obj(3)]);

    // The page refers to its content stream; the arrow is on the line of /Contents.
    the(&harness, Region::Center, Role::Link, "4 0 R").click();
    harness.run_steps(3);
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(4)));
    assert_eq!(harness.state().state.history.visited(), [obj(3), obj(4)]);
    assert!(center(&harness).contains(&"4 0 obj".to_owned()));

    // Back, with the arrow of the header.
    the(&harness, Region::Center, Role::Button, "Back").click();
    harness.run_steps(3);
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(3)));
    assert!(center(&harness).contains(&"3 0 obj".to_owned()));
    // Forward, with the key.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::CloseBracket);
    harness.run_steps(3);
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(4)));
    // Back, with the key; the history keeps its order.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::OpenBracket);
    harness.run_steps(3);
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(3)));
    assert_eq!(harness.state().state.history.visited(), [obj(3), obj(4)]);
}

#[test]
fn raw_bytes_show_the_hex_of_the_exact_file_range() {
    let mut harness = objects_at("minimal-one-page", 3);

    the(&harness, Region::Center, Role::Button, "Raw bytes").click();
    harness.run_steps(3);

    assert_eq!(harness.state().state.objects.mode, ObjectMode::Raw);
    let range = doc(&harness).object_range(ObjRef::new(3, 0)).unwrap();
    assert_eq!(range, 121..246);
    let shown = center(&harness);
    // `3 0 obj\n` is the first eight bytes of the object, on the first line, at offset 121.
    assert!(shown.contains(&"00000079".to_owned()), "{shown:?}");
    assert!(
        shown.contains(&"33 20 30 20 6f 62 6a 0a  3c 3c 20 2f 54 79 70 65".to_owned()),
        "{shown:?}"
    );
    assert!(shown.contains(&"3 0 obj.<< /Type".to_owned()), "{shown:?}");
    assert!(
        shown.contains(&"Bytes 121..246 · 125 bytes".to_owned()),
        "{shown:?}"
    );
    // Smoke: the bytes shown are the file's.
    let bytes = &doc(&harness).bytes()[range];
    assert!(bytes.starts_with(b"3 0 obj\n<< /Type"));
}

#[test]
fn a_diagnostic_card_jumps_to_the_bytes_it_is_about() {
    let mut harness = objects_at("broken-xref-offsets", 3);
    let expected = doc(&harness)
        .info()
        .diagnostics
        .iter()
        .find(|d| d.object == Some(ObjRef::new(3, 0)))
        .and_then(pdfxray_core::DiagnosticInfo::byte_range)
        .unwrap();
    assert_eq!(expected, 477..495);

    // The card names the problem in plain words.
    let inspector = texts_in(&harness, Region::Inspector, Role::Label);
    assert!(
        inspector.contains(&"xref-offset-wrong".to_owned()),
        "{inspector:?}"
    );
    assert!(
        inspector
            .iter()
            .any(|t| t.starts_with("The index says an object is at byte 128")),
        "{inspector:?}"
    );
    assert_eq!(harness.state().state.objects.mode, ObjectMode::Decoded);

    the(&harness, Region::Inspector, Role::Button, "Show bytes").click();
    harness.run_steps(3);

    assert_eq!(harness.state().state.objects.mode, ObjectMode::Raw);
    assert_eq!(harness.state().state.objects.highlight, Some(expected.clone()));
    // The xref lies outside the object, so the whole file is listed, and the range is named.
    let shown = center(&harness);
    assert!(shown.contains(&"highlighted 477..495".to_owned()), "{shown:?}");
    assert!(
        shown.iter().any(|t| t.starts_with("Whole file 0..667")),
        "{shown:?}"
    );
    // The marked line (offset 0x1dd) is on screen: scrolling brought it in.
    assert!(shown.contains(&"000001d0".to_owned()), "{shown:?}");
    // Smoke: the help popover answers too.
    the(&harness, Region::Inspector, Role::Button, "What is the xref?").click();
    harness.run_steps(3);
    assert!(
        harness
            .query_by_label_contains("search the file for the object")
            .is_some()
    );
}

#[test]
fn references_list_who_uses_the_object_and_the_resources_it_uses() {
    let mut harness = objects_at("minimal-one-page", 4);

    let refs = doc(&harness).object_refs(ObjRef::new(4, 0));
    assert_eq!(refs.used_by, [(ObjRef::new(3, 0), "/Contents".to_owned())]);
    assert_eq!(refs.uses.len(), 1);
    let drawer = texts_in(&harness, Region::Drawer, Role::Label);
    for text in [
        "Used by",
        "1 object",
        "Page 1",
        "3 0 R",
        "/Contents",
        "Resources it uses",
        "1 name",
        "/F1",
        "5 0 R",
    ] {
        assert!(drawer.contains(&text.to_owned()), "{text} in {drawer:?}");
    }
    assert!(drawer.contains(&refs.uses[0].summary), "{drawer:?}");
    assert_eq!(
        harness
            .state()
            .state
            .object_facts()
            .map(|f| f.used_by.len() + f.uses.len()),
        Some(2)
    );
    let badge = texts_in(&harness, Region::Drawer, Role::Label);
    assert!(badge.contains(&"2".to_owned()), "the tab count: {badge:?}");

    // A reference in the drawer navigates, and the history follows.
    the(&harness, Region::Drawer, Role::Link, "3 0 R").click();
    harness.run_steps(3);
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(3)));
    assert_eq!(harness.state().state.history.visited(), [obj(4), obj(3)]);
}

#[test]
fn the_revision_chip_lists_the_revisions_and_picking_one_shows_the_old_object() {
    let mut harness = objects_at("incremental-update", 4);
    // The newest content is shown as instructions.
    assert!(center(&harness).contains(&"(Hello pdfxray rev 2)".to_owned()));

    let chip = title_chip(&harness);
    assert!(chip.ends_with(" · rev 2/2"), "{chip}");
    click_title_chip(&harness);
    harness.run_steps(3);

    // The timeline: newest first, each with where its xref is and how many objects it wrote.
    let rows: Vec<String> = harness
        .query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| l == "rev 1" || l == "rev 2")
        .collect();
    assert_eq!(rows, ["rev 2", "rev 1"]);
    let popover: Vec<String> = common::all_label_texts(&harness);
    for text in [
        "latest",
        "xref table @ 826 · 2 objects",
        "xref table @ 410 · 5 objects",
    ] {
        assert!(popover.contains(&text.to_owned()), "{text} in {popover:?}");
    }

    harness.get_by_role_and_label(Role::Button, "rev 1").click();
    harness.run_steps(3);

    assert_eq!(harness.state().state.viewed_revision(), Some(0));
    assert_eq!(
        title_chip(&harness),
        chip.replace("rev 2/2", "rev 1/2 · read-only")
    );
    // The popover closed; the object is the one as written in revision 1, as plain text.
    assert!(harness.query_by_role_and_label(Role::Button, "rev 2").is_none());
    let shown = center(&harness);
    assert!(
        shown.contains(&"BT /F1 18 Tf 20 40 Td (Hello pdfxray) Tj ET".to_owned()),
        "{shown:?}"
    );
    assert!(!shown.iter().any(|t| t.contains("rev 2)")), "{shown:?}");
    // Objects added later do not exist then: 6 0 obj is gone from the list.
    assert!(harness.query_by_role_and_label(Role::Button, "6 0 obj").is_none());
    assert!(
        texts_in(&harness, Region::Navigator, Role::Label).contains(&"5 objects · rev 1 of 2".to_owned())
    );
    // The drawer says references are not tracked per revision.
    assert!(
        texts_in(&harness, Region::Drawer, Role::Label)
            .contains(&"References are only tracked for the newest revision.".to_owned())
    );

    // Back to the newest revision.
    click_title_chip(&harness);
    harness.run_steps(3);
    harness.get_by_role_and_label(Role::Button, "rev 2").click();
    harness.run_steps(3);
    assert_eq!(harness.state().state.viewed_revision(), None);
    assert_eq!(title_chip(&harness), chip);
    assert!(harness.query_by_role_and_label(Role::Button, "6 0 obj").is_some());
}

#[test]
fn only_objects_redefined_in_a_later_revision_carry_the_changed_badge() {
    let mut harness = objects_at("incremental-update", 4);

    let rows = harness.state_mut().state.object_rows();

    let changed: Vec<(u32, Option<u32>)> = rows.iter().map(|r| (r.r.num, r.changed_in)).collect();
    // Object 4 was written in revision 1 and again in revision 2; object 6 only exists since 2.
    assert_eq!(
        changed,
        [
            (1, None),
            (2, None),
            (3, None),
            (4, Some(2)),
            (5, None),
            (6, None)
        ]
    );
    // The row shows it, and so does the header of the object view.
    let navigator = texts_in(&harness, Region::Navigator, Role::Label);
    let all = navigator.iter().position(|t| t == "ALL OBJECTS").unwrap();
    assert_eq!(
        navigator[all..].iter().filter(|t| t.as_str() == "rev 2").count(),
        1,
        "{navigator:?}"
    );
    assert!(center(&harness).contains(&"changed in rev 2".to_owned()));
    // Smoke: an object that was not redefined has no such chip.
    select(&mut harness, 3);
    assert!(!center(&harness).contains(&"changed in rev 2".to_owned()));
    let inspector = texts_in(&harness, Region::Inspector, Role::Label);
    assert!(
        inspector.contains(&"rev 1 (original)".to_owned()),
        "{inspector:?}"
    );
}

#[test]
fn the_inspector_describes_the_object_and_right_click_on_its_title_opens_the_raw_bytes() {
    let mut harness = objects_at("text-state", 4);

    let inspector = texts_in(&harness, Region::Inspector, Role::Label);
    for text in [
        "Content stream",
        "obj:4:0 · /Contents of page 1",
        "4 0",
        "stream · page drawing",
        "byte 257 · index ok",
        "rev 1 (original)",
    ] {
        assert!(inspector.contains(&text.to_owned()), "{text} in {inspector:?}");
    }
    let crumbs = harness.state().state.object_facts().unwrap().crumbs.clone();
    assert_eq!(crumbs.last(), Some(&ObjRef::new(4, 0)));
    assert!(crumbs.len() >= 2, "{crumbs:?}");

    // The button footer is gone: its actions are on the title's right-click menu.
    let buttons = buttons_in(&harness, Region::Inspector);
    for gone in ["Raw object", "Stream bytes", "Copy JSON"] {
        assert!(!buttons.contains(&gone.to_owned()), "{gone} in {buttons:?}");
    }
    the(&harness, Region::Inspector, Role::Label, "Content stream").click_secondary();
    harness.run_steps(3);
    harness.get_by_role_and_label(Role::MenuItem, "Raw bytes").click();
    harness.run_steps(3);

    assert_eq!(harness.state().state.objects.mode, ObjectMode::Raw);
    assert_eq!(harness.state().state.objects.highlight, None);
    // Smoke: the object stays selected.
    assert_eq!(
        harness.state().state.selection.primary().cloned(),
        Some(NodeId::Object(ObjRef::new(4, 0)))
    );
}

/// A one-page file whose content stream declares `/Length 10` but holds 20 bytes.
fn wrong_length_file() -> std::path::PathBuf {
    use pdfxray_fixtures::writer::{PdfVersion, PdfWriter, Trailer};
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>",
    );
    w.stream_with_length(4, "", b"0 0 10 10 re f % ok  ", 10);
    w.finish_table(&Trailer::new(1)).unwrap();
    let path = std::env::temp_dir().join("pdfxray-objects-wrong-length.pdf");
    std::fs::write(&path, w.into_output().unwrap().bytes).unwrap();
    path
}

#[test]
fn a_wrong_stream_length_is_marked_on_its_key_line_with_a_button_to_the_bytes() {
    let mut harness = app();
    open_fixture(&mut harness, "minimal-one-page");
    let path = wrong_length_file();
    harness.state_mut().state.open_path(&path);
    harness.run();
    common::wait_for_open(&mut harness);
    click_rail(&mut harness, "Objects");
    select(&mut harness, 4);

    let facts = harness.state().state.object_facts().unwrap().clone();
    let diagnostic = facts.length_diagnostic().unwrap().clone();
    assert_eq!(diagnostic.code, "stream-length-wrong");
    let stream = facts.stream.clone().unwrap();
    assert_eq!((stream.declared_length, stream.encoded_len), (Some(10), 21));
    let shown = center(&harness);
    assert!(
        shown.contains(&"Declared 10 B, actual 21 B".to_owned()),
        "{shown:?}"
    );
    // The marker is on the /Length line: its key, then its value, then the marker.
    let key = shown.iter().position(|t| t == "/Length ").expect("the key");
    assert_eq!(shown[key + 1], "10");
    assert_eq!(shown[key + 2], "Declared 10 B, actual 21 B");
    // The inspector says it in plain words, with both figures.
    let inspector = texts_in(&harness, Region::Inspector, Role::Label);
    assert!(
        inspector
            .iter()
            .any(|t| t.contains("says it is 10 bytes long") && t.contains("really is 21")),
        "{inspector:?}"
    );
    assert!(
        inspector.contains(&"stream-length-wrong".to_owned()),
        "{inspector:?}"
    );

    the(&harness, Region::Center, Role::Button, "Show bytes").click();
    harness.run_steps(3);

    assert_eq!(harness.state().state.objects.mode, ObjectMode::Raw);
    assert_eq!(harness.state().state.objects.highlight, diagnostic.byte_range());
    assert!(harness.state().state.objects.highlight.is_some());
}

#[test]
fn the_resources_of_the_page_are_listed_by_category_and_open_their_object() {
    let mut harness = app();
    open_fixture(&mut harness, "resources-inheritance");
    click_rail(&mut harness, "Objects");

    let navigator = texts_in(&harness, Region::Navigator, Role::Label);
    for text in [
        "RESOURCES · PAGE 1",
        "Font",
        "XObject",
        "ExtGState",
        "/F1",
        "/F2",
        "/F3",
        "/Fm1",
        "×2",
    ] {
        assert!(navigator.contains(&text.to_owned()), "{text} in {navigator:?}");
    }
    // Fonts and forms are open; the other categories are folded until opened.
    assert!(navigator.contains(&"/Fm2".to_owned()));
    assert!(!navigator.contains(&"/GS1".to_owned()), "{navigator:?}");
    the(&harness, Region::Navigator, Role::Button, "ExtGState").click();
    harness.run_steps(3);
    assert!(texts_in(&harness, Region::Navigator, Role::Label).contains(&"/GS1".to_owned()));

    // A font row opens the font object: /F1 of page 1 is 9 0 obj.
    the(&harness, Region::Navigator, Role::Button, "/F1").click();
    harness.run_steps(3);
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(9)));
    let shown = center(&harness);
    assert!(shown.contains(&"9 0 obj".to_owned()), "{shown:?}");
    assert!(shown.contains(&"Font · Helvetica".to_owned()), "{shown:?}");
}

#[test]
fn the_filter_narrows_every_section_and_the_document_rows_open_the_catalog_and_trailer() {
    let mut harness = app();
    open_fixture(&mut harness, "resources-inheritance");
    click_rail(&mut harness, "Objects");

    harness.state_mut().state.nav.filter = "form".to_owned();
    harness.run_steps(3);

    // Objects whose type says Form, and the Form resources of the page.
    let rows = common::nav_rows(&harness, 0);
    assert_eq!(
        rows,
        [
            "XObject",
            "Collapse XObject",
            "/Fm1",
            "/Fm2",
            "12 0 obj",
            "13 0 obj"
        ]
    );

    harness.state_mut().state.nav.filter = "no such thing".to_owned();
    harness.run_steps(3);
    let labels = texts_in(&harness, Region::Navigator, Role::Label);
    let empty = labels
        .iter()
        .position(|t| t == "No objects match “no such thing”.");
    // Under the heading of the list, not above the rows it sits beside.
    assert!(
        empty.is_some_and(|at| labels[..at].contains(&"ALL OBJECTS".to_owned())),
        "{labels:?}"
    );

    harness.state_mut().state.nav.filter = String::new();
    harness.run_steps(3);
    the(&harness, Region::Navigator, Role::Button, "/Catalog").click();
    harness.run_steps(3);
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(1)));
    assert!(center(&harness).contains(&"1 0 obj".to_owned()));
    assert_eq!(title_of_inspector(&harness), "Catalog");
    the(&harness, Region::Navigator, Role::Button, "trailer").click();
    harness.run_steps(3);
    assert_eq!(
        harness.state().state.selection.primary().cloned(),
        Some(NodeId::Trailer)
    );
    let shown = center(&harness);
    assert!(shown.contains(&"Trailer".to_owned()), "{shown:?}");
    assert!(shown.contains(&"/Size ".to_owned()), "{shown:?}");
}

#[test]
fn a_binary_stream_is_summarised_and_an_image_names_its_size() {
    let mut harness = app();
    open_fixture(&mut harness, "xref-stream-objstm");
    click_rail(&mut harness, "Objects");
    let xref = harness
        .state_mut()
        .state
        .object_rows()
        .iter()
        .find(|r| r.detail.contains("/XRef"))
        .map(|r| r.r)
        .expect("a cross-reference stream");

    select(&mut harness, xref.num);

    let shown = center(&harness);
    assert!(shown.contains(&"Binary data".to_owned()), "{shown:?}");
    assert!(
        shown.iter().any(|t| t.contains("Bytes are not listed here")),
        "{shown:?}"
    );

    // An image is pictured instead (see `object_previews.rs`); its subtitle names its size.
    open_fixture(&mut harness, "images");
    click_rail(&mut harness, "Objects");
    select(&mut harness, 5);
    let shown = center(&harness);
    assert!(shown.contains(&"Image · 2×2".to_owned()), "{shown:?}");
    assert!(!shown.contains(&"Binary data".to_owned()), "{shown:?}");
}

#[test]
fn right_click_on_an_object_row_lists_the_actions_and_copy_id_copies_its_id() {
    let mut harness = objects_at("text-state", 4);
    the(&harness, Region::Navigator, Role::Button, "3 0 obj").click_secondary();
    harness.run_steps(3);

    let items: Vec<String> = harness
        .query_all_by_role(Role::MenuItem)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    assert_eq!(
        items,
        ["Show in tree", "Object", "Raw bytes", "Copy id", "Copy JSON"]
    );

    harness.get_by_role_and_label(Role::MenuItem, "Copy id").click();
    harness.step();
    let copied = harness
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
    assert_eq!(copied, Some("obj:3:0".to_owned()));
    // Smoke: the menu is for the row that was clicked, not for the selected object.
    assert_eq!(
        harness.state().state.selection.primary().cloned(),
        Some(NodeId::Object(ObjRef::new(4, 0)))
    );
}

#[test]
fn stream_bytes_opens_the_raw_view_with_the_streams_data_marked_and_only_streams_offer_it() {
    let mut harness = objects_at("minimal-one-page", 4);
    let range = harness
        .state()
        .state
        .object_facts()
        .and_then(|facts| facts.stream.as_ref())
        .map(|stream| stream.file_range.clone())
        .expect("object 4 is a stream");

    the(&harness, Region::Inspector, Role::Label, "Content stream").click_secondary();
    harness.run_steps(3);
    let items: Vec<String> = harness
        .query_all_by_role(Role::MenuItem)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    assert!(items.contains(&"Stream bytes".to_owned()), "{items:?}");
    harness
        .get_by_role_and_label(Role::MenuItem, "Stream bytes")
        .click();
    harness.run_steps(3);

    assert_eq!(harness.state().state.objects.mode, ObjectMode::Raw);
    assert_eq!(harness.state().state.objects.highlight, Some(range.clone()));
    // The range is the stream's data, inside the object, which stays selected.
    let object = doc(&harness).object_range(ObjRef::new(4, 0)).unwrap();
    assert!(
        object.start < range.start && range.end <= object.end,
        "{object:?} {range:?}"
    );
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(4)));
    // Smoke: the range really is the bytes between `stream` and `endstream`.
    let data = &doc(&harness).bytes()[range];
    assert!(data.starts_with(b"BT"), "{:?}", String::from_utf8_lossy(data));

    // A dictionary object has no stream data to mark.
    select(&mut harness, 3);
    the(&harness, Region::Inspector, Role::Label, "Page").click_secondary();
    harness.run_steps(3);
    let items: Vec<String> = harness
        .query_all_by_role(Role::MenuItem)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    assert!(items.contains(&"Raw bytes".to_owned()), "{items:?}");
    assert!(!items.contains(&"Stream bytes".to_owned()), "{items:?}");
}

#[test]
fn the_decoded_and_raw_switch_sits_at_the_right_end_of_the_object_header() {
    let harness = objects_at("images", 5);
    let title = the(&harness, Region::Center, Role::Label, "5 0 obj").rect();
    let decoded = the(&harness, Region::Center, Role::Button, "Decoded").rect();
    let raw = the(&harness, Region::Center, Role::Button, "Raw bytes").rect();
    let column_right = common::WINDOW.x - pdfxray_app::theme::tokens::INSPECTOR_W;

    // Its last option ends at the header's right margin, not just after the chips.
    assert!(
        (column_right - 14.0 - raw.max.x).abs() <= 6.0,
        "{raw:?} should end near {}",
        column_right - 14.0
    );
    assert!(
        decoded.min.x > title.max.x + 200.0,
        "{decoded:?} right after {title:?}"
    );
    // Smoke: it still reads Decoded, then Raw bytes, on the title's line.
    assert!(decoded.max.x <= raw.min.x, "{decoded:?} {raw:?}");
    assert!((decoded.center().y - title.center().y).abs() < 6.0);
}

/// The references of object 6 of [`views_file`]: 70 of them, `10 0 R` to `79 0 R`, more than three
/// lines of the dictionary hold.
fn many_refs() -> Vec<String> {
    (10..80).map(|n| format!("{n} 0 R")).collect()
}

/// The operands of the one operator of [`views_file`]: 120 dash lengths and the phase.
fn dash_operands() -> String {
    let dashes: Vec<String> = (0..120).map(|n| (n % 9 + 1).to_string()).collect();
    format!("[{}] 0", dashes.join(" "))
}

/// A one-page file for the views of the Objects entry. Its content stream (4) is one operator, a
/// dash pattern of 120 numbers; object 5 is a stream of three lines of text, the last one longer
/// than the view; object 6 is a dictionary of 42 lines whose `/Refs` array wraps and folds.
fn views_file() -> std::path::PathBuf {
    use std::fmt::Write as _;

    use pdfxray_fixtures::writer::{PdfVersion, PdfWriter, Trailer};
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>",
    );
    w.stream(4, "", format!("{} d\n", dash_operands()).as_bytes());
    let long = "word ".repeat(80);
    w.stream(5, "", format!("first line\nsecond line\n{long}\n").as_bytes());
    let keys = (1..=40).fold(String::new(), |mut keys, n| {
        write!(keys, " /K{n} {n}").unwrap();
        keys
    });
    w.object(6, format!("<< /Refs [{}]{keys} >>", many_refs().join(" ")));
    w.finish_table(&Trailer::new(1)).unwrap();
    let path = std::env::temp_dir().join("pdfxray-objects-views.pdf");
    std::fs::write(&path, w.into_output().unwrap().bytes).unwrap();
    path
}

/// [`views_file`] open on the Objects entry with object `n` selected.
fn views_at(n: u32) -> Harness<'static, PdfxrayApp> {
    let mut harness = app();
    common::open_path(&mut harness, views_file());
    click_rail(&mut harness, "Objects");
    harness.state_mut().state.select(obj(n));
    harness.run_steps(3);
    harness
}

/// The node of the label whose text is `text` in the centre.
fn label_rect(harness: &Harness<'_, PdfxrayApp>, text: &str) -> egui::Rect {
    the(harness, Region::Center, Role::Label, text).rect()
}

#[test]
fn an_object_that_a_later_revision_added_says_which_revision_it_is_missing_from() {
    let mut harness = objects_at("incremental-update", 6);
    assert!(harness.state().state.object_facts().is_some());

    // Revision 1 of 2, which 6 0 obj is not in.
    harness.state_mut().state.set_revision(Some(0));
    harness.run_steps(3);

    assert_eq!(center(&harness), ["6 0 R does not exist in revision 1."]);
    // Smoke: back to the newest revision, the object is there again.
    harness.state_mut().state.set_revision(None);
    harness.run_steps(3);
    assert!(harness.state().state.object_facts().is_some());
}

#[test]
fn one_operator_is_counted_in_the_singular_and_its_row_is_a_live_button() {
    let harness = views_at(4);

    let shown = center(&harness);
    assert!(shown.contains(&"1 operator".to_owned()), "{shown:?}");
    let row = the(&harness, Region::Center, Role::Button, "#0");
    assert_eq!(
        (row.accesskit_node().is_disabled(), common::is_selected(&row)),
        (false, false)
    );
    // Smoke: a stream of three text lines is not counted in operators.
    let harness = views_at(5);
    assert!(
        !center(&harness)
            .iter()
            .any(|t| t.ends_with(" operator") || t.ends_with(" operators"))
    );
}

/// The cursor while the pointer rests on `at`.
fn cursor_over(harness: &mut Harness<'_, PdfxrayApp>, at: egui::Pos2) -> egui::CursorIcon {
    harness.hover_at(at);
    harness.run_steps(2);
    harness.output().platform_output.cursor_icon
}

#[test]
fn an_instruction_row_keeps_its_operator_clear_of_the_note_and_cuts_the_operands_short() {
    let mut harness = views_at(4);
    harness.state_mut().state.objects.explain = true;
    harness.run_steps(3);
    // One `d` whose 120 numbers do not fit the row beside the operator and the note.
    let row = the(&harness, Region::Center, Role::Button, "#0").rect();
    let labels: Vec<(String, egui::Rect)> = common::nodes_in(&harness, Region::Center, Role::Label)
        .into_iter()
        .filter(|node| (node.rect().center().y - row.center().y).abs() < 2.0)
        .map(|node| (node.value().unwrap_or_default(), node.rect()))
        .collect();
    let texts: Vec<&str> = labels.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(texts[..3], ["#0", dash_operands().as_str(), "d"]);
    assert!(texts[3].starts_with("set dashed lines: "), "{texts:?}");
    assert_eq!(texts.len(), 4, "{texts:?}");
    let (operands, operator, note) = (labels[1].1, labels[2].1, labels[3].1);

    // The note ends 14 points in from the row's right edge; the operator ends 24 points before
    // it (4 of the note's slot, 16 of gap, 4 of the operator's own slot), and the operands start
    // 52 points in and stop at least 8 short of the operator.
    assert!(
        (note.max.x - (row.max.x - 14.0)).abs() < 0.5,
        "{note:?} in {row:?}"
    );
    assert!(
        (operator.max.x - (note.min.x - 24.0)).abs() < 1.0,
        "{operator:?} before {note:?}"
    );
    assert!(
        (operands.min.x - (row.min.x + 52.0)).abs() < 0.5,
        "{operands:?} in {row:?}"
    );
    assert!(
        operands.max.x <= operator.min.x - 8.0 && operands.max.x > operator.min.x - 20.0,
        "{operands:?} before {operator:?}"
    );
    // None of the three is selectable text: the pointer stays an arrow over each.
    for rect in [operands, operator, note] {
        assert_eq!(
            cursor_over(&mut harness, rect.center()),
            egui::CursorIcon::Default
        );
    }
    // Smoke: without the note, the operator takes the room it left.
    harness.state_mut().state.objects.explain = false;
    harness.remove_cursor();
    harness.run_steps(3);
    let operator_alone = the(&harness, Region::Center, Role::Label, "d").rect();
    assert!(
        (operator_alone.max.x - (row.max.x - 18.0)).abs() < 1.0,
        "{operator_alone:?} in {row:?}"
    );
}

#[test]
// Positions on a line are its edge plus whole points: exact by design.
#[allow(clippy::float_cmp)]
fn a_text_stream_numbers_its_lines_from_one_beside_the_text_and_cuts_a_long_one_at_the_edge() {
    let mut harness = views_at(5);
    // Three lines: two short ones and 80 words that cannot fit.
    let shown = center(&harness);
    let from = shown.iter().position(|t| t == "3 lines").expect("the line count");
    let lines = &shown[from + 1..];
    let long = "word ".repeat(80);
    assert_eq!(lines, ["1", "first line", "2", "second line", "3", long.as_str()]);

    // The numbers end 10 points before the text starts, which is 52 in from the row. (The
    // dictionary above numbers its lines too.)
    let number = common::named(&harness, Region::Center, Role::Label, "1")
        .into_iter()
        .map(|node| node.rect())
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .expect("the number of the first line");
    let text = label_rect(&harness, "first line");
    assert_eq!(text.min.x - number.max.x, 10.0);
    // The cut line stops 10 points before the right edge, where the count ends 14 before it.
    let edge = label_rect(&harness, "3 lines").max.x + 14.0;
    let long = label_rect(&harness, &long);
    assert!(
        long.max.x <= edge - 10.0 + 0.5 && long.max.x > edge - 20.0,
        "{long:?} against {edge}"
    );
    // Every line is listed, so nothing says more are left out.
    let notes: Vec<String> = common::all_label_texts(&harness)
        .into_iter()
        .filter(|t| t.ends_with(" more lines"))
        .collect();
    assert_eq!(notes, Vec::<String>::new());
    // The text is not selectable: the pointer stays an arrow over it.
    assert_eq!(
        cursor_over(&mut harness, text.center()),
        egui::CursorIcon::Default
    );
    // Smoke: the first line is level with its number.
    assert!(
        (text.center().y - number.center().y).abs() < 1.0,
        "{text:?} {number:?}"
    );
}

#[test]
// Positions on a line are its top plus whole points: exact by design.
#[allow(clippy::float_cmp)]
fn a_folded_array_of_references_draws_each_once_and_the_fold_line_under_its_third_line() {
    let mut harness = views_at(6);
    // `/Refs` is line 2: 70 references, three lines of them, then the fold.
    let links: Vec<String> = texts_in(&harness, Region::Center, Role::Link);
    let refs = many_refs();
    assert_eq!(links, refs[..links.len()]);
    assert_eq!(links.len(), 36);
    let more = format!("{} more values", refs.len() - links.len());
    let fold = the(&harness, Region::Center, Role::Button, &more).rect();
    // The line's number is centred on its first row; the fold line on the fourth line, with half
    // of what the fold line is taller than a wrap line: 12 + 3 × 20 − 12 + 22 / 2.
    let number = common::named(&harness, Region::Center, Role::Label, "2")
        .into_iter()
        .map(|node| node.rect())
        .min_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .expect("the number of line 2");
    assert_eq!(fold.center().y - number.center().y, 61.0);
    // The whole value is one label, read out whole and not disabled.
    let value = common::nodes_in(&harness, Region::Center, Role::Label)
        .into_iter()
        .find(|node| node.value().is_some_and(|v| v.starts_with("[10 0 R")))
        .expect("the value of /Refs");
    assert_eq!(
        (value.value(), value.accesskit_node().is_disabled()),
        (Some(format!("[{}]", refs.join(" "))), false)
    );
    // Only the lines in view are drawn: the numbers of lines 1 to 17 of 42, wherever a label of
    // the window is.
    let numbers: Vec<u32> = harness
        .query_all_by_role(Role::Label)
        .filter(|node| (370.0..400.0).contains(&node.rect().center().x))
        .filter_map(|node| node.value()?.parse().ok())
        .collect();
    assert_eq!(numbers, (1..=17).collect::<Vec<u32>>());
    // A plain value is not selectable text: the pointer stays an arrow over it.
    let k1 = label_rect(&harness, "/K1 ");
    assert_eq!(
        cursor_over(&mut harness, k1.right_center() + egui::vec2(4.0, 0.0)),
        egui::CursorIcon::Default
    );
    // Smoke: a reference of the value is a hand.
    let first = the(&harness, Region::Center, Role::Link, "10 0 R").rect();
    assert_eq!(
        cursor_over(&mut harness, first.center()),
        egui::CursorIcon::PointingHand
    );
}

#[test]
fn dragging_across_a_reference_selects_no_text_to_copy() {
    // The page object: `/Parent 2 0 R` on a line of its own.
    let mut harness = views_at(3);
    let link = the(&harness, Region::Center, Role::Link, "2 0 R");
    assert!(!link.accesskit_node().is_disabled());
    let link = link.rect();

    // Press left of the middle, drag to its right end, let go, and ask for a copy.
    harness.hover_at(link.left_center() + egui::vec2(2.0, 0.0));
    harness.drag_at(link.left_center() + egui::vec2(2.0, 0.0));
    harness.run_steps(2);
    harness.hover_at(link.right_center() - egui::vec2(2.0, 0.0));
    harness.run_steps(2);
    harness.drop_at(link.right_center() - egui::vec2(2.0, 0.0));
    harness.run_steps(2);
    harness.event(egui::Event::Copy);
    harness.step();

    let copied: Vec<String> = harness
        .output()
        .platform_output
        .commands
        .iter()
        .filter_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(copied, Vec::<String>::new());
    // Smoke: the drag did not follow the reference either.
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(3)));
}

#[test]
fn a_text_stream_cut_at_two_thousand_lines_says_in_view_how_many_more_it_has() {
    use std::fmt::Write as _;

    use pdfxray_fixtures::writer::{PdfVersion, PdfWriter, Trailer};
    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    texts(shape, out);
                }
            }
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            _ => {}
        }
    }
    // A stream of 2,100 lines of text: the view lists 2,000 and says the rest.
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>");
    let lines = (0..2100).fold(String::new(), |mut lines, n| {
        writeln!(lines, "line {n}").unwrap();
        lines
    });
    w.stream(4, "", lines.as_bytes());
    w.finish_table(&Trailer::new(1)).unwrap();
    let path = std::env::temp_dir().join("pdfxray-objects-long-text.pdf");
    std::fs::write(&path, w.into_output().unwrap().bytes).unwrap();
    let mut harness = app();
    common::open_path(&mut harness, path);
    click_rail(&mut harness, "Objects");
    harness.state_mut().state.select(obj(4));
    harness.run_steps(3);
    let mut painted = Vec::new();
    for clipped in &harness.output().shapes {
        texts(&clipped.shape, &mut painted);
    }

    // The note is there for assistive tech; it must be on screen as well.
    assert!(common::has_label(&harness, "… 100 more lines"));
    painted.retain(|text| text.ends_with(" more lines"));
    assert_eq!(painted, ["… 100 more lines"]);
    // Smoke: the header counts every line of the stream.
    assert!(center(&harness).contains(&"2,100 lines".to_owned()));
}

#[test]
fn the_raw_bytes_are_not_selectable_text_and_a_far_highlight_is_scrolled_into_view() {
    let mut harness = views_at(4);
    the(&harness, Region::Center, Role::Button, "Raw bytes").click();
    harness.run_steps(3);
    // The first line of `4 0 obj`: its offset, its hex and its text, none selectable.
    let start = doc(&harness).object_range(ObjRef::new(4, 0)).unwrap().start;
    let address = format!("{start:08x}");
    let first = label_rect(&harness, &address);
    let mut line: Vec<(String, egui::Rect)> = common::nodes_in(&harness, Region::Center, Role::Label)
        .into_iter()
        .filter(|node| (node.rect().center().y - first.center().y).abs() < 1.0)
        .map(|node| (node.value().unwrap_or_default(), node.rect()))
        .collect();
    line.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
    let texts: Vec<&str> = line.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(
        texts,
        [
            address.as_str(),
            "34 20 30 20 6f 62 6a 0a  3c 3c 20 2f 4c 65 6e 67",
            "4 0 obj.<< /Leng"
        ]
    );
    for (_, rect) in line {
        assert_eq!(
            cursor_over(&mut harness, rect.center()),
            egui::CursorIcon::Default
        );
    }

    // A highlight in the middle of the file lies outside the object: the whole file is listed,
    // scrolled so the highlighted line is a third of the way down the list.
    let len = doc(&harness).bytes().len();
    let far = len / 2 / 16 * 16;
    harness.state_mut().state.show_bytes(far..far + 4);
    harness.remove_cursor();
    harness.run_steps(3);
    let mut lines: Vec<(String, egui::Rect)> = common::nodes_in(&harness, Region::Center, Role::Label)
        .into_iter()
        .filter_map(|node| {
            let text = node.value()?;
            (text.len() == 8 && usize::from_str_radix(&text, 16).is_ok()).then(|| (text, node.rect()))
        })
        .collect();
    lines.sort_by(|a, b| a.1.min.y.total_cmp(&b.1.min.y));
    let at = lines
        .iter()
        .position(|(text, _)| *text == format!("{far:08x}"))
        .unwrap_or_else(|| panic!("{far:08x} not in {lines:?}"));
    assert!(
        at > 0 && at < lines.len() / 2,
        "line {at} of the {} in view",
        lines.len()
    );
    // Smoke: the first line of the file is out of view.
    assert!(common::named(&harness, Region::Center, Role::Label, "00000000").is_empty());
}

#[test]
fn a_resource_row_past_the_first_of_its_category_opens_its_own_object() {
    // resources-inheritance, page 1: fonts /F1 9, /F2 10, /F3 11; forms /Fm1 12, /Fm2 13.
    let mut harness = app();
    open_fixture(&mut harness, "resources-inheritance");
    click_rail(&mut harness, "Objects");

    let mut opened = Vec::new();
    for name in ["/F2", "/Fm2", "/F3"] {
        the(&harness, Region::Navigator, Role::Button, name).click();
        harness.run_steps(3);
        opened.push(harness.state().state.selection.primary().cloned());
    }

    assert_eq!(opened, [Some(obj(10)), Some(obj(13)), Some(obj(11))]);
    // Smoke: the first row of a category opens its own object too.
    the(&harness, Region::Navigator, Role::Button, "/Fm1").click();
    harness.run_steps(3);
    assert_eq!(harness.state().state.selection.primary().cloned(), Some(obj(12)));
}

#[test]
// The three edges come from the same layout arithmetic: they are equal, not merely close.
#[allow(clippy::float_cmp)]
fn the_line_that_says_no_object_matches_and_its_button_line_up_with_the_heading() {
    use pdfxray_app::navigator::CLEAR_FILTER_LABEL;
    let mut harness = app();
    open_fixture(&mut harness, "resources-inheritance");
    click_rail(&mut harness, "Objects");

    harness.state_mut().state.nav.filter = "zzq".to_owned();
    harness.run_steps(3);

    // The heading, the line under it and the button under that start 6 pt into their rows.
    let left = |node: egui_kittest::Node<'_>| node.rect().min.x;
    let heading = left(the(&harness, Region::Navigator, Role::Label, "ALL OBJECTS"));
    let says = left(the(
        &harness,
        Region::Navigator,
        Role::Label,
        "No objects match “zzq”.",
    ));
    let clear = left(the(&harness, Region::Navigator, Role::Button, CLEAR_FILTER_LABEL));
    assert_eq!([says, clear], [heading, heading]);
    // Smoke: cleared, the list is back under the same heading.
    the(&harness, Region::Navigator, Role::Button, CLEAR_FILTER_LABEL).click();
    harness.run_steps(3);
    assert_eq!(
        left(the(&harness, Region::Navigator, Role::Label, "ALL OBJECTS")),
        heading
    );
    assert!(!common::has_label(&harness, "No objects match “zzq”."));
}
