//! The crumbs and the title of the selected node. Right-clicking the title lists what can be done
//! with the node (see [`crate::actions`]).

use egui::{Align, Frame, Label, Layout, Margin, Response, RichText, Sense, Ui, Vec2, vec2};
use pdfxray_core::capture::{OpRecord, PaintKind};
use pdfxray_core::numeric::usize_from_u32;
use pdfxray_core::{Document, NodeId, Props};

use super::Action;
use crate::components::crumb::{MAX_TEXT_W, SEPARATOR_WIDTH, separator};
use crate::components::{Crumb, Icon, ToolButton, tooltip};
use crate::state::AppState;
use crate::state::path::crumb_label;
use crate::theme::{fonts, tokens};

/// Name of the button that keeps the inspector on its node.
pub const PIN_LABEL: &str = "Pin";

/// The icon of a node's kind.
pub fn icon_of(id: &NodeId) -> Icon {
    match id {
        NodeId::StructElem(_) => Icon::Tags,
        NodeId::MarkedContent { .. } | NodeId::Op { .. } => Icon::Content,
        NodeId::Glyph { .. } => Icon::Font,
        NodeId::Artifact { .. } => Icon::Artifacts,
        NodeId::Page(_) | NodeId::PageBox { .. } => Icon::Pages,
        NodeId::Object(_) | NodeId::Trailer | NodeId::Resource { .. } | NodeId::Group(_) => Icon::Objects,
        NodeId::Revision(_) => Icon::Revisions,
        NodeId::Document => Icon::File,
        NodeId::Diagnostic(_) => Icon::Warning,
        NodeId::Validation(_) => Icon::Validation,
    }
}

/// The title, the id line and the icon of a node. An operator that draws an image or a form is
/// named for it (`Image XObject /Im1`), a glyph for its character (`Glyph 'A'`).
fn heading(doc: &Document, id: &NodeId, props: Option<&Props>) -> (String, String, Icon) {
    let plain = || {
        let title = props.map_or_else(|| id.to_string(), |p| p.title.clone());
        let line = match props {
            Some(p) => format!("{id} · {}", p.kind),
            None => id.to_string(),
        };
        (title, line, icon_of(id))
    };
    match id {
        NodeId::Op { page, ix } => {
            let Some(op) = doc
                .captured(*page)
                .and_then(|c| c.ops.get(usize_from_u32(*ix)))
                .filter(|op| op.ix == *ix)
            else {
                return plain();
            };
            let painted_image = op.item_count > 0
                && doc.captured(*page).is_some_and(|c| {
                    op.first_item
                        .and_then(|f| c.items.get(usize_from_u32(f)))
                        .is_some_and(|item| matches!(item.kind, PaintKind::Image { .. }))
                });
            if op.operator == "Do" {
                let name = op.operands.first().cloned().unwrap_or_default();
                let (word, icon) = if painted_image {
                    ("Image", Icon::Image)
                } else {
                    ("Form", Icon::Content)
                };
                let object = state_xobject(doc, *page, op).map_or_else(String::new, |o| format!(" · {o}"));
                return (format!("{word} XObject {name}"), format!("{id}{object}"), icon);
            }
            let (title, _, icon) = plain();
            (title, format!("{id} · op #{ix}"), icon)
        }
        NodeId::Glyph { page, op, .. } => {
            let shown = doc
                .glyph_info(id)
                .and_then(|info| info.unicode)
                .filter(|u| !u.is_empty());
            let operator = doc
                .captured(*page)
                .and_then(|c| c.ops.get(usize_from_u32(*op)))
                .map_or("", |o| o.operator.as_str());
            (
                shown.map_or_else(|| "Glyph".to_owned(), |u| format!("Glyph '{u}'")),
                format!("{id} · in {operator} op #{op}"),
                Icon::Font,
            )
        }
        _ => plain(),
    }
}

/// The object a `Do` drew, when it is an indirect object.
fn state_xobject(doc: &Document, page: u32, op: &OpRecord) -> Option<pdfxray_core::ObjRef> {
    let captured = doc.captured(page)?;
    captured
        .xobjects
        .iter()
        .find(|x| x.op == op.ix)
        .and_then(|x| x.obj)
}

/// The short name of a node in the breadcrumb.
fn title_of(doc: &Document, id: &NodeId) -> String {
    crumb_label(doc, id)
}

/// One crumb of a breadcrumb line: its text, its kind colour and the node it selects.
pub(super) struct CrumbItem {
    pub(super) name: String,
    pub(super) color: egui::Color32,
    pub(super) id: NodeId,
}

/// The width the first crumb is cut at when the chain does not fit: it is the file name for most
/// nodes, and a long one must not push the selection out of the row. When the chain fits, the
/// name keeps whatever room the other crumbs leave.
const FIRST_MAX_TEXT_W: f32 = 120.0;
/// What a crumb adds around its name: margins, dot, gap and stroke (see `Crumb::width`).
const CRUMB_CHROME: f32 = 2.0 * 5.0 + 6.0 + 5.0 + 2.0;
/// The least of its name the selection keeps when the row is short.
const LAST_MIN_TEXT_W: f32 = 40.0;

/// A breadcrumb on one line. When it does not fit, the crumbs after the first fold into "···"
/// (its tooltip names them), oldest first, until the rest fits; the selection always shows, and
/// a name that is still too long is cut with an ellipsis.
pub(super) fn crumb_line(ui: &mut Ui, items: &[CrumbItem], action: &mut Action) {
    let Some(last) = items.len().checked_sub(1) else {
        return;
    };
    Frame::new()
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(2.0, 4.0);
            let row = ui.available_width();
            let gap = SEPARATOR_WIDTH + 4.0;
            // `first_max` is the width the file name is cut at.
            let crumb = |i: usize, first_max: f32| {
                let item = &items[i];
                let crumb = Crumb::new(&item.name, item.color).current(i == last);
                if i == 0 { crumb.max_text(first_max) } else { crumb }
            };
            let alone = (row - CRUMB_CHROME).max(LAST_MIN_TEXT_W);
            let floor = if last > 0 { FIRST_MAX_TEXT_W } else { alone };
            let widths: Vec<f32> = (0..items.len()).map(|i| crumb(i, floor).width(ui)).collect();
            let ellipsis = Crumb::more().width(ui) + gap;
            // Crumbs 1..=hidden are folded; the first and the selection never are.
            let mut hidden = 0;
            loop {
                let shown: f32 = widths
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i == 0 || *i > hidden)
                    .map(|(i, w)| if i == 0 { *w } else { w + gap })
                    .sum();
                let width = shown + if hidden > 0 { ellipsis } else { 0.0 };
                if width <= row || hidden + 1 >= last {
                    break;
                }
                hidden += 1;
            }
            // With nothing folded, the name keeps the room the row has left.
            let first_max = if hidden == 0 {
                let used: f32 = widths
                    .iter()
                    .enumerate()
                    .map(|(i, w)| if i == 0 { *w } else { w + gap })
                    .sum();
                floor + (row - used - 2.0).max(0.0)
            } else {
                floor
            };
            // With crumbs folded the selection gets what the first one and the dots leave.
            let last_max = if hidden > 0 && last > 0 {
                (row - widths[0] - ellipsis - 2.0 * gap - CRUMB_CHROME).clamp(LAST_MIN_TEXT_W, MAX_TEXT_W)
            } else {
                MAX_TEXT_W
            };
            ui.horizontal(|ui| {
                for (i, item) in items.iter().enumerate() {
                    if (1..=hidden).contains(&i) {
                        if i == 1 {
                            separator(ui);
                            let names: Vec<&str> =
                                items[1..=hidden].iter().map(|c| c.name.as_str()).collect();
                            tooltip::text(Crumb::more().show(ui), names.join(" › "));
                        }
                        continue;
                    }
                    if i > 0 {
                        separator(ui);
                    }
                    let shown = if i == last && last > 0 {
                        crumb(i, first_max).max_text(last_max)
                    } else {
                        crumb(i, first_max)
                    };
                    if shown.show(ui).clicked() {
                        action.navigate = Some(item.id.clone());
                    }
                }
            });
        });
}

/// The path from the document to the selection, one crumb per ancestor; clicking one selects it.
pub(super) fn crumbs(ui: &mut Ui, state: &AppState, selection: &NodeId, action: &mut Action) {
    let Some(loaded) = &state.document else {
        return;
    };
    let doc = &loaded.doc;
    let items: Vec<CrumbItem> = state
        .path_to(selection)
        .into_iter()
        .map(|id| CrumbItem {
            name: title_of(doc, &id),
            color: tokens::kind_color(&id),
            id,
        })
        .collect();
    crumb_line(ui, &items, action);
}

/// What the title block reports.
pub(super) struct TitleOutput {
    /// The pin button was pressed.
    pub pin_pressed: bool,
    /// The title and the line under it: a right-click on it opens the node's menu.
    pub area: Response,
}

/// Most lines the title takes before it is cut with an ellipsis.
const TITLE_ROWS: usize = 2;
/// Width kept for the pin button at the right end of the title.
const PIN_W: f32 = 34.0;

/// The icon well, the title in 17 px (it wraps onto a second line, then is cut with an ellipsis and
/// the whole name goes to its tooltip), the line
/// under it and, when `pin` is `Some`, the pin button (pressed when `pin` is `Some(true)`).
pub(super) fn block(
    ui: &mut Ui,
    icon: impl FnOnce(&mut Ui),
    name: &str,
    line: &str,
    pin: Option<bool>,
) -> TitleOutput {
    let (pin_pressed, area) = Frame::new()
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let mut pin_pressed = false;
                Frame::new()
                    .fill(tokens::SURFACE_3)
                    .corner_radius(tokens::RADIUS_MD)
                    .inner_margin(Margin::same(8))
                    .show(ui, icon);
                let reserved = if pin.is_some() { PIN_W } else { 0.0 };
                let width = (ui.available_width() - reserved - ui.spacing().item_spacing.x).max(60.0);
                // The title, and under it the id line (the row around them runs across).
                let text = ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    // A long name is cut after two lines (the Name row has all of it).
                    let mut title = fonts::inspector_title(name);
                    title.wrap.max_rows = TITLE_ROWS;
                    title.wrap.max_width = width;
                    let cut = ui.painter().layout_job(title.clone()).elided;
                    let shown = ui.add(Label::new(title).wrap().selectable(false));
                    if cut {
                        tooltip::text(shown, name);
                    }
                    ui.add(
                        Label::new(
                            RichText::new(line)
                                .font(fonts::mono(tokens::mono::SMALL))
                                .color(tokens::TEXT_3),
                        )
                        .wrap()
                        .selectable(false),
                    );
                });
                // Over the text only, so the pin keeps its own clicks.
                let area = ui.interact(text.response.rect, ui.scope_id().with("title-menu"), Sense::CLICK);
                if let Some(pinned) = pin {
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        let button = ToolButton::new(PIN_LABEL)
                            .icon(Icon::Pin)
                            .icon_only(true)
                            .active(pinned)
                            .show(ui);
                        pin_pressed = button.clicked();
                        tooltip::text(
                            button,
                            "Keep the inspector on this node while the selection moves",
                        );
                    });
                }
                (pin_pressed, area)
            })
            .inner
        })
        .inner;
    TitleOutput { pin_pressed, area }
}

/// The icon, the title, the id line and the pin button of the selection. `named` replaces the
/// title and the line under it.
pub(super) fn title(
    ui: &mut Ui,
    state: &AppState,
    id: &NodeId,
    props: Option<&Props>,
    named: Option<(String, String)>,
) -> TitleOutput {
    let (name, line, icon) = state.document.as_ref().map_or_else(
        || (id.to_string(), id.to_string(), icon_of(id)),
        |loaded| heading(&loaded.doc, id, props),
    );
    let (name, line) = named.unwrap_or((name, line));
    let pinned = state.selection.pinned.is_some();
    block(
        ui,
        |ui| {
            icon.show(ui, 16.0, tokens::kind_color(id));
        },
        &name,
        &line,
        Some(pinned),
    )
}

#[cfg(test)]
// The geometry compared is exact by design: whole points, laid out by the same f32 arithmetic.
#[allow(clippy::float_cmp)]
mod tests {
    use pretty_assertions::assert_eq;

    use egui::{Rect, Role, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    use super::*;
    use crate::components::crumb::MORE;
    use crate::state::RailItem;

    /// A name of `chars` copies of `letter`: wider than any crumb keeps.
    fn long(letter: char, chars: usize) -> String {
        std::iter::repeat_n(letter, chars).collect()
    }

    /// A breadcrumb of `names` in a row `row` points wide (inside the line's 12-point margins).
    fn crumbs(names: &[String], row: f32) -> Harness<'static> {
        let items: Vec<CrumbItem> = names
            .iter()
            .zip(0..)
            .map(|(name, page)| CrumbItem {
                name: name.clone(),
                color: tokens::TEXT_3,
                id: NodeId::Page(page),
            })
            .collect();
        let mut harness = Harness::builder()
            .with_size(vec2(row + 100.0, 120.0))
            .with_context_setup(crate::theme::install)
            .build_ui(move |ui| {
                ui.allocate_ui_with_layout(vec2(row + 24.0, 100.0), Layout::top_down(Align::Min), |ui| {
                    crumb_line(ui, &items, &mut Action::default());
                });
            });
        harness.run();
        harness
    }

    /// The crumbs shown, by name, with where each starts and ends from the row's left edge.
    fn shown(harness: &Harness<'_>) -> Vec<(String, f32, f32)> {
        let crumbs: Vec<(String, Rect)> = harness
            .query_all_by_role(Role::Button)
            .filter_map(|node| Some((node.accesskit_node().label()?, node.rect())))
            .collect();
        let left = crumbs[0].1.min.x;
        crumbs
            .into_iter()
            .map(|(name, rect)| (name, rect.min.x - left, rect.max.x - left))
            .collect()
    }

    /// The names of [`shown`].
    fn names(harness: &Harness<'_>) -> Vec<String> {
        shown(harness).into_iter().map(|(name, ..)| name).collect()
    }

    // The crumbs' letters are 6 points wide; a cut name shows whole letters and an ellipsis,
    // so it can end a point or two short of the width it was given. A crumb adds 23 points
    // around its name and a separator 15 between crumbs.

    #[test]
    fn a_lone_crumb_is_cut_to_the_width_of_the_row() {
        // One name of 60 letters (360 points) in a 300-point row: 277 points of name are left.
        let name = long('a', 60);
        let harness = crumbs(std::slice::from_ref(&name), 300.0);

        assert_eq!(shown(&harness), [(name, 0.0, 299.0)]);
        // Smoke: a short name keeps its whole width.
        assert_eq!(
            shown(&crumbs(&["p".to_owned()], 300.0)),
            [("p".to_owned(), 0.0, 29.0)]
        );
    }

    #[test]
    fn crumbs_exactly_as_wide_as_the_row_all_show() {
        // Each name is cut: the first at 120 points, the others at 140. With their chrome
        // (23) and the separators (15) the three take 143 + 178 + 178 = 499 points.
        let names = [long('a', 60), long('b', 60), long('c', 60)];
        let harness = crumbs(&names, 499.0);

        assert_eq!(
            shown(&harness),
            [
                (names[0].clone(), 0.0, 143.0),
                (names[1].clone(), 158.0, 319.0),
                (names[2].clone(), 334.0, 495.0),
            ]
        );
        // Smoke: a point less folds the middle one.
        assert_eq!(
            names_of(&crumbs(&names, 498.0)),
            [names[0].clone(), MORE.to_owned(), names[2].clone()]
        );
    }

    fn names_of(harness: &Harness<'_>) -> Vec<String> {
        names(harness)
    }

    #[test]
    fn a_short_row_folds_the_middle_and_gives_the_selection_what_is_left() {
        // 300 points for three long crumbs: the middle one folds into the dots, and the last
        // takes the row up to a separator before its end, less the cut letter.
        let names = [long('a', 60), long('b', 60), long('c', 60)];
        let harness = crumbs(&names, 300.0);
        let shown = shown(&harness);
        let last = shown.last().unwrap().2;

        assert_eq!(
            names_of(&harness),
            [names[0].clone(), MORE.to_owned(), names[2].clone()]
        );
        assert!((last - 280.0).abs() < 0.01, "the selection ends at {last}");
        // Smoke: the first crumb keeps its 120 points of name.
        assert_eq!(shown[0], (names[0].clone(), 0.0, 143.0));
    }

    #[test]
    fn two_long_crumbs_that_fit_keep_the_selection_at_its_full_width() {
        // 143 + 15 + 163 = 321 points: nothing folds, and the last keeps its 140 points of name.
        let names = [long('a', 60), long('b', 60)];
        let harness = crumbs(&names, 321.0);

        assert_eq!(
            shown(&harness),
            [(names[0].clone(), 0.0, 143.0), (names[1].clone(), 158.0, 319.0),]
        );
        // Smoke: two crumbs never fold, even in a row too short for them.
        assert_eq!(names_of(&crumbs(&names, 200.0)), names);
    }

    #[test]
    fn with_nothing_folded_the_first_crumb_takes_the_room_left_but_two_points() {
        // A long first name and a one-letter selection (29 points) in 300 points: the first
        // gets 231 points of name, 38 letters with the ellipsis.
        let names = [long('a', 60), "p".to_owned()];
        let harness = crumbs(&names, 300.0);
        let end = shown(&harness).last().unwrap().2;

        assert!((end - 295.0).abs() < 0.01, "the crumbs end at {end}");
        // Smoke: with a crumb more between them, its width and separator are counted once:
        // 187 points of name, 31 letters.
        let three = [long('a', 60), "p".to_owned(), "q".to_owned()];
        let end = shown(&crumbs(&three, 300.0)).last().unwrap().2;
        assert!((end - 297.0).abs() < 0.01, "the three crumbs end at {end}");
    }

    #[test]
    fn the_dots_name_the_folded_crumbs_only() {
        let names = [long('a', 60), long('b', 60), long('c', 60)];
        let mut harness = crumbs(&names, 300.0);

        harness.get_by_role_and_label(Role::Button, MORE).hover();
        harness.run_steps(4);

        assert_eq!(
            (
                harness.query_by_label(&names[1]).is_some(),
                harness
                    .query_by_label(&format!("{} › {}", names[0], names[1]))
                    .is_some()
            ),
            (true, false)
        );
        // Smoke: the crumbs on either side of the dots are still there.
        assert_eq!(
            names_of(&harness),
            [names[0].clone(), MORE.to_owned(), names[2].clone()]
        );
    }

    /// The item spacing of the row of a title block, and how many frames reported its pin
    /// pressed.
    struct Title {
        spacing: f32,
        pressed: usize,
    }

    fn title_block(name: &str, pin: Option<bool>) -> Harness<'static, Title> {
        let name = name.to_owned();
        let mut harness = Harness::builder()
            .with_size(vec2(340.0, 160.0))
            .with_context_setup(crate::theme::install)
            .build_ui_state(
                move |ui, title: &mut Title| {
                    let output = block(
                        ui,
                        |ui| drop(Icon::Pages.show(ui, 16.0, tokens::TEXT)),
                        &name,
                        "line",
                        pin,
                    );
                    title.spacing = ui.spacing().item_spacing.x;
                    title.pressed += usize::from(output.pin_pressed);
                },
                Title {
                    spacing: 0.0,
                    pressed: 0,
                },
            );
        harness.run();
        harness
    }

    #[test]
    fn the_pin_reports_a_press_only_when_it_is_clicked() {
        let mut harness = title_block("Page 1", Some(false));
        let before = harness.state().pressed;

        harness.get_by_role_and_label(Role::Button, PIN_LABEL).click();
        harness.run();
        assert_eq!((before, harness.state().pressed), (0, 1));
        // Smoke: a title without a pin never reports one pressed.
        let unpinned = title_block("2 selected", None);
        assert_eq!(unpinned.state().pressed, 0);
    }

    #[test]
    fn a_long_title_wraps_short_of_the_pin_and_its_spacing() {
        // One word of 80 letters: it breaks anywhere, so its first line fills the room.
        let harness = title_block(&"W".repeat(80), Some(false));
        let pin = harness.get_by_role_and_label(Role::Button, PIN_LABEL).rect();
        let title = harness
            .query_all_by_role(Role::Label)
            .find(|node| {
                node.accesskit_node()
                    .value()
                    .is_some_and(|v| v.starts_with("WWW"))
            })
            .unwrap()
            .rect();
        // The text may take the row up to the room kept for the pin (34 points) and the gap.
        let room = pin.max.x - PIN_W - harness.state().spacing;

        assert!(
            title.max.x <= room && title.max.x > room - 20.0,
            "the title ends at {}, the room at {room}",
            title.max.x
        );
        // Smoke: the pin keeps its own place at the end of the row.
        assert_eq!(pin.max.x, 320.0);
    }

    #[test]
    fn the_title_and_its_line_are_text_not_controls() {
        let harness = title_block("Page 1", Some(false));
        let clickable: Vec<(String, bool)> = harness
            .query_all_by_role(Role::Label)
            .filter_map(|node| {
                let node = node.accesskit_node();
                Some((
                    node.value()?,
                    node.data().supports_action(egui::accesskit::Action::Click),
                ))
            })
            .collect();

        assert_eq!(
            clickable,
            [("Page 1".to_owned(), false), ("line".to_owned(), false)]
        );
        // Smoke: the pin next to them is a control.
        let pin = harness.get_by_role_and_label(Role::Button, PIN_LABEL);
        assert!(
            pin.accesskit_node()
                .data()
                .supports_action(egui::accesskit::Action::Click)
        );
    }

    #[test]
    fn a_do_that_painted_an_image_is_titled_for_it_and_one_that_ran_a_form_for_that() {
        // images: op 2 draws /Im1 (one image item), op 10 runs the form /Fm1 (6 0 R), whose own
        // operators paint.
        let doc = crate::test_support::fixture("images");
        let op = |ix| NodeId::Op { page: 0, ix };
        let titles: Vec<(String, String)> = [op(2), op(10)]
            .iter()
            .map(|id| {
                let (title, line, _) = heading(&doc, id, None);
                (title, line)
            })
            .collect();

        assert_eq!(
            titles,
            [
                ("Image XObject /Im1".to_owned(), "op:0:2".to_owned()),
                ("Form XObject /Fm1".to_owned(), "op:0:10 · 6 0 R".to_owned()),
            ]
        );
        // Smoke: any other operator is named by its props and numbered.
        let state = super::super::tests::fixture_state("images", RailItem::Content, op(1));
        let props = state.document.as_ref().unwrap().doc.node(&op(1));
        assert_eq!(heading(&doc, &op(1), props.as_ref()).1, "op:0:1 · op #1");
    }
}
