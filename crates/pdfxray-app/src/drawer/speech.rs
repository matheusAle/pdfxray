//! The Speech tab: what a screen reader announces, as a transcript.
//!
//! One row per announcement of the document, grouped by page: its number, a chip in the role's
//! colour, the announced text and small chips for what is special about it (the text comes from
//! `/Alt`, the language changes, the table headers read with a cell, a footnote link, a link
//! target). The reader is picked at the top: the spec-neutral structure reading or one of the
//! viewer approximations, which say so and list in a tooltip how they differ and on what
//! evidence. *Show skipped* adds what is not announced, dimmed, with the reason.
//!
//! Resting on a row previews its node on the canvas; a click selects it and takes the canvas
//! there. A node selected elsewhere highlights its row and scrolls the transcript to it.

use std::fmt::Write as _;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align, Label, Layout, Rect, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
};
use egui::{pos2, vec2};
use pdfxray_core::numeric::f32_from_usize;
use pdfxray_core::{
    LinkTarget, NodeId, NoteRole, PageIx, SkipReason, SpeechItem, SpeechPreset, Substitution,
};

use super::table;
use crate::components::{Chip, Segment, segmented, switch, tooltip};
use crate::roles::role_color;
use crate::state::{AppState, SpeechData};
use crate::theme::{fonts, tokens};

/// The label of the chip that says the reader is modelled, not recorded.
pub const APPROXIMATION_LABEL: &str = "approximation";

/// The name of the switch that lists what is not announced.
pub const SHOW_SKIPPED_LABEL: &str = "Show skipped";

/// Shown when the reader announces nothing.
pub const NOTHING_ANNOUNCED: &str = "Nothing is announced under this reader.";

/// Added when the file has no structure tree, which most readers need.
pub const UNTAGGED_NOTE: &str = "The file has no structure tree.";

/// The last line of the tooltip of an approximation.
pub const NOT_RECORDED: &str =
    "Built from public documentation and source code. Not recorded from a screen reader.";

/// The chip of a row whose item is not announced is dimmed to this share of its colour.
const DIM: f32 = 0.45;

const NUMBER_W: f32 = 34.0;
const CHIP_W: f32 = 72.0;
const PAD: f32 = 8.0;
const FLAG_H: f32 = 16.0;
/// Width of the `+n` chip that stands for the flags that did not fit.
const MORE_W: f32 = 26.0;
/// Space between two chips at the right end of a row.
const FLAG_GAP: f32 = 4.0;
/// Room the announced text keeps before flags take the rest of the row.
const TEXT_MIN_W: f32 = 140.0;
/// Header cells named on a row before the rest are counted.
const HEADERS_SHOWN: usize = 3;
/// Characters of a header cell's text on a chip.
const HEADER_CHARS: usize = 18;

/// The short name of a reader, for the picker and the header note.
pub const fn preset_title(preset: SpeechPreset) -> &'static str {
    match preset {
        SpeechPreset::Structure => "Structure (spec)",
        SpeechPreset::AcrobatWindows => "Acrobat (NVDA/JAWS)",
        SpeechPreset::FirefoxPdfJs => "Firefox",
        SpeechPreset::ChromiumDefault => "Chrome/Edge",
    }
}

/// The note at the right end of the tab bar while the transcript shows:
/// `Acrobat (NVDA/JAWS) · approximation · 42 spoken · 6 skipped`. Nothing until the document has
/// been read for the reader.
pub fn header_note(state: &AppState) -> Option<String> {
    notes(state).map(|(full, _)| full)
}

/// The note and the shorter one the tab bar falls back to when the tabs leave too little room:
/// without the name of the reader, which the picker shows anyway.
pub fn header_notes(state: &AppState) -> Vec<String> {
    notes(state)
        .map(|(full, short)| vec![full, short])
        .unwrap_or_default()
}

fn notes(state: &AppState) -> Option<(String, String)> {
    let preset = state.drawer.speech.preset;
    let data = state.speech_if_read(preset)?;
    let mut parts = Vec::new();
    if preset.is_approximation() {
        parts.push(APPROXIMATION_LABEL.to_owned());
    }
    parts.push(format!("{} spoken", data.spoken));
    parts.push(format!("{} skipped", data.skipped));
    let short = parts.join(" · ");
    Some((format!("{} · {short}", preset_title(preset)), short))
}

/// Why `item` is not announced, in words: `artifact`, `Private`, `hidden by Alt on Sect`, `empty`.
/// `None` for an item that is announced.
pub fn skip_text(data: &SpeechData, item: &SpeechItem) -> Option<String> {
    Some(match item.skipped.as_ref()? {
        SkipReason::Artifact => "artifact".to_owned(),
        SkipReason::Private => "Private".to_owned(),
        SkipReason::Empty => "empty".to_owned(),
        SkipReason::CoveredBy(by) => {
            let cover = data.item_of(by);
            let how = cover
                .and_then(|cover| cover.substituted_by)
                .map_or("a replacement", |by| substitution_text(by));
            let role = cover.map_or("an element", |cover| cover.declared_role.as_str());
            format!("hidden by {how} on {role}")
        }
    })
}

const fn substitution_text(by: Substitution) -> &'static str {
    match by {
        Substitution::Alt => "Alt",
        Substitution::ActualText => "ActualText",
        Substitution::Expansion => "Expansion",
    }
}

/// The chips of a row, left to right: the substitution, the language change, the table headers
/// the cell is read with, the footnote link and the link target.
pub fn flags(data: &SpeechData, item: &SpeechItem) -> Vec<String> {
    let mut flags = Vec::new();
    if let Some(by) = item.substituted_by {
        flags.push(substitution_text(by).to_owned());
    }
    if item.also_actual_text.is_some() {
        flags.push("also ActualText".to_owned());
    }
    if let Some(change) = &item.lang_change {
        flags.push(format!("lang: {}", change.to.as_deref().unwrap_or("unknown")));
    }
    if let Some(cell) = &item.cell {
        flags.extend(cell.headers.iter().take(HEADERS_SHOWN).map(|header| {
            let name = data.item_of(&header.cell).map_or("", |h| h.text.as_str());
            format!("header: {}", shorten(name, HEADER_CHARS))
        }));
        if cell.headers.len() > HEADERS_SHOWN {
            flags.push(format!("+{}", cell.headers.len() - HEADERS_SHOWN));
        }
    }
    if let Some(note) = &item.note {
        let arrow = match note.role {
            NoteRole::Reference => "↗",
            NoteRole::Note => "↙",
        };
        flags.push(format!("note {arrow} {} apart", note.items_apart));
    }
    if let Some(link) = &item.link {
        flags.push(match &link.target {
            Some(LinkTarget::Uri(uri)) => format!("link → {uri}"),
            Some(LinkTarget::Page(page)) => format!("link → p{}", page + 1),
            Some(LinkTarget::Other(other)) => format!("link → {other}"),
            None => link.subtype.to_lowercase(),
        });
    }
    if item.invisible {
        flags.push("invisible".to_owned());
    }
    flags
}

/// `text`, or its first `max` characters and a `…`.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        text.chars().take(max).chain(std::iter::once('…')).collect()
    }
}

/// What a row shows for the announced text: the text, or `(no name)` for an item that has none.
const NO_NAME: &str = "(no name)";

fn shown_text(item: &SpeechItem) -> &str {
    if item.text.is_empty() { NO_NAME } else { &item.text }
}

/// What the role chip of a row says: the role the reader announces, `text` for text it announces
/// without one, and for an item it does not announce the element's own type.
fn chip_text(item: &SpeechItem) -> &str {
    match (&item.role, item.skipped.is_some()) {
        (Some(role), _) => role,
        (None, true) if !item.declared_role.is_empty() => &item.declared_role,
        (None, true) => "—",
        (None, false) => "text",
    }
}

/// The accessible name of a row: `Item 5: Figure · Revenue chart · Alt`; an item that is not
/// announced says why: `Item 3 (not announced: hidden by Alt on Sect): P · Revenue grew…`.
pub fn row_name(data: &SpeechData, item: &SpeechItem) -> String {
    let mut name = format!("Item {}", item.index);
    if let Some(why) = skip_text(data, item) {
        let _ = write!(name, " (not announced: {why})");
    }
    let _ = write!(name, ": {} · {}", chip_text(item), shown_text(item));
    for flag in flags(data, item) {
        name.push_str(" · ");
        name.push_str(&flag);
    }
    name
}

/// The accessible name of a page separator.
pub fn page_name(page: PageIx) -> String {
    format!("Page {}", page + 1)
}

/// One line of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    /// The start of a page's items.
    Page(PageIx),
    /// An item, by its position in the order.
    Item(usize),
}

/// The lines of the list: items (the skipped ones only when asked for), a separator before the
/// first item of each page.
fn lines(data: &SpeechData, show_skipped: bool) -> Vec<Line> {
    let mut lines = Vec::with_capacity(data.order.items.len() + 1);
    let mut page = None;
    for (at, item) in data.order.items.iter().enumerate() {
        if item.skipped.is_some() && !show_skipped {
            continue;
        }
        if let Some(on) = item.page
            && page != Some(on)
        {
            page = Some(on);
            lines.push(Line::Page(on));
        }
        lines.push(Line::Item(at));
    }
    lines
}

/// True when `item` is what the selection is: its node, or the marked content it was read from.
fn is_selected(item: &SpeechItem, selection: Option<&NodeId>) -> bool {
    selection.is_some_and(|id| item.node == *id || item.marked_content.contains(id))
}

/// What the list looked like last frame, to tell what changed and where it is scrolled.
#[derive(Debug, Clone)]
struct Seen {
    /// The reader, whether skipped items are listed, and the selection.
    key: (SpeechPreset, bool, Option<NodeId>),
    /// How far the list is scrolled.
    offset: f32,
    /// How tall the part of the list in view is.
    view: f32,
}

/// Draws the tab.
pub(super) fn ui(ui: &mut Ui, state: &mut AppState) {
    let preset = controls(ui, state);
    let Some(data) = state.speech(preset) else {
        return;
    };
    if data.order.items.is_empty() {
        let tagged = state.document.as_ref().is_some_and(|loaded| loaded.tagged);
        let text = if tagged {
            NOTHING_ANNOUNCED.to_owned()
        } else {
            format!("{NOTHING_ANNOUNCED} {UNTAGGED_NOTE}")
        };
        ui.label(RichText::new(text).color(tokens::TEXT_3));
        return;
    }
    let show_skipped = state.drawer.speech.show_skipped;
    let lines = lines(&data, show_skipped);
    let selection = state.selection.primary().cloned();
    let selected_line = lines.iter().position(
        |line| matches!(line, Line::Item(at) if is_selected(&data.order.items[*at], selection.as_ref())),
    );

    let mut area = ScrollArea::vertical()
        .id_salt(("speech", preset, show_skipped))
        .auto_shrink(false);
    // The transcript follows a selection made elsewhere (and starts on it when it is opened).
    let memory = ui.make_persistent_id("speech-seen");
    let seen: Option<Seen> = ui.data(|d| d.get_temp(memory));
    let key = (preset, show_skipped, selection.clone());
    if seen.as_ref().is_none_or(|seen| seen.key != key)
        && let Some(at) = selected_line
    {
        // Line numbers are far below f32's exact integer range.
        let top = f32_from_usize(at) * super::row_pitch(ui);
        let (offset, view) = seen
            .as_ref()
            .map_or((0.0, ui.available_height()), |seen| (seen.offset, seen.view));
        if top < offset || top + tokens::ROW_H > offset + view {
            area = area.vertical_scroll_offset((top - (view - tokens::ROW_H) / 2.0).max(0.0));
        }
    }

    let mut clicked = None;
    let mut hovered = None;
    let shown = area.show_rows(ui, tokens::ROW_H, lines.len(), |ui, rows| {
        for line in &lines[rows] {
            match *line {
                Line::Page(page) => separator(ui, page),
                Line::Item(at) => {
                    let item = &data.order.items[at];
                    let selected = is_selected(item, selection.as_ref());
                    let response = item_row(ui, &data, item, selected);
                    if response.clicked() {
                        clicked = Some(at);
                    }
                    if response.hovered() {
                        hovered = Some(item.node.clone());
                    }
                }
            }
        }
    });
    let seen = Seen {
        key,
        offset: shown.state.clamped_offset().y,
        view: shown.inner_rect.height(),
    };
    ui.data_mut(|d| d.insert_temp(memory, seen));
    if hovered.is_some() {
        state.canvas.preview = hovered;
    }
    if let Some(at) = clicked {
        state.select_speech_item(&data.order.items[at]);
    }
}

/// The picker of the reader, the approximation label and the switch for skipped items. Returns
/// the reader now picked.
fn controls(ui: &mut Ui, state: &mut AppState) -> SpeechPreset {
    let mut preset = state.drawer.speech.preset;
    let mut show_skipped = state.drawer.speech.show_skipped;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let segments = SpeechPreset::ALL.map(|p| Segment::new(p, preset_title(p)));
        segmented(ui, &mut preset, &segments);
        if preset.is_approximation() {
            let chip = Chip::new(APPROXIMATION_LABEL).show(ui);
            tooltip::custom(chip, |ui| rules(ui, preset));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            switch(ui, &mut show_skipped, SHOW_SKIPPED_LABEL);
        });
    });
    ui.add_space(2.0);
    state.drawer.speech.preset = preset;
    state.drawer.speech.show_skipped = show_skipped;
    preset
}

/// The tooltip of the approximation label: how the reader differs from the spec reading, rule by
/// rule, and on what evidence.
fn rules(ui: &mut Ui, preset: SpeechPreset) {
    ui.set_max_width(360.0);
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.label(
        RichText::new(format!("Approximation of {}", preset.label()))
            .font(fonts::semibold(tokens::text::BODY))
            .color(tokens::TEXT),
    );
    for rule in preset.rules() {
        ui.add_space(2.0);
        ui.label(
            RichText::new(rule.topic)
                .font(fonts::medium(tokens::text::BODY))
                .color(tokens::TEXT),
        );
        ui.add(Label::new(RichText::new(rule.behaviour).color(tokens::TEXT_2)).wrap());
        ui.add(
            Label::new(
                RichText::new(rule.evidence)
                    .font(fonts::mono(tokens::mono::SMALL))
                    .color(tokens::TEXT_3),
            )
            .wrap(),
        );
    }
    ui.add_space(2.0);
    ui.add(Label::new(RichText::new(NOT_RECORDED).color(tokens::TEXT_3)).wrap());
}

/// The line that opens a page's items: its name and a hairline.
fn separator(ui: &mut Ui, page: PageIx) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), tokens::ROW_H), Sense::hover());
    let name = page_name(page);
    response.widget_info(|| WidgetInfo::labeled(Role::Heading, true, name.clone()));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let galley = ui
        .painter()
        .layout_job(fonts::section_header(&name.to_uppercase()));
    let y = rect.center().y;
    let after = rect.min.x + PAD + galley.size().x + 10.0;
    ui.painter().galley(
        pos2(rect.min.x + PAD, y - galley.size().y / 2.0),
        galley,
        tokens::TEXT_3,
    );
    ui.painter()
        .hline(after..=rect.max.x - PAD, y, Stroke::new(1.0, tokens::BORDER));
}

/// How many of the leading chips of `widths` are left out for lack of `room` (the width that
/// may go to the chips, gaps included, the text keeping the rest). The last chip is drawn first,
/// at the right end; where any are left out a `+n` chip takes a place of [`MORE_W`] too.
fn hidden_flags(widths: &[f32], room: f32) -> usize {
    let mut left = room;
    for (n, width) in widths.iter().enumerate().rev() {
        let more = if n > 0 { MORE_W + FLAG_GAP } else { 0.0 };
        if left - width < more {
            return n + 1;
        }
        left -= width + FLAG_GAP;
    }
    0
}

/// One announcement.
fn item_row(ui: &mut Ui, data: &SpeechData, item: &SpeechItem, selected: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), tokens::ROW_H), Sense::hover());
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("speech-row", item.index)),
        Sense::click(),
    );
    let name = row_name(data, item);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name.clone()));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let skip = skip_text(data, item);
    let dim = skip.is_some();
    let response = table::row_background(ui, rect, response, selected);
    let painter = ui.painter();
    let y = rect.center().y;
    // The number.
    let number = painter.layout_no_wrap(
        item.index.to_string(),
        fonts::mono(tokens::mono::SMALL),
        tokens::TEXT_3,
    );
    painter.galley(
        pos2(rect.min.x + PAD, y - number.size().y / 2.0),
        number,
        tokens::TEXT_3,
    );
    // The role chip, in the role's colour.
    let color = role_color(item.class);
    let fill = if dim { color.gamma_multiply(DIM) } else { color };
    let mut role = LayoutJob::single_section(
        chip_text(item).to_owned(),
        TextFormat::simple(fonts::bold(tokens::text::SMALL), tokens::BG),
    );
    role.wrap = TextWrapping {
        max_width: CHIP_W - 14.0,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = painter.layout_job(role);
    let chip_x = rect.min.x + PAD + NUMBER_W;
    let chip_rect = Rect::from_min_size(
        pos2(chip_x, y - galley.size().y / 2.0 - 2.0),
        vec2(galley.size().x + 10.0, galley.size().y + 4.0),
    );
    painter.rect_filled(chip_rect, tokens::RADIUS_SM, fill);
    painter.galley(chip_rect.min + vec2(5.0, 2.0), galley, tokens::BG);
    // The chips at the right end, as many as leave the text its room.
    let text_x = chip_x + CHIP_W + 4.0;
    let mut right = rect.max.x - PAD;
    let mut chips: Vec<String> = flags(data, item);
    if let Some(why) = &skip {
        chips.push(why.clone());
    }
    let galleys: Vec<_> = chips
        .iter()
        .map(|text| painter.layout_no_wrap(text.clone(), fonts::mono(tokens::mono::SMALL), tokens::TEXT_2))
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|galley| galley.size().x + 12.0).collect();
    // The leading chips that did not fit; the `+n` chip stands for them.
    let hidden = hidden_flags(&widths, right - text_x - TEXT_MIN_W);
    for (n, galley) in galleys.into_iter().enumerate().skip(hidden).rev() {
        let width = widths[n];
        let at = Rect::from_min_size(pos2(right - width, y - FLAG_H / 2.0), vec2(width, FLAG_H));
        let skip_chip = skip.is_some() && n + 1 == chips.len();
        if skip_chip {
            painter.rect_stroke(
                at,
                tokens::RADIUS_SM,
                Stroke::new(1.0, tokens::BORDER_STRONG),
                StrokeKind::Inside,
            );
        } else {
            painter.rect_filled(at, tokens::RADIUS_SM, tokens::SURFACE_3);
        }
        let ink = if dim { tokens::TEXT_3 } else { tokens::TEXT_2 };
        painter.galley_with_override_text_color(
            at.min + vec2(6.0, (FLAG_H - galley.size().y) / 2.0),
            galley,
            ink,
        );
        right = at.min.x - FLAG_GAP;
    }
    if hidden > 0 {
        let galley = painter.layout_no_wrap(
            format!("+{hidden}"),
            fonts::mono(tokens::mono::SMALL),
            tokens::TEXT_3,
        );
        let at = Rect::from_min_size(pos2(right - MORE_W, y - FLAG_H / 2.0), vec2(MORE_W, FLAG_H));
        painter.rect_filled(at, tokens::RADIUS_SM, tokens::SURFACE_3);
        painter.galley_with_override_text_color(at.center() - galley.size() / 2.0, galley, tokens::TEXT_3);
        right = at.min.x - FLAG_GAP;
    }
    // The announced text, cut to what is left.
    let ink = if dim || item.text.is_empty() {
        tokens::TEXT_3
    } else {
        tokens::TEXT
    };
    let mut job = LayoutJob::single_section(
        shown_text(item).to_owned(),
        TextFormat::simple(fonts::ui(tokens::text::BODY), ink),
    );
    job.wrap = TextWrapping {
        max_width: (right - 6.0 - text_x).max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = painter.layout_job(job);
    painter.galley(pos2(text_x, y - galley.size().y / 2.0), galley, ink);
    if hidden > 0 {
        response.on_hover_text(chips[..hidden].join("\n"))
    } else {
        response
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::test_support::fixture;

    #[test]
    fn flags_that_do_not_fit_are_counted_from_the_front_and_leave_room_for_the_plus_chip() {
        // Three chips of 40 with 4 between: all fit in 3 * 40 + 2 * 4.
        assert_eq!(hidden_flags(&[40.0, 40.0, 40.0], 128.0), 0);
        // One short and the first goes; the `+1` chip (MORE_W and a gap) then has to fit too.
        assert_eq!(hidden_flags(&[40.0, 40.0, 40.0], 127.0), 1);
        assert_eq!(
            hidden_flags(&[40.0, 40.0, 40.0], 80.0 + FLAG_GAP + MORE_W + FLAG_GAP),
            1
        );
        assert_eq!(
            hidden_flags(&[40.0, 40.0, 40.0], 80.0 + FLAG_GAP + MORE_W + FLAG_GAP - 1.0),
            2
        );
        // Smoke: nothing fits, and everything is hidden; no flags hide nothing.
        assert_eq!(hidden_flags(&[40.0, 40.0, 40.0], 10.0), 3);
        assert_eq!(hidden_flags(&[], 10.0), 0);
    }

    fn data(name: &str, preset: SpeechPreset) -> SpeechData {
        let doc = fixture(name);
        SpeechData::new(doc.speech_order(preset))
    }

    #[test]
    fn a_skipped_item_says_why_in_words() {
        let hidden = data("speech-alt-hides", SpeechPreset::Structure);
        let artifacts = data("speech-artifacts", SpeechPreset::Structure);

        assert_eq!(
            hidden
                .order
                .items
                .iter()
                .map(|item| skip_text(&hidden, item))
                .collect::<Vec<_>>(),
            [
                None,
                None,
                Some("hidden by Alt on Sect".to_owned()),
                Some("hidden by Alt on Sect".to_owned()),
                None,
                None,
                None
            ]
        );
        assert_eq!(
            skip_text(&artifacts, &artifacts.order.items[0]).as_deref(),
            Some("artifact")
        );
        // Smoke: what is announced has no reason.
        assert_eq!(skip_text(&artifacts, &artifacts.order.items[1]), None);
    }

    #[test]
    fn the_flags_of_a_row_are_its_substitution_language_headers_note_and_link() {
        let alt = data("speech-alt-hides", SpeechPreset::Structure);
        let lang = data("speech-lang", SpeechPreset::Structure);
        let table = data("table-scope-pdf2", SpeechPreset::Structure);
        let links = data("speech-link-objr", SpeechPreset::Structure);
        let notes = data("speech-footnote", SpeechPreset::Structure);

        assert_eq!(flags(&alt, &alt.order.items[1]), ["Alt"]);
        assert_eq!(flags(&lang, &lang.order.items[1]), ["lang: de-DE"]);
        assert_eq!(
            flags(&table, &table.order.items[4]),
            ["header: Q1", "header: North"]
        );
        assert_eq!(
            flags(&links, &links.order.items[1]),
            ["link → https://example.com/report"]
        );
        assert_eq!(flags(&links, &links.order.items[2]), ["link → p1"]);
        assert_eq!(flags(&notes, &notes.order.items[1]), ["note ↗ 1 apart"]);
        assert_eq!(flags(&notes, &notes.order.items[3]), ["note ↙ 1 apart"]);
        // Smoke: a plain paragraph has none.
        assert_eq!(flags(&alt, &alt.order.items[0]), Vec::<String>::new());
    }

    #[test]
    fn the_list_has_a_separator_before_each_page_and_leaves_the_skipped_out_unless_asked() {
        let artifacts = data("speech-artifacts", SpeechPreset::Structure);
        let long = data("long-doc", SpeechPreset::Structure);

        assert_eq!(
            lines(&artifacts, false),
            [Line::Page(0), Line::Item(1), Line::Item(2)]
        );
        assert_eq!(
            lines(&artifacts, true),
            [
                Line::Page(0),
                Line::Item(0),
                Line::Item(1),
                Line::Item(2),
                Line::Item(3)
            ]
        );
        let on_page_two = lines(&long, false)
            .iter()
            .position(|line| *line == Line::Page(1))
            .unwrap();
        // Three paragraphs and a heading in front of it, and the first page's own separator.
        assert_eq!(on_page_two, 5);
    }

    #[test]
    fn the_chip_says_the_announced_role_text_for_none_and_the_element_for_a_skipped_item() {
        let artifacts = data("speech-artifacts", SpeechPreset::Structure);
        let chrome = data("speech-alt-hides", SpeechPreset::ChromiumDefault);

        assert_eq!(chip_text(&artifacts.order.items[0]), "Artifact");
        assert_eq!(chip_text(&artifacts.order.items[1]), "H1");
        assert_eq!(chip_text(&chrome.order.items[0]), "text");
    }

    #[test]
    fn long_header_names_are_cut_with_an_ellipsis() {
        assert_eq!(shorten("Region", 18), "Region");
        assert_eq!(shorten("Revenue per region in euros", 10), "Revenue pe…");
    }

    #[test]
    fn rows_are_named_with_their_number_role_text_flags_and_skip_reason() {
        let hidden = data("speech-alt-hides", SpeechPreset::Structure);

        assert_eq!(
            row_name(&hidden, &hidden.order.items[1]),
            "Item 2: Sect · Summary of results · Alt"
        );
        assert_eq!(
            row_name(&hidden, &hidden.order.items[2]),
            "Item 3 (not announced: hidden by Alt on Sect): P · Revenue grew in every region."
        );
        assert_eq!(page_name(0), "Page 1");
    }

    #[test]
    fn a_cell_names_three_headers_and_counts_the_ones_after() {
        // Cell 4 of the table is read with two headers, Q1 and North; copies of Q1 make three and
        // four.
        let mut table = data("table-scope-pdf2", SpeechPreset::Structure);
        let with_headers = |table: &mut SpeechData, count: usize| {
            let cell = table.order.items[4].cell.as_mut().unwrap();
            while cell.headers.len() < count {
                cell.headers.push(cell.headers[0].clone());
            }
            flags(table, &table.order.items[4])
        };

        assert_eq!(
            with_headers(&mut table, 3),
            ["header: Q1", "header: North", "header: Q1"]
        );
        // Smoke: a fourth header is counted, not named.
        assert_eq!(
            with_headers(&mut table, 4),
            ["header: Q1", "header: North", "header: Q1", "+1"]
        );
    }

    #[test]
    fn a_header_name_of_exactly_the_chip_length_is_kept_whole() {
        let eighteen = "Revenue per region";

        assert_eq!(eighteen.chars().count(), HEADER_CHARS);
        assert_eq!(shorten(eighteen, HEADER_CHARS), eighteen);
        // Smoke: one more character and it is cut.
        assert_eq!(
            shorten("Revenue per regions", HEADER_CHARS),
            "Revenue per region…"
        );
    }

    #[test]
    fn a_reader_that_announces_nothing_has_no_lines() {
        let mut empty = data("speech-artifacts", SpeechPreset::Structure);
        empty.order.items.clear();

        assert_eq!(lines(&empty, true), []);
        // Smoke: the same reading with its items has lines.
        let full = data("speech-artifacts", SpeechPreset::Structure);
        assert_eq!(lines(&full, false).len(), 3);
    }

    /// A text `item_row` drew: what it says, its colour, whether it was cut, and its extent.
    #[derive(Debug)]
    struct Drawn {
        text: String,
        color: egui::Color32,
        cut: bool,
        rect: Rect,
    }

    /// A chip `item_row` drew: its fill, its outline's colour and its rect.
    type ChipDrawn = (egui::Color32, egui::Color32, Rect);

    /// What `item_row` paints for `item` in a row `width` wide at the origin: its texts, its
    /// filled or outlined chips (fill, stroke colour, rect), and the row's accessible description.
    fn painted_row(
        data: &SpeechData,
        item: &SpeechItem,
        width: f32,
    ) -> (Vec<Drawn>, Vec<ChipDrawn>, Option<String>) {
        let mut name = String::new();
        let (shapes, nodes) = crate::drawer::tests::drawn(&mut AppState::default(), width, None, |ui, _| {
            name = row_name(data, item);
            let _ = item_row(ui, data, item, false);
        });
        let mut texts = Vec::new();
        let mut chips = Vec::new();
        for shape in &shapes {
            match shape {
                egui::Shape::Text(text) => texts.push(Drawn {
                    text: text.galley.text().to_owned(),
                    color: text
                        .override_text_color
                        .unwrap_or(text.galley.job.sections[0].format.color),
                    cut: text.galley.elided,
                    rect: text.galley.rect.translate(text.pos.to_vec2()),
                }),
                egui::Shape::Rect(rect) => chips.push((rect.fill, rect.stroke.color, rect.rect)),
                _ => {}
            }
        }
        let description = nodes
            .iter()
            .find(|node| node.label() == Some(name.as_str()))
            .and_then(|node| node.description().map(str::to_owned));
        (texts, chips, description)
    }

    /// The announced text is the text drawn right of the role chip.
    fn announced(texts: &[Drawn]) -> &Drawn {
        texts
            .iter()
            .find(|t| t.rect.min.x == PAD + NUMBER_W + CHIP_W + 4.0)
            .unwrap()
    }

    /// An item of `speech-link-objr` with a long text and four flags: `Alt`, `also ActualText`,
    /// the link and `invisible`.
    fn flagged() -> (SpeechData, SpeechItem) {
        let links = data("speech-link-objr", SpeechPreset::Structure);
        let mut item = links.order.items[1].clone();
        item.text = "Annual report: https://example.com/an-address-without-a-single-space-in-it".to_owned();
        item.substituted_by = Some(Substitution::Alt);
        item.also_actual_text = Some("Report".to_owned());
        item.invisible = true;
        (links, item)
    }

    #[test]
    fn the_flags_that_fit_sit_at_the_right_end_and_a_plus_chip_names_the_rest() {
        // A row 600 wide leaves the chips 600 - 8 - 118 - 140 = 334. The chips, a small mono
        // glyph 6 wide and 12 of padding, are Alt 30, also ActualText 102, the link 210 and
        // invisible 66: the link and invisible fit with the `+n` chip (26), the first two do not.
        let (links, item) = flagged();
        let (texts, chips, description) = painted_row(&links, &item, 600.0);
        let link = "link → https://example.com/report";
        let at = |text: &str| texts.iter().find(|t| t.text == text).unwrap().rect;
        let chip_of = |text: &str| {
            let galley = at(text);
            chips
                .iter()
                .find(|(_, _, rect)| rect.contains_rect(galley))
                .unwrap()
                .2
        };

        // The `+2` chip, then the link and invisible, FLAG_GAP apart and ending PAD inside.
        let more = chip_of("+2");
        let (link_chip, invisible) = (chip_of(link), chip_of("invisible"));
        assert_eq!(
            [more, link_chip, invisible].map(|r| (r.min.x, r.max.x)),
            [
                (link_chip.min.x - FLAG_GAP - MORE_W, link_chip.min.x - FLAG_GAP),
                (
                    invisible.min.x - FLAG_GAP - link_chip.width(),
                    invisible.min.x - FLAG_GAP
                ),
                (600.0 - PAD - invisible.width(), 600.0 - PAD),
            ]
        );
        assert_eq!(description.as_deref(), Some("Alt\nalso ActualText"));
        // The text is cut within a glyph of 6 short of the `+2` chip.
        let text = announced(&texts);
        assert!(text.cut, "{text:?}");
        let edge = more.min.x - FLAG_GAP - 6.0;
        assert!(
            text.rect.max.x <= edge + 0.01 && text.rect.max.x > edge - 9.0,
            "{text:?} vs {edge}"
        );
        // Smoke: a row with room for every chip has no `+n` chip and no description.
        let (wide, _, description) = painted_row(&links, &item, 2000.0);
        assert!(
            ["Alt", "also ActualText", link, "invisible"]
                .iter()
                .all(|chip| wide.iter().any(|t| t.text == *chip)),
            "{wide:?}"
        );
        assert!(!wide.iter().any(|t| t.text.starts_with('+')), "{wide:?}");
        assert_eq!(description, None);
    }

    /// The chips of a row, left to right: the texts right of the announced one.
    fn chip_texts(texts: &[Drawn]) -> Vec<&str> {
        let end = announced(texts).rect.max.x;
        let mut chips: Vec<&Drawn> = texts.iter().filter(|t| t.rect.min.x > end).collect();
        chips.sort_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x));
        chips.into_iter().map(|t| t.text.as_str()).collect()
    }

    #[test]
    fn one_flag_left_out_is_a_plus_one_chip_and_the_rows_description() {
        // A row 684 wide leaves the chips 418, 2 short of all four (420, gaps included): Alt
        // alone is left out.
        let (links, item) = flagged();

        let (texts, _, description) = painted_row(&links, &item, 684.0);

        assert_eq!(
            chip_texts(&texts),
            [
                "+1",
                "also ActualText",
                "link → https://example.com/report",
                "invisible"
            ]
        );
        assert_eq!(description.as_deref(), Some("Alt"));
        // Smoke: 460 wide leaves 194, where invisible (66) alone fits with the `+n` chip.
        let (texts, _, description) = painted_row(&links, &item, 460.0);
        assert_eq!(chip_texts(&texts), ["+3", "invisible"]);
        assert_eq!(
            description.as_deref(),
            Some("Alt\nalso ActualText\nlink → https://example.com/report")
        );
    }

    #[test]
    fn a_skipped_items_reason_is_an_outlined_chip_and_its_text_is_dim() {
        // A Private item substituted by Alt: an Alt chip, then the reason.
        let alt = data("speech-alt-hides", SpeechPreset::Structure);
        let mut item = alt.order.items[1].clone();
        item.skipped = Some(SkipReason::Private);

        let (texts, chips, _) = painted_row(&alt, &item, 900.0);

        let chip_of = |text: &str| {
            let galley = texts.iter().find(|t| t.text == text).unwrap().rect;
            chips
                .iter()
                .find(|(_, _, rect)| rect.contains_rect(galley))
                .map(|(fill, stroke, _)| (*fill, *stroke))
                .unwrap()
        };
        assert_eq!(
            [chip_of("Alt"), chip_of("Private")],
            [
                (tokens::SURFACE_3, egui::Color32::TRANSPARENT),
                (egui::Color32::TRANSPARENT, tokens::BORDER_STRONG)
            ]
        );
        assert_eq!(
            (announced(&texts).text.as_str(), announced(&texts).color),
            ("Summary of results", tokens::TEXT_3)
        );
        // Smoke: announced, the text is bright; announced without a text, it is dim again.
        item.skipped = None;
        let (texts, ..) = painted_row(&alt, &item, 900.0);
        assert_eq!(announced(&texts).color, tokens::TEXT);
        item.text.clear();
        let (texts, ..) = painted_row(&alt, &item, 900.0);
        assert_eq!(
            (announced(&texts).text.as_str(), announced(&texts).color),
            (NO_NAME, tokens::TEXT_3)
        );
    }

    #[test]
    fn a_long_role_is_cut_inside_its_chip() {
        // A role of several words, far wider than the chip's text room of CHIP_W - 14.
        let alt = data("speech-alt-hides", SpeechPreset::Structure);
        let mut item = alt.order.items[0].clone();
        item.role = Some("Table Header Cell Of A Kind".to_owned());

        let (texts, ..) = painted_row(&alt, &item, 900.0);

        let role = texts
            .iter()
            .find(|t| t.text == "Table Header Cell Of A Kind")
            .unwrap();
        let (left, right) = (PAD + NUMBER_W + 5.0, PAD + NUMBER_W + 5.0 + CHIP_W - 14.0);
        assert!(role.cut, "{role:?}");
        assert!(
            (role.rect.min.x - left).abs() < 0.01
                && role.rect.max.x <= right + 0.01
                && role.rect.max.x > right - 9.0,
            "{role:?} in {left}..{right}"
        );
        // Smoke: a short role is whole.
        item.role = Some("P".to_owned());
        let (texts, ..) = painted_row(&alt, &item, 900.0);
        assert!(texts.iter().any(|t| t.text == "P" && !t.cut), "{texts:?}");
    }

    #[test]
    fn rows_and_page_separators_are_enabled_for_assistive_tech() {
        // Item 2 of `speech-alt-hides`, selected, after the separator of page 1.
        let alt = data("speech-alt-hides", SpeechPreset::Structure);
        let item = alt.order.items[1].clone();
        let mut state = AppState::default();

        let (_, nodes) = crate::drawer::tests::drawn(&mut state, 900.0, None, |ui, _| {
            separator(ui, 0);
            let _ = item_row(ui, &alt, &item, true);
        });

        let access = |role| {
            crate::drawer::tests::named(&nodes, role)
                .into_iter()
                .map(|(name, node)| (name, node.is_disabled(), node.toggled()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            access(egui::accesskit::Role::Heading),
            [("Page 1".to_owned(), false, None)]
        );
        assert_eq!(
            access(egui::accesskit::Role::Button),
            [(
                "Item 2: Sect · Summary of results · Alt".to_owned(),
                false,
                Some(egui::accesskit::Toggled::True)
            )]
        );
    }

    /// `long-doc` open, and the lines of its transcript under the spec reader.
    fn long_doc() -> (AppState, Vec<Line>) {
        let mut state = AppState::default();
        crate::test_support::install_fixture(&mut state, "long-doc");
        let data = state.speech(SpeechPreset::Structure).unwrap();
        let lines = lines(&data, false);
        (state, lines)
    }

    /// What happens before a few frames of the transcript run.
    #[derive(Debug, Clone, Copy)]
    enum Step {
        /// The node of the item on this line of the transcript is selected.
        Select(usize),
        /// The pointer rests in the middle of the list and the wheel moves it by this much.
        Wheel(f32),
    }

    /// The tab drawn in a frame 900 wide and `height` tall at the origin, over `steps`. For each
    /// step, the top of the selected row in the last of three frames.
    fn tops_over(state: &mut AppState, lines: &[Line], height: f32, steps: &[Step]) -> Vec<Option<f32>> {
        use crate::drawer::tests::{context, frame, selected_top};
        let ctx = context();
        let is_item =
            |node: &egui::accesskit::Node| node.label().is_some_and(|name| name.starts_with("Item "));
        let size = vec2(900.0, height);
        let run = |state: &mut AppState, events: Vec<egui::Event>| {
            let _ = frame(&ctx, size, events, |ui| super::ui(ui, state));
            let _ = frame(&ctx, size, Vec::new(), |ui| super::ui(ui, state));
            let (_, nodes, ()) = frame(&ctx, size, Vec::new(), |ui| super::ui(ui, state));
            selected_top(&nodes, is_item)
        };
        let _ = run(state, Vec::new());
        let data = state.speech(SpeechPreset::Structure).unwrap();
        steps
            .iter()
            .map(|step| match *step {
                Step::Select(line) => {
                    let Line::Item(at) = lines[line] else {
                        panic!("line {line} is a page's separator");
                    };
                    state.select(data.order.items[at].node.clone());
                    run(state, Vec::new())
                }
                Step::Wheel(dy) => {
                    let events = vec![
                        egui::Event::PointerMoved(pos2(450.0, height - 40.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: vec2(0.0, dy),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Wheel,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ];
                    run(state, events)
                }
            })
            .collect()
    }

    /// [`tops_over`] selecting the item on each line of `steps` in turn.
    fn selected_tops(state: &mut AppState, lines: &[Line], height: f32, steps: &[usize]) -> Vec<Option<f32>> {
        let steps: Vec<Step> = steps.iter().map(|&line| Step::Select(line)).collect();
        tops_over(state, lines, height, &steps)
    }

    /// Where the transcript's lines start, and how far apart they are: the tops of lines 1 and
    /// 2 (the first two items, after page 1's separator) while nothing is scrolled.
    fn transcript_lines(state: &mut AppState, lines: &[Line]) -> (f32, f32) {
        let tops = selected_tops(state, lines, 2000.0, &[1, 2]);
        let pitch = tops[1].unwrap() - tops[0].unwrap();
        (tops[0].unwrap() - pitch, pitch)
    }

    // Row positions are whole points by design.
    #[allow(clippy::float_cmp)]
    #[test]
    fn an_item_selected_out_of_view_is_scrolled_to_the_middle_and_one_in_view_stays() {
        // Lines 28 tall and 32 apart in a view of 28 + 6 * 32 = 220: seven lines, the middle
        // one 96 down. Every fifth line is a page's separator. Line 31 is far below and comes to
        // the middle (the list scrolled by 28 lines); then line 28, now the top one, and line 34,
        // now the bottom one, stay.
        let (mut state, lines) = long_doc();
        let (top, pitch) = transcript_lines(&mut state, &lines);
        let view = tokens::ROW_H + 6.0 * pitch;

        let tops = selected_tops(&mut state, &lines, top + view, &[31, 28, 34]);

        assert_eq!(pitch, tokens::ROW_H + 4.0);
        assert_eq!(
            tops,
            [Some(top + 3.0 * pitch), Some(top), Some(top + 6.0 * pitch)]
        );
        // Smoke: back to the first item, the list scrolls to its start.
        let tops = selected_tops(&mut long_doc().0, &lines, top + view, &[31, 1]);
        assert_eq!(tops, [Some(top + 3.0 * pitch), Some(top + pitch)]);
    }

    #[test]
    fn an_item_just_out_of_view_or_just_in_it_is_scrolled_only_when_out() {
        // Lines 0 to 6 fill the view of 220 exactly; line 7 starts past its end.
        let (mut state, lines) = long_doc();
        let (top, pitch) = transcript_lines(&mut state, &lines);
        let view = tokens::ROW_H + 6.0 * pitch;

        let in_view = selected_tops(&mut long_doc().0, &lines, top + view, &[6]);
        let below = selected_tops(&mut long_doc().0, &lines, top + view, &[7]);

        assert_eq!(
            [in_view, below],
            [[Some(top + 6.0 * pitch)], [Some(top + 3.0 * pitch)]]
        );
    }

    #[test]
    fn once_it_has_followed_the_selection_the_transcript_scrolls_where_the_user_takes_it() {
        // Line 31 is brought to the middle of the view of 220; then the wheel moves the list
        // down by 400, and the selected row goes with it, out of view: the transcript does not
        // pull it back.
        let (mut state, lines) = long_doc();
        let (top, pitch) = transcript_lines(&mut state, &lines);
        let view = tokens::ROW_H + 6.0 * pitch;
        let middle = top + 3.0 * pitch;

        let tops = tops_over(
            &mut long_doc().0,
            &lines,
            top + view,
            &[Step::Select(31), Step::Wheel(400.0)],
        );

        assert_eq!(tops, [Some(middle), None]);
        // Smoke: without the wheel it stays in the middle.
        let tops = tops_over(
            &mut long_doc().0,
            &lines,
            top + view,
            &[Step::Select(31), Step::Wheel(0.0)],
        );
        assert_eq!(tops, [Some(middle), Some(middle)]);
    }
}
