//! Badges.

use super::*;

#[test]
fn a_badge_shows_its_count() {
    let harness = builder(vec2(200.0, 50.0)).build_ui(|ui| {
        on_surface(ui, |ui| {
            ui.horizontal(|ui| {
                Badge::new(5).show(ui);
                Badge::new(377).tone(Tone::Warn).show(ui);
            });
        });
    });

    let _five = harness.get_by_role_and_label(Role::Label, "5");
    let _many = harness.get_by_role_and_label(Role::Label, "377");
}

#[test]
fn a_badge_is_a_pill_with_half_round_ends_and_its_digits_are_not_text_to_select() {
    let mut harness = builder(vec2(200.0, 50.0)).build_ui(|ui| {
        on_surface(ui, |ui| {
            ui.horizontal(|ui| {
                Badge::new(5).show(ui);
                ui.add(egui::Label::new("Name").selectable(true));
            });
        });
    });
    harness.run();
    let digit = harness.get_by_role_and_label(Role::Label, "5").rect();
    // The cursor while the pointer rests on the node `name`.
    let cursor_on = |harness: &mut Harness<'_>, name: &str| {
        let at = harness.get_by_role_and_label(Role::Label, name).rect().center();
        harness.hover_at(at);
        harness.run();
        harness.output().platform_output.cursor_icon
    };

    // The pill under the digit: 16 points tall, its corners half of that.
    let pill = shapes_of(&harness)
        .into_iter()
        .find_map(|shape| match shape {
            egui::Shape::Rect(r) if r.fill == tokens::SURFACE_3 && r.rect.contains_rect(digit) => Some(r),
            _ => None,
        })
        .expect("the pill");
    assert_eq!(
        (pill.rect.height(), pill.corner_radius),
        (16.0, egui::CornerRadius::same(8))
    );
    // Resting on the digit keeps the arrow: it is a count, not text to select.
    assert_eq!(cursor_on(&mut harness, "5"), egui::CursorIcon::Default);
    // Smoke: on text that can be selected, the cursor is the text cursor.
    assert_eq!(cursor_on(&mut harness, "Name"), egui::CursorIcon::Text);
}
