//! The inspector: breadcrumb, title, a strip of facts, the selection's problem, then the sections
//! of the selected node.
//!
//! There is no button footer: what the old buttons did (raw object, stream bytes, copy as JSON)
//! is in the right-click menu of the title and of every value, and on the canvas action bar. The
//! Validation entry keeps its Previous, Rule docs and Next finding bar.

pub mod change;
pub mod defaults;
pub mod diagnostic_card;
pub mod font;
pub mod geometry;
pub mod glyph;
pub mod graphics;
pub mod header;
pub mod measure;
pub mod multi;
pub mod object;
pub mod paint_order;
pub mod print;
pub mod problem;
pub mod reading_order;
pub mod relevance;
pub mod structure;
pub mod summary;
pub mod table;
pub mod text_state;
pub mod validation;

use egui::{Frame, Margin, Panel, RichText, ScrollArea, Stroke, Ui};
use pdfxray_core::{NodeId, OpPosition, Props};

use crate::components::{context_menu, prop_row};
use crate::state::AppState;
use crate::theme::tokens;

/// Shown when nothing is selected.
pub const NOTHING_SELECTED: &str = "Nothing selected.";

/// Space between the left edge of the panel and its plain text (a note, an empty-state line):
/// the inset the property rows keep.
pub(super) const INSET: i8 = 8;

/// A line of plain text in the panel body, inset like the property rows around it.
pub(super) fn note(ui: &mut Ui, text: RichText) {
    Frame::new()
        .inner_margin(Margin::symmetric(INSET, 4))
        .show(ui, |ui| {
            ui.label(text);
        });
}

/// What the user asked for in the inspector this frame.
#[derive(Debug, Default)]
pub(crate) struct Action {
    /// Select this node (a crumb, a link).
    pub(crate) navigate: Option<NodeId>,
    /// Move the paint-order stepper to this operator of the page it is on (the Paint order
    /// section only shows for the operator the stepper stopped at).
    pub(crate) step_to: Option<u32>,
    /// Open this validation finding (the Details button of a problem card).
    pub(crate) details: Option<u32>,
}

/// Draws the inspector host for the current selection.
pub fn ui(ui: &mut Ui, state: &mut AppState) {
    // In a comparison, a change, a node of B or a paired element of A: the pair, both sides.
    if change::wants(state) {
        change::ui(ui, state);
        return;
    }
    // Three or more selected: their summary, unless the inspector is pinned to a node.
    let pinned = state.selection.pinned.is_some();
    if !pinned && state.selection.shows_summary() {
        multi::ui(ui, state);
        return;
    }
    let Some(selection) = state
        .selection
        .pinned
        .clone()
        .or_else(|| state.selection.primary().cloned())
    else {
        Frame::new().inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.label(RichText::new(NOTHING_SELECTED).color(tokens::TEXT_3));
        });
        return;
    };
    // The value menu of another panel is not ours.
    prop_row::take_context(ui.ctx());
    let mut action = Action::default();
    // The Validation entry shows the failed check instead of the node's properties.
    let finding = validation::finding_of(state, &selection);
    let props = state
        .document
        .as_ref()
        .and_then(|loaded| loaded.doc.node(&selection));

    if let Some(index) = finding {
        Panel::bottom("inspector_footer")
            .frame(Frame::new().inner_margin(Margin::symmetric(10, 8)))
            .show(ui, |ui| validation::footer(ui, state, index));
    }

    // One node of a multi-selection: the way back to the summary and to the other nodes.
    if !pinned && state.selection.stepped_in() {
        multi::stepped_bar(ui, state);
    }

    // The reading order of a selected page; read here so the panels below only borrow the state.
    let extras = Extras {
        order: reading_order::Data::of(state, &selection),
        table: table::Data::of(state, &selection),
    };
    // Two selected are the compare view.
    let comparing = !pinned && state.selection.other().is_some();
    if comparing {
        measure::ui(ui, state, &mut action);
    } else if let Some(index) = finding {
        validation::ui(ui, state, index, &selection, &mut action);
    } else if let Some(facts) = state
        .object_facts()
        .filter(|facts| facts.object.is_some())
        .cloned()
    {
        object::ui(ui, state, &facts, &mut action);
    } else {
        header::crumbs(ui, state, &selection, &mut action);
        let heading = extras
            .order
            .as_ref()
            .filter(|_| state.canvas.view.show.reading_order)
            .zip(match selection {
                NodeId::Page(page) => Some(page),
                _ => None,
            })
            .map(|(data, page)| reading_order::heading(page, data));
        let title = header::title(ui, state, &selection, props.as_ref(), heading);
        if title.pin_pressed {
            state.selection.pinned = state.selection.pinned.is_none().then(|| selection.clone());
        }
        context_menu::attach(&title.area, state, &selection);
        summary::show(ui, &summary::of(state, &selection, props.as_ref()));
        let problems = problem::of(state, &selection);
        body(
            ui,
            state,
            &selection,
            props.as_ref(),
            &problems,
            &extras,
            &mut action,
        );
    }
    // The menu of a value lists the copy lines, then the actions of the selection.
    if let Some(target) = prop_row::take_context(ui.ctx()) {
        context_menu::attach_value(&target, Some((state, &selection)));
    }

    if let Some(id) = action.navigate {
        state.select(id);
    }
    if let Some(ix) = action.step_to {
        state.step_to(OpPosition::new(state.canvas.view.step.page, ix));
    }
    if let Some(finding) = action.details {
        problem::open(state, finding);
    }
}

/// What the sections that read more of the document than the node itself need, read before the
/// panels are drawn so they only borrow the state.
struct Extras {
    /// The reading order of a selected page.
    order: Option<reading_order::Data>,
    /// The table that holds the selection.
    table: Option<table::Data>,
}

fn body(
    ui: &mut Ui,
    state: &AppState,
    selection: &NodeId,
    props: Option<&Props>,
    problems: &[problem::Problem],
    extras: &Extras,
    action: &mut Action,
) {
    let lengths = state.lengths();
    // A new node starts at the top, not where the last one was scrolled to.
    let last = ui.scope_id().with("inspector-last");
    let moved = ui.data_mut(|d| d.get_temp::<NodeId>(last).as_ref() != Some(selection));
    if moved {
        ui.data_mut(|d| d.insert_temp(last, selection.clone()));
    }
    let mut area = ScrollArea::vertical().id_salt("inspector").auto_shrink(false);
    if moved {
        area = area.vertical_scroll_offset(0.0);
    }
    let output = area.show(ui, |ui| {
        // Rows are told apart per node, so a value flashes when it changes under the same
        // node and not each time the selection moves.
        ui.push_id(selection, |ui| {
            action.details = problem::show(ui, problems);
            let Some(props) = props else {
                note(
                    ui,
                    RichText::new(format!("No properties are available for {selection} yet."))
                        .color(tokens::TEXT_3),
                );
                return;
            };
            if let Some(order) = &extras.order {
                reading_order::show(ui, state, order, action);
            }
            if let Some(table) = &extras.table {
                table::show(ui, table, action);
            }
            if structure::handles(selection) {
                structure::sections(ui, state, selection, props, action);
            } else {
                structure::props(ui, props, &lengths, state.nav.rail, action);
            }
            if props.groups.is_empty() && problems.is_empty() {
                note(
                    ui,
                    RichText::new("This node has no properties.").color(tokens::TEXT_3),
                );
            }
        });
    });
    // Once the body is scrolled, a hairline tells where it slides under the header stack.
    if output.state.clamped_offset().y > 0.5 {
        let top = output.inner_rect.top();
        ui.painter()
            .hline(output.inner_rect.x_range(), top, Stroke::new(1.0, tokens::BORDER));
    }
}

#[cfg(test)]
// The geometry compared is exact by design: whole points, laid out by the same f32 arithmetic.
#[allow(clippy::float_cmp)]
mod tests {
    //! Helpers the sections' own tests share: a one-off page, the inspector drawn for a state, and
    //! what a frame painted.

    use std::path::Path;
    use std::time::Duration;

    use egui::{Color32, Role, Shape, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use pdfxray_core::{Document, NodeId};
    use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};

    use crate::state::{AppState, RailItem};
    use crate::theme::tokens;

    /// A 100 × 100 page whose content is `content`, with Helvetica as `/F1`.
    pub(super) fn one_page(content: &str) -> Document {
        let mut w = PdfWriter::new(PdfVersion::V1_7);
        w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
        w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        w.object(
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        );
        w.stream(4, "", content.as_bytes());
        w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
        w.finish_table(&Trailer::new(1)).unwrap();
        Document::from_bytes("one-off.pdf", w.into_output().unwrap().bytes).unwrap()
    }

    /// `doc` open in a fresh state, on `rail`, with `node` selected.
    pub(super) fn state_with(doc: Document, rail: RailItem, node: NodeId) -> AppState {
        let mut state = AppState::default();
        state.install(doc, Path::new("one-off.pdf"), Duration::ZERO, false);
        state.set_rail(rail);
        state.select(node);
        state
    }

    /// The generated fixture `name` open in a fresh state, on `rail`, with `node` selected.
    pub(super) fn fixture_state(name: &str, rail: RailItem, node: NodeId) -> AppState {
        state_with(crate::test_support::fixture(name), rail, node)
    }

    /// The inspector of `state`, as wide as the app's and tall enough to show every section,
    /// after its first frames.
    pub(super) fn inspector(state: AppState) -> Harness<'static, AppState> {
        let mut harness = Harness::builder()
            .with_size(vec2(tokens::INSPECTOR_W, 2400.0))
            .with_context_setup(crate::theme::install)
            .build_ui_state(|ui, state: &mut AppState| super::ui(ui, state), state);
        harness.run();
        harness
    }

    /// Every text the last frame painted, with its colour, in paint order.
    pub(super) fn painted_texts<S>(harness: &Harness<'_, S>) -> Vec<(String, Color32)> {
        fn walk(shape: &Shape, out: &mut Vec<(String, Color32)>) {
            match shape {
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
                Shape::Text(text) => {
                    let colour = text.override_text_color.unwrap_or_else(|| {
                        text.galley
                            .job
                            .sections
                            .first()
                            .map_or(text.fallback_color, |section| section.format.color)
                    });
                    out.push((text.galley.text().to_owned(), colour));
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    /// The colour the last frame painted `text` in; it must be painted once.
    pub(super) fn colour_of<S>(harness: &Harness<'_, S>, text: &str) -> Color32 {
        let found: Vec<Color32> = painted_texts(harness)
            .into_iter()
            .filter(|(painted, _)| painted == text)
            .map(|(_, colour)| colour)
            .collect();
        assert_eq!(found.len(), 1, "`{text}` is painted once: {found:?}");
        found[0]
    }

    /// The role and name of every row (a property row, a link) and button the inspector shows,
    /// in order.
    pub(super) fn widgets<S>(harness: &Harness<'_, S>) -> Vec<(Role, String)> {
        harness
            .query_all_by(|node| matches!(node.role(), Role::Button | Role::Link | Role::ListItem))
            .filter_map(|node| {
                let node = node.accesskit_node();
                Some((node.role(), node.label()?))
            })
            .collect()
    }

    /// The rows and buttons between the section header `from` and the one named `to`.
    pub(super) fn section<S>(harness: &Harness<'_, S>, from: &str, to: &str) -> Vec<(Role, String)> {
        let all = widgets(harness);
        let header = |name: &str| (Role::Button, name.to_owned());
        let start = all
            .iter()
            .position(|w| *w == header(from))
            .unwrap_or_else(|| panic!("no section `{from}` in {all:?}"));
        let end = all[start..]
            .iter()
            .position(|w| *w == header(to))
            .map_or(all.len(), |at| start + at);
        all[start + 1..end].to_vec()
    }

    /// A row of a section, as [`section`] lists it.
    pub(super) fn row(role: Role, name: &str) -> (Role, String) {
        (role, name.to_owned())
    }

    /// The horizontal lines in the border colour the last frame painted.
    fn border_lines<S>(harness: &Harness<'_, S>) -> Vec<[egui::Pos2; 2]> {
        harness
            .output()
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::LineSegment { points, stroke }
                    if points[0].y == points[1].y && stroke.color == tokens::BORDER =>
                {
                    Some(*points)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_hairline_under_the_header_shows_once_the_body_is_scrolled_more_than_half_a_point() {
        // images, op 2, in a 500-point inspector: the sections run past its foot. Each wheel
        // step scrolls the body half a point.
        let state = fixture_state("images", RailItem::Content, NodeId::Op { page: 0, ix: 2 });
        let mut harness = Harness::builder()
            .with_size(vec2(tokens::INSPECTOR_W, 500.0))
            .with_context_setup(crate::theme::install)
            .build_ui_state(|ui, state: &mut AppState| super::ui(ui, state), state);
        harness.run();
        let mut seen = Vec::new();
        for _ in 0..2 {
            harness.hover_at(egui::pos2(170.0, 400.0));
            harness.input_mut().events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -0.5),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run();
            seen.push(border_lines(&harness));
        }

        // Half a point: no line yet. A point: the line across the body, at its top.
        assert_eq!(
            seen,
            [vec![], vec![[egui::pos2(8.0, 139.0), egui::pos2(332.0, 139.0)]]]
        );
        // Smoke: back at the top, the line goes.
        harness.input_mut().events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run();
        assert_eq!(border_lines(&harness), Vec::<[egui::Pos2; 2]>::new());
    }
}
