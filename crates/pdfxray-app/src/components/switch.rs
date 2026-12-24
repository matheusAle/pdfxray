//! A small on/off switch with its label to the right.

use egui::{Rect, Response, Role, Sense, Ui, WidgetInfo, vec2};

use super::focus;
use crate::theme::{fonts, tokens};

/// Height of the area that takes the click.
const HIT_H: f32 = tokens::CONTROL_H - 6.0;

/// Size of the track the knob slides in.
const TRACK: egui::Vec2 = vec2(26.0, 14.0);

/// Space between the track and the label.
const LABEL_GAP: f32 = 6.0;

/// The width [`switch`] takes with `label`, to lay out a row before drawing it.
pub fn switch_width(ui: &Ui, label: &str) -> f32 {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), fonts::ui(tokens::text::BODY), tokens::TEXT_2);
    TRACK.x + LABEL_GAP + galley.size().x
}

/// Draws a switch that flips `on` when clicked. The response of the whole control is
/// [`Response::changed`] after a flip; its accessible name is `label`.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    switch_named(ui, on, label, label)
}

/// A [`switch`] that shows `label`, a shortened one, and is named `name` for assistive tech.
pub fn switch_named(ui: &mut Ui, on: &mut bool, label: &str, name: &str) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), fonts::ui(tokens::text::BODY), tokens::TEXT_2);
    let track = TRACK;
    // Taller than the track, so the pointer does not have to find 14 points.
    let size = vec2(track.x + LABEL_GAP + galley.size().x, HIT_H.max(galley.size().y));
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Switch, true, *on, name));
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let track_rect = Rect::from_min_size(egui::pos2(rect.min.x, rect.center().y - track.y / 2.0), track);
    let hovered = response.hovered();
    let (fill, knob_x) = if *on {
        let accent = if hovered {
            tokens::ACCENT
        } else {
            tokens::ACCENT.gamma_multiply(0.85)
        };
        (accent, track_rect.max.x - 7.0)
    } else {
        let off = if hovered {
            tokens::BORDER_STRONG
        } else {
            tokens::SURFACE_3
        };
        (off, track_rect.min.x + 7.0)
    };
    let ink = if hovered { tokens::TEXT } else { tokens::TEXT_2 };
    ui.painter().rect_filled(track_rect, track.y / 2.0, fill);
    focus::ring(ui, &response, track_rect, track.y / 2.0);
    ui.painter()
        .circle_filled(egui::pos2(knob_x, track_rect.center().y), 5.0, tokens::BG);
    ui.painter().galley_with_override_text_color(
        egui::pos2(
            track_rect.max.x + LABEL_GAP,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        ink,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use egui::epaint::{CornerRadius, RectShape};
    use egui::{Shape, StrokeKind, pos2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use pretty_assertions::assert_eq;

    use super::*;

    const LABEL: &str = "Show hidden";

    /// A switch that is off, and the width [`switch_width`] reserved for it.
    struct Shown {
        on: bool,
        reserved: f32,
        drawn: Rect,
    }

    fn harness() -> Harness<'static, Shown> {
        let mut harness = Harness::builder()
            .with_size(vec2(300.0, 60.0))
            .with_context_setup(crate::theme::install)
            .build_ui_state(
                |ui, state: &mut Shown| {
                    state.reserved = switch_width(ui, LABEL);
                    state.drawn = switch(ui, &mut state.on, LABEL).rect;
                },
                Shown {
                    on: false,
                    reserved: 0.0,
                    drawn: Rect::NOTHING,
                },
            );
        harness.run();
        harness
    }

    /// Every rectangle of the last frame.
    fn rects<S>(harness: &Harness<'_, S>) -> Vec<RectShape> {
        fn flatten(shape: &Shape, out: &mut Vec<RectShape>) {
            match shape {
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| flatten(shape, out)),
                Shape::Rect(r) => out.push(r.clone()),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            flatten(&clipped.shape, &mut out);
        }
        out
    }

    /// The track of the drawn switch: 26 × 14 at its left end, centred.
    fn track(drawn: Rect) -> Rect {
        Rect::from_min_size(pos2(drawn.min.x, drawn.center().y - 7.0), TRACK)
    }

    #[test]
    fn a_switch_takes_the_width_it_reserves() {
        let harness = harness();

        let state = harness.state();
        assert!(
            (state.drawn.width() - state.reserved).abs() < 0.01,
            "drawn {:?}, reserved {}",
            state.drawn,
            state.reserved
        );
        // Smoke: the track, the gap and the label make it wider than the track alone.
        assert!(state.reserved > TRACK.x + LABEL_GAP, "{}", state.reserved);
    }

    #[test]
    fn a_switch_is_an_enabled_switch_for_assistive_tech() {
        let mut harness = harness();

        let node = harness.get_by_role_and_label(Role::Switch, LABEL);
        assert_eq!(
            (
                node.accesskit_node().is_disabled(),
                node.accesskit_node().toggled()
            ),
            (false, Some(egui::accesskit::Toggled::False))
        );
        // Smoke: a click turns it on.
        node.click();
        harness.run();
        assert!(harness.state().on);
    }

    #[test]
    fn the_track_and_its_focus_ring_are_round_at_the_ends() {
        let mut harness = harness();
        let track = track(harness.state().drawn);
        let round = |harness: &Harness<'_, Shown>, at: Rect| -> Vec<(CornerRadius, Option<StrokeKind>)> {
            rects(harness)
                .into_iter()
                .filter(|r| (r.rect.min - at.min).length() < 0.01 && (r.rect.max - at.max).length() < 0.01)
                .map(|r| {
                    let ring = (r.stroke.width > 0.0).then_some(r.stroke_kind);
                    (r.corner_radius, ring)
                })
                .collect()
        };
        // The off track: a pill, its radius half its 14-point height.
        assert_eq!(round(&harness, track), [(CornerRadius::same(7), None)]);

        harness.get_by_role_and_label(Role::Switch, LABEL).focus();
        harness.run();

        // The ring stands 2 points off the track, its corners 2 points rounder.
        assert_eq!(
            round(&harness, track.expand(2.0)),
            [(CornerRadius::same(9), Some(StrokeKind::Outside))]
        );
        // Smoke: the focus does not turn it on.
        assert!(!harness.state().on);
    }
}
