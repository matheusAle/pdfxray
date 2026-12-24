//! The table model: grids, spans and the header cells of every cell under the PDF 2.0 and PDF 1.7
//! rules, through the public query API.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers fail loudly on unexpected input"
)]

use std::fmt::Write as _;

use pdfxray_core::{
    Document, HeaderPlace, HeaderSource, IrregularRow, NodeId, ObjRef, RowGroup, ScopeSource, TableModel,
    TableRules, TableScope,
};
use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};
use pretty_assertions::assert_eq;

fn fixture(name: &str) -> Document {
    Document::open(pdfxray_fixtures::pdf_path(name)).unwrap()
}

fn elem(n: u32) -> NodeId {
    NodeId::StructElem(ObjRef::new(n, 0))
}

fn table_of(doc: &Document, n: u32) -> TableModel {
    doc.table(&elem(n)).unwrap()
}

/// `(row, column, headers as "object via")` of every cell.
fn associations(model: &TableModel) -> Vec<(u32, u32, Vec<String>)> {
    model
        .cells
        .iter()
        .map(|c| {
            (
                c.row,
                c.col,
                c.headers
                    .iter()
                    .map(|h| {
                        let via = match h.via {
                            HeaderSource::Headers => "headers",
                            HeaderSource::Scope => "scope",
                            HeaderSource::Position => "position",
                        };
                        format!("{} {via}", h.cell)
                    })
                    .collect(),
            )
        })
        .collect()
}

// ---- table-simple-pdf17 -----------------------------------------------------------------------

#[test]
fn a_th_row_without_scope_heads_its_columns_by_position_under_the_pdf_17_rules() {
    let doc = fixture("table-simple-pdf17");

    let model = table_of(&doc, 8);

    assert_eq!(model.rules, TableRules::Pdf17);
    assert_eq!((model.rows, model.cols), (3, 3));
    assert_eq!(
        associations(&model),
        [
            (0, 0, vec![]),
            (0, 1, vec![]),
            (0, 2, vec![]),
            (1, 0, vec!["struct:12:0 position".to_owned()]),
            (1, 1, vec!["struct:13:0 position".to_owned()]),
            (1, 2, vec!["struct:14:0 position".to_owned()]),
            (2, 0, vec!["struct:12:0 position".to_owned()]),
            (2, 1, vec!["struct:13:0 position".to_owned()]),
            (2, 2, vec!["struct:14:0 position".to_owned()]),
        ]
    );
    assert_eq!(
        model.cells.iter().map(|c| c.header).collect::<Vec<_>>(),
        [true, true, true, false, false, false, false, false, false]
    );
    assert_eq!(model.slots, (0..9).map(Some).collect::<Vec<_>>());
    assert_eq!(model.irregular, []);
    // Smoke: nine cells, three of them headers.
    assert_eq!(model.cells.iter().filter(|c| c.header).count(), 3);
}

#[test]
fn a_cell_is_found_by_position_and_by_element() {
    let doc = fixture("table-simple-pdf17");
    let model = table_of(&doc, 8);

    assert_eq!(model.cell_at(1, 2).map(|c| c.node.clone()), Some(elem(17)));
    assert_eq!(model.cell_of(&elem(20)).map(|c| (c.row, c.col)), Some((2, 2)));
    assert_eq!(model.cell_at(3, 0), None);
    assert_eq!(model.cell_at(0, 3), None);
    assert_eq!(model.cell_of(&elem(8)), None);
    // Smoke.
    assert!(model.cell_at(0, 0).is_some_and(|c| c.header));
}

// ---- table-scope-pdf2 -------------------------------------------------------------------------

#[test]
fn the_pdf_2_algorithm_finds_headers_by_scope_and_skips_a_header_whose_scope_conflicts() {
    let doc = fixture("table-scope-pdf2");

    let model = table_of(&doc, 9);

    assert_eq!(model.rules, TableRules::Pdf2);
    assert_eq!(
        associations(&model),
        [
            (0, 0, vec![]),
            (0, 1, vec![]),
            (0, 2, vec![]),
            // A row header sees the column header above it ...
            (1, 0, vec!["struct:13:0 scope".to_owned()]),
            // ... and a data cell sees its column header, then its row header.
            (
                1,
                1,
                vec!["struct:14:0 scope".to_owned(), "struct:16:0 scope".to_owned()]
            ),
            (
                1,
                2,
                vec!["struct:15:0 scope".to_owned(), "struct:16:0 scope".to_owned()]
            ),
            // Scope Row on "North" conflicts with the upward search from "South" and does not
            // stop it: the search goes on to "Region".
            (2, 0, vec!["struct:13:0 scope".to_owned()]),
            (
                2,
                1,
                vec!["struct:14:0 scope".to_owned(), "struct:19:0 scope".to_owned()]
            ),
            (
                2,
                2,
                vec!["struct:15:0 scope".to_owned(), "struct:19:0 scope".to_owned()]
            ),
        ]
    );
    assert_eq!(
        model.cells.iter().map(|c| c.scope).collect::<Vec<_>>(),
        [
            Some(TableScope::Column),
            Some(TableScope::Column),
            Some(TableScope::Column),
            Some(TableScope::Row),
            None,
            None,
            Some(TableScope::Row),
            None,
            None
        ]
    );
    // Smoke: every data cell has two headers.
    assert!(
        model
            .cells
            .iter()
            .filter(|c| !c.header)
            .all(|c| c.headers.len() == 2)
    );
}

// ---- table-headers-ids ------------------------------------------------------------------------

#[test]
fn spans_place_cells_and_headers_lists_resolve_recursively_with_dangling_ids_reported() {
    let doc = fixture("table-headers-ids");

    let model = table_of(&doc, 8);

    assert_eq!(model.rules, TableRules::Pdf17);
    assert_eq!((model.rows, model.cols), (4, 3));
    assert_eq!(
        model
            .cells
            .iter()
            .map(|c| (c.row, c.col, c.row_span, c.col_span))
            .collect::<Vec<_>>(),
        [
            (0, 0, 2, 1),
            (0, 1, 1, 2),
            (1, 1, 1, 1),
            (1, 2, 1, 1),
            (2, 0, 1, 1),
            (2, 1, 1, 1),
            (2, 2, 1, 1),
            (3, 0, 1, 1),
            (3, 1, 1, 1),
            (3, 2, 1, 1),
        ]
    );
    // The merged corner covers both of its rows, the merged header both of its columns.
    assert_eq!(
        model.slots,
        [
            Some(0),
            Some(1),
            Some(1),
            Some(0),
            Some(2),
            Some(3),
            Some(4),
            Some(5),
            Some(6),
            Some(7),
            Some(8),
            Some(9)
        ]
    );
    assert_eq!(model.cell_at(1, 0).map(|c| c.node.clone()), Some(elem(13)));
    assert_eq!(model.irregular, []);
    assert_eq!(
        associations(&model),
        [
            (0, 0, vec![]),
            (0, 1, vec![]),
            (1, 1, vec!["struct:14:0 headers".to_owned()]),
            (1, 2, vec!["struct:14:0 headers".to_owned()]),
            // No Scope and no list: a header by position, here the column header "Region".
            (2, 0, vec!["struct:13:0 position".to_owned()]),
            // The list names North and Q1; Q1's own list adds Sales.
            (
                2,
                1,
                vec![
                    "struct:17:0 headers".to_owned(),
                    "struct:15:0 headers".to_owned(),
                    "struct:14:0 headers".to_owned()
                ]
            ),
            (
                2,
                2,
                vec![
                    "struct:17:0 headers".to_owned(),
                    "struct:16:0 headers".to_owned(),
                    "struct:14:0 headers".to_owned()
                ]
            ),
            (3, 0, vec!["struct:13:0 position".to_owned()]),
            (
                3,
                1,
                vec![
                    "struct:20:0 headers".to_owned(),
                    "struct:15:0 headers".to_owned(),
                    "struct:14:0 headers".to_owned()
                ]
            ),
            (
                3,
                2,
                vec![
                    "struct:20:0 headers".to_owned(),
                    "struct:16:0 headers".to_owned(),
                    "struct:14:0 headers".to_owned()
                ]
            ),
        ]
    );
    assert_eq!(
        model
            .cells
            .iter()
            .map(|c| c.missing_header_ids.clone())
            .collect::<Vec<_>>()
            .concat(),
        ["h-missing"]
    );
    assert_eq!(
        model
            .cells
            .iter()
            .filter_map(|c| c.id.as_deref())
            .collect::<Vec<_>>(),
        ["h-region", "h-sales", "h-q1", "h-q2", "h-north", "h-south"]
    );
    // Smoke: only the last cell has a list entry nobody answers.
    assert_eq!(model.cells[9].missing_header_ids.len(), 1);
}

// ---- header scope -----------------------------------------------------------------------------

/// `(object, scope, source, place, objects it governs, objects that name it)` of every header cell.
type ScopeRow = (u32, TableScope, ScopeSource, HeaderPlace, Vec<u32>, Vec<u32>);

fn scopes(model: &TableModel) -> Vec<ScopeRow> {
    let num = |node: &NodeId| match node {
        NodeId::StructElem(r) => r.num,
        other => panic!("{other} is not an element"),
    };
    model
        .cells
        .iter()
        .filter_map(|c| {
            let s = c.header_scope.as_ref()?;
            Some((
                num(&c.node),
                s.scope,
                s.source,
                s.place,
                s.governs.iter().map(num).collect(),
                s.named_by.iter().map(num).collect(),
            ))
        })
        .collect()
}

#[test]
fn a_declared_scope_is_declared_unless_its_place_says_the_other_way_and_each_header_lists_what_it_governs() {
    use HeaderPlace::{FirstColumn, HeaderRow, TopRow};
    use ScopeSource::{Conflict, Declared};
    use TableScope::{Both, Column, Row};

    let doc = fixture("table-scope-conflict");

    let model = table_of(&doc, 8);

    assert_eq!(
        scopes(&model),
        [
            // Region: right along both its rows, and down its column.
            (13, Both, Declared, TopRow, vec![14, 15, 16, 17, 20], vec![]),
            (14, Column, Declared, TopRow, vec![15, 16, 18, 19, 21, 22], vec![]),
            (15, Column, Declared, HeaderRow, vec![18, 21], vec![]),
            (16, Column, Declared, HeaderRow, vec![19, 22], vec![]),
            (17, Row, Declared, FirstColumn, vec![18, 19], vec![]),
            // South says Column but sits where a row header does; nothing is below it.
            (20, Column, Conflict, FirstColumn, vec![], vec![]),
        ]
    );
    // The place reads as the other direction, in words.
    let south = model.cell_of(&elem(20)).unwrap().header_scope.as_ref().unwrap();
    assert_eq!(south.place.reads_as(), Row);
    assert_eq!(south.place.phrase(), "the first column");
    // Smoke: data cells have no scope of their own.
    assert!(
        model
            .cells
            .iter()
            .filter(|c| !c.header)
            .all(|c| c.header_scope.is_none())
    );
}

#[test]
fn a_header_without_scope_is_inferred_from_its_place_and_lists_the_cells_that_name_its_id() {
    use HeaderPlace::{FirstColumn, HeaderRow, TopRow};
    use ScopeSource::Inferred;
    use TableScope::{Column, Row};

    let doc = fixture("table-headers-ids");

    let model = table_of(&doc, 8);

    assert_eq!(
        scopes(&model),
        [
            // Region has an ID nobody names; it heads North and South by position.
            (13, Column, Inferred, TopRow, vec![17, 20], vec![]),
            // Sales is named by Q1 and Q2, and reaches the data through their lists.
            (
                14,
                Column,
                Inferred,
                TopRow,
                vec![15, 16, 18, 19, 21, 22],
                vec![15, 16]
            ),
            (15, Column, Inferred, HeaderRow, vec![18, 21], vec![18, 21]),
            (16, Column, Inferred, HeaderRow, vec![19, 22], vec![19, 22]),
            (17, Row, Inferred, FirstColumn, vec![18, 19], vec![18, 19]),
            (20, Row, Inferred, FirstColumn, vec![21, 22], vec![21, 22]),
        ]
    );
}

#[test]
fn a_row_scope_in_the_top_row_conflicts_and_both_or_a_matching_scope_never_does() {
    // A row of two headers over a data row whose first cell is a header. Cells: the top row 11
    // and 12, the data row 13 (TH) and 14 (TD).
    let rows: [&[(&str, &str)]; 2] = [
        &[
            ("TH", "/A << /O /Table /Scope /Row >>"),
            ("TH", "/A << /O /Table /Scope /Both >>"),
        ],
        &[("TH", "/A << /O /Table /Scope /Row >>"), ("TD", "")],
    ];
    let doc = table_doc(PdfVersion::V1_7, false, &rows);

    let found: Vec<(u32, ScopeSource, HeaderPlace)> = scopes(&table_of(&doc, 8))
        .into_iter()
        .map(|(n, _, source, place, _, _)| (n, source, place))
        .collect();

    assert_eq!(
        found,
        [
            (11, ScopeSource::Conflict, HeaderPlace::TopRow),
            (12, ScopeSource::Declared, HeaderPlace::TopRow),
            (13, ScopeSource::Declared, HeaderPlace::FirstColumn),
        ]
    );
    // The check names the cell, what it says and how its place reads.
    let conflicts: Vec<String> = doc
        .info()
        .diagnostics
        .iter()
        .filter(|d| d.code == "table-header-scope-conflict")
        .map(|d| d.message.clone())
        .collect();
    assert_eq!(
        conflicts,
        ["11 0 R has /Scope /Row, but sits in the top row, where it reads as a column header"]
    );
}

#[test]
fn a_header_in_a_later_column_of_a_data_row_reads_as_a_row_header() {
    // Cells: a header row 11 and 12, then 13 (TD) and 14 (TH with Scope Column).
    let rows: [&[(&str, &str)]; 2] = [
        &[("TH", ""), ("TH", "")],
        &[("TD", ""), ("TH", "/A << /O /Table /Scope /Column >>")],
    ];
    let doc = table_doc(PdfVersion::V1_7, false, &rows);

    let model = table_of(&doc, 8);
    let late = model.cell_of(&elem(14)).unwrap().header_scope.clone().unwrap();

    assert_eq!(
        (late.source, late.place, late.place.phrase()),
        (ScopeSource::Conflict, HeaderPlace::DataRow, "a row of data cells")
    );
    // Smoke: the header row is inferred, and reads as column headers.
    assert_eq!(
        model
            .cell_of(&elem(11))
            .unwrap()
            .header_scope
            .as_ref()
            .map(|s| (s.scope, s.source)),
        Some((TableScope::Column, ScopeSource::Inferred))
    );
}

// ---- pdf 2.0 against pdf 1.7 ------------------------------------------------------------------

/// A table of `rows` of `(role, extra entries)` cells under a `Document` (object 7), one line of
/// text per cell. Objects: table 8, rows from 9, then the cells.
fn table_doc(version: PdfVersion, namespaced: bool, rows: &[&[(&str, &str)]]) -> Document {
    let ns = if namespaced { " /NS 91 0 R" } else { "" };
    let mut content = String::new();
    let mut objects: Vec<(u32, String)> = Vec::new();
    let mut owners = Vec::new();
    let mut next = 9 + u32::try_from(rows.len()).unwrap();
    let mut row_refs = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let row_obj = 9 + u32::try_from(r).unwrap();
        row_refs.push(format!("{row_obj} 0 R"));
        let mut cell_refs = Vec::new();
        for (c, (role, extra)) in row.iter().enumerate() {
            let mcid = owners.len();
            let _ = writeln!(
                content,
                "/{role} << /MCID {mcid} >> BDC BT /F1 12 Tf {} {} Td (r{r}c{c}) Tj ET EMC",
                20 + 60 * c,
                380 - 20 * r
            );
            objects.push((
                next,
                format!(
                    "<< /Type /StructElem /S /{role} /P {row_obj} 0 R /Pg 3 0 R {extra}{ns} /K {mcid} >>"
                ),
            ));
            owners.push(next);
            cell_refs.push(format!("{next} 0 R"));
            next += 1;
        }
        objects.push((
            row_obj,
            format!(
                "<< /Type /StructElem /S /TR /P 8 0 R{ns} /K [{}] >>",
                cell_refs.join(" ")
            ),
        ));
    }
    objects.push((
        8,
        format!(
            "<< /Type /StructElem /S /Table /P 7 0 R{ns} /K [{}] >>",
            row_refs.join(" ")
        ),
    ));
    objects.push((
        7,
        format!("<< /Type /StructElem /S /Document /P 6 0 R{ns} /K [8 0 R] >>"),
    ));
    objects.sort_by_key(|(n, _)| *n);
    let mut w = PdfWriter::new(version);
    let ns_root = if namespaced { "/Namespaces [91 0 R]" } else { "" };
    w.object(
        1,
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R /MarkInfo << /Marked true >> /Lang (en-US) >>",
    );
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /StructParents 0 \
         /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
    );
    w.stream(4, "", content.as_bytes());
    w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    w.object(
        6,
        format!("<< /Type /StructTreeRoot /K 7 0 R {ns_root} /ParentTree 90 0 R /ParentTreeNextKey 1 >>"),
    );
    for (n, body) in &objects {
        w.object(*n, body);
    }
    w.object(
        90,
        format!(
            "<< /Nums [0 [{}]] >>",
            owners
                .iter()
                .map(|o| format!("{o} 0 R"))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    );
    w.object(91, "<< /Type /Namespace /NS (http://iso.org/pdf2/ssn) >>");
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("table.pdf", w.into_output().unwrap().bytes).unwrap()
}

/// A header row, a data row, a sub-header row and a data row, with no `Scope` anywhere.
const SUBHEADED: [&[(&str, &str)]; 4] = [
    &[("TH", ""), ("TH", "")],
    &[("TD", ""), ("TD", "")],
    &[("TH", ""), ("TH", "")],
    &[("TD", ""), ("TD", "")],
];

#[test]
fn the_pdf_2_search_stops_at_data_after_a_header_and_pdf_17_collects_every_column_header() {
    // Cells: row 0 objects 13 and 14, row 1 15 and 16, row 2 17 and 18, row 3 19 and 20.
    let pdf2 = table_doc(PdfVersion::V2_0, true, &SUBHEADED);
    let pdf17 = table_doc(PdfVersion::V1_7, false, &SUBHEADED);

    let last = |doc: &Document| {
        let model = table_of(doc, 8);
        (model.rules, associations(&model).pop().unwrap())
    };

    assert_eq!(
        last(&pdf2),
        (TableRules::Pdf2, (3, 1, vec!["struct:18:0 position".to_owned()]))
    );
    assert_eq!(
        last(&pdf17),
        (
            TableRules::Pdf17,
            (
                3,
                1,
                vec![
                    "struct:18:0 position".to_owned(),
                    "struct:14:0 position".to_owned()
                ]
            )
        )
    );
    // Smoke: a PDF 2.0 file without namespaces follows the PDF 1.7 rules.
    let no_namespaces = table_doc(PdfVersion::V2_0, false, &SUBHEADED);
    assert_eq!(table_of(&no_namespaces, 8).rules, TableRules::Pdf17);
}

#[test]
fn a_header_with_its_own_headers_list_ends_the_pdf_2_search_and_is_not_counted() {
    let rows: [&[(&str, &str)]; 3] = [
        &[("TH", "/ID (top)")],
        &[("TH", "/A << /O /Table /Headers [(top)] >>")],
        &[("TD", "")],
    ];
    let pdf2 = table_doc(PdfVersion::V2_0, true, &rows);
    let pdf17 = table_doc(PdfVersion::V1_7, false, &rows);

    // Cells: 12 (top), 13 (the header with a list), 14 (the data cell).
    assert_eq!(associations(&table_of(&pdf2, 8))[2], (2, 0, vec![]));
    assert_eq!(
        associations(&table_of(&pdf17, 8))[2],
        (
            2,
            0,
            vec![
                "struct:13:0 position".to_owned(),
                "struct:12:0 position".to_owned()
            ]
        )
    );
}

// ---- grids ------------------------------------------------------------------------------------

#[test]
fn a_short_row_is_irregular_and_leaves_an_empty_slot() {
    let rows: [&[(&str, &str)]; 2] = [&[("TH", ""), ("TH", ""), ("TH", "")], &[("TD", ""), ("TD", "")]];
    let doc = table_doc(PdfVersion::V1_7, false, &rows);

    let model = table_of(&doc, 8);

    assert_eq!((model.rows, model.cols), (2, 3));
    assert_eq!(model.slots, [Some(0), Some(1), Some(2), Some(3), Some(4), None]);
    assert_eq!(model.irregular, [IrregularRow { row: 1, width: 2 }]);
    assert_eq!(model.cell_at(1, 2), None);
    // Smoke.
    assert_eq!(model.irregular.len(), 1);
}

#[test]
fn a_row_span_pushes_the_cells_of_the_next_row_and_a_span_past_the_table_is_clipped() {
    let rows: [&[(&str, &str)]; 2] = [
        &[("TD", "/A << /O /Table /RowSpan 5 >>"), ("TD", "")],
        &[("TD", "")],
    ];
    let doc = table_doc(PdfVersion::V1_7, false, &rows);

    let model = table_of(&doc, 8);

    assert_eq!(
        model
            .cells
            .iter()
            .map(|c| (c.row, c.col, c.row_span))
            .collect::<Vec<_>>(),
        [(0, 0, 5), (0, 1, 1), (1, 1, 1)]
    );
    assert_eq!((model.rows, model.cols), (2, 2));
    assert_eq!(model.slots, [Some(0), Some(1), Some(0), Some(2)]);
    assert_eq!(model.irregular, []);
}

#[test]
fn row_groups_and_custom_cell_roles_are_followed_through_the_role_map() {
    let content = "\
/Cell << /MCID 0 >> BDC BT /F1 12 Tf 20 380 Td (head) Tj ET EMC
/TD << /MCID 1 >> BDC BT /F1 12 Tf 20 360 Td (body) Tj ET EMC
/TD << /MCID 2 >> BDC BT /F1 12 Tf 20 340 Td (foot) Tj ET EMC";
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(
        1,
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R /MarkInfo << /Marked true >> >>",
    );
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /Resources << /Font << /F1 5 0 R >> >> \
         /Contents 4 0 R >>",
    );
    w.stream(4, "", content.as_bytes());
    w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    w.object(6, "<< /Type /StructTreeRoot /K 7 0 R /RoleMap << /Cell /TD >> >>");
    w.object(7, "<< /Type /StructElem /S /Document /P 6 0 R /K [8 0 R] >>");
    w.object(
        8,
        "<< /Type /StructElem /S /Table /P 7 0 R /K [9 0 R 11 0 R 13 0 R] >>",
    );
    for (group, row, cell, mcid, role) in [
        (9, 10, 15, 0, "Cell"),
        (11, 12, 16, 1, "TD"),
        (13, 14, 17, 2, "TD"),
    ] {
        let section = match group {
            9 => "THead",
            11 => "TBody",
            _ => "TFoot",
        };
        w.object(
            group,
            format!("<< /Type /StructElem /S /{section} /P 8 0 R /K [{row} 0 R] >>"),
        );
        w.object(
            row,
            format!("<< /Type /StructElem /S /TR /P {group} 0 R /K [{cell} 0 R] >>"),
        );
        w.object(
            cell,
            format!("<< /Type /StructElem /S /{role} /P {row} 0 R /Pg 3 0 R /K {mcid} >>"),
        );
    }
    w.finish_table(&Trailer::new(1)).unwrap();
    let doc = Document::from_bytes("groups.pdf", w.into_output().unwrap().bytes).unwrap();

    let model = table_of(&doc, 8);

    assert_eq!(
        model
            .cells
            .iter()
            .map(|c| (c.node.clone(), c.group, c.row))
            .collect::<Vec<_>>(),
        [
            (elem(15), RowGroup::Head, 0),
            (elem(16), RowGroup::Body, 1),
            (elem(17), RowGroup::Foot, 2)
        ]
    );
    // Smoke: a custom role mapped to TD is a data cell.
    assert!(model.cells.iter().all(|c| !c.header));
}

// ---- queries ----------------------------------------------------------------------------------

#[test]
fn only_table_elements_have_a_model_and_a_page_lists_its_tables() {
    let doc = fixture("table-simple-pdf17");

    assert_eq!(doc.table(&elem(7)), None);
    assert_eq!(doc.table(&elem(12)), None);
    assert_eq!(doc.table(&NodeId::Page(0)), None);
    assert_eq!(doc.table(&elem(999)), None);
    assert_eq!(doc.tables(0), [elem(8)]);
    assert_eq!(doc.tables(1), []);
    // Smoke: another fixture has no table at all.
    assert_eq!(fixture("speech-lang").tables(0), []);
}

// ---- limits and first elements ------------------------------------------------------------------

/// A tagged page whose structure tree root holds `root_kids`, with the elements `objects`
/// (object, body). MCID n of the page is owned by `owners[n]`; `content` paints them.
fn tree_doc(content: &str, root_kids: &str, owners: &[u32], objects: &[(u32, String)]) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(
        1,
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R /MarkInfo << /Marked true >> >>",
    );
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /StructParents 0 \
         /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
    );
    w.stream(4, "", content.as_bytes());
    w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let owners: Vec<String> = owners.iter().map(|o| format!("{o} 0 R")).collect();
    w.object(
        6,
        format!(
            "<< /Type /StructTreeRoot /K {root_kids} /ParentTree << /Nums [0 [{}]] >> >>",
            owners.join(" ")
        ),
    );
    for (n, body) in objects {
        w.object(*n, body);
    }
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("tree.pdf", w.into_output().unwrap().bytes).unwrap()
}

/// Table `table` (under the root) holding the row groups `groups` nested one in the other, the
/// innermost holding one `TR` with one `TD` (MCID `mcid`). Objects from `table` on.
fn nested_groups(table: u32, groups: &[&str], mcid: u32) -> Vec<(u32, String)> {
    let mut objects = Vec::new();
    let mut parent = table;
    let mut next = table + 1;
    let first = next;
    for group in groups {
        objects.push((
            next,
            format!(
                "<< /Type /StructElem /S /{group} /P {parent} 0 R /K [{} 0 R] >>",
                next + 1
            ),
        ));
        parent = next;
        next += 1;
    }
    objects.push((
        next,
        format!(
            "<< /Type /StructElem /S /TR /P {parent} 0 R /K [{} 0 R] >>",
            next + 1
        ),
    ));
    objects.push((
        next + 1,
        format!("<< /Type /StructElem /S /TD /P {next} 0 R /Pg 3 0 R /K {mcid} >>"),
    ));
    objects.push((
        table,
        format!("<< /Type /StructElem /S /Table /P 6 0 R /K [{first} 0 R] >>"),
    ));
    objects
}

#[test]
fn rows_are_found_through_four_nested_row_groups_and_no_more() {
    // Table 10: THead > TBody > TFoot > THead > TR > TD (MCID 0). Table 30: one TBody more.
    let mut objects = nested_groups(10, &["THead", "TBody", "TFoot", "THead"], 0);
    objects.extend(nested_groups(
        30,
        &["THead", "TBody", "TFoot", "THead", "TBody"],
        1,
    ));
    let doc = tree_doc(
        "/TD << /MCID 0 >> BDC BT /F1 12 Tf 20 380 Td (four) Tj ET EMC\n\
         /TD << /MCID 1 >> BDC BT /F1 12 Tf 20 360 Td (five) Tj ET EMC",
        "[10 0 R 30 0 R]",
        &[16, 37],
        &objects,
    );

    let four = table_of(&doc, 10);
    let five = table_of(&doc, 30);

    assert_eq!((four.rows, four.cols), (1, 1));
    assert_eq!(
        four.cells
            .iter()
            .map(|c| (c.node.clone(), c.group, c.row, c.col))
            .collect::<Vec<_>>(),
        [(elem(16), RowGroup::Head, 0, 0)]
    );
    // Smoke: five levels deep the row is not followed, and the table is empty.
    assert_eq!((five.rows, five.cols), (0, 0));
    assert_eq!(five.cells, []);
    assert_eq!(five.slots, []);
}

#[test]
fn a_span_of_zero_or_less_covers_one_slot() {
    // One row: a TD with /ColSpan 0, a TD with /RowSpan -3, then a plain TD.
    let rows: [&[(&str, &str)]; 1] = [&[
        ("TD", "/A << /O /Table /ColSpan 0 >>"),
        ("TD", "/A << /O /Table /RowSpan -3 >>"),
        ("TD", ""),
    ]];
    let doc = table_doc(PdfVersion::V1_7, false, &rows);

    let model = table_of(&doc, 8);

    assert_eq!(
        model
            .cells
            .iter()
            .map(|c| (c.row, c.col, c.row_span, c.col_span))
            .collect::<Vec<_>>(),
        [(0, 0, 1, 1), (0, 1, 1, 1), (0, 2, 1, 1)]
    );
    assert_eq!(model.slots, [Some(0), Some(1), Some(2)]);
    // Smoke.
    assert_eq!((model.rows, model.cols), (1, 3));
}

#[test]
fn a_short_first_row_is_irregular() {
    let rows: [&[(&str, &str)]; 2] = [&[("TD", "")], &[("TD", ""), ("TD", "")]];
    let doc = table_doc(PdfVersion::V1_7, false, &rows);

    let model = table_of(&doc, 8);

    assert_eq!(model.irregular, [IrregularRow { row: 0, width: 1 }]);
    assert_eq!(model.slots, [Some(0), None, Some(1), Some(2)]);
    // Smoke: it is reported on the table.
    let info = doc.info();
    let irregular: Vec<_> = info
        .diagnostics
        .iter()
        .filter(|d| d.code == "table-irregular")
        .map(|d| (d.object.map(|o| o.num), d.message.as_str()))
        .collect();
    assert_eq!(
        irregular,
        [(Some(8), "8 0 R is 2 columns wide, but row 1 covers 1")]
    );
}

#[test]
fn a_table_that_is_the_first_element_is_listed_and_checked() {
    // The root holds Table 8 directly: two rows of two TD, no header.
    let mut objects = vec![(
        8,
        "<< /Type /StructElem /S /Table /P 6 0 R /K [9 0 R 10 0 R] >>".to_owned(),
    )];
    let mut content = String::new();
    for (row, cells) in [(9_u32, [11_u32, 12]), (10, [13, 14])] {
        objects.push((
            row,
            format!(
                "<< /Type /StructElem /S /TR /P 8 0 R /K [{} 0 R {} 0 R] >>",
                cells[0], cells[1]
            ),
        ));
        for cell in cells {
            let mcid = cell - 11;
            objects.push((
                cell,
                format!("<< /Type /StructElem /S /TD /P {row} 0 R /Pg 3 0 R /K {mcid} >>"),
            ));
            let _ = writeln!(
                content,
                "/TD << /MCID {mcid} >> BDC BT /F1 12 Tf {} {} Td (c{mcid}) Tj ET EMC",
                20 + 60 * (mcid % 2),
                380 - 20 * (mcid / 2)
            );
        }
    }
    let doc = tree_doc(&content, "[8 0 R]", &[11, 12, 13, 14], &objects);

    assert_eq!(doc.tables(0), [elem(8)]);
    let info = doc.info();
    let got: Vec<_> = info
        .diagnostics
        .iter()
        .map(|d| (d.code, d.object.map(|o| o.num), d.message.as_str()))
        .collect();
    assert_eq!(
        got,
        [(
            "table-header-missing",
            Some(8),
            "8 0 R is a table of 2 rows and 2 columns with no header cell (TH)"
        )]
    );
    // Smoke: no other page has it.
    assert_eq!(doc.tables(1), []);
}
