//! Tool buttons.

use pretty_assertions::assert_eq;

use super::*;

#[test]
fn a_tool_button_toggles_shows_it_and_keeps_its_name_when_only_the_icon_is_drawn() {
    struct Tools {
        xray: bool,
        disabled_clicks: u32,
    }
    let mut harness = builder(vec2(360.0, 60.0)).build_ui_state(
        |ui, state: &mut Tools| {
            on_surface(ui, |ui| {
                ui.horizontal(|ui| {
                    if ToolButton::new("X-ray")
                        .icon(Icon::Xray)
                        .active(state.xray)
                        .show(ui)
                        .clicked()
                    {
                        state.xray = !state.xray;
                    }
                    ToolButton::new("Measure")
                        .icon(Icon::Measure)
                        .icon_only(true)
                        .show(ui);
                    ui.add_enabled_ui(false, |ui| {
                        if ToolButton::new("Isolate").icon(Icon::Isolate).show(ui).clicked() {
                            state.disabled_clicks += 1;
                        }
                    });
                });
            });
        },
        Tools {
            xray: false,
            disabled_clicks: 0,
        },
    );
    harness.run();

    assert!(!is_on(&harness.get_by_role_and_label(Role::Button, "X-ray")));
    harness.get_by_role_and_label(Role::Button, "X-ray").click();
    harness.run();
    assert!(harness.state().xray);
    assert!(is_on(&harness.get_by_role_and_label(Role::Button, "X-ray")));
    // Icon only: no text is drawn but the name is there, and the button is square.
    let measure = harness.get_by_role_and_label(Role::Button, "Measure").rect();
    assert_eq!(measure.width(), tokens::CONTROL_H);
    assert!(harness.query_by_role_and_label(Role::Label, "Measure").is_none());
    // A disabled button is disabled and does nothing.
    let isolate = harness.get_by_role_and_label(Role::Button, "Isolate");
    assert!(isolate.accesskit_node().is_disabled());
    isolate.click();
    harness.run();
    assert_eq!(harness.state().disabled_clicks, 0);
}

#[test]
fn only_a_button_marked_as_opening_a_popup_looks_pressed_while_it_is_open() {
    // Two ghost buttons that each toggle a popover: "View" is marked as opening it, "Help" is not.
    let mut harness = builder(vec2(420.0, 260.0)).build_ui(|ui| {
        on_surface(ui, |ui| {
            ui.horizontal(|ui| {
                let view = ToolButton::new("View").opens_popup().show(ui);
                popover::show(&view, egui::RectAlign::BOTTOM_START, 120.0, |ui| {
                    ui.label("view menu");
                });
                let help = ToolButton::new("Help").show(ui);
                popover::show(&help, egui::RectAlign::BOTTOM_START, 120.0, |ui| {
                    ui.label("help text");
                });
            });
        });
    });
    harness.run();
    // The fills drawn on the button `name`, the pointer elsewhere.
    let fills = |harness: &mut Harness<'_, ()>, name: &str| -> Vec<egui::Color32> {
        harness.remove_cursor();
        harness.run();
        let button = harness.get_by_role_and_label(Role::Button, name).rect();
        rect_shapes_at(&shapes_of(harness), button)
            .into_iter()
            .map(|r| r.fill)
            .filter(|fill| *fill != egui::Color32::TRANSPARENT)
            .collect()
    };

    harness.get_by_role_and_label(Role::Button, "Help").click();
    harness.run();
    let help_open = fills(&mut harness, "Help");
    assert!(harness.query_by_label("help text").is_some());
    harness.key_press(Key::Escape);
    harness.run();
    harness.get_by_role_and_label(Role::Button, "View").click();
    harness.run();
    let view_open = fills(&mut harness, "View");
    assert!(harness.query_by_label("view menu").is_some());

    assert_eq!([help_open, view_open], [Vec::new(), vec![tokens::NEUTRAL_ACTIVE]]);
    // Smoke: closed, the marked one is at rest too.
    harness.key_press(Key::Escape);
    harness.run();
    assert_eq!(fills(&mut harness, "View"), []);
}
