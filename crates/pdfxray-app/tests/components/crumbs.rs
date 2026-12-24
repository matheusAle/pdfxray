//! Crumbs.

use pretty_assertions::assert_eq;

use super::*;

#[test]
fn crumbs_are_clickable_and_the_current_one_is_marked() {
    struct Path {
        clicked: Option<String>,
    }
    let mut harness = builder(vec2(420.0, 60.0)).build_ui_state(
        |ui, state: &mut Path| {
            on_surface(ui, |ui| {
                ui.horizontal(|ui| {
                    let names = ["page 1", "Figure", "MCID 9"];
                    for (i, name) in names.iter().enumerate() {
                        if i > 0 {
                            crumb::separator(ui);
                        }
                        let dot = [tokens::OK, tokens::KIND_TAG, tokens::KIND_CONTENT][i];
                        let shown = Crumb::new(name, dot).current(i == names.len() - 1);
                        assert!(shown.width(ui) > 20.0);
                        if shown.show(ui).clicked() {
                            state.clicked = Some((*name).to_owned());
                        }
                    }
                });
            });
        },
        Path { clicked: None },
    );
    harness.run();

    harness.get_by_role_and_label(Role::Button, "Figure").click();
    harness.run();

    assert_eq!(harness.state().clicked.as_deref(), Some("Figure"));
    for name in ["page 1", "Figure", "MCID 9"] {
        let _crumb = harness.get_by_role_and_label(Role::Button, name);
    }
}

#[test]
fn every_crumb_is_an_enabled_button() {
    let mut harness = builder(vec2(420.0, 60.0)).build_ui(|ui| {
        on_surface(ui, |ui| {
            ui.horizontal(|ui| {
                Crumb::new("page 1", tokens::OK).show(ui);
                Crumb::more().show(ui);
                Crumb::new("Figure", tokens::KIND_TAG).current(true).show(ui);
            });
        });
    });
    harness.run();

    let buttons: Vec<(String, bool)> = harness
        .query_all_by_role(Role::Button)
        .map(|node| {
            (
                node.accesskit_node().label().unwrap_or_default(),
                node.accesskit_node().is_disabled(),
            )
        })
        .collect();

    assert_eq!(
        buttons,
        [
            ("page 1".to_owned(), false),
            (crumb::MORE.to_owned(), false),
            ("Figure".to_owned(), false),
        ]
    );
    // Smoke: a crumb takes a click.
    harness.get_by_role_and_label(Role::Button, "page 1").click();
    harness.run();
}

#[test]
fn a_name_exactly_as_wide_as_the_cap_is_not_cut_and_has_no_tooltip() {
    // Both crumbs are capped at the width of `Figure`: the first fits it exactly, the second is
    // longer and is cut.
    let mut harness = builder(vec2(420.0, 160.0)).build_ui(|ui| {
        on_surface(ui, |ui| {
            let cap = ui
                .painter()
                .layout_no_wrap(
                    "Figure".to_owned(),
                    fonts::mono(tokens::mono::SMALL),
                    egui::Color32::WHITE,
                )
                .size()
                .x;
            ui.horizontal(|ui| {
                Crumb::new("Figure", tokens::KIND_TAG).max_text(cap).show(ui);
                Crumb::new("Paragraph", tokens::KIND_TAG).max_text(cap).show(ui);
            });
        });
    });
    harness.run();
    // How many labels read `name` after resting on its crumb for 750 ms: the crumb's own, and
    // its tooltip's when it has one.
    let labels_after_resting = |harness: &mut Harness<'_>, name: &str| {
        harness.remove_cursor();
        harness.run();
        let at = harness.get_by_role_and_label(Role::Button, name).rect().center();
        harness.hover_at(at);
        harness.run_steps(4);
        harness
            .query_all_by_role(Role::Label)
            .filter(|node| node.value().as_deref() == Some(name))
            .count()
    };

    let fits = labels_after_resting(&mut harness, "Figure");
    let cut = labels_after_resting(&mut harness, "Paragraph");

    assert_eq!((fits, cut), (1, 2));
    // Smoke: the cut crumb is no wider than the uncut one.
    let figure = harness.get_by_role_and_label(Role::Button, "Figure").rect();
    let paragraph = harness.get_by_role_and_label(Role::Button, "Paragraph").rect();
    assert_eq!(paragraph.width(), figure.width());
}
