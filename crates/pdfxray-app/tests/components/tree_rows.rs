//! Tree rows.

use pretty_assertions::assert_eq;

use super::*;

struct RowState {
    selected: bool,
    open: bool,
    toggled: u32,
    clicked: u32,
}

#[test]
fn a_tree_row_shows_its_parts_and_reports_clicks_and_toggles_separately() {
    let state = RowState {
        selected: false,
        open: false,
        toggled: 0,
        clicked: 0,
    };
    let mut harness = builder(vec2(320.0, 60.0)).build_ui_state(
        |ui, state: &mut RowState| {
            on_surface(ui, |ui| {
                let annotations = [Annotation::Text("MCID 4".to_owned())];
                let out = TreeRow::new(1, "P")
                    .detail(Some("12 0 R"))
                    .dot(tokens::KIND_TAG)
                    .expandable(state.open)
                    .selected(state.selected)
                    .annotations(&annotations)
                    .show(ui, Id::unique("row"));
                if out.toggled {
                    state.toggled += 1;
                    state.open = !state.open;
                } else if out.row.clicked() {
                    state.clicked += 1;
                    state.selected = true;
                }
            });
        },
        state,
    );
    harness.run();

    // The label, the dim id and the annotation are all there, and the chevron says "Expand".
    for text in ["P", "12 0 R", "MCID 4"] {
        let _label = harness.get_by_role_and_label(Role::Label, text);
    }
    assert!(!is_on(&harness.get_by_role_and_label(Role::Button, "P")));

    // The chevron toggles and does not select.
    harness.get_by_role_and_label(Role::Button, "Expand P").click();
    harness.run();
    assert_eq!((harness.state().toggled, harness.state().clicked), (1, 0));
    assert!(harness.state().open);
    let _collapse = harness.get_by_role_and_label(Role::Button, "Collapse P");

    // The row selects, and selected rows say so.
    harness.get_by_role_and_label(Role::Button, "P").click();
    harness.run();
    assert_eq!((harness.state().toggled, harness.state().clicked), (1, 1));
    assert!(is_on(&harness.get_by_role_and_label(Role::Button, "P")));
}

#[test]
fn a_content_reference_row_is_quiet_text_with_an_arrow_that_nothing_can_click() {
    let state = RowState {
        selected: false,
        open: false,
        toggled: 0,
        clicked: 0,
    };
    let mut harness = builder(vec2(360.0, 80.0)).build_ui_state(
        |ui, state: &mut RowState| {
            on_surface(ui, |ui| {
                let tag = TreeRow::new(1, "Figure")
                    .expandable(true)
                    .selected(state.selected)
                    .show(ui, Id::unique("tag"));
                let out = TreeRow::new(2, "MCID 2")
                    .detail(Some("p1"))
                    .content_ref()
                    .show(ui, Id::unique("ref"));
                if out.toggled {
                    state.toggled += 1;
                }
                if out.row.clicked() || out.row.double_clicked() || out.row.has_focus() {
                    state.clicked += 1;
                }
                if tag.row.clicked() {
                    state.selected = true;
                }
            });
        },
        state,
    );
    harness.run();

    // The label and the page are text; the row is no button, so it is not focusable either.
    for text in ["MCID 2", "p1"] {
        let _label = harness.get_by_role_and_label(Role::Label, text);
    }
    assert!(harness.query_by_role_and_label(Role::Button, "MCID 2").is_none());
    // Clicks, double clicks and Tab do nothing to it.
    let at = harness
        .get_by_role_and_label(Role::Label, "MCID 2")
        .rect()
        .center();
    harness.hover_at(at);
    harness.run();
    for _ in 0..2 {
        harness.drag_at(at);
        harness.drop_at(at);
        harness.run();
    }
    harness.key_press(Key::Tab);
    harness.run();
    assert_eq!((harness.state().toggled, harness.state().clicked), (0, 0));
    // The tag row beside it is still a button and still selects.
    harness.get_by_role_and_label(Role::Button, "Figure").click();
    harness.run();
    assert!(harness.state().selected);
    assert!(is_on(&harness.get_by_role_and_label(Role::Button, "Figure")));
    // Resting on the row explains it after 400 ms.
    harness.remove_cursor();
    harness.run();
    harness.hover_at(at);
    harness.run_steps(4);
    let tip = pdfxray_app::components::tree_row::CONTENT_REF_TIP;
    let _tooltip = harness.get_by_role_and_label(Role::Label, tip);
    // Smoke: the row is still there, with its text.
    let _label = harness.get_by_role_and_label(Role::Label, "MCID 2");
}

#[test]
fn a_tree_row_its_chevron_and_its_finding_dot_are_enabled_for_assistive_tech() {
    // One collapsed row "P" with children and one finding marked by a dot.
    let mut harness = builder(vec2(320.0, 60.0)).build_ui(|ui| {
        on_surface(ui, |ui| {
            let annotations = [Annotation::Dot {
                color: tokens::ERR,
                name: "1 finding".to_owned(),
            }];
            TreeRow::new(0, "P")
                .expandable(false)
                .annotations(&annotations)
                .show(ui, Id::unique("enabled-row"));
        });
    });
    harness.run();

    let enabled = |role: Role, name: &str| {
        let node = harness.get_by_role_and_label(role, name);
        (name.to_owned(), !node.accesskit_node().is_disabled())
    };
    assert_eq!(
        [
            enabled(Role::Button, "P"),
            enabled(Role::Button, "Expand P"),
            enabled(Role::Image, "1 finding"),
        ],
        [
            ("P".to_owned(), true),
            ("Expand P".to_owned(), true),
            ("1 finding".to_owned(), true),
        ]
    );
    // Smoke: a collapsed row is not selected.
    assert!(!is_on(&harness.get_by_role_and_label(Role::Button, "P")));
}

#[test]
fn finding_dots_stand_at_the_right_end_of_the_row_14_points_apart() {
    // Two dots: the last one ends 6 points (the row's padding) before the row's right edge, the
    // one before it 14 points further in. Each dot's target is 10 points wide.
    let mut harness = builder(vec2(320.0, 60.0)).build_ui(|ui| {
        on_surface(ui, |ui| {
            let annotations = [
                Annotation::Dot {
                    color: tokens::ERR,
                    name: "first finding".to_owned(),
                },
                Annotation::Dot {
                    color: tokens::WARN,
                    name: "second finding".to_owned(),
                },
            ];
            TreeRow::new(0, "Figure")
                .annotations(&annotations)
                .show(ui, Id::unique("dots-row"));
        });
    });
    harness.run();

    let row = harness.get_by_role_and_label(Role::Button, "Figure").rect();
    let from_right = |name: &str| {
        let dot = harness.get_by_role_and_label(Role::Image, name).rect();
        (row.max.x - dot.min.x, row.max.x - dot.max.x, dot.center().y)
    };
    assert_eq!(
        [from_right("first finding"), from_right("second finding")],
        [(30.0, 20.0, row.center().y), (16.0, 6.0, row.center().y)]
    );
    // Smoke: the label still starts at the left, after the chevron's and the dot's room.
    let label = harness.get_by_role_and_label(Role::Label, "Figure").rect();
    assert_eq!(label.min.x - row.min.x, 6.0 + 16.0 + 12.0);
}

/// The rectangles filled with the hover wash that contain `at`.
fn washes_at<S>(harness: &Harness<'_, S>, at: egui::Pos2) -> Vec<egui::Rect> {
    shapes_of(harness)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(r) if r.fill == tokens::NEUTRAL_HOVER && r.rect.contains(at) => Some(r.rect),
            _ => None,
        })
        .collect()
}

#[test]
fn a_pointed_at_row_is_washed_and_a_pointed_at_content_reference_is_not() {
    // A tag row and, under it, a content reference row.
    let mut harness = builder(vec2(320.0, 90.0)).build_ui(|ui| {
        on_surface(ui, |ui| {
            TreeRow::new(0, "Figure").show(ui, Id::unique("wash-tag"));
            TreeRow::new(1, "MCID 2")
                .content_ref()
                .show(ui, Id::unique("wash-ref"));
        });
    });
    harness.run();
    let row = harness.get_by_role_and_label(Role::Button, "Figure").rect();
    let reference = harness
        .get_by_role_and_label(Role::Label, "MCID 2")
        .rect()
        .center();

    harness.hover_at(row.center());
    harness.run();
    assert_eq!(washes_at(&harness, row.center()), [row.shrink2(vec2(2.0, 0.5))]);

    harness.hover_at(reference);
    harness.run();
    assert_eq!(washes_at(&harness, reference), []);
    // Smoke: the tag row lost its wash with the pointer.
    assert_eq!(washes_at(&harness, row.center()), []);
}

#[test]
fn a_long_label_is_cut_4_points_before_the_annotations() {
    // A label of 200 narrow letters on a 320-point surface, with one text annotation at the
    // right. The annotation's text ends 2 points before the row's right padding and the space
    // left for the label ends 8 + 4 points before the annotation's text.
    let long = "i".repeat(200);
    let label = long.clone();
    let mut harness = builder(vec2(320.0, 60.0)).build_ui(move |ui| {
        on_surface(ui, |ui| {
            let annotations = [Annotation::Text("MCID 4".to_owned())];
            TreeRow::new(0, &label)
                .detail(Some("12 0 R"))
                .annotations(&annotations)
                .show(ui, Id::unique("long-row"));
        });
    });
    harness.run();

    let annotation = harness.get_by_role_and_label(Role::Label, "MCID 4").rect();
    let cut = harness.get_by_role_and_label(Role::Label, &long).rect();
    let row = harness.get_by_role_and_label(Role::Button, &long).rect();
    let gap = annotation.min.x - cut.max.x;
    // The cut ends within one narrow letter of the end of its room.
    assert!(
        (12.0..15.0).contains(&gap),
        "{gap} between the label and the annotation"
    );
    assert_eq!(cut.min.x - row.min.x, 34.0);
    // No room is left for the detail.
    assert!(harness.query_by_label("12 0 R").is_none());
    // Smoke: the annotation keeps its whole text, ending 8 points before the row's edge.
    assert_eq!(row.max.x - annotation.max.x, 8.0);
}

#[test]
fn a_detail_shows_only_with_more_than_12_points_of_room() {
    // A row "Span" with a detail. The room for the detail is the row's width less the padding
    // (6 + 6), the chevron and dot slots (16 + 12), the label (its text + 2), 6 points before the
    // detail: the row is made exactly 12 points wider than that, then one point wider.
    let mut harness = builder(vec2(320.0, 60.0)).build_ui_state(
        |ui, width: &mut f32| {
            on_surface(ui, |ui| {
                ui.allocate_ui(vec2(*width, tokens::ROW_H), |ui| {
                    TreeRow::new(0, "Span")
                        .detail(Some("12 0 R"))
                        .show(ui, Id::unique("room-row"));
                });
            });
        },
        200.0,
    );
    harness.run();
    let text = harness.ctx.fonts_mut(|f| {
        f.layout_no_wrap("Span".to_owned(), fonts::ui(tokens::text::BODY), tokens::TEXT)
            .size()
            .x
    });
    let exactly_12 = 6.0 + 16.0 + 12.0 + (text + 2.0) + 6.0 + 12.0 + 6.0;

    *harness.state_mut() = exactly_12;
    harness.run();
    let row = harness.get_by_role_and_label(Role::Button, "Span").rect();
    assert_eq!(row.width(), exactly_12);
    assert!(
        harness.query_by_label("12 0 R").is_none(),
        "no detail at exactly 12 points"
    );

    // Smoke: one point more and the detail shows.
    *harness.state_mut() = exactly_12 + 1.0;
    harness.run();
    assert!(harness.query_by_label("12 0 R").is_some());
}

#[test]
fn the_arrow_keys_leave_the_keyboard_on_the_focused_tree_row() {
    // Row "A" with row "C" to its right and row "B" under both: without the lock, egui would
    // move the focus right to C and down to B.
    let mut harness = builder(vec2(320.0, 100.0)).build_ui(|ui| {
        on_surface(ui, |ui| {
            ui.horizontal(|ui| {
                ui.allocate_ui(vec2(140.0, tokens::ROW_H), |ui| {
                    TreeRow::new(0, "A").show(ui, Id::unique("arrow-a"));
                });
                ui.allocate_ui(vec2(140.0, tokens::ROW_H), |ui| {
                    TreeRow::new(0, "C").show(ui, Id::unique("arrow-c"));
                });
            });
            TreeRow::new(0, "B").show(ui, Id::unique("arrow-b"));
        });
    });
    harness.run();
    let focused = |harness: &Harness<'_, ()>| {
        #[expect(
            clippy::redundant_closure_for_method_calls,
            reason = "the method path is not general enough over the node's lifetime"
        )]
        harness
            .query_by(|node| node.is_focused())
            .and_then(|node| node.accesskit_node().label())
    };
    harness.get_by_role_and_label(Role::Button, "A").focus();
    harness.run();
    assert_eq!(focused(&harness).as_deref(), Some("A"));

    let mut after = Vec::new();
    for key in [Key::ArrowRight, Key::ArrowDown, Key::ArrowLeft, Key::ArrowUp] {
        harness.key_press(key);
        harness.run();
        after.push(focused(&harness));
    }

    assert_eq!(after, vec![Some("A".to_owned()); 4]);
    // Smoke: Tab still moves the keyboard on.
    harness.key_press(Key::Tab);
    harness.run();
    assert_ne!(focused(&harness).as_deref(), Some("A"));
}
