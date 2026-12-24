//! A quiet confirmation after a copy: "✓ Copied MCID 9 · Do /Im1 · page 1", in the popover
//! style at the foot of the panel the copy came from, for [`TOAST_FOR`] seconds. Assistive tech
//! announces it: it is a polite live region.
//!
//! [`copied`] asks for one; [`show`] draws it, once per frame after the panels.

use egui::accesskit::Live;
use egui::{Align2, Area, Context, Id, Order, Rect, RichText, Role, Sense, Ui, WidgetInfo, vec2};

use super::Icon;
use crate::theme::{effects, fonts, tokens};

/// How long a toast stays, in seconds.
pub const TOAST_FOR: f64 = 1.6;
/// Longest piece of the copied text a toast repeats; the rest ends in an ellipsis.
const MAX_CHARS: usize = 48;
/// Space between the toast and the corner of the panel it sits in.
const INSET: f32 = 12.0;

#[derive(Debug, Clone)]
struct Toast {
    /// What was copied, as the toast shows it.
    what: String,
    /// When it goes, in the input's time.
    until: f64,
    /// The panel it sits at the foot of.
    around: Rect,
}

fn slot() -> Id {
    Id::unique("pdfxray-toast")
}

/// The id of the toast's node, the live region assistive tech announces.
fn node_id() -> Id {
    slot().with("node")
}

/// What the toast shows for `copied`: one line, cut after [`MAX_CHARS`] characters.
fn shown_text(copied: &str) -> String {
    let line = copied.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MAX_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(MAX_CHARS).collect();
    cut.push('…');
    cut
}

/// Asks for the toast "Copied `copied`" at the foot of `around` for [`TOAST_FOR`] seconds.
pub fn copied(ctx: &Context, copied: &str, around: Rect) {
    let now = ctx.input(|i| i.time);
    let toast = Toast {
        what: shown_text(copied),
        until: now + TOAST_FOR,
        around,
    };
    ctx.data_mut(|d| d.insert_temp(slot(), toast));
    ctx.request_repaint();
}

/// Draws the toast while it lasts; call it once per frame, after the panels.
pub fn show(ctx: &Context) {
    let now = ctx.input(|i| i.time);
    let Some(toast) = ctx.data(|d| d.get_temp::<Toast>(slot())) else {
        return;
    };
    if now >= toast.until {
        ctx.data_mut(|d| d.remove::<Toast>(slot()));
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(toast.until - now));
    Area::new(slot().with("area"))
        .order(Order::Tooltip)
        .interactable(false)
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(toast.around.left_bottom() + vec2(INSET, -INSET))
        .show(ctx, |ui| {
            effects::frosted_panel()
                .inner_margin(egui::Margin::symmetric(10, 6))
                .corner_radius(tokens::RADIUS_MD)
                .show(ui, |ui| body(ui, &toast));
        });
}

fn body(ui: &mut Ui, toast: &Toast) {
    let inner = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        Icon::Check.show(ui, 13.0, tokens::OK);
        ui.label(
            RichText::new("Copied")
                .font(fonts::ui(tokens::text::BODY))
                .color(tokens::TEXT),
        );
        ui.label(
            RichText::new(&toast.what)
                .font(fonts::mono(tokens::mono::BODY))
                .color(tokens::TEXT_2),
        );
    });
    // One node for the whole line, announced politely when it appears.
    let name = format!("Copied {}", toast.what);
    let node = ui.interact(inner.response.rect, node_id(), Sense::hover());
    node.widget_info(|| WidgetInfo::labeled(Role::Status, true, name.clone()));
    ui.ctx().accesskit_node_builder(node.id, |builder| {
        builder.set_live(Live::Polite);
    });
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_toast_repeats_a_short_value_whole_and_cuts_a_long_one() {
        assert_eq!(
            shown_text("MCID 9 · Do /Im1 · page 1"),
            "MCID 9 · Do /Im1 · page 1"
        );
        let long = format!("[{}]", vec!["278"; 40].join(" "));
        let cut = shown_text(&long);
        assert_eq!(cut.chars().count(), MAX_CHARS + 1);
        assert!(cut.starts_with("[278 278") && cut.ends_with('…'), "{cut}");
        // Smoke: line breaks become spaces, so the toast stays one line.
        assert_eq!(shown_text("a\nb"), "a b");
    }

    #[test]
    fn a_value_of_exactly_48_characters_is_repeated_whole() {
        let exact = "7".repeat(MAX_CHARS);

        assert_eq!(shown_text(&exact), exact);
        // Smoke: one more character and it is cut.
        assert_eq!(shown_text(&"7".repeat(MAX_CHARS + 1)), format!("{exact}…"));
    }

    /// When the test copies, in the input's time.
    const COPY_AT: f64 = 10.0;

    /// A panel that copies `3 0 R` on the frame its state asks for it, and shows the toast.
    fn harness() -> Harness<'static, bool> {
        let mut harness = Harness::builder()
            .with_size(vec2(300.0, 200.0))
            .with_context_setup(crate::theme::install)
            .build_ui_state(
                |ui, copy: &mut bool| {
                    ui.label("panel");
                    if std::mem::take(copy) {
                        copied(ui.ctx(), "3 0 R", ui.max_rect());
                    }
                    show(ui.ctx());
                },
                false,
            );
        harness.run();
        harness
    }

    /// Runs one frame at `time`.
    fn frame_at(harness: &mut Harness<'_, bool>, time: f64) {
        harness.input_mut().time = Some(time);
        harness.step();
    }

    /// Copies at [`COPY_AT`] and lets the toast lay itself out.
    fn copy(harness: &mut Harness<'_, bool>) {
        *harness.state_mut() = true;
        frame_at(harness, COPY_AT);
        frame_at(harness, COPY_AT + 0.25);
    }

    #[test]
    fn a_toast_is_an_enabled_status_that_takes_no_pointer() {
        let mut harness = harness();
        // The toast sits 12 points in from the bottom-left corner of the panel.
        let at = harness.ctx.content_rect().left_bottom() + vec2(60.0, -25.0);
        let under = harness.ctx.layer_id_at(at);
        copy(&mut harness);

        let toast = harness.get_by_role(Role::Status);
        assert!(toast.rect().contains(at), "{:?}", toast.rect());
        assert_eq!(
            (
                toast.accesskit_node().label(),
                toast.accesskit_node().is_disabled()
            ),
            (Some("Copied 3 0 R".to_owned()), false)
        );
        // What is under the pointer there is still what was there before the toast.
        assert_eq!(harness.ctx.layer_id_at(at), under);
        // Smoke: the toast is drawn there, on the tooltip layer.
        assert!(harness.ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .iter()
                .any(|layer| layer.order == Order::Tooltip)
        }));
    }

    #[test]
    fn a_toast_asks_for_a_frame_when_it_ends_and_is_gone_at_that_moment() {
        let mut harness = harness();
        copy(&mut harness);

        frame_at(&mut harness, COPY_AT + 1.0);
        let wait = harness.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(
            (wait.as_secs_f64() - 0.6).abs() < 1e-3,
            "{wait:?} until the toast ends"
        );
        assert!(harness.query_by_role(Role::Status).is_some());

        frame_at(&mut harness, COPY_AT + TOAST_FOR);
        assert!(harness.query_by_role(Role::Status).is_none(), "gone at 1.6 s");
        // Smoke: the panel is still there.
        assert!(harness.query_by_label("panel").is_some());
    }
}
