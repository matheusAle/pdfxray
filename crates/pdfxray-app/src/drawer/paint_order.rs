//! The Paint order tab: the stepper over the paint order of the whole document. Buttons (page
//! start, previous, play, next, page end), the position `211 / 1 120 ops` with the page and
//! operator it is at (`page 3 · op #42`), the "Unpainted boxes", "Follow step" and "Skip
//! state-only ops" switches, a scrubbable track over every page's operators with marks and a
//! hairline where each page starts, and a row of cards for the operators around the current one
//! on its page: four before, the current one, two after.
//!
//! *Page start* goes to the first operator of the page, and from there to the first of the page
//! before; *Page end* likewise to the last operator, then the last of the page after (Home and
//! End do the same).
//!
//! Clicking a card or the track moves the stepper there; the canvas, the tree, the breadcrumb
//! and the inspector follow because the stepper selects the operator it stops at.
//!
//! In a comparison each file has its own step: a line with its position and a track per side,
//! A then B, each moving that side alone. The buttons, the keys and play move the sides the
//! *Moves* switch names (A, both or B; both at first), each through its own paint order; the
//! cards are those of the side last shown (the selection's), and wait for a drawer tall enough.

use egui::text::LayoutJob;
use egui::{
    Align, Color32, CursorIcon, Layout, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    pos2, vec2,
};
use pdfxray_core::capture::{CapturedPage, OpRecord};
use pdfxray_core::diff::Side;
use pdfxray_core::explain;
use pdfxray_core::numeric::{f32_from_i64, f32_from_u32, usize_from_u32};
use pdfxray_core::{OpPosition, PageIx};

use super::operators::text_of;
use crate::components::segmented::{Segment, segmented_mini, segmented_mini_width};
use crate::components::step_track::{PageMark, StepTrack, Tick, TickKind};
use crate::components::{Icon, ToolButton, focus, switch_named, switch_width, tooltip};
use crate::state::AppState;
use crate::stepper::Stepping;
use crate::theme::{fonts, tokens};

/// Name of the button that goes to the start of the page.
pub const PAGE_START_LABEL: &str = "Page start";

/// Name of the button that steps one operator back.
pub const PREVIOUS_LABEL: &str = "Previous operator";

/// Name of the play button while paused.
pub const PLAY_LABEL: &str = "Play";

/// Name of the play button while playing.
pub const PAUSE_LABEL: &str = "Pause";

/// Name of the button that steps one operator forward.
pub const NEXT_LABEL: &str = "Next operator";

/// Name of the button that goes to the end of the page.
pub const PAGE_END_LABEL: &str = "Page end";

/// The tooltip of a page-edge button: its name, and where pressing it at the edge goes, e.g.
/// `Page start (previous page)`.
pub fn page_edge_hint(forward: bool, crosses: bool) -> String {
    match (forward, crosses) {
        (false, false) => PAGE_START_LABEL.to_owned(),
        (false, true) => format!("{PAGE_START_LABEL} (previous page)"),
        (true, false) => PAGE_END_LABEL.to_owned(),
        (true, true) => format!("{PAGE_END_LABEL} (next page)"),
    }
}

/// Name of the switch that makes stepping skip operators that paint nothing.
pub const SKIP_LABEL: &str = "Skip state-only ops";

/// Name of the switch that makes the canvas scroll to what each step paints.
pub const FOLLOW_LABEL: &str = "Follow step";

/// What [`FOLLOW_LABEL`] does, in its tooltip.
pub const FOLLOW_HINT: &str = "Scroll the canvas to what each step paints when it is out of view";

/// Name of the switch that outlines what is not painted yet.
pub const UNPAINTED_LABEL: &str = "Unpainted boxes";

/// What [`UNPAINTED_LABEL`] does, in its tooltip.
pub const UNPAINTED_HINT: &str = "Outline what the later operators of the page will paint";

/// Name of a comparison's switch of the sides the buttons move.
pub const MOVES_LABEL: &str = "Moves";

/// What [`MOVES_LABEL`] does, in its tooltip.
pub const MOVES_HINT: &str = "Which files the buttons, the arrow keys and play move. Each file keeps its own step; its track moves it alone";

/// The accessible name of `side`'s track in a comparison: `A paint order position`.
pub fn track_name(side: Side) -> String {
    format!(
        "{} {}",
        side_letter(side),
        crate::components::step_track::LABEL.to_lowercase()
    )
}

/// `A` or `B`.
const fn side_letter(side: Side) -> &'static str {
    match side {
        Side::A => "A",
        Side::B => "B",
    }
}

/// What a side's row says when its document has no operators, e.g. `B has no operators.`
pub fn no_operators_of(side: Side) -> String {
    format!("{} has no operators.", side_letter(side))
}

/// Shown when no page has captured operators.
pub const NO_OPERATORS: &str = "This document has no operators.";

/// Operators shown before the current one.
pub const CARDS_BEFORE: u32 = 4;

/// Operators shown after the current one.
pub const CARDS_AFTER: u32 = 2;

/// Most operators the track marks; documents with more are left unmarked to keep a frame cheap.
const MAX_MARKED: u32 = 20_000;

const CARD_H: f32 = 58.0;
const GAP: f32 = 6.0;
const PLAY_SIZE: f32 = 32.0;

/// The name of the card of operator `ix`, e.g. `op #211 Do`.
pub fn card_label(ix: u32, operator: &str) -> String {
    format!("op #{ix} {operator}")
}

/// The position text of the stepper, e.g. `211 / 1120 ops`: how many operators of the whole
/// document have run, of how many.
pub fn position_text(count: u32, total: u32) -> String {
    format!("{count} / {total} ops")
}

/// Where the stepper is, after its position, e.g. `page 3 · op #42` (the page one-based).
pub fn at_text(at: OpPosition) -> String {
    format!("page {} · op #{}", u64::from(at.page) + 1, at.ix)
}

/// An operator in a few words: its index, the operator and what it works on, e.g.
/// `#355 Tj “DRAFT”` or `#211 Do /Im1`.
pub(crate) fn summary(captured: &CapturedPage, op: &OpRecord) -> String {
    let detail = text_of(captured, op).map_or_else(|| op.operands.join(" "), |text| format!("“{text}”"));
    let mut line = format!("#{} {} {detail}", op.ix, op.operator);
    if line.chars().count() > 28 {
        line = line.chars().take(27).collect::<String>() + "…";
    }
    line.trim_end().to_owned()
}

/// What the user did in the tab this frame.
enum Act {
    /// An operator of the lead side's page (a card).
    To(u32),
    /// A paint-order position of a side's whole document (its track).
    Index(Side, u32),
    /// The start (`false`) or end of the page.
    PageEdge(bool),
    Next(bool),
    Play,
    Skip(bool),
    Follow(bool),
    Unpainted(bool),
    /// The sides a comparison's buttons move.
    Moves(Stepping),
}

/// One operator card.
struct Card {
    ix: u32,
    operator: String,
    note: String,
}

pub(super) fn ui(ui: &mut Ui, state: &mut AppState) {
    let lead = state.lead_side();
    let (Some(index), Some(last), Some(at)) = (
        state.step_index_of(lead).filter(|_| state.canvas.view.stepper),
        state.last_step_index_of(lead),
        state.step_of(lead),
    ) else {
        ui.label(RichText::new(NO_OPERATORS).color(tokens::TEXT_3));
        return;
    };
    let comparing = state.in_diff();
    let card_side = card_side(state);
    let card_at = state.step_of(card_side).unwrap_or(at);
    let cards = cards(state, card_side, card_at);
    let mut act = None;
    if !controls(ui, state, !comparing, &mut act) {
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), tokens::CONTROL_H),
            Layout::right_to_left(Align::Center),
            |ui| switches(ui, state, Labels::Short, &mut act),
        );
    }
    ui.add_space(2.0);
    if comparing {
        for side in [Side::A, Side::B] {
            side_track(ui, state, side, &mut act);
        }
    } else {
        let ticks = ticks(state, lead, last);
        let pages = page_marks(state, lead);
        if let Some(picked) = StepTrack::new(index, last).ticks(&ticks).pages(&pages).show(ui) {
            act = Some(Act::Index(lead, picked));
        }
    }
    ui.add_space(4.0);
    // Two tracks leave a short drawer no room for the cards: they come back as it grows.
    if !comparing || ui.available_height() >= CARD_H {
        card_row(ui, &cards, card_at.ix, &mut act);
    }
    match act {
        Some(Act::To(ix)) => {
            state.step_side_to(card_side, OpPosition::new(card_at.page, ix), true);
        }
        Some(Act::Index(side, picked)) => state.step_side_to_index(side, picked),
        Some(Act::PageEdge(forward)) => {
            state.step_to_page_edge(forward);
        }
        Some(Act::Next(forward)) => {
            state.step_next(forward);
        }
        Some(Act::Play) => state.toggle_play(),
        Some(Act::Skip(on)) => state.canvas.view.skip_state_only = on,
        Some(Act::Follow(on)) => state.canvas.view.follow_step = on,
        Some(Act::Unpainted(on)) => state.canvas.view.unpainted = on,
        Some(Act::Moves(stepping)) => state.set_stepping(stepping),
        None => {}
    }
}

/// The side whose operators the cards show: in a comparison, the side of the selection when it
/// has a step (moving a side's track selects its operator), the lead side otherwise.
fn card_side(state: &AppState) -> Side {
    let side = state.selection.side();
    if state.in_diff() && state.step_of(side).is_some() {
        side
    } else {
        state.lead_side()
    }
}

/// Height of a comparison's track, its page numbers excluded: lower than a document's alone, so
/// two fit the drawer.
const SIDE_TRACK_H: f32 = 18.0;

/// A comparison's row for `side`: its letter (in the accent while the buttons move it) and its
/// position, then its track across the rest of the row, which moves that side alone.
fn side_track(ui: &mut Ui, state: &mut AppState, side: Side, act: &mut Option<Act>) {
    let total = state.op_total_of(side);
    let (Some(index), Some(last), Some(at)) = (
        state.step_index_of(side),
        state.last_step_index_of(side),
        state.step_of(side),
    ) else {
        ui.label(RichText::new(no_operators_of(side)).color(tokens::TEXT_3));
        return;
    };
    let moving = state.moving_sides().contains(&side);
    let ticks = ticks(state, side, last);
    let pages = page_marks(state, side);
    let name = track_name(side);
    // Both rows keep the room of the wider position, so the two tracks line up.
    let room = [Side::A, Side::B]
        .map(|s| position_room(ui, state.op_total_of(s), page_count_of(state, s)))
        .into_iter()
        .fold(0.0, f32::max);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let ink = if moving { tokens::ACCENT } else { tokens::TEXT_3 };
        let from = ui.cursor().min.x;
        ui.label(
            RichText::new(side_letter(side))
                .font(fonts::mono_medium(tokens::mono::LARGE))
                .color(ink),
        );
        position(ui, total, index + 1, at);
        let used = ui.cursor().min.x - from;
        ui.add_space((room + LETTER_W - used).max(0.0));
        if let Some(picked) = StepTrack::new(index, last)
            .ticks(&ticks)
            .pages(&pages)
            .name(&name)
            .height(SIDE_TRACK_H)
            .show(ui)
        {
            *act = Some(Act::Index(side, picked));
        }
    });
}

/// Room for a side's letter and the space after it, before its position.
const LETTER_W: f32 = 16.0;

/// The number of pages of `side`'s document.
fn page_count_of(state: &AppState, side: Side) -> PageIx {
    let count = state.doc_of(side).map_or(0, |doc| doc.page_count());
    PageIx::try_from(count).unwrap_or(PageIx::MAX)
}

/// The marks of `side`'s track, at paint-order positions of its whole document: a dim tick per
/// operator that paints nothing and a red one per operator that paints untagged content. The
/// red ones are the open document's checks, so B's track has none.
fn ticks(state: &mut AppState, side: Side, last: u32) -> Vec<Tick> {
    if last >= MAX_MARKED {
        return Vec::new();
    }
    let flagged = side == Side::A;
    let mut ticks = Vec::new();
    for page in 0..page_count_of(state, side) {
        let Some(doc) = state.doc_of(side) else {
            break;
        };
        let (Some(start), Some(page_last)) = (
            doc.paint_order_index(OpPosition::new(page, 0)),
            state.last_op_of(side, page),
        ) else {
            continue;
        };
        ticks.extend(
            (0..=page_last)
                .filter(|ix| doc.is_state_only(page, *ix))
                .map(|ix| Tick {
                    ix: start + ix,
                    kind: TickKind::StateOnly,
                }),
        );
        if !flagged {
            continue;
        }
        if let Some(stats) = state.page_stats(page) {
            ticks.extend(stats.coverage.untagged_ops.iter().map(|&ix| Tick {
                ix: start + ix,
                kind: TickKind::Flagged,
            }));
        }
    }
    ticks
}

/// Where each page starts on `side`'s track, for a document of more than one page that has
/// operators.
fn page_marks(state: &AppState, side: Side) -> Vec<PageMark> {
    let Some(doc) = state.doc_of(side) else {
        return Vec::new();
    };
    let pages = page_count_of(state, side);
    if pages < 2 {
        return Vec::new();
    }
    (0..pages)
        .filter_map(|page| {
            let ix = doc.paint_order_index(OpPosition::new(page, 0))?;
            Some(PageMark { ix, page })
        })
        .collect()
}

/// The cards around `at`, `side`'s step, all on its page.
fn cards(state: &AppState, side: Side, at: OpPosition) -> Vec<Card> {
    let Some(captured) = state.doc_of(side).and_then(|doc| doc.captured(at.page)) else {
        return Vec::new();
    };
    let last = captured.ops.last().map_or(0, |op| op.ix);
    (at.ix.saturating_sub(CARDS_BEFORE)..=(at.ix + CARDS_AFTER).min(last))
        .filter_map(|ix| {
            let op = captured.ops.get(usize_from_u32(ix)).filter(|op| op.ix == ix)?;
            let text = text_of(captured, op);
            Some(Card {
                ix,
                operator: op.operator.clone(),
                note: explain::operator_with_text(&op.operator, &op.operands, text.as_deref()),
            })
        })
        .collect()
}

/// The buttons, the position when `with_position` (a comparison has one per side, over its
/// track), then the switches when they fit; returns whether they did.
fn controls(ui: &mut Ui, state: &AppState, with_position: bool, act: &mut Option<Act>) -> bool {
    let view = &state.canvas.view;
    let can_back = state.can_step(false);
    let can_forward = state.can_step(true);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_enabled_ui(state.can_step_to_page_edge(false), |ui| {
            let start = ToolButton::new(PAGE_START_LABEL)
                .icon(Icon::StepBack)
                .icon_only(true)
                .show(ui);
            if start.clicked() {
                *act = Some(Act::PageEdge(false));
            }
            let hint = page_edge_hint(false, state.page_edge_crosses(false));
            tooltip::with_shortcut(start, &hint, "Home");
        });
        ui.add_enabled_ui(can_back, |ui| {
            let back = ToolButton::new(PREVIOUS_LABEL)
                .icon(Icon::ChevronLeft)
                .icon_only(true)
                .show(ui);
            if back.clicked() {
                *act = Some(Act::Next(false));
            }
            tooltip::with_shortcut(back, "Previous operator", "←");
        });
        if play_button(ui, view.playing).clicked() {
            *act = Some(Act::Play);
        }
        ui.add_enabled_ui(can_forward, |ui| {
            let forward = ToolButton::new(NEXT_LABEL)
                .icon(Icon::ChevronRight)
                .icon_only(true)
                .show(ui);
            if forward.clicked() {
                *act = Some(Act::Next(true));
            }
            tooltip::with_shortcut(forward, "Next operator", "→");
        });
        ui.add_enabled_ui(state.can_step_to_page_edge(true), |ui| {
            let end = ToolButton::new(PAGE_END_LABEL)
                .icon(Icon::StepForward)
                .icon_only(true)
                .show(ui);
            if end.clicked() {
                *act = Some(Act::PageEdge(true));
            }
            let hint = page_edge_hint(true, state.page_edge_crosses(true));
            tooltip::with_shortcut(end, &hint, "End");
        });
        ui.add_space(10.0);
        if with_position {
            let count = state.step_index().map_or(0, |index| index + 1);
            let from = ui.cursor().min.x;
            position(ui, state.op_total(), count, view.step);
            // Keep the widest position's room, so the switches do not move as the stepper does.
            let used = ui.cursor().min.x - from;
            let room = position_room(ui, state.op_total(), page_count_of(state, Side::A));
            ui.add_space((room - used).max(0.0));
        }
        // The switches go at the end of the row, their labels shortened when the full ones do
        // not fit after the position; when neither fits they go on a row of their own: they
        // never run over the position.
        let room = ui.available_width() - 12.0;
        let labels = [Labels::Full, Labels::Short]
            .into_iter()
            .find(|labels| switches_width(ui, state, *labels) <= room);
        if let Some(labels) = labels {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                switches(ui, state, labels, act);
            });
        }
        labels.is_some()
    })
    .inner
}

/// Which labels the switches show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Labels {
    /// Their names.
    Full,
    /// [`SHORT_LABELS`]; the names stay their accessible names and tooltips.
    Short,
}

/// The switches' names, in the order they are drawn right to left: skip, follow, unpainted.
const NAMES: [&str; 3] = [SKIP_LABEL, FOLLOW_LABEL, UNPAINTED_LABEL];

/// What the switches show where their names do not fit: skip, follow, unpainted.
pub const SHORT_LABELS: [&str; 3] = ["Skip state-only", "Follow", "Unpainted"];

/// What each switch does, in its tooltip, in the order of [`NAMES`].
const HINTS: [Option<&str>; 3] = [None, Some(FOLLOW_HINT), Some(UNPAINTED_HINT)];

/// The width the switches take with `labels`, a comparison's *Moves* switch included.
fn switches_width(ui: &Ui, state: &AppState, labels: Labels) -> f32 {
    let shown = if labels == Labels::Full {
        NAMES
    } else {
        SHORT_LABELS
    };
    let switches: f32 = shown.iter().map(|label| switch_width(ui, label)).sum::<f32>() + 2.0 * 8.0;
    let side = if state.in_diff() {
        12.0 + segmented_mini_width(ui, &moves_segments())
    } else {
        0.0
    };
    // The spacing between the items of the row, one per item.
    switches + side + ui.spacing().item_spacing.x * 4.0
}

/// The segments of a comparison's *Moves* switch, backwards: the row it is in runs right to
/// left, so they read A, Both, B.
fn moves_segments() -> [Segment<'static, Stepping>; 3] {
    [
        Segment::new(Stepping::B, "B"),
        Segment::new(Stepping::Both, "Both"),
        Segment::new(Stepping::A, "A"),
    ]
}

/// The switches, right to left, and before them a comparison's *Moves* switch.
fn switches(ui: &mut Ui, state: &AppState, labels: Labels, act: &mut Option<Act>) {
    let view = &state.canvas.view;
    let mut values = [view.skip_state_only, view.follow_step, view.unpainted];
    for (n, name) in NAMES.iter().enumerate() {
        if n > 0 {
            ui.add_space(8.0);
        }
        let label = if labels == Labels::Full {
            name
        } else {
            &SHORT_LABELS[n]
        };
        let response = switch_named(ui, &mut values[n], label, name);
        let changed = response.changed();
        match (HINTS[n], labels) {
            (Some(hint), _) => {
                tooltip::text(response, hint);
            }
            (None, Labels::Short) => {
                tooltip::text(response, *name);
            }
            (None, Labels::Full) => {}
        }
        if changed {
            *act = Some(match n {
                0 => Act::Skip(values[n]),
                1 => Act::Follow(values[n]),
                _ => Act::Unpainted(values[n]),
            });
        }
    }
    if let Some(diff) = state.diff.as_ref() {
        ui.add_space(12.0);
        let mut stepping = diff.stepping;
        let toggle = ui
            .scope(|ui| segmented_mini(ui, &mut stepping, &moves_segments()))
            .response;
        if stepping != diff.stepping {
            *act = Some(Act::Moves(stepping));
        }
        tooltip::named(toggle, MOVES_LABEL, MOVES_HINT, None);
    }
}

/// `211 / 1120 ops` (the count large, the rest dim), then where that is: `page 3 · op #42`.
fn position(ui: &mut Ui, total: u32, count: u32, at: OpPosition) {
    let (count_job, at_text) = position_parts(total, count, at);
    ui.label(count_job);
    ui.add_space(4.0);
    ui.label(at_text);
}

/// The two parts of [`position`]: the count and where it is.
fn position_parts(total: u32, count: u32, at: OpPosition) -> (LayoutJob, RichText) {
    let mut job = LayoutJob::default();
    let big = egui::TextFormat::simple(fonts::mono_medium(tokens::mono::LARGE + 2.0), tokens::TEXT);
    let dim = egui::TextFormat::simple(fonts::mono(tokens::mono::LARGE), tokens::TEXT_3);
    job.append(&count.to_string(), 0.0, big);
    job.append(&format!(" / {total} ops"), 0.0, dim);
    let at = RichText::new(at_text(at))
        .font(fonts::mono(tokens::mono::LARGE))
        .color(tokens::TEXT_2);
    (job, at)
}

/// The widest [`position`] of a document of `total` operators over `pages` pages: the count at
/// its largest, the last page and an operator number as long as the total. The row keeps this
/// room, so it does not change its layout as the stepper moves.
fn position_room(ui: &Ui, total: u32, pages: PageIx) -> f32 {
    let widest = OpPosition::new(pages.saturating_sub(1), total);
    let (job, at) = position_parts(total, total, widest);
    let painter = ui.painter();
    let count = painter.layout_job(job).size().x;
    let at = painter
        .layout_no_wrap(
            at.text().to_owned(),
            fonts::mono(tokens::mono::LARGE),
            tokens::TEXT_2,
        )
        .size()
        .x;
    count + 4.0 + at + 2.0 * ui.spacing().item_spacing.x
}

/// The round accent button: a triangle to play, two bars to pause.
fn play_button(ui: &mut Ui, playing: bool) -> egui::Response {
    let label = if playing { PAUSE_LABEL } else { PLAY_LABEL };
    let (rect, response) = ui.allocate_exact_size(vec2(PLAY_SIZE, PLAY_SIZE), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    let fill = if response.hovered() {
        tokens::ACCENT.gamma_multiply(0.22)
    } else {
        tokens::ACCENT_DIM
    };
    painter.circle(
        rect.center(),
        PLAY_SIZE / 2.0 - 1.0,
        fill,
        Stroke::new(1.5, tokens::ACCENT),
    );
    let c = rect.center();
    if playing {
        for dx in [-3.5, 3.5] {
            painter.rect_filled(
                Rect::from_center_size(pos2(c.x + dx, c.y), vec2(3.0, 11.0)),
                1.0,
                tokens::ACCENT,
            );
        }
    } else {
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(c.x - 3.5, c.y - 6.0),
                pos2(c.x - 3.5, c.y + 6.0),
                pos2(c.x + 6.5, c.y),
            ],
            tokens::ACCENT,
            Stroke::NONE,
        ));
    }
    // The button already has an accent outline: the ring stands off it.
    focus::ring(ui, &response, rect.expand(3.0), PLAY_SIZE / 2.0 + 3.0);
    tooltip::with_shortcut(response, label, "space")
}

/// The cards, one slot each: the current operator always has the fifth slot, so cards do not
/// jump when stepping; near the ends the slots outside the page stay empty.
fn card_row(ui: &mut Ui, cards: &[Card], step: u32, act: &mut Option<Act>) {
    let slots = CARDS_BEFORE + 1 + CARDS_AFTER;
    let width = ((ui.available_width() - GAP * f32_from_u32(slots - 1)) / f32_from_u32(slots)).max(40.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD_H), Sense::hover());
    let first = i64::from(step) - i64::from(CARDS_BEFORE);
    for card in cards {
        let slot = i64::from(card.ix) - first;
        let x = row.min.x + f32_from_i64(slot) * (width + GAP);
        let rect = Rect::from_min_size(pos2(x, row.min.y), vec2(width, CARD_H));
        if card_ui(ui, rect, card, card.ix == step, card.ix > step) {
            *act = Some(Act::To(card.ix));
        }
    }
}

fn card_ui(ui: &mut Ui, rect: Rect, card: &Card, current: bool, future: bool) -> bool {
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("paint-card", card.ix)),
        Sense::click(),
    );
    let name = card_label(card.ix, &card.operator);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, current, name.clone()));
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(&card.note);
    let dim = if future { 0.5 } else { 1.0 };
    let painter = ui.painter();
    let (fill, stroke) = if current {
        (tokens::ACCENT_DIM, Stroke::new(1.5, tokens::ACCENT))
    } else if response.hovered() {
        (tokens::SURFACE_3, Stroke::new(1.0, tokens::BORDER_STRONG))
    } else {
        (tokens::SURFACE_2, Stroke::new(1.0, tokens::BORDER))
    };
    painter.rect(
        rect,
        tokens::RADIUS_MD,
        fill.gamma_multiply(if current { 1.0 } else { dim }),
        Stroke::new(
            stroke.width,
            stroke.color.gamma_multiply(if current { 1.0 } else { dim }),
        ),
        StrokeKind::Inside,
    );
    focus::ring(ui, &response, rect, tokens::RADIUS_MD);
    let ink = |color: Color32| color.gamma_multiply(dim);
    let top = rect.min + vec2(8.0, 7.0);
    let operator_ink = if current {
        tokens::ACCENT
    } else {
        ink(tokens::TEXT)
    };
    painter.text(
        top,
        egui::Align2::LEFT_TOP,
        &card.operator,
        fonts::mono_medium(tokens::mono::LARGE),
        operator_ink,
    );
    painter.text(
        pos2(rect.max.x - 8.0, top.y + 1.0),
        egui::Align2::RIGHT_TOP,
        format!("#{}", card.ix),
        fonts::mono(tokens::mono::SMALL),
        ink(tokens::TEXT_3),
    );
    let mut job = LayoutJob::simple(
        card.note.clone(),
        fonts::ui(tokens::text::SMALL),
        ink(tokens::TEXT_3),
        rect.width() - 16.0,
    );
    job.wrap.max_rows = 2;
    job.wrap.break_anywhere = false;
    let galley = painter.layout_job(job);
    painter.galley(rect.min + vec2(8.0, 25.0), galley, ink(tokens::TEXT_3));
    response.clicked()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::drawer::tests::bounds;
    use crate::test_support::install_two_overlapping_pages;

    #[test]
    fn the_marks_of_later_pages_sit_at_their_place_in_the_whole_document() {
        let mut state = AppState::default();
        install_two_overlapping_pages(&mut state);
        state.set_stepper(true);
        let last = state.last_step_index().unwrap();

        let mut marks = ticks(&mut state, Side::A, last);
        marks.sort_by_key(|t| (t.ix, t.kind == TickKind::Flagged));
        let by_kind = |kind| {
            marks
                .iter()
                .filter(|t| t.kind == kind)
                .map(|t| t.ix)
                .collect::<Vec<_>>()
        };

        // Page 1 runs 4 operators, so page 2's operators 0..6 are positions 4..10.
        assert_eq!(last, 9);
        assert_eq!(by_kind(TickKind::StateOnly), [0, 1, 2, 4, 5, 7, 8]);
        assert_eq!(by_kind(TickKind::Flagged), [3, 6, 9], "every fill is untagged");
        // smoke: each mark is the operator at that place of the document
        let doc = &state.document.as_ref().unwrap().doc;
        for tick in &marks {
            let at = doc.op_at(tick.ix).unwrap();
            assert_eq!(
                doc.is_state_only(at.page, at.ix),
                tick.kind == TickKind::StateOnly,
                "{tick:?} -> {at:?}"
            );
        }
    }

    #[test]
    fn a_summary_of_exactly_28_characters_is_kept_whole() {
        // Operator 3 of the first page of `images`, made a `Do` of a name that brings the line
        // to 28 characters: `#3 Do ` and 22 more.
        let doc = crate::test_support::fixture("images");
        let captured = doc.captured(0).unwrap();
        let mut op = captured.ops[3].clone();
        op.operator = "Do".to_owned();
        op.first_item = None;
        op.operands = vec!["/ImageWithALongName123".to_owned()];

        assert_eq!(summary(captured, &op), "#3 Do /ImageWithALongName123");
        assert_eq!(summary(captured, &op).chars().count(), 28);
        // Smoke: one character more and it is cut to 27 and a `…`.
        op.operands = vec!["/ImageWithALongName1234".to_owned()];
        assert_eq!(summary(captured, &op), "#3 Do /ImageWithALongName12…");
    }

    #[test]
    fn a_document_of_the_most_marked_operators_has_no_marks() {
        // The two pages run 10 operators; the track is asked as if the last were MAX_MARKED.
        let mut state = AppState::default();
        install_two_overlapping_pages(&mut state);
        state.set_stepper(true);

        assert_eq!(ticks(&mut state, Side::A, MAX_MARKED), []);
        // Smoke: one fewer and the marks are there.
        assert_eq!(ticks(&mut state, Side::A, MAX_MARKED - 1).len(), 10);
    }

    /// What `draw` paints in a frame `width` wide at the origin, every tooltip shown, the
    /// keyboard focus on the widget whose id `draw` returns (if any): the shapes and the
    /// accessible nodes of the last of four frames.
    fn drawn(
        state: &mut AppState,
        width: f32,
        draw: impl FnMut(&mut Ui, &mut AppState) -> Option<egui::Id>,
    ) -> (Vec<egui::Shape>, Vec<egui::accesskit::Node>) {
        drawn_in(state, vec2(width, 300.0), draw)
    }

    /// [`drawn`] in a frame of `size`.
    fn drawn_in(
        state: &mut AppState,
        size: egui::Vec2,
        mut draw: impl FnMut(&mut Ui, &mut AppState) -> Option<egui::Id>,
    ) -> (Vec<egui::Shape>, Vec<egui::accesskit::Node>) {
        let ctx = crate::drawer::tests::context();
        ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
        let mut last = (Vec::new(), Vec::new());
        for _ in 0..4 {
            let (shapes, nodes, focus) =
                crate::drawer::tests::frame(&ctx, size, Vec::new(), |ui| draw(ui, state));
            if let Some(id) = focus {
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
            last = (shapes, nodes);
        }
        last
    }

    /// The node named `name`: its role, whether it is disabled, and its bounds.
    fn node<'a>(nodes: &'a [egui::accesskit::Node], name: &str) -> &'a egui::accesskit::Node {
        let found: Vec<_> = nodes.iter().filter(|node| node.label() == Some(name)).collect();
        assert_eq!(found.len(), 1, "one node named {name}");
        found[0]
    }

    /// What the texts among `shapes` say.
    fn texts(shapes: &[egui::Shape]) -> Vec<String> {
        crate::drawer::tests::texts(shapes)
            .into_iter()
            .map(|(text, ..)| text)
            .collect()
    }

    #[test]
    fn the_pause_button_is_two_bars_either_side_of_its_centre_and_its_ring_stands_off_it() {
        // The button, playing, with the keyboard focus on it.
        let mut state = AppState::default();

        let (shapes, nodes) = drawn(&mut state, 200.0, |ui, _| Some(play_button(ui, true).id));

        let button = node(&nodes, PAUSE_LABEL);
        assert_eq!(
            (button.role(), button.is_disabled()),
            (egui::accesskit::Role::Button, false)
        );
        let at = bounds(button);
        let c = at.center();
        let mut bars: Vec<Rect> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect) if rect.fill == tokens::ACCENT => Some(rect.rect),
                _ => None,
            })
            .collect();
        // The order they are painted in shows nowhere.
        bars.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        assert_eq!(
            bars,
            [-3.5, 3.5].map(|dx| Rect::from_center_size(pos2(c.x + dx, c.y), vec2(3.0, 11.0)))
        );
        // The ring: 3 off the button and RING_GAP more, its corners as round.
        let rings: Vec<(Rect, egui::CornerRadius)> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect)
                    if rect.stroke.color == tokens::ACCENT && rect.fill == egui::Color32::TRANSPARENT =>
                {
                    Some((rect.rect, rect.corner_radius))
                }
                _ => None,
            })
            .collect();
        let (ring, radius) = focus::ring_rect(at.expand(3.0), PLAY_SIZE / 2.0 + 3.0);
        assert_eq!(rings, [(ring, egui::CornerRadius::from(radius))]);
        // Smoke: paused, it is the Play button, a triangle and no bars.
        let (shapes, nodes) = drawn(&mut state, 200.0, |ui, _| {
            let _ = play_button(ui, false);
            None
        });
        assert!(!node(&nodes, PLAY_LABEL).is_disabled());
        assert!(
            !shapes
                .iter()
                .any(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == tokens::ACCENT)),
            "{shapes:?}"
        );
    }

    #[test]
    fn a_card_is_an_enabled_button_selected_while_it_is_the_step() {
        let card = Card {
            ix: 7,
            operator: "Do".to_owned(),
            note: "Draws the image /Im1".to_owned(),
        };
        let mut state = AppState::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(120.0, CARD_H));

        let (_, nodes) = drawn(&mut state, 200.0, |ui, _| {
            let _ = card_ui(ui, rect, &card, true, false);
            None
        });

        let found = node(&nodes, &card_label(7, "Do"));
        assert_eq!(
            (found.role(), found.is_disabled(), found.toggled()),
            (
                egui::accesskit::Role::Button,
                false,
                Some(egui::accesskit::Toggled::True)
            )
        );
        // Smoke: a card that is not the step is not selected.
        let (_, nodes) = drawn(&mut state, 200.0, |ui, _| {
            let _ = card_ui(ui, rect, &card, false, true);
            None
        });
        assert_eq!(
            node(&nodes, &card_label(7, "Do")).toggled(),
            Some(egui::accesskit::Toggled::False)
        );
    }

    #[test]
    fn at_the_first_operator_of_a_later_page_the_edge_buttons_say_where_they_go() {
        // Two pages of 4 and 6 operators; the stepper is on the first operator of page 2
        // (position 4): Page start goes back to page 1, Page end stays on page 2.
        let mut state = AppState::default();
        install_two_overlapping_pages(&mut state);
        state.set_stepper(true);
        state.step_to_index(4);

        let (shapes, nodes) = drawn(&mut state, 1400.0, |ui, state| {
            let _ = controls(ui, state, true, &mut None);
            None
        });

        let tips: Vec<String> = texts(&shapes)
            .into_iter()
            .filter(|text| text.starts_with("Page "))
            .collect();
        assert_eq!(tips, [page_edge_hint(false, true), page_edge_hint(true, false)]);
        assert_eq!(tips, ["Page start (previous page)", "Page end"]);
        let enabled = |nodes: &[egui::accesskit::Node]| {
            [PAGE_START_LABEL, PREVIOUS_LABEL, NEXT_LABEL, PAGE_END_LABEL]
                .map(|name| !node(nodes, name).is_disabled())
        };
        assert_eq!(enabled(&nodes), [true, true, true, true]);
        // Smoke: on the very first operator there is nothing before it.
        state.step_to_index(0);
        let (shapes, nodes) = drawn(&mut state, 1400.0, |ui, state| {
            let _ = controls(ui, state, true, &mut None);
            None
        });
        assert_eq!(enabled(&nodes), [false, false, true, true]);
        assert!(
            texts(&shapes).contains(&"Page end".to_owned()),
            "{:?}",
            texts(&shapes)
        );
    }

    /// How the stepper's row lays out `width` wide: which labels the switches show (`None` when
    /// they went to a row of their own), where the row's content left of them ends, and where
    /// the leftmost of them (the *Moves* switch in a comparison) starts.
    fn switch_row(state: &mut AppState, width: f32) -> (Option<Labels>, f32, f32) {
        let comparing = state.in_diff();
        let mut room = 0.0;
        let mut fit = false;
        let (shapes, nodes) = drawn(state, width, |ui, state| {
            room = position_room(ui, state.op_total(), page_count_of(state, Side::A));
            fit = controls(ui, state, !comparing, &mut None);
            None
        });
        let shown = texts(&shapes);
        let labels = fit.then(|| {
            if shown.iter().any(|text| text == FOLLOW_LABEL) {
                Labels::Full
            } else {
                Labels::Short
            }
        });
        let ends = if comparing {
            // The buttons, the space between items and the 10 points after them.
            bounds(node(&nodes, PAGE_END_LABEL)).max.x + 6.0 + 10.0
        } else {
            // The position keeps the room of the widest one.
            let count = nodes
                .iter()
                .find(|node| {
                    node.value()
                        .is_some_and(|v| v.contains(" / ") && v.ends_with(" ops"))
                })
                .unwrap();
            bounds(count).min.x + room
        };
        let leftmost = nodes
            .iter()
            .filter(|node| {
                node.role() == egui::accesskit::Role::Switch
                    || ["A", "Both", "B"].contains(&node.label().unwrap_or_default())
            })
            .map(|node| bounds(node).min.x)
            .fold(f32::INFINITY, f32::min);
        (labels, ends, leftmost)
    }

    /// Every width from `from` to `to` where the switches share the row but come within 12
    /// points of what is left of them; and which labels were seen.
    fn crowded(state: &mut AppState, widths: std::ops::Range<u16>) -> (Vec<(u16, f32)>, Vec<Option<Labels>>) {
        let mut crowded = Vec::new();
        let mut seen = Vec::new();
        for width in widths {
            let (labels, ends, leftmost) = switch_row(state, f32::from(width));
            if labels.is_some() && leftmost - ends < 12.0 {
                crowded.push((width, leftmost - ends));
            }
            if !seen.contains(&labels) {
                seen.push(labels);
            }
        }
        (crowded, seen)
    }

    #[test]
    fn the_switches_share_the_row_only_with_12_points_to_spare_after_the_position() {
        // Two pages of 4 and 6 operators, the stepper on. From too narrow for the switches to
        // roomy enough for their full names, a point at a time.
        let mut state = AppState::default();
        install_two_overlapping_pages(&mut state);
        state.set_stepper(true);

        let (crowded, seen) = crowded(&mut state, 400..1000);

        assert_eq!(crowded, []);
        // Smoke: the sweep went through every arrangement, narrowest first.
        assert_eq!(seen, [None, Some(Labels::Short), Some(Labels::Full)]);
    }

    #[test]
    fn in_a_comparison_the_moves_switch_keeps_the_same_room_after_the_buttons() {
        // The two pages compared with themselves: the row has no position, and the Moves switch
        // left of the others.
        let mut state = AppState::default();
        install_two_overlapping_pages(&mut state);
        let b = pdfxray_core::Document::from_bytes(
            "b.pdf",
            pdfxray_fixtures::paint_pages::two_overlapping_pages().unwrap(),
        )
        .unwrap();
        state.install_b(b, std::path::Path::new("b.pdf"), std::time::Duration::ZERO);
        state.set_stepper(true);
        assert!(state.in_diff());

        let (crowded, seen) = crowded(&mut state, 300..900);

        assert_eq!(crowded, []);
        // Smoke: as alone, every arrangement was seen.
        assert_eq!(seen, [None, Some(Labels::Short), Some(Labels::Full)]);
    }

    #[test]
    fn the_full_names_are_used_when_they_fill_the_room_exactly() {
        // Two pages of 4 and 6 operators, the stepper on. The row is made exactly as wide as
        // the position's end, the 12 points and the full switches' width.
        let mut state = AppState::default();
        install_two_overlapping_pages(&mut state);
        state.set_stepper(true);
        let (_, ends, _) = switch_row(&mut state, 1400.0);
        let mut full = 0.0;
        let _ = drawn(&mut state, 1400.0, |ui, state| {
            full = switches_width(ui, state, Labels::Full);
            None
        });

        let (labels, ..) = switch_row(&mut state, ends + 12.0 + full);

        assert_eq!(labels, Some(Labels::Full));
        // Smoke: a point less and they are short.
        let (labels, ..) = switch_row(&mut state, ends + 12.0 + full - 1.0);
        assert_eq!(labels, Some(Labels::Short));
    }

    /// `two_overlapping_pages` open and compared with `b`, the stepper on.
    fn comparing(b: pdfxray_core::Document) -> AppState {
        let mut state = AppState::default();
        install_two_overlapping_pages(&mut state);
        state.install_b(b, std::path::Path::new("b.pdf"), std::time::Duration::ZERO);
        state.set_stepper(true);
        state
    }

    fn two_pages() -> pdfxray_core::Document {
        pdfxray_core::Document::from_bytes(
            "b.pdf",
            pdfxray_fixtures::paint_pages::two_overlapping_pages().unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn the_cards_are_of_the_lead_side_while_the_selected_side_has_no_step() {
        // B is `encrypted-stub`, which the engine cannot read: it has no operators, so no step.
        // A page of B is selected.
        let mut state = comparing(crate::test_support::fixture("encrypted-stub"));
        state.select_in(Side::B, pdfxray_core::NodeId::Page(0));

        assert_eq!(
            (state.selection.side(), state.step_of(Side::B), card_side(&state)),
            (Side::B, None, Side::A)
        );
        // Smoke: a B with operators of its own has the cards once its page is selected.
        let mut state = comparing(two_pages());
        state.select_in(Side::B, pdfxray_core::NodeId::Page(0));
        assert_eq!(card_side(&state), Side::B);
    }

    /// The names of the cards `ui` shows for `state` in a frame of `size`, and the top of the
    /// first.
    fn cards_shown(state: &mut AppState, size: egui::Vec2) -> (Vec<String>, Option<f32>) {
        let (_, nodes) = drawn_in(state, size, |ui, state| {
            super::ui(ui, state);
            None
        });
        let cards: Vec<&egui::accesskit::Node> = nodes
            .iter()
            .filter(|node| node.label().is_some_and(|name| name.starts_with("op #")))
            .collect();
        let top = cards.first().map(|card| bounds(card).min.y);
        (
            cards
                .iter()
                .filter_map(|card| card.label().map(str::to_owned))
                .collect(),
            top,
        )
    }

    #[test]
    fn a_comparison_shows_the_cards_in_a_drawer_just_tall_enough_for_them() {
        // The two pages compared with themselves, at the first operator: two tracks, then the
        // cards when CARD_H is left under them.
        let mut state = comparing(two_pages());
        let (names, top) = cards_shown(&mut state, vec2(900.0, 600.0));
        let top = top.unwrap();

        let (exactly, _) = cards_shown(&mut state, vec2(900.0, top + CARD_H));

        assert_eq!(exactly, names);
        // Page 1's four operators, the step among them.
        assert_eq!(names.len(), 4, "{names:?}");
        // Smoke: a point shorter and they wait.
        let (short, _) = cards_shown(&mut state, vec2(900.0, top + CARD_H - 1.0));
        assert_eq!(short, Vec::<String>::new());
    }

    #[test]
    fn the_room_of_the_position_is_the_width_of_the_widest_one() {
        // A document of 120 operators over 9 pages: its widest position is the last count on
        // page 9 (one digit), drawn after a gap of the row's spacing.
        let ctx = crate::drawer::tests::context();
        let measured = |pages: PageIx| {
            let (.., widths) = crate::drawer::tests::frame(&ctx, vec2(900.0, 100.0), Vec::new(), |ui| {
                ui.horizontal(|ui| {
                    let from = ui.cursor().min.x;
                    position(ui, 120, 120, OpPosition::new(pages - 1, 120));
                    (ui.cursor().min.x - from, position_room(ui, 120, pages))
                })
                .inner
            });
            widths
        };

        let (used, room) = measured(9);

        assert!(
            (room - used).abs() < 0.01,
            "room {room}, the widest position takes {used}"
        );
        // Smoke: a tenth page adds a digit to the widest position, and to its room.
        let (used_ten, room_ten) = measured(10);
        assert!(
            (room_ten - used_ten).abs() < 0.01,
            "room {room_ten} vs {used_ten}"
        );
        assert!(room_ten > room, "{room_ten} vs {room}");
    }
}
