//! What the table overlay and the footnote connectors share: lines between two boxes that leave
//! them at their edges, three line styles, arrow heads and the small label chips that sit on a
//! line and are buttons.

use egui::{
    Color32, CursorIcon, Id, Painter, Pos2, Rect as UiRect, Role, Sense, Shape, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};

use super::tag_overlay::{px_rect, ui_rect};
use crate::components::focus;
use crate::theme::{fonts, tokens};

/// Width of a connector.
pub(super) const WIDTH: f32 = 1.5;

/// Length of an arrow head.
const ARROW: f32 = 7.0;

/// Dash and gap of a dashed connector.
const DASH: (f32, f32) = (6.0, 4.0);

/// Dot spacing of a dotted connector.
const DOT: (f32, f32) = (1.5, 4.0);

/// How a connector is drawn: what kind of tie it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LineStyle {
    /// An explicit tie.
    Solid,
    /// A tie by a rule that reaches over several cells.
    Dashed,
    /// A tie by position alone.
    Dotted,
}

/// The point where the line from the centre of `rect` towards `to` leaves `rect`. `to` inside the
/// rectangle gives its centre.
pub(super) fn edge_toward(rect: UiRect, to: Pos2) -> Pos2 {
    let centre = rect.center();
    let delta = to - centre;
    if rect.contains(to) || (delta.x == 0.0 && delta.y == 0.0) {
        return centre;
    }
    let half = rect.size() / 2.0;
    let sx = if delta.x == 0.0 {
        f32::INFINITY
    } else {
        half.x / delta.x.abs()
    };
    let sy = if delta.y == 0.0 {
        f32::INFINITY
    } else {
        half.y / delta.y.abs()
    };
    centre + delta * sx.min(sy)
}

/// Draws a line from `from` to `to`.
pub(super) fn line(painter: &Painter, from: Pos2, to: Pos2, color: Color32, style: LineStyle) {
    let stroke = Stroke::new(WIDTH, color);
    match style {
        LineStyle::Solid => {
            painter.line_segment([from, to], stroke);
        }
        LineStyle::Dashed => painter.extend(Shape::dashed_line(&[from, to], stroke, DASH.0, DASH.1)),
        LineStyle::Dotted => painter.extend(Shape::dashed_line(&[from, to], stroke, DOT.0, DOT.1)),
    }
}

/// An arrow head with its tip at `tip`, for a line that comes from `from`.
pub(super) fn arrow_head(painter: &Painter, tip: Pos2, from: Pos2, color: Color32) {
    let back = (from - tip).normalized();
    if !back.is_finite() {
        return;
    }
    let side = vec2(-back.y, back.x) * (ARROW * 0.5);
    let base = tip + back * ARROW;
    painter.add(Shape::convex_polygon(
        vec![tip, base + side, base - side],
        color,
        Stroke::NONE,
    ));
}

/// How far a label sits off the line it belongs to, so a short connector stays visible.
const BESIDE: f32 = 11.0;

/// The middle of the line from `from` to `to`, moved to one side of it.
pub(super) fn beside(from: Pos2, to: Pos2) -> Pos2 {
    let mid = from.lerp(to, 0.5);
    let along = (to - from).normalized();
    if along.is_finite() {
        mid + vec2(-along.y, along.x) * BESIDE
    } else {
        mid
    }
}

/// `rect` moved down clear of `placed` by the annotation layout's one nudging rule.
fn clear_of(placed: &[UiRect], rect: UiRect) -> UiRect {
    let placed: Vec<_> = placed.iter().copied().map(px_rect).collect();
    ui_rect(pdfxray_render::annotate::clear_of(&placed, px_rect(rect), 1.0))
}

/// What a [`label`] says and is called.
#[derive(Debug, Clone, Copy)]
pub(super) struct Label<'a> {
    /// The text on the chip.
    pub(super) text: &'a str,
    /// The colour of the text and the border.
    pub(super) ink: Color32,
    /// The widget's id.
    pub(super) id: Id,
    /// The widget's accessible name.
    pub(super) name: &'a str,
}

/// A label chip centred on `at`, clear of the chips in `placed`: mono text on a dark fill with a
/// border of the same colour, as a button.
pub(super) fn label(
    ui: &Ui,
    painter: &Painter,
    placed: &mut Vec<UiRect>,
    at: Pos2,
    label: &Label<'_>,
) -> egui::Response {
    let galley = painter.layout_no_wrap(
        label.text.to_owned(),
        fonts::mono_medium(tokens::mono::SMALL),
        label.ink,
    );
    let size = galley.size() + vec2(10.0, 5.0);
    let rect = clear_of(placed, UiRect::from_center_size(at, size));
    placed.push(rect);
    let response = ui
        .interact(rect, label.id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label.name));
    // Under the pointer the chip takes a wash of its colour and a full-strength border.
    let hovered = response.hovered();
    painter.rect_filled(rect, tokens::RADIUS_SM, tokens::BG.gamma_multiply(0.92));
    if hovered {
        painter.rect_filled(rect, tokens::RADIUS_SM, label.ink.gamma_multiply(0.18));
    }
    painter.rect_stroke(
        rect,
        tokens::RADIUS_SM,
        Stroke::new(1.0, label.ink.gamma_multiply(if hovered { 1.0 } else { 0.6 })),
        StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(5.0, 2.5), galley, label.ink);
    focus::page_ring(painter, &response, rect, tokens::RADIUS_SM);
    response
}

/// A small dot at `at`, where a connector starts.
pub(super) fn anchor(painter: &Painter, at: Pos2, color: Color32) {
    painter.circle_filled(at, 2.5, color);
}

/// The point `inset` inside the page rectangle's right edge at the height of `y`: where a
/// connector to another page leaves, and arrives.
pub(super) fn margin_point(page: UiRect, y: f32, inset: f32) -> Pos2 {
    pos2(
        page.max.x - inset,
        y.clamp(page.min.y + inset, page.max.y - inset),
    )
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_target_inside_the_box_gives_its_centre() {
        let rect = UiRect::from_min_max(pos2(0.0, 0.0), pos2(20.0, 10.0));

        assert_eq!(edge_toward(rect, pos2(15.0, 2.0)), pos2(10.0, 5.0));
        // Smoke: a target outside leaves through the edge facing it.
        assert_eq!(edge_toward(rect, pos2(30.0, 5.0)), pos2(20.0, 5.0));
    }

    #[test]
    fn a_connector_to_another_page_leaves_inset_from_the_right_edge_and_inside_the_page() {
        let page = UiRect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 200.0));

        assert_eq!(
            [-10.0, 50.0, 300.0].map(|y| margin_point(page, y, 5.0)),
            [pos2(95.0, 5.0), pos2(95.0, 50.0), pos2(95.0, 195.0)]
        );
    }

    /// The segments `style` draws from (0, 0) to (20, 0).
    fn segments(style: LineStyle) -> Vec<[Pos2; 2]> {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            line(ui.painter(), pos2(0.0, 0.0), pos2(20.0, 0.0), Color32::RED, style);
        });
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::LineSegment { points, .. } => Some(*points),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_dotted_connector_is_dots_of_1_5_points_4_points_apart() {
        let dash = |from: f32, to: f32| [pos2(from, 0.0), pos2(to, 0.0)];

        assert_eq!(
            segments(LineStyle::Dotted),
            [dash(0.0, 1.5), dash(5.5, 7.0), dash(11.0, 12.5), dash(16.5, 18.0)]
        );
        // Smoke: dashed is 6 on, 4 off; solid is one segment.
        assert_eq!(segments(LineStyle::Dashed), [dash(0.0, 6.0), dash(10.0, 16.0)]);
        assert_eq!(segments(LineStyle::Solid), [dash(0.0, 20.0)]);
    }
}
