//! The drawer under the canvas: tabs with live counts, drag-resizable by its top edge.
//!
//! Collapsed it is a strip of tabs; see [`crate::state::drawer`] for when it opens.

pub mod diagnostics;
pub mod hit_stack;
pub mod operators;
pub mod paint_order;
pub mod references;
pub mod speech;
mod table;
pub mod validation;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{CursorIcon, Frame, Label, Margin, RichText, Role, Sense, Shape, Stroke, Ui, WidgetInfo, vec2};

use pdfxray_core::Severity;
use pdfxray_core::diff::Side;
use pdfxray_core::numeric::usize_from_u32;

use crate::components::{Badge, Tone, focus};
use crate::state::drawer::{Opened, STRIP_H};
use crate::state::{AppState, DrawerTab};
use crate::theme::{fonts, tokens};

/// The References tab while a node of B is selected: it lists A's objects.
pub const B_REFERENCES: &str =
    "References list the objects of A. Select an element of A, or read B's hits in the Hit stack.";

const HANDLE_H: f32 = 5.0;

/// The tone of a tab's count: neutral, except where the count is of problems. Diagnostics take
/// the colour of the worst one (information stays neutral) and failed validation checks are
/// errors.
pub fn badge_tone(state: &AppState, tab: DrawerTab) -> Tone {
    let Some(loaded) = &state.document else {
        return Tone::Neutral;
    };
    match tab {
        DrawerTab::Diagnostics => match loaded.info.diagnostics.iter().map(|d| d.severity).max() {
            Some(Severity::Error) => Tone::Err,
            Some(Severity::Warning) => Tone::Warn,
            Some(Severity::Info) | None => Tone::Neutral,
        },
        DrawerTab::Validation if count(state, tab) > 0 => Tone::Err,
        _ => Tone::Neutral,
    }
}

/// How many rows the tab lists: its count badge. The Speech tab counts what the reader announces
/// once the document has been read for it; until then it has no badge (see [`has_count`]).
pub fn count(state: &AppState, tab: DrawerTab) -> usize {
    let Some(loaded) = &state.document else {
        return 0;
    };
    match tab {
        DrawerTab::HitStack => state
            .drawer
            .hit_stack
            .as_ref()
            .map_or(0, |stack| stack.entries.len()),
        DrawerTab::Diagnostics => loaded.info.diagnostics.len(),
        DrawerTab::Validation => loaded.doc.validation().map_or(0, |run| run.findings.len()),
        DrawerTab::Operators => loaded
            .doc
            .captured(state.canvas.page)
            .map_or(0, |captured| captured.ops.len()),
        DrawerTab::PaintOrder => usize_from_u32(state.op_total()),
        DrawerTab::References => references::count(state),
        DrawerTab::Speech => state
            .speech_if_read(state.drawer.speech.preset)
            .map_or(0, |data| data.spoken),
    }
}

/// True when the tab shows its count: every tab does, but Speech, whose count costs a read of the
/// whole document and so waits until the tab has been looked at.
pub fn has_count(state: &AppState, tab: DrawerTab) -> bool {
    tab != DrawerTab::Speech || state.speech_if_read(state.drawer.speech.preset).is_some()
}

/// Draws the drawer host.
pub fn ui(ui: &mut Ui, state: &mut AppState) {
    // A tab that does not belong to this entry (left over from another one) gives way to the first.
    let tabs = DrawerTab::for_rail(state.nav.rail, state.canvas.view.stepper);
    if !tabs.contains(&state.drawer.tab) {
        // While stepping, the stepper takes the tabs of Operators and of what is left over.
        state.drawer.settle_tab(if tabs.contains(&DrawerTab::PaintOrder) {
            DrawerTab::PaintOrder
        } else {
            tabs[0]
        });
    }
    let validated = state.validation_finished();
    let stepping = state.canvas.view.stepper;
    let opened = state.drawer.follow(stepping, validated);
    if opened != Opened::No {
        ui.ctx().request_repaint();
    }
    if opened == Opened::Validated && tabs.contains(&DrawerTab::Validation) {
        state.drawer.show_tab(DrawerTab::Validation);
    }
    if !state.drawer.open {
        tab_bar(ui, state);
        return;
    }
    // The transcript's note and count need the document read for its reader.
    if state.drawer.tab == DrawerTab::Speech {
        state.speech(state.drawer.speech.preset);
    }
    resize_handle(ui, state);
    tab_bar(ui, state);
    Frame::new()
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| match state.drawer.tab {
            DrawerTab::HitStack => hit_stack::ui(ui, state),
            DrawerTab::Diagnostics => diagnostics::ui(ui, state),
            DrawerTab::Validation => validation::ui(ui, state),
            DrawerTab::Operators => operators::ui(ui, state),
            DrawerTab::PaintOrder => paint_order::ui(ui, state),
            DrawerTab::References if state.selection.side() == Side::B => {
                ui.label(RichText::new(B_REFERENCES).color(tokens::TEXT_3));
            }
            DrawerTab::References => references::ui(ui, state),
            DrawerTab::Speech => speech::ui(ui, state),
        });
}

/// The distance from the top of one table row to the next: the row and the space the list
/// leaves after it. Scrolling a row into view counts in these.
fn row_pitch(ui: &Ui) -> f32 {
    tokens::ROW_H + ui.spacing().item_spacing.y
}

/// The top edge: dragging it up makes the drawer taller.
fn resize_handle(ui: &mut Ui, state: &mut AppState) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), HANDLE_H), Sense::drag());
    response.widget_info(|| WidgetInfo::labeled(Role::Splitter, true, "Resize drawer"));
    if response.dragged() {
        state.drawer.height = (state.drawer.height - response.drag_delta().y).max(tokens::DRAWER_MIN_H);
    }
    if response.hovered() || response.dragged() {
        ui.painter().hline(
            rect.x_range(),
            rect.min.y + 1.0,
            Stroke::new(2.0, tokens::ACCENT.gamma_multiply(0.6)),
        );
    }
    response.on_hover_cursor(CursorIcon::ResizeVertical);
}

/// Space between the strip's edge and the first tab, and the last tab and the edge.
const STRIP_INSET: f32 = 10.0;

/// How the tabs of the strip are set: the space between tabs, between a title and its count, and
/// whether the tabs that are not open keep a count that is not a problem.
#[derive(Debug, Clone, Copy)]
struct Strip {
    gap: f32,
    inner: f32,
    quiet: bool,
}

/// The looks of the strip, from the roomiest; the first one whose tabs all fit is used, so a tab
/// is never cut at the edge of a narrow drawer.
const STRIPS: [Strip; 3] = [
    Strip {
        gap: 12.0,
        inner: 6.0,
        quiet: false,
    },
    Strip {
        gap: 8.0,
        inner: 4.0,
        quiet: false,
    },
    Strip {
        gap: 8.0,
        inner: 4.0,
        quiet: true,
    },
];

impl Strip {
    /// Whether `tab` shows its count: counts that are problems stay, and so does the one of the
    /// open tab, when the strip is `quiet`.
    fn counts(self, state: &AppState, tab: DrawerTab) -> bool {
        has_count(state, tab)
            && (!self.quiet || state.drawer.tab == tab || badge_tone(state, tab) != Tone::Neutral)
    }

    /// The width of all the tabs, the open one in medium like the rest.
    fn width(self, ui: &Ui, state: &AppState, tabs: &[DrawerTab]) -> f32 {
        // Each tab with a gap after it, less the one after the last.
        let widths: f32 = tabs
            .iter()
            .map(|&tab| {
                let title = ui
                    .painter()
                    .layout_no_wrap(
                        tab.title().to_owned(),
                        fonts::medium(tokens::text::BODY),
                        tokens::TEXT,
                    )
                    .size()
                    .x;
                let badge = if self.counts(state, tab) {
                    self.inner + Badge::new(count(state, tab)).width(ui)
                } else {
                    0.0
                };
                title + badge + self.gap
            })
            .sum();
        (widths - self.gap).max(0.0)
    }
}

fn tab_bar(ui: &mut Ui, state: &mut AppState) {
    let width = ui.available_width();
    let (bar, _) = ui.allocate_exact_size(vec2(width, STRIP_H), Sense::hover());
    let mut tabs = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar.shrink2(vec2(STRIP_INSET, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let all = DrawerTab::for_rail(state.nav.rail, state.canvas.view.stepper);
    let room = width - 2.0 * STRIP_INSET;
    let strip = STRIPS
        .into_iter()
        .find(|strip| strip.width(ui, state, all) <= room)
        .unwrap_or(STRIPS[STRIPS.len() - 1]);
    tabs.spacing_mut().item_spacing.x = strip.gap;
    for &tab in all {
        let active = state.drawer.tab == tab;
        let count = count(state, tab);
        let tab_id = tabs.make_persistent_id(("drawer-tab", tab));
        // The tab was laid out before the pointer reached it, so it follows last frame's hover.
        let was_hovered = tabs
            .ctx()
            .read_response(tab_id)
            .is_some_and(|last| last.hovered());
        // The wash goes under the tab, whose size is known only once it is laid out.
        let wash = tabs.painter().add(Shape::Noop);
        let inner = tabs.scope(|ui| {
            ui.spacing_mut().item_spacing.x = strip.inner;
            ui.horizontal(|ui| {
                let ink = if active || was_hovered {
                    tokens::TEXT
                } else {
                    tokens::TEXT_2
                };
                // The active tab is medium; the others keep its width, so activating one moves
                // nothing.
                let medium = ui.painter().layout_no_wrap(
                    tab.title().to_owned(),
                    fonts::medium(tokens::text::BODY),
                    ink,
                );
                let font = if active {
                    fonts::medium(tokens::text::BODY)
                } else {
                    fonts::ui(tokens::text::BODY)
                };
                ui.add_sized(
                    medium.size(),
                    Label::new(RichText::new(tab.title()).font(font).color(ink)).selectable(false),
                );
                if strip.counts(state, tab) {
                    Badge::new(count).tone(badge_tone(state, tab)).show(ui);
                }
            });
        });
        let rect = inner.response.rect.expand2(vec2(2.0, 0.0));
        let click = tabs
            .interact(rect, tab_id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        click.widget_info(|| WidgetInfo::selected(Role::Button, true, active, tab.title()));
        let target = rect.expand2(vec2(4.0, -6.0));
        if click.hovered() && !active {
            tabs.painter().set(
                wash,
                Shape::rect_filled(target, tokens::RADIUS_SM, tokens::NEUTRAL_HOVER),
            );
        }
        focus::ring(ui, &click, target, tokens::RADIUS_SM);
        if active && state.drawer.open {
            ui.painter()
                .hline(rect.x_range(), bar.max.y - 1.0, Stroke::new(2.0, tokens::ACCENT));
        }
        if click.clicked() {
            state.drawer.click_tab(tab);
        }
    }
    let notes: Vec<String> = match state.drawer.tab {
        DrawerTab::HitStack => hit_stack::header_note(state).into_iter().collect(),
        DrawerTab::Operators => operators::header_note(state).into_iter().collect(),
        DrawerTab::Diagnostics => diagnostics::header_note(state).into_iter().collect(),
        DrawerTab::Validation => validation::header_note(state).into_iter().collect(),
        DrawerTab::Speech => speech::header_notes(state),
        DrawerTab::References | DrawerTab::PaintOrder => {
            state.drawer.tab.hint().map(str::to_owned).into_iter().collect()
        }
    };
    if state.drawer.open {
        tab_hint(ui, bar, tabs.min_rect().max.x, &notes);
    }
}

/// Room kept between the last tab and the note.
const HINT_GAP: f32 = 10.0;

/// The dim line at the right end of the tab bar: the first of `notes` (longest first) that fits
/// between the last tab and the edge, or the last one cut with a `…`.
fn tab_hint(ui: &Ui, bar: egui::Rect, tabs_end: f32, notes: &[String]) {
    let right = bar.max.x - 12.0;
    let room = (right - tabs_end - HINT_GAP).max(0.0);
    let layout = |note: &str| {
        let mut job = LayoutJob::single_section(
            note.to_owned(),
            TextFormat::simple(fonts::mono(tokens::mono::SMALL), tokens::TEXT_3),
        );
        job.wrap = TextWrapping {
            max_width: room,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        ui.painter().layout_job(job)
    };
    let fitting = notes
        .iter()
        .map(|note| layout(note))
        .find(|galley| galley.rows.len() == 1 && !galley.elided);
    let Some(galley) = fitting.or_else(|| notes.last().map(|note| layout(note))) else {
        return;
    };
    let at = egui::pos2(right - galley.size().x, bar.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, tokens::TEXT_3);
}

#[cfg(test)]
mod tests {
    use egui::{Context, Event, Pos2, RawInput, Rect, Vec2, accesskit, pos2};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::test_support::install_fixture;

    /// `name` opened in a fresh state, the drawer open on `tab`.
    fn opened(name: &str, tab: DrawerTab) -> AppState {
        let mut state = AppState::default();
        install_fixture(&mut state, name);
        state.drawer.tab = tab;
        state.drawer.open = true;
        state
    }

    /// A context with the app's theme, its fonts loaded, and the accessibility tree on.
    pub(super) fn context() -> Context {
        let ctx = Context::default();
        crate::theme::install(&ctx);
        ctx.enable_accesskit();
        // The fonts of the theme are there from the second frame.
        ctx.run_ui(RawInput::default(), |_| {}).textures_delta.clear();
        ctx
    }

    /// One frame of `ctx` with `events`, `draw` given a frame of `size` at the origin: the shapes
    /// it painted (groups unpacked), its accessible nodes, and what `draw` returned.
    pub(super) fn frame<R>(
        ctx: &Context,
        size: Vec2,
        events: Vec<Event>,
        mut draw: impl FnMut(&mut Ui) -> R,
    ) -> (Vec<Shape>, Vec<accesskit::Node>, R) {
        let input = RawInput {
            events,
            ..RawInput::default()
        };
        let mut drawn = None;
        let mut output = ctx.run_ui(input, |ui| {
            let area = Rect::from_min_size(pos2(0.0, 0.0), size);
            drawn = Some(
                ui.scope_builder(egui::UiBuilder::new().max_rect(area), &mut draw)
                    .inner,
            );
        });
        output.textures_delta.clear();
        let shapes = output
            .shapes
            .iter()
            .flat_map(|clipped| match &clipped.shape {
                Shape::Vec(shapes) => shapes.clone(),
                other => vec![other.clone()],
            })
            .collect();
        let nodes = output.platform_output.accesskit_update.take().unwrap().nodes;
        (
            shapes,
            nodes.into_iter().map(|(_, node)| node).collect(),
            drawn.unwrap(),
        )
    }

    /// What `draw` paints into a frame `width` wide at the origin, in the third frame with the
    /// pointer resting at `pointer` (hover follows the pointer from the frame after it moves):
    /// its shapes and its accessible nodes.
    pub(super) fn drawn(
        state: &mut AppState,
        width: f32,
        pointer: Option<Pos2>,
        mut draw: impl FnMut(&mut Ui, &mut AppState),
    ) -> (Vec<Shape>, Vec<accesskit::Node>) {
        let ctx = context();
        let events = || pointer.map(Event::PointerMoved).into_iter().collect();
        let _ = frame(&ctx, vec2(width, 300.0), events(), |ui| draw(ui, state));
        let _ = frame(&ctx, vec2(width, 300.0), events(), |ui| draw(ui, state));
        let (shapes, nodes, ()) = frame(&ctx, vec2(width, 300.0), events(), |ui| draw(ui, state));
        (shapes, nodes)
    }

    /// The texts among `shapes`: what each says, whether it was cut with a `…`, and where it
    /// starts and ends.
    pub(super) fn texts(shapes: &[Shape]) -> Vec<(String, bool, f32, f32)> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Text(text) => {
                    let at = text.galley.rect.translate(text.pos.to_vec2());
                    Some((
                        text.galley.text().to_owned(),
                        text.galley.elided,
                        at.min.x,
                        at.max.x,
                    ))
                }
                _ => None,
            })
            .collect()
    }

    /// The top of the one row marked selected among `nodes` that `is_row` accepts.
    pub(super) fn selected_top(
        nodes: &[accesskit::Node],
        is_row: impl Fn(&accesskit::Node) -> bool,
    ) -> Option<f32> {
        nodes
            .iter()
            .find(|node| node.toggled() == Some(accesskit::Toggled::True) && is_row(node))
            .map(|node| bounds(node).min.y)
    }

    /// The bounds of an accessible node as an egui rect.
    pub(super) fn bounds(node: &accesskit::Node) -> Rect {
        let b = node.bounds().unwrap();
        #[allow(clippy::cast_possible_truncation)]
        Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))
    }

    /// The nodes with `role`, by name.
    pub(super) fn named(nodes: &[accesskit::Node], role: accesskit::Role) -> Vec<(String, &accesskit::Node)> {
        nodes
            .iter()
            .filter(|node| node.role() == role)
            .filter_map(|node| Some((node.label()?.to_owned(), node)))
            .collect()
    }

    #[test]
    fn an_empty_tab_counts_nothing() {
        // `encrypted-stub` cannot be read by the engine: no page has operators. Nothing is
        // selected, and the document has not been read for the speech reader.
        let state = opened("encrypted-stub", DrawerTab::Operators);

        assert_eq!(
            [DrawerTab::Operators, DrawerTab::References, DrawerTab::Speech].map(|tab| count(&state, tab)),
            [0, 0, 0]
        );
        // Smoke: a page that runs operators counts them.
        let plain = opened("minimal-one-page", DrawerTab::Operators);
        let ops = plain
            .document
            .as_ref()
            .unwrap()
            .doc
            .captured(0)
            .unwrap()
            .ops
            .len();
        assert!(ops > 0);
        assert_eq!(count(&plain, DrawerTab::Operators), ops);
    }

    /// A veraPDF report of `failed` failed checks of rule 7.1-3, on the document.
    pub(super) fn report(failed: usize) -> pdfxray_core::validation::Report {
        use pdfxray_core::validation::{Finding, Locator, Report, RuleId, Status};
        let finding = Finding {
            rule: RuleId {
                specification: "ISO 14289-1:2014".to_owned(),
                clause: "7.1".to_owned(),
                test_number: 3,
            },
            description: "A requirement".to_owned(),
            status: Status::Failed,
            context: String::new(),
            locator: Locator::Document,
            error_message: None,
            error_arguments: Vec::new(),
            object: String::new(),
            tags: Vec::new(),
        };
        Report {
            profile: "PDF/UA-1 validation profile".to_owned(),
            compliant: failed == 0,
            checks_passed: 0,
            checks_failed: u64::try_from(failed).unwrap(),
            findings: vec![finding; failed],
            verapdf_version: None,
            raw_xml: String::new(),
        }
    }

    #[test]
    fn one_failed_check_makes_the_validation_badge_an_error() {
        let state = opened("struct-rich", DrawerTab::Validation);
        let doc = &state.document.as_ref().unwrap().doc;
        doc.set_validation(&report(1));

        assert_eq!(
            (
                count(&state, DrawerTab::Validation),
                badge_tone(&state, DrawerTab::Validation)
            ),
            (1, Tone::Err)
        );
        // Smoke: a run with no failed check is neutral.
        doc.set_validation(&report(0));
        assert_eq!(
            (
                count(&state, DrawerTab::Validation),
                badge_tone(&state, DrawerTab::Validation)
            ),
            (0, Tone::Neutral)
        );
    }

    #[test]
    fn a_quiet_strip_keeps_only_the_open_tabs_count_and_the_counts_of_problems() {
        // A damaged file: its diagnostics are warnings. The drawer is open on Operators; Speech
        // has not been read, so it has no count in any strip.
        let state = opened("broken-xref-offsets", DrawerTab::Operators);
        let tabs = DrawerTab::for_rail(state.nav.rail, false);
        let counts = |strip: Strip| {
            tabs.iter()
                .map(|&tab| strip.counts(&state, tab))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            tabs,
            [
                DrawerTab::HitStack,
                DrawerTab::Diagnostics,
                DrawerTab::Validation,
                DrawerTab::Operators,
                DrawerTab::Speech
            ]
        );
        assert_eq!(counts(STRIPS[2]), [false, true, false, true, false]);
        // Smoke: the roomier strips keep every count there is.
        assert_eq!(counts(STRIPS[0]), [true, true, true, true, false]);
        assert_eq!(counts(STRIPS[1]), [true, true, true, true, false]);
    }

    /// The tabs of the strip, left to right: name, bounds, and whether disabled or selected.
    fn tabs_of(nodes: &[accesskit::Node]) -> Vec<(String, Rect, bool, bool)> {
        let mut tabs: Vec<_> = named(nodes, accesskit::Role::Button)
            .into_iter()
            .map(|(name, node)| {
                let selected = node.toggled() == Some(accesskit::Toggled::True);
                (name, bounds(node), node.is_disabled(), selected)
            })
            .collect();
        tabs.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
        tabs
    }

    #[test]
    fn the_roomiest_strip_is_used_while_its_tabs_fit_exactly() {
        // `minimal-one-page`, the drawer open on Diagnostics. The roomiest strip's width is
        // measured first; a bar of exactly that and its insets still uses it.
        let mut state = opened("minimal-one-page", DrawerTab::Diagnostics);
        let mut roomy = 0.0;
        let _ = drawn(&mut state, 2000.0, None, |ui, state| {
            roomy = STRIPS[0].width(ui, state, DrawerTab::for_rail(state.nav.rail, false));
        });
        let gaps = |state: &mut AppState, width: f32| {
            let (_, nodes) = drawn(state, width, None, tab_bar);
            let tabs = tabs_of(&nodes);
            let first = tabs[0].1.min.x;
            let last = tabs[tabs.len() - 1].1.max.x;
            // Each tab's target reaches 2 past its title and count on both sides.
            let gaps: Vec<f32> = tabs
                .windows(2)
                .map(|pair| pair[1].1.min.x - pair[0].1.max.x + 4.0)
                .collect();
            (last - first - 4.0, gaps)
        };

        let (span, wide) = gaps(&mut state, roomy + 2.0 * STRIP_INSET);

        assert!(
            (span - roomy).abs() < 0.01,
            "the tabs span {span}, the strip says {roomy}"
        );
        assert_eq!(wide, [STRIPS[0].gap; 4]);
        // Smoke: a point less and the tighter strip takes over.
        let (_, tight) = gaps(&mut state, roomy + 2.0 * STRIP_INSET - 1.0);
        assert_eq!(tight, [STRIPS[1].gap; 4]);
    }

    #[test]
    fn a_tab_is_an_enabled_button_whose_hover_wash_reaches_past_it() {
        // `minimal-one-page`, the drawer open on Diagnostics; the pointer then rests on
        // Operators.
        let mut state = opened("minimal-one-page", DrawerTab::Diagnostics);
        let (_, nodes) = drawn(&mut state, 1000.0, None, tab_bar);
        let tabs = tabs_of(&nodes);
        let operators = tabs.iter().find(|tab| tab.0 == "Operators").unwrap().1;

        let (shapes, _) = drawn(&mut state, 1000.0, Some(operators.center()), |ui, state| {
            tab_bar(ui, state);
        });

        assert_eq!(
            tabs.iter()
                .map(|(name, _, disabled, selected)| (name.as_str(), *disabled, *selected))
                .collect::<Vec<_>>(),
            [
                ("Hit stack", false, false),
                ("Diagnostics", false, true),
                ("Validation", false, false),
                ("Operators", false, false),
                ("Speech", false, false),
            ]
        );
        let washes: Vec<Rect> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) if rect.fill == tokens::NEUTRAL_HOVER => Some(rect.rect),
                _ => None,
            })
            .collect();
        assert_eq!(washes, [operators.expand2(vec2(4.0, -6.0))]);
        // Smoke: on the open tab there is no wash.
        let diagnostics = tabs[1].1;
        let (shapes, _) = drawn(&mut state, 1000.0, Some(diagnostics.center()), |ui, state| {
            tab_bar(ui, state);
        });
        assert!(
            !shapes
                .iter()
                .any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == tokens::NEUTRAL_HOVER)),
            "{shapes:?}"
        );
    }

    /// The horizontal accent lines among `shapes`: their ends and stroke.
    fn lines(shapes: &[Shape]) -> Vec<([Pos2; 2], Stroke)> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::LineSegment { points, stroke } => Some((*points, *stroke)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_resize_handle_is_an_enabled_splitter_lit_under_the_pointer() {
        // The handle is the top 5 points of a 600 wide drawer; the pointer rests on it.
        let mut state = opened("minimal-one-page", DrawerTab::Diagnostics);

        let (shapes, nodes) = drawn(&mut state, 600.0, Some(pos2(300.0, 2.0)), |ui, state| {
            resize_handle(ui, state);
        });

        let splitter = named(&nodes, accesskit::Role::Splitter);
        assert_eq!(
            splitter
                .iter()
                .map(|(name, node)| (name.as_str(), node.is_disabled()))
                .collect::<Vec<_>>(),
            [("Resize drawer", false)]
        );
        assert_eq!(
            lines(&shapes),
            [(
                [pos2(0.0, 1.0), pos2(600.0, 1.0)],
                Stroke::new(2.0, tokens::ACCENT.gamma_multiply(0.6))
            )]
        );
        // Smoke: with the pointer away it is not lit.
        let (shapes, _) = drawn(&mut state, 600.0, Some(pos2(300.0, 200.0)), |ui, state| {
            resize_handle(ui, state);
        });
        assert_eq!(lines(&shapes), []);
    }

    /// The text `tab_hint` draws for `notes` in a bar 600 wide whose tabs end at `tabs_end`:
    /// what it says, whether it was cut, and where it starts and ends.
    fn hint(tabs_end: f32, notes: &[&str]) -> Vec<(String, bool, f32, f32)> {
        let notes: Vec<String> = notes.iter().map(|&note| note.to_owned()).collect();
        let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, STRIP_H));
        let mut state = AppState::default();
        let (shapes, _) = drawn(&mut state, 600.0, None, |ui, _| {
            tab_hint(ui, bar, tabs_end, &notes);
        });
        texts(&shapes)
    }

    /// How wide `note` is in the hint's font.
    fn hint_width(note: &str) -> f32 {
        let (.., width) = frame(&context(), vec2(600.0, 100.0), Vec::new(), |ui| {
            ui.painter()
                .layout_no_wrap(note.to_owned(), fonts::mono(tokens::mono::SMALL), tokens::TEXT_3)
                .size()
                .x
        });
        width
    }

    #[test]
    fn the_hint_is_the_longest_note_that_fits_right_of_the_tabs() {
        // The bar is 600 wide, its notes end 12 inside it and keep HINT_GAP clear of the tabs.
        let full = "Acrobat (NVDA/JAWS) · approximation · 42 spoken · 6 skipped";
        let short = "approximation · 42 spoken · 6 skipped";
        let right = 600.0 - 12.0;
        // The tabs end where the full note has 2 points too few.
        let tight = right - HINT_GAP - hint_width(full) + 2.0;

        assert_eq!(
            hint(tight - 4.0, &[full, short]),
            [(full.to_owned(), false, right - hint_width(full), right)]
        );
        assert_eq!(
            hint(tight, &[full, short]),
            [(short.to_owned(), false, right - hint_width(short), right)]
        );
        // When neither fits, the last is cut with a `…`, inside its long last word, up to the
        // tabs' gap: here 30 points short.
        let long_word = "filtered: pageboxesoneveryrotatedpage";
        let room_starts = right - hint_width(long_word) + 30.0;
        let cut = hint(room_starts - HINT_GAP, &[full, long_word]);
        assert_eq!(cut.len(), 1);
        let (text, elided, from, to) = &cut[0];
        assert!(
            text == long_word
                && *elided
                && (*to - right).abs() < 0.01
                && *from >= room_starts - 0.01
                && *from < room_starts + 8.0,
            "{cut:?} in {room_starts}..{right}"
        );
        // Smoke: no notes, no hint.
        assert_eq!(hint(100.0, &[]), []);
    }
}
