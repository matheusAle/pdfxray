//! "Table": what the inspector shows for a selected table, row, cell or anything inside a cell.
//!
//! A mini grid of the table (rows by columns, spans drawn as one wide or tall cell, header cells
//! bold, the selected cell accented, a cell that cannot be read with a header outlined in amber;
//! a click selects the cell), the rule set the header cells were found with, and for a selected
//! cell the header cells that are read with it, each with the rule that found it.
//!
//! A selected header cell also says which way it heads: its Scope row (`Column · declared`,
//! `Column · inferred`, `Row · declared, conflicts with position`), how many cells it governs,
//! the cells whose `/Headers` name it, and for a conflict the `table-header-scope-conflict` card
//! in plain words.

use std::fmt::Write as _;

use egui::{Frame, Margin, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use pdfxray_core::numeric::f32_from_u32;
use pdfxray_core::{HeaderScope, NodeId, ScopeSource, TableCell, TableRules, explain};

use super::Action;
use crate::center::canvas::header_scope::{governs_text, hint, scope_text};
use crate::center::canvas::table_overlay::{no_header_reason, rule_hint, rule_label};
use crate::components::{PropRow, focus, section, tooltip};
use crate::state::{AppState, TableContext, TableData};
use crate::theme::{fonts, tokens};

/// Title of the section.
pub const TITLE: &str = "Table";

/// The diagnostic of a header whose scope its position contradicts.
pub const SCOPE_CONFLICT_CODE: &str = "table-header-scope-conflict";
/// The sub-header over the cells that name a header cell by its `/ID`.
pub const NAMED_BY: &str = "Named by /Headers";
/// The sub-header over the header cells read with the selected cell.
pub const HEADERS_OF_THE_CELL: &str = "Headers of the cell";

/// What the rule set is called: `PDF 2.0 algorithm`.
pub const fn rules_name(rules: TableRules) -> &'static str {
    match rules {
        TableRules::Pdf2 => "PDF 2.0 algorithm",
        TableRules::Pdf17 => "PDF 1.7 rules",
    }
}

/// What the rule set does, in a line.
pub const fn rules_hint(rules: TableRules) -> &'static str {
    match rules {
        TableRules::Pdf2 => {
            "ISO 32000-2: from the cell, search up each column and left along each row; /Headers wins"
        }
        TableRules::Pdf17 => "PDF 1.7: /Headers, else a header’s /Scope, else where it sits; no search",
    }
}

/// Most rows and columns the mini grid draws; a bigger table shows the part around the selection.
const MAX_ROWS: u32 = 10;
const MAX_COLS: u32 = 8;
const CELL_H: f32 = 24.0;
const GAP: f32 = 2.0;

/// The table the selection is in, read before the panel is drawn.
#[derive(Debug, Clone)]
pub(super) struct Data {
    context: TableContext,
}

impl Data {
    /// The table that holds `selection`, if any.
    pub(super) fn of(state: &mut AppState, selection: &NodeId) -> Option<Self> {
        Some(Self {
            context: state.table_context(selection)?,
        })
    }
}

/// The accessible name of a cell of the mini grid: `Cell row 2, column 3: 1.2`, `Header cell row 1,
/// column 2, 2 columns wide: Sales` for a header that spans.
pub fn cell_name(cell: &TableCell, text: &str) -> String {
    let kind = if cell.header { "Header cell" } else { "Cell" };
    let mut name = format!("{kind} row {}, column {}", cell.row + 1, cell.col + 1);
    if cell.col_span > 1 {
        let _ = write!(name, ", {} columns wide", cell.col_span);
    }
    if cell.row_span > 1 {
        let _ = write!(name, ", {} rows tall", cell.row_span);
    }
    if !text.is_empty() {
        name.push_str(": ");
        name.push_str(text);
    }
    name
}

/// `4 rows × 3 columns`.
pub fn size_text(rows: u32, cols: u32) -> String {
    format!(
        "{rows} row{} × {cols} column{}",
        if rows == 1 { "" } else { "s" },
        if cols == 1 { "" } else { "s" }
    )
}

/// The first row or column shown of `total`, when at most `max` fit and `focus` (the selected one)
/// should be among them, in the middle where it can.
fn window(total: u32, max: u32, focus: Option<u32>) -> u32 {
    if total <= max {
        return 0;
    }
    let focus = focus.unwrap_or(0).min(total - 1);
    focus.saturating_sub(max / 2).min(total - max)
}

/// Draws the section.
pub(super) fn show(ui: &mut Ui, data: &Data, action: &mut Action) {
    let TableContext { data: table, cell } = &data.context;
    let model = &table.model;
    section::show_with(ui, TITLE, TITLE, true, |ui| {
        PropRow::new("Grid", &size_text(model.rows, model.cols)).show(ui);
        let rules = PropRow::new("Rules", rules_name(model.rules))
            .copy_text(rules_name(model.rules))
            .show(ui);
        tooltip::text(rules.value, rules_hint(model.rules));
        if !model.irregular.is_empty() {
            let rows: Vec<String> = model.irregular.iter().map(|r| (r.row + 1).to_string()).collect();
            PropRow::new("Irregular", &format!("row {}", rows.join(", ")))
                .warn(true)
                .show(ui);
        }
        ui.add_space(6.0);
        // The grid lines up with the text of the rows around it.
        Frame::new()
            .inner_margin(Margin::symmetric(8, 0))
            .show(ui, |ui| grid(ui, table, *cell, action));
        if let Some(at) = *cell {
            if let Some(scope) = &model.cells[at].header_scope {
                ui.add_space(10.0);
                header_scope(ui, table, scope, action);
            }
            ui.add_space(10.0);
            headers(ui, table, at, action);
        }
    });
}

/// The mini grid.
fn grid(ui: &mut Ui, table: &TableData, selected: Option<usize>, action: &mut Action) {
    let model = &table.model;
    if model.rows == 0 || model.cols == 0 {
        return;
    }
    let focus = selected.map(|at| &model.cells[at]);
    let first_row = window(model.rows, MAX_ROWS, focus.map(|c| c.row));
    let first_col = window(model.cols, MAX_COLS, focus.map(|c| c.col));
    let rows = model.rows.min(MAX_ROWS);
    let cols = model.cols.min(MAX_COLS);
    let (rows_f, cols_f) = (f32_from_u32(rows), f32_from_u32(cols));
    let width = ui.available_width();
    let cell_w = ((width - GAP * (cols_f - 1.0)) / cols_f).max(18.0);
    let size = vec2(width, rows_f * CELL_H + (rows_f - 1.0) * GAP);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let slot = |row: u32, col: u32| {
        pos2(
            area.min.x + f32_from_u32(col - first_col) * (cell_w + GAP),
            area.min.y + f32_from_u32(row - first_row) * (CELL_H + GAP),
        )
    };
    for (at, cell) in model.cells.iter().enumerate() {
        // The part of the cell inside the window.
        let (from_row, from_col) = (cell.row.max(first_row), cell.col.max(first_col));
        let (to_row, to_col) = (
            (cell.row + cell.row_span).min(first_row + rows),
            (cell.col + cell.col_span).min(first_col + cols),
        );
        if from_row >= to_row || from_col >= to_col {
            continue;
        }
        let rect = Rect::from_min_size(
            slot(from_row, from_col),
            vec2(
                f32_from_u32(to_col - from_col) * (cell_w + GAP) - GAP,
                f32_from_u32(to_row - from_row) * (CELL_H + GAP) - GAP,
            ),
        );
        let text = table.text(at);
        let response = ui
            .interact(
                rect,
                ui.make_persistent_id(("table-cell", &cell.node)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let name = cell_name(cell, text);
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected == Some(at), name.clone()));
        let lacking = TableData::lacks_header(cell);
        if ui.is_rect_visible(rect) {
            paint_cell(
                ui,
                rect,
                cell,
                text,
                selected == Some(at),
                lacking,
                response.hovered(),
            );
            focus::ring(ui, &response, rect, tokens::RADIUS_SM);
        }
        let response = if lacking {
            tooltip::text(response, no_header_reason(cell))
        } else {
            response
        };
        if response.clicked() {
            action.navigate = Some(cell.node.clone());
        }
    }
    if model.rows > rows || model.cols > cols {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!(
                "rows {}–{} of {}, columns {}–{} of {}",
                first_row + 1,
                first_row + rows,
                model.rows,
                first_col + 1,
                first_col + cols,
                model.cols
            ))
            .font(fonts::mono(tokens::mono::SMALL))
            .color(tokens::TEXT_3),
        );
    }
}

fn paint_cell(
    ui: &Ui,
    rect: Rect,
    cell: &TableCell,
    text: &str,
    selected: bool,
    lacking: bool,
    hovered: bool,
) {
    let painter = ui.painter();
    // Under the pointer a cell steps up one surface and takes the hover wash, whatever its
    // outline says.
    let fill = if selected {
        tokens::ACCENT_DIM
    } else if cell.header || hovered {
        tokens::SURFACE_3
    } else {
        tokens::SURFACE_2
    };
    painter.rect_filled(rect, tokens::RADIUS_SM, fill);
    if hovered && !selected {
        painter.rect_filled(rect, tokens::RADIUS_SM, tokens::NEUTRAL_HOVER);
    }
    let stroke = if selected {
        Stroke::new(1.5, tokens::ACCENT)
    } else if lacking {
        Stroke::new(if hovered { 2.0 } else { 1.5 }, tokens::WARN)
    } else if hovered {
        Stroke::new(1.0, tokens::BORDER_STRONG)
    } else {
        Stroke::new(1.0, tokens::BORDER)
    };
    painter.rect_stroke(rect, tokens::RADIUS_SM, stroke, StrokeKind::Inside);
    let (font, ink) = if cell.header {
        (fonts::bold(tokens::text::SMALL), tokens::TEXT)
    } else {
        (fonts::ui(tokens::text::SMALL), tokens::TEXT_2)
    };
    let clip = painter.with_clip_rect(rect.shrink2(vec2(3.0, 0.0)));
    let galley = clip.layout_no_wrap(text.to_owned(), font, ink);
    clip.galley(
        pos2(rect.min.x + 6.0, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
}

/// The value of a link to cell `at`: `1.2 · row 3, col 2`.
fn cell_link(table: &TableData, at: usize) -> String {
    let cell = &table.model.cells[at];
    let text = table.text(at);
    format!(
        "{} · row {}, col {}",
        if text.is_empty() { "empty cell" } else { text },
        cell.row + 1,
        cell.col + 1
    )
}

/// Which way a selected header cell heads, how many cells it governs and which cells name it;
/// a conflict between its scope and its position as a card.
fn header_scope(ui: &mut Ui, table: &TableData, scope: &HeaderScope, action: &mut Action) {
    let conflict = scope.source == ScopeSource::Conflict;
    let text = scope_text(scope);
    let row = PropRow::new("Scope", &text).warn(conflict).show(ui);
    tooltip::text(row.value, hint(scope));
    PropRow::new("Governs", &governs_text(scope.governs.len())).show(ui);
    if !scope.named_by.is_empty() {
        ui.add_space(6.0);
        section::sub_header(ui, NAMED_BY);
        ui.add_space(4.0);
        for node in &scope.named_by {
            let Some(at) = table.index_of(node) else {
                continue;
            };
            let row = PropRow::new("/Headers", &cell_link(table, at))
                .link(true)
                .show(ui);
            tooltip::text(row.value.clone(), "This cell names the header by its /ID");
            if row.followed {
                action.navigate = Some(node.clone());
            }
        }
    }
    if conflict {
        ui.add_space(6.0);
        conflict_card(ui, scope);
    }
}

/// The plain-language card for `table-header-scope-conflict`.
fn conflict_card(ui: &mut Ui, scope: &HeaderScope) {
    let color = tokens::WARN;
    Frame::new()
        // Inset like the problem cards.
        .outer_margin(Margin::symmetric(12, 0))
        .fill(color.gamma_multiply(0.08))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.35)))
        .corner_radius(tokens::RADIUS_LG)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(SCOPE_CONFLICT_CODE)
                    .font(fonts::mono_medium(tokens::mono::BODY))
                    .color(color),
            );
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(hint(scope)).color(tokens::TEXT)).wrap());
            if let Some(why) = explain::diagnostic(SCOPE_CONFLICT_CODE) {
                ui.add(egui::Label::new(RichText::new(why).color(tokens::TEXT_2)).wrap());
            }
        });
}

/// The header cells read with cell `at`, nearest first.
fn headers(ui: &mut Ui, table: &TableData, at: usize, action: &mut Action) {
    let cell = &table.model.cells[at];
    section::sub_header(ui, HEADERS_OF_THE_CELL);
    ui.add_space(4.0);
    if cell.headers.is_empty() {
        let (text, warn) = if cell.header {
            ("none: a header cell", false)
        } else {
            ("none found", true)
        };
        PropRow::new("Headers", text).warn(warn).show(ui);
    }
    for header in &cell.headers {
        let Some(found) = table.index_of(&header.cell) else {
            continue;
        };
        let value = cell_link(table, found);
        let row = PropRow::new(rule_label(header.via), &value).link(true).show(ui);
        tooltip::text(row.value.clone(), rule_hint(header.via));
        if row.followed {
            action.navigate = Some(header.cell.clone());
        }
    }
    for id in &cell.missing_header_ids {
        PropRow::new("/Headers", &format!("{id}: no cell has this ID"))
            .warn(true)
            .show(ui);
    }
}

#[cfg(test)]
// The geometry compared is exact by design: whole points, laid out by the same f32 arithmetic.
#[allow(clippy::float_cmp)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use pdfxray_core::{Document, ObjRef};
    use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};

    use super::super::tests::{colour_of, fixture_state, inspector, state_with};
    use crate::state::RailItem;

    /// A tagged page holding one table (8 0 R) of `rows` rows (9 0 R on) of `cols` cells each
    /// (numbered after the rows, row by row). The cells of the first row are `TH` when `head`
    /// is set, every other cell is a `TD`; no cell has content.
    fn table_doc(rows: u32, cols: u32, head: bool) -> Document {
        let mut w = PdfWriter::new(PdfVersion::V1_7);
        w.object(
            1,
            "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> /StructTreeRoot 7 0 R >>",
        );
        w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        w.object(
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>",
        );
        w.stream(4, "", b"");
        w.object(7, "<< /Type /StructTreeRoot /K [8 0 R] >>");
        let kids: Vec<String> = (0..rows).map(|r| format!("{} 0 R", 9 + r)).collect();
        w.object(
            8,
            format!(
                "<< /Type /StructElem /S /Table /P 7 0 R /K [{}] >>",
                kids.join(" ")
            ),
        );
        for r in 0..rows {
            let cells: Vec<String> = (0..cols)
                .map(|c| format!("{} 0 R", cell_obj(rows, cols, r, c)))
                .collect();
            w.object(
                9 + r,
                format!("<< /Type /StructElem /S /TR /P 8 0 R /K [{}] >>", cells.join(" ")),
            );
            let role = if head && r == 0 { "TH" } else { "TD" };
            for c in 0..cols {
                w.object(
                    cell_obj(rows, cols, r, c),
                    format!("<< /Type /StructElem /S /{role} /P {} 0 R >>", 9 + r),
                );
            }
        }
        w.finish_table(&Trailer::new(1)).unwrap();
        Document::from_bytes("table.pdf", w.into_output().unwrap().bytes).unwrap()
    }

    /// The object of the cell in row `r`, column `c` (from 0) of [`table_doc`].
    const fn cell_obj(rows: u32, cols: u32, r: u32, c: u32) -> u32 {
        9 + rows + r * cols + c
    }

    /// The inspector of [`table_doc`] with `node` selected on the Tags entry.
    fn table_inspector(rows: u32, cols: u32, head: bool, node: u32) -> Harness<'static, AppState> {
        let id = NodeId::StructElem(ObjRef::new(node, 0));
        inspector(state_with(table_doc(rows, cols, head), RailItem::Tags, id))
    }

    /// Each cell of the mini grid: its name, whether it is selected and whether it is disabled.
    fn grid_cells<S>(harness: &Harness<'_, S>) -> Vec<(String, bool, bool)> {
        harness
            .query_all_by_role(Role::Button)
            .filter_map(|node| {
                let node = node.accesskit_node();
                let name = node.label().filter(|name| name.starts_with("Cell row "))?;
                Some((
                    name,
                    node.toggled() == Some(egui::accesskit::Toggled::True),
                    node.is_disabled(),
                ))
            })
            .collect()
    }

    /// The cells of rows `rows` and columns `cols` (from 1), none disabled, the one at
    /// `selected` selected.
    fn expected_cells(
        rows: std::ops::RangeInclusive<u32>,
        cols: std::ops::RangeInclusive<u32>,
        selected: (u32, u32),
    ) -> Vec<(String, bool, bool)> {
        rows.flat_map(|r| {
            cols.clone()
                .map(move |c| (format!("Cell row {r}, column {c}"), (r, c) == selected, false))
        })
        .collect()
    }

    #[test]
    fn a_twelve_row_table_shows_the_ten_rows_that_end_at_the_selection_and_says_so() {
        // 12 × 3, the first cell of the last row selected: rows 3 to 12 fit the grid.
        let harness = table_inspector(12, 3, false, cell_obj(12, 3, 11, 0));
        let caption = harness.get_by_label("rows 3–12 of 12, columns 1–3 of 3").rect();
        let last = harness
            .get_by_role_and_label(Role::Button, "Cell row 12, column 3")
            .rect();

        assert_eq!(grid_cells(&harness), expected_cells(3..=12, 1..=3, (12, 1)));
        // The window's last row sits right on the caption under the grid.
        assert_eq!(caption.min.y - last.max.y, 5.0);
        // Smoke: a cell with no header says none was found, as a warning.
        assert_eq!(colour_of(&harness, "none found"), tokens::WARN);
    }

    #[test]
    fn a_nine_column_table_shows_the_eight_columns_that_end_at_the_selection() {
        // 3 × 9, the last cell of the first row selected: columns 2 to 9 fit the grid.
        let harness = table_inspector(3, 9, false, cell_obj(3, 9, 0, 8));
        let caption = harness.get_by_label("rows 1–3 of 3, columns 2–9 of 9").rect();
        let first = harness
            .get_by_role_and_label(Role::Button, "Cell row 1, column 2")
            .rect();

        assert_eq!(grid_cells(&harness), expected_cells(1..=3, 2..=9, (1, 9)));
        // The window's first column starts the grid, where the caption starts.
        assert_eq!(first.min.x, caption.min.x);
        // Smoke: eight columns fit whole, with no caption.
        let fits = table_inspector(3, 8, false, cell_obj(3, 8, 0, 7));
        assert!(
            fits.query_by_label("rows 1–3 of 3, columns 1–8 of 8").is_none(),
            "no caption for a table that fits"
        );
    }

    #[test]
    fn a_table_of_one_row_or_one_column_still_has_its_grid() {
        // The table itself (8 0 R) selected: no cell is.
        let one_row = table_inspector(1, 3, false, 8);
        let one_column = table_inspector(3, 1, false, 8);

        assert_eq!(
            [grid_cells(&one_row), grid_cells(&one_column)],
            [
                expected_cells(1..=1, 1..=3, (0, 0)),
                expected_cells(1..=3, 1..=1, (0, 0))
            ]
        );
        // Smoke: a table with no row has no grid.
        assert_eq!(grid_cells(&table_inspector(0, 0, false, 8)), Vec::new());
    }

    #[test]
    fn rows_without_cells_keep_no_room_for_a_grid() {
        // Two rows and no cell: 2 rows × 0 columns.
        let harness = table_inspector(2, 0, false, 8);
        let rules = harness
            .get_by_role_and_label(Role::ListItem, "Rules: PDF 1.7 rules")
            .rect();
        let next = harness
            .get_by_role_and_label(Role::Button, super::super::structure::ACCESSIBILITY_SECTION)
            .rect();

        assert_eq!((grid_cells(&harness), next.min.y - rules.max.y), (vec![], 35.0));
        // Smoke: a row of cells takes its 24 points between them.
        let one_row = table_inspector(1, 3, false, 8);
        let rules = one_row
            .get_by_role_and_label(Role::ListItem, "Rules: PDF 1.7 rules")
            .rect();
        let next = one_row
            .get_by_role_and_label(Role::Button, super::super::structure::ACCESSIBILITY_SECTION)
            .rect();
        assert_eq!(next.min.y - rules.max.y, 59.0);
    }

    #[test]
    fn a_header_cell_without_headers_says_so_plainly() {
        // 2 × 2 with a header row: the first TH heads, nothing heads it.
        let harness = table_inspector(2, 2, true, cell_obj(2, 2, 0, 0));

        assert_eq!(colour_of(&harness, "none: a header cell"), tokens::TEXT);
        // Smoke: a data cell of a table with no header cell found none, as a warning.
        let headless = table_inspector(2, 2, false, cell_obj(2, 2, 0, 0));
        assert_eq!(colour_of(&headless, "none found"), tokens::WARN);
    }

    #[test]
    fn a_scope_conflict_card_follows_the_rows_above_it_with_no_extra_margin() {
        // table-scope-conflict: "South" says Column but sits where a row header does.
        let doc = crate::test_support::fixture("table-scope-conflict");
        let table = doc.table(&NodeId::StructElem(ObjRef::new(8, 0))).unwrap();
        let south = table
            .cells
            .iter()
            .find(|cell| {
                cell.header_scope
                    .as_ref()
                    .is_some_and(|scope| scope.source == ScopeSource::Conflict)
            })
            .unwrap()
            .node
            .clone();
        let harness = inspector(fixture_state("table-scope-conflict", RailItem::Tags, south));
        let governs = harness
            .get_by_role_and_label(Role::ListItem, "Governs: 0 cells")
            .rect();
        // The card's code line: the first one under the Governs row (the diagnostics further
        // down name the code too).
        let code = harness
            .query_all_by_label(SCOPE_CONFLICT_CODE)
            .map(|node| node.rect().min.y)
            .filter(|top| *top > governs.max.y)
            .fold(f32::INFINITY, f32::min);

        // 6 points of space, then the card's stroke and its 10-point inner margin; no margin of
        // its own above.
        assert_eq!(code - governs.max.y, 18.0);
        // Smoke: the Scope row that conflicts is a warning.
        assert_eq!(
            colour_of(&harness, "Column · declared, conflicts with position"),
            tokens::WARN
        );
    }

    #[test]
    fn a_window_without_a_selection_starts_at_the_first_row() {
        // One fits: with nothing selected it is the first, else the selected one.
        assert_eq!([window(40, 1, None), window(40, 1, Some(5))], [0, 5]);
        // Smoke: the grid's own ten rows start at the first one too.
        assert_eq!(window(40, MAX_ROWS, None), 0);
    }

    #[test]
    fn a_big_table_shows_the_part_around_the_selection() {
        assert_eq!(window(4, 10, Some(2)), 0);
        assert_eq!(window(40, 10, None), 0);
        assert_eq!(window(40, 10, Some(20)), 15);
        // Near the end the window stops at the last row.
        assert_eq!(window(40, 10, Some(39)), 30);
        assert_eq!(window(40, 10, Some(2)), 0);
    }

    #[test]
    fn sizes_and_spans_read_in_words() {
        assert_eq!(size_text(1, 1), "1 row × 1 column");
        assert_eq!(size_text(4, 3), "4 rows × 3 columns");
    }
}
