//! Segmented controls.

use pretty_assertions::assert_eq;

use super::*;

#[test]
fn a_segmented_control_picks_exactly_one_option() {
    let mut harness = builder(vec2(420.0, 60.0)).build_ui_state(
        |ui, state: &mut &'static str| {
            on_surface(ui, |ui| {
                let segments = [
                    Segment::new("all", "All"),
                    Segment::new("tags", "Tags").dot(tokens::KIND_TAG),
                    Segment::new("content", "Content").dot(tokens::KIND_CONTENT),
                ];
                segmented(ui, state, &segments);
            });
        },
        "all",
    );
    harness.run();
    let selected = |harness: &Harness<'_, &'static str>| {
        ["All", "Tags", "Content"]
            .into_iter()
            .filter(|name| is_on(&harness.get_by_role_and_label(Role::Button, name)))
            .collect::<Vec<_>>()
    };
    assert_eq!(selected(&harness), ["All"]);

    harness.get_by_role_and_label(Role::Button, "Content").click();
    harness.run();

    assert_eq!(*harness.state(), "content");
    assert_eq!(selected(&harness), ["Content"]);
    // Picking the selected one again changes nothing.
    harness.get_by_role_and_label(Role::Button, "Content").click();
    harness.run();
    assert_eq!(*harness.state(), "content");
}

/// A mini control of three options, the middle one with a kind dot, and what it reported.
struct Mini {
    current: u8,
    /// What `segmented_mini_width` reserves for it.
    reserved: f32,
    /// How wide it was drawn.
    drawn: f32,
    /// What each frame's call returned.
    changed: Vec<bool>,
}

fn mini(ui: &mut egui::Ui, state: &mut Mini) {
    on_surface(ui, |ui| {
        let segments = [
            Segment::new(0, "Fit"),
            Segment::new(1, "Tags").dot(tokens::KIND_TAG),
            Segment::new(2, "1:1"),
        ];
        state.reserved = pdfxray_app::components::segmented_mini_width(ui, &segments);
        let drawn =
            ui.horizontal(|ui| pdfxray_app::components::segmented_mini(ui, &mut state.current, &segments));
        state.drawn = drawn.response.rect.width();
        state.changed.push(drawn.inner);
    });
}

#[test]
fn a_mini_control_reserves_the_width_it_draws_dots_and_gaps_included() {
    // The mini variant uses one font, selected or not, so what it reserves is what it draws.
    let mut harness = builder(vec2(420.0, 60.0)).build_ui_state(
        mini,
        Mini {
            current: 0,
            reserved: 0.0,
            drawn: 0.0,
            changed: Vec::new(),
        },
    );
    harness.run();

    let state = harness.state();
    assert!(
        (state.reserved - state.drawn).abs() < 0.01,
        "reserved {} for {} drawn",
        state.reserved,
        state.drawn
    );
    // Smoke: three options with a dot are wider than the bare labels.
    assert!(state.drawn > 3.0 * 12.0 + 12.0, "{}", state.drawn);
}

#[test]
fn a_segmented_control_reports_a_change_only_on_the_frame_of_a_new_pick() {
    let mut harness = builder(vec2(420.0, 60.0)).build_ui_state(
        mini,
        Mini {
            current: 0,
            reserved: 0.0,
            drawn: 0.0,
            changed: Vec::new(),
        },
    );
    harness.run();
    assert!(
        harness.state().changed.iter().all(|changed| !changed),
        "{:?} before any click",
        harness.state().changed
    );

    harness.state_mut().changed.clear();
    harness.get_by_role_and_label(Role::Button, "1:1").click();
    harness.run();

    let changed = &harness.state().changed;
    assert_eq!(
        (harness.state().current, changed.iter().filter(|c| **c).count()),
        (2, 1),
        "{changed:?}"
    );
    // Smoke: picking the picked option again is no change.
    harness.state_mut().changed.clear();
    harness.get_by_role_and_label(Role::Button, "1:1").click();
    harness.run();
    assert!(harness.state().changed.iter().all(|changed| !changed));
}
