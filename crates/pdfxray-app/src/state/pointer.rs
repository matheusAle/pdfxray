//! What the pointer does on the canvas and what a node means there: hovering, cycling down the
//! hit stack, zooming to a node and the label shown above the selection.

use pdfxray_core::capture::PaintKind;
use pdfxray_core::numeric::{f32_from_f64, usize_from_u32};
use pdfxray_core::{LayerMode, NodeId, PageIx, Point, num};

use super::AppState;
use super::canvas::Reveal;
use super::drawer::HitStack;
use super::path::crumb_label;

/// Padding around a node when the canvas zooms to it: the node fills this fraction of the view.
const ZOOM_FILL: f64 = 1.0 / 1.4;

/// The text on the tag above the selected node's box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionLabel {
    /// The text, e.g. `Figure · MCID 9 · Do /Im1`.
    pub text: String,
    /// The node is a problem (untagged content): the tag is drawn in red.
    pub warn: bool,
}

impl AppState {
    /// Records the node under the pointer, a point on a page. `None` when the pointer is off
    /// every page.
    pub fn update_hover(&mut self, at: Option<(PageIx, Point)>) {
        let Some((page, point)) = at else {
            self.canvas.hover = None;
            return;
        };
        self.canvas.hover = if self.canvas.marquee.is_some() {
            // The marquee outlines what it catches; one more outline would only blur it.
            None
        } else {
            self.pick_at(page, point)
        };
    }

    /// The topmost node of the Pick target at `point` of `page`: what the pointer hovers and a
    /// click there selects. The page itself does not count, nor do its boxes outside the Boxes
    /// target.
    pub fn pick_at(&self, page: PageIx, point: Point) -> Option<NodeId> {
        let layer = self.canvas.layer_mode;
        self.document.as_ref().and_then(|loaded| {
            loaded
                .doc
                .hit(page, point, layer)
                .into_iter()
                .find(|id| match id {
                    NodeId::Page(_) => false,
                    NodeId::PageBox { .. } => layer == LayerMode::Boxes,
                    _ => true,
                })
        })
    }

    /// True when a drag that starts at `point` of `page` draws a marquee: from empty space, where
    /// nothing of the Pick target is. Page boxes are outlines, so with the Boxes target the whole
    /// page counts as empty space. ⌘ starts one anywhere (the canvas checks that).
    pub fn marquee_starts_at(&self, page: PageIx, point: Point) -> bool {
        self.canvas.layer_mode == LayerMode::Boxes || self.pick_at(page, point).is_none()
    }

    /// Shift-click: adds the node under `point` to the selection, or takes it out when it is
    /// already in ([`Self::select_additional`]). That is the topmost node under the point, unless
    /// one further down the hit stack is selected (an element a marquee caught, say): then it is
    /// that one. The hit stack lists what is under the point as for a plain click.
    pub fn shift_click_page_point(&mut self, point: Point) {
        let Some(stack) = self.collect_hit_stack(point) else {
            return;
        };
        let id = self
            .selected_in(&stack)
            .or_else(|| stack.entries.first().map(|entry| entry.id.clone()));
        self.drawer.show_hits(stack);
        if let Some(id) = id {
            self.select_additional(id);
        }
    }

    /// Option/Alt-click: on a multi-selection, takes the selected node under `point` out of it;
    /// otherwise goes down the hit stack ([`Self::cycle_page_point`]).
    pub fn alt_click_page_point(&mut self, point: Point) {
        if self.selection.len() < 2 {
            self.cycle_page_point(point);
            return;
        }
        let Some(stack) = self.collect_hit_stack(point) else {
            return;
        };
        let selected = self.selected_in(&stack);
        self.drawer.show_hits(stack);
        if let Some(id) = selected {
            self.deselect(&id);
        }
    }

    /// The first node of `stack` that is selected; the page does not count, it holds everything.
    fn selected_in(&self, stack: &HitStack) -> Option<NodeId> {
        stack
            .entries
            .iter()
            .find(|entry| !matches!(entry.id, NodeId::Page(_)) && self.selection.contains(&entry.id))
            .map(|entry| entry.id.clone())
    }

    /// Option/Alt-click: goes down the hit stack under `point`, selecting the next node below
    /// the selected one and wrapping to the top after the last. A click somewhere else starts a
    /// new stack at its top.
    pub fn cycle_page_point(&mut self, point: Point) {
        let zoom = f64::from(self.canvas.zoom).max(f64::EPSILON);
        let tolerance = 2.0 / zoom;
        let same_spot = self.drawer.hit_stack.as_ref().is_some_and(|stack| {
            stack.page == self.canvas.page
                && (stack.point.x - point.x).abs() <= tolerance
                && (stack.point.y - point.y).abs() <= tolerance
        });
        if !same_spot {
            self.click_page_point(point);
            return;
        }
        let Some(stack) = &self.drawer.hit_stack else {
            return;
        };
        let at = self
            .selection
            .primary()
            .and_then(|selected| stack.entries.iter().position(|e| &e.id == selected));
        let next = match at {
            Some(at) => (at + 1) % stack.entries.len(),
            None => 0,
        };
        if let Some(entry) = stack.entries.get(next) {
            self.select_on_canvas(entry.id.clone());
            self.canvas.reveal = Some(Reveal::Centre);
        }
    }

    /// Selects `id` and zooms the canvas so its box fills the view (the page itself fits).
    pub fn zoom_to_node(&mut self, id: NodeId) {
        let target = self
            .document
            .as_ref()
            .and_then(|loaded| {
                let (page, rect) = loaded.doc.bbox(&id)?;
                let rotate = loaded.doc.page(page).map_or(0, |info| info.rotate);
                Some((rect, rotate))
            })
            .filter(|_| !matches!(id, NodeId::Page(_)));
        let is_page = matches!(id, NodeId::Page(_));
        self.select(id);
        if is_page {
            self.fit_page();
            return;
        }
        let Some((rect, rotate)) = target else {
            return;
        };
        let (width, height) = if rotate % 180 == 90 {
            (rect.height(), rect.width())
        } else {
            (rect.width(), rect.height())
        };
        let view = self.canvas.viewport;
        if width <= 0.0 || height <= 0.0 || view.x <= 0.0 || view.y <= 0.0 {
            return;
        }
        let zoom = (f64::from(view.x) * ZOOM_FILL / width).min(f64::from(view.y) * ZOOM_FILL / height);
        // Zoom is clamped to 0.1..=8 right away.
        self.set_zoom(f32_from_f64(zoom));
    }

    /// True when `op` of the page on the canvas paints something outside every marked-content
    /// sequence.
    pub fn is_untagged_op(&mut self, op: u32) -> bool {
        let page = self.canvas.page;
        let paints = self
            .document
            .as_ref()
            .and_then(|loaded| loaded.doc.captured(page))
            .and_then(|captured| captured.ops.get(usize_from_u32(op)))
            .is_some_and(|record| record.ix == op && record.item_count > 0);
        paints
            && self
                .page_stats(page)
                .is_some_and(|stats| stats.coverage.untagged_ops.binary_search(&op).is_ok())
    }

    /// The tag over the selected node's box, `None` when the node has no box or no label.
    pub fn selection_label(&mut self) -> Option<SelectionLabel> {
        let selected = self.selection.primary().cloned()?;
        let label = |text: String, warn: bool| Some(SelectionLabel { text, warn });
        match &selected {
            NodeId::Glyph { page, op, glyph } => {
                let info = self.document.as_ref()?.doc.glyph_info(&NodeId::Glyph {
                    page: *page,
                    op: *op,
                    glyph: *glyph,
                })?;
                let shown = info.unicode.as_deref().filter(|u| !u.is_empty()).unwrap_or("?");
                let points: Vec<String> = info.code_points.iter().map(|c| format!("U+{c:04X}")).collect();
                let mut parts = vec![format!("'{shown}' {}", points.join(" ")).trim_end().to_owned()];
                if let Some(font) = &info.font
                    && let Some(resource) = &font.resource
                {
                    parts.push(format!("/{resource} {} pt", num(info.font_size)));
                }
                parts.push(format!("w {}", num(info.width_units)));
                label(parts.join(" · "), false)
            }
            NodeId::Op { page, ix } if *page == self.canvas.page && self.is_untagged_op(*ix) => {
                label(format!("⚠ untagged · op #{ix} · not in an artifact"), true)
            }
            NodeId::Op { .. } | NodeId::MarkedContent { .. } | NodeId::Artifact { .. } => {
                let path = self.path_to(&selected);
                let doc = &self.document.as_ref()?.doc;
                let parts: Vec<String> = path
                    .iter()
                    .filter(|id| !matches!(id, NodeId::Page(_)))
                    .map(|id| match id {
                        NodeId::StructElem(_) => doc.node(id).map_or_else(|| id.to_string(), |p| p.title),
                        other => crumb_label(doc, other),
                    })
                    .collect();
                (!parts.is_empty()).then(|| SelectionLabel {
                    text: parts.join(" · "),
                    warn: false,
                })
            }
            NodeId::StructElem(object) => {
                let title = self.document.as_ref()?.doc.node(&selected)?.title;
                label(format!("{title} · {object}"), false)
            }
            NodeId::PageBox { .. } | NodeId::Validation(_) => {
                let title = self.document.as_ref()?.doc.node(&selected)?.title;
                label(title, false)
            }
            _ => None,
        }
    }

    /// The boxes of the glyphs of the text operator behind the selection (a glyph or the
    /// operator itself), with the index of the selected glyph. Empty for other nodes.
    pub fn selected_glyph_boxes(&self) -> (Vec<pdfxray_core::Rect>, Option<usize>) {
        let (page, op, selected) = match self.selection.primary() {
            Some(NodeId::Glyph { page, op, glyph }) => (*page, *op, Some(*glyph)),
            Some(NodeId::Op { page, ix }) => (*page, *ix, None),
            _ => return (Vec::new(), None),
        };
        let Some(captured) = self.document.as_ref().and_then(|l| l.doc.captured(page)) else {
            return (Vec::new(), None);
        };
        let Some(record) = captured.ops.get(usize_from_u32(op)).filter(|r| r.ix == op) else {
            return (Vec::new(), None);
        };
        let Some(first) = record.first_item.and_then(|f| usize::try_from(f).ok()) else {
            return (Vec::new(), None);
        };
        let mut boxes = Vec::new();
        let mut chosen = None;
        for item in captured
            .items
            .iter()
            .skip(first)
            .take(usize_from_u32(record.item_count))
        {
            if let PaintKind::Glyph { glyph_index, .. } = item.kind {
                if Some(glyph_index) == selected {
                    chosen = Some(boxes.len());
                }
                boxes.push(item.bbox);
            }
        }
        (boxes, chosen)
    }
}

#[cfg(test)]
mod tests {
    use egui::Vec2;
    use pdfxray_core::{BoxKind, Document, ObjRef};
    use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::test_support::install_fixture;
    use crate::view::ZoomMode;

    fn elem(n: u32) -> NodeId {
        NodeId::StructElem(ObjRef::new(n, 0))
    }

    /// Marked content 0 on page 1 of `struct-rich`: the first line.
    const FIRST_LINE: NodeId = NodeId::MarkedContent { page: 0, mcid: 0 };

    /// `struct-rich` open, clicks picking structure. Under (25, 366), on the first glyph, the
    /// hit stack is marked content 0, elements 12, 11 and 10, then the page.
    fn struct_rich() -> AppState {
        let mut state = AppState::default();
        install_fixture(&mut state, "struct-rich");
        state.canvas.layer_mode = LayerMode::Tags;
        state
    }

    fn primary(state: &AppState) -> Option<NodeId> {
        state.selection.primary().cloned()
    }

    /// Two 100 × 100 pages, the second turned a quarter (`/Rotate 90`), each with a 40 × 20
    /// fill at (10, 10), operator 1. The first page's trim box is 0 wide and 40 high, its bleed
    /// box 40 wide and 0 high.
    fn boxes() -> AppState {
        let mut w = PdfWriter::new(PdfVersion::V1_7);
        w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
        w.object(
            2,
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 100 100] >>",
        );
        w.object(
            3,
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /TrimBox [10 10 10 50] /BleedBox [10 10 50 10] >>",
        );
        w.object(4, "<< /Type /Page /Parent 2 0 R /Rotate 90 /Contents 5 0 R >>");
        w.stream(5, "", b"10 10 40 20 re f");
        w.finish_table(&Trailer::new(1)).unwrap();
        let doc = Document::from_bytes("boxes.pdf", w.into_output().unwrap().bytes).unwrap();
        let mut state = AppState::default();
        state.install(
            doc,
            std::path::Path::new("boxes.pdf"),
            std::time::Duration::ZERO,
            false,
        );
        state
    }

    /// The zoom after zooming to `node` in a canvas of `view`.
    fn zoom_to(node: NodeId, view: Vec2) -> (f32, ZoomMode) {
        let mut state = boxes();
        state.canvas.viewport = view;
        state.zoom_to_node(node);
        (state.canvas.zoom, state.canvas.zoom_mode)
    }

    /// The 40 × 20 fill of `page`.
    const fn fill(page: PageIx) -> NodeId {
        NodeId::Op { page, ix: 1 }
    }

    #[test]
    fn alt_click_within_two_points_of_the_last_click_goes_down_the_stack() {
        let mut state = struct_rich();
        state.click_page_point(Point::new(25.0, 366.0));

        state.cycle_page_point(Point::new(27.0, 366.0));
        let across = primary(&state);
        state.cycle_page_point(Point::new(25.0, 368.0));

        assert_eq!((across, primary(&state)), (Some(elem(12)), Some(elem(11))));
        // Smoke: the stack is still the one of the first click.
        assert_eq!(
            state.drawer.hit_stack.as_ref().unwrap().point,
            Point::new(25.0, 366.0)
        );
    }

    #[test]
    fn at_four_times_zoom_one_page_point_away_is_another_spot() {
        // Two screen points are half a page point at 400 %.
        let mut state = struct_rich();
        state.set_zoom(4.0);
        state.click_page_point(Point::new(25.0, 366.0));

        state.cycle_page_point(Point::new(26.0, 366.0));

        assert_eq!(primary(&state), Some(FIRST_LINE));
        assert_eq!(
            state.drawer.hit_stack.as_ref().unwrap().point,
            Point::new(26.0, 366.0)
        );
        // Smoke: half a page point away is the same spot.
        state.cycle_page_point(Point::new(26.5, 366.0));
        assert_eq!(primary(&state), Some(elem(12)));
    }

    #[test]
    fn alt_click_far_away_on_the_same_row_or_column_starts_a_new_stack() {
        let mut state = struct_rich();
        state.click_page_point(Point::new(25.0, 366.0));

        // Far to the right, on the same row: nothing but the page is there.
        state.cycle_page_point(Point::new(390.0, 366.0));
        let same_row = primary(&state);
        state.click_page_point(Point::new(25.0, 366.0));
        // Far down, in the same column.
        state.cycle_page_point(Point::new(25.0, 10.0));

        assert_eq!(same_row, Some(NodeId::Page(0)));
        assert_eq!(primary(&state), Some(NodeId::Page(0)));
        // Smoke: the hit stack is the new point's.
        assert_eq!(
            state.drawer.hit_stack.as_ref().unwrap().point,
            Point::new(25.0, 10.0)
        );
    }

    #[test]
    fn alt_click_where_the_selection_is_not_in_the_stack_starts_at_its_top() {
        let mut state = struct_rich();
        state.click_page_point(Point::new(25.0, 366.0));
        state.select_on_canvas(NodeId::Document);

        state.cycle_page_point(Point::new(25.0, 366.0));

        assert_eq!(primary(&state), Some(FIRST_LINE));
        // Smoke: the next alt-click goes one down.
        state.cycle_page_point(Point::new(25.0, 366.0));
        assert_eq!(primary(&state), Some(elem(12)));
    }

    #[test]
    fn alt_click_on_one_of_two_selected_nodes_takes_it_out() {
        let mut state = struct_rich();
        state.click_page_point(Point::new(25.0, 366.0));
        state.select_additional(elem(10));

        state.alt_click_page_point(Point::new(25.0, 366.0));

        assert_eq!(state.selection.nodes(), [elem(10)]);
        // Smoke: with one node selected, alt-click goes down the stack, from element 10 to the
        // page.
        state.alt_click_page_point(Point::new(25.0, 366.0));
        assert_eq!(state.selection.nodes(), [NodeId::Page(0)]);
    }

    #[test]
    fn zoom_to_a_node_fits_it_into_the_view_with_a_margin() {
        // The view is 140 wide: the 40 × 20 fill gets 100 of it across, 2.5×. On the turned
        // page it shows 20 wide and 40 high: a 140 square view gives it 100 down, 2.5× again.
        let unturned = zoom_to(fill(0), Vec2::new(140.0, 280.0));
        let turned = zoom_to(fill(1), Vec2::new(140.0, 140.0));

        for (zoom, mode) in [unturned, turned] {
            assert!((zoom - 2.5).abs() < 1e-5, "{zoom}");
            assert_eq!(mode, ZoomMode::Manual);
        }
        // Smoke: the page itself is fitted.
        let mut state = boxes();
        state.canvas.viewport = Vec2::new(140.0, 140.0);
        state.zoom_to_node(NodeId::Page(0));
        assert_eq!(state.canvas.zoom_mode, ZoomMode::Fit);
    }

    #[test]
    fn zoom_to_a_node_or_a_view_without_area_leaves_the_zoom_alone() {
        let view = Vec2::new(140.0, 140.0);
        let untouched = (1.0, ZoomMode::Fit);

        let trim = NodeId::PageBox {
            page: 0,
            kind: BoxKind::Trim,
        };
        let bleed = NodeId::PageBox {
            page: 0,
            kind: BoxKind::Bleed,
        };

        assert_eq!(zoom_to(trim, view), untouched, "a box 0 wide");
        assert_eq!(zoom_to(bleed, view), untouched, "a box 0 high");
        assert_eq!(
            zoom_to(fill(0), Vec2::new(0.0, 140.0)),
            untouched,
            "a view 0 wide"
        );
        assert_eq!(
            zoom_to(fill(0), Vec2::new(140.0, 0.0)),
            untouched,
            "a view 0 high"
        );
        // Smoke: the fill in a view with area zooms.
        assert_eq!(zoom_to(fill(0), view).1, ZoomMode::Manual);
    }

    #[test]
    fn the_label_of_marked_content_is_its_path_and_no_warning() {
        let mut state = struct_rich();
        state.select(FIRST_LINE);

        let label = state.selection_label();

        assert_eq!(
            label,
            Some(SelectionLabel {
                text: "H1 · MCID 0".to_owned(),
                warn: false,
            })
        );
        // Smoke: an untagged operator warns.
        let mut state = AppState::default();
        install_fixture(&mut state, "minimal-one-page");
        state.select(NodeId::Op { page: 0, ix: 3 });
        assert_eq!(state.selection_label().map(|l| l.warn), Some(true));
    }
}
