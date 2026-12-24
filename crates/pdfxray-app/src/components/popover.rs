//! Popovers anchored to the widget that opens them. Esc and a click outside close them.
//!
//! They use the frosted frame and open with a fade and a scale from 0.97 to 1 over
//! [`motion::POPOVER`] (140 ms). egui scales a layer's shapes around a point, so the scale is
//! centred on the point of the popover nearest to its anchor, which reads as growing out of it;
//! only what is drawn is scaled, hit-testing uses the final geometry.

use egui::containers::{Popup, PopupCloseBehavior};
use egui::emath::TSTransform;
use egui::{Context, Id, LayerId, Pos2, Rect, RectAlign, Response, Ui};

use crate::theme::{effects, motion};

/// The `width` to ask [`show`] for so that the popover, frame included, is `outer` wide: the
/// width of a popover is the one of its content.
pub fn inner_width(outer: f32) -> f32 {
    outer - effects::frosted_panel().total_margin().sum().x
}

/// Shows a popover next to `anchor` while it is open. A click on `anchor` toggles it. Returns
/// what `content` returns while it is open.
pub fn show<R>(
    anchor: &Response,
    align: RectAlign,
    width: f32,
    content: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    show_with_gap(anchor, align, width, None, content)
}

/// Like [`show`], with `gap` points between the anchor and the popover instead of the default,
/// e.g. to open it beside a whole panel rather than beside the one value inside it.
pub fn show_with_gap<R>(
    anchor: &Response,
    align: RectAlign,
    width: f32,
    gap: Option<f32>,
    content: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    show_beside(anchor, anchor.rect, align, width, gap, content)
}

/// Like [`show_with_gap`] for a control made of several widgets: a click on `anchor` (one of
/// them) toggles the popover, which opens beside `around`, the rectangle of the whole control.
pub fn show_beside<R>(
    anchor: &Response,
    around: Rect,
    align: RectAlign,
    width: f32,
    gap: Option<f32>,
    content: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let mut popup = Popup::from_toggle_button_response(anchor).anchor(around);
    if let Some(gap) = gap {
        popup = popup.gap(gap);
    }
    let ctx = anchor.ctx.clone();
    let id = popup.get_id();
    // The frame is chosen before the popup runs, so the opening state is the one of the frame
    // that was drawn last: the first frame of a popup is its (invisible) sizing pass anyway.
    let opening = if popup.is_open() {
        motion::appear(&ctx, id, motion::POPOVER)
    } else {
        motion::reset(&ctx, id);
        0.0
    };
    let shown = popup
        .align(align)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .width(width)
        .frame(effects::frosted_panel_at(opening))
        .show(|ui| {
            ui.multiply_opacity(opening);
            ui.set_min_width(width);
            content(ui)
        })?;
    scale_in(
        &ctx,
        shown.response.layer_id,
        shown.response.rect,
        around,
        opening,
    );
    Some(shown.inner)
}

/// Draws the layer of an overlay at the scale of its opening state `progress` (0..=1): 0.97 at
/// the start, 1 when done, centred on the point of `rect` nearest to `anchor`.
pub(super) fn scale_in(ctx: &Context, layer: LayerId, rect: Rect, anchor: Rect, progress: f32) {
    if progress >= 1.0 {
        return;
    }
    let scale = motion::POPOVER_FROM_SCALE + (1.0 - motion::POPOVER_FROM_SCALE) * progress;
    let pivot: Pos2 = rect.clamp(anchor.center());
    ctx.transform_layer_shapes_after_rounding(
        layer,
        TSTransform::new(pivot.to_vec2() * (1.0 - scale), scale),
    );
}

/// The id the opening animation of a tooltip for `widget` is kept under.
pub(super) fn tooltip_motion_id(widget: Id) -> Id {
    widget.with("pdfxray-tooltip")
}

#[cfg(test)]
mod tests {
    use egui::{Color32, Order, RawInput, Shape, pos2};
    use pretty_assertions::assert_eq;

    use super::*;

    /// The popover's rectangle in the tests: 100 points square.
    fn popover() -> Rect {
        Rect::from_min_max(pos2(100.0, 100.0), pos2(200.0, 200.0))
    }

    /// The transform the shapes of a popover layer get from [`scale_in`] at `progress`, opened
    /// from `anchor`.
    fn transform_at(anchor: Rect, progress: f32) -> TSTransform {
        let ctx = Context::default();
        let layer = LayerId::new(Order::Foreground, Id::unique("scale-in-test"));
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            ui.ctx()
                .layer_painter(layer)
                .rect_filled(popover(), 0.0, Color32::RED);
            scale_in(ui.ctx(), layer, popover(), anchor, progress);
        });
        // No renderer takes the font atlas here.
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .find(|clipped| matches!(&clipped.shape, Shape::Rect(r) if r.fill == Color32::RED))
            .expect("the popover's shape")
            .transform_after_tessellation
    }

    /// `v` in thousandths, rounded.
    fn thousandths(v: f32) -> f32 {
        (v * 1000.0).round()
    }

    /// Where `transform` puts `at`, to a thousandth of a point.
    fn moved(transform: TSTransform, at: Pos2) -> (f32, f32) {
        let to = transform * at;
        (thousandths(to.x) / 1000.0, thousandths(to.y) / 1000.0)
    }

    #[test]
    fn a_popover_grows_out_of_the_corner_nearest_its_anchor() {
        // The anchor is up and to the left of the popover: the nearest point is its top-left
        // corner, which stays put while the rest is drawn at 0.97 and then 0.985.
        let anchor = Rect::from_min_max(pos2(0.0, 80.0), pos2(40.0, 100.0));

        let start = transform_at(anchor, 0.0);
        let half = transform_at(anchor, 0.5);

        assert_eq!(
            [
                (
                    thousandths(start.scaling),
                    moved(start, pos2(100.0, 100.0)),
                    moved(start, pos2(200.0, 200.0))
                ),
                (
                    thousandths(half.scaling),
                    moved(half, pos2(100.0, 100.0)),
                    moved(half, pos2(200.0, 200.0))
                ),
            ],
            [
                (970.0, (100.0, 100.0), (197.0, 197.0)),
                (985.0, (100.0, 100.0), (198.5, 198.5)),
            ]
        );
        // Smoke: an anchor below the middle pins the middle of the bottom edge.
        let below = transform_at(Rect::from_min_max(pos2(140.0, 240.0), pos2(160.0, 260.0)), 0.0);
        assert_eq!(moved(below, pos2(150.0, 200.0)), (150.0, 200.0));
    }
}
