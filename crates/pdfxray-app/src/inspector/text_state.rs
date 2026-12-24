//! The TEXT STATE section: the parameters of text operators (ISO 32000-2 §9.3) in force.

use egui::Ui;
use pdfxray_core::{Matrix, NodeId};

use super::defaults::{self, DefaultValue};
use super::geometry::matrix_text;
use super::structure::Cx;
use crate::components::PropRow;

/// Title of the section.
pub const TITLE: &str = "Text state";

/// `0 · fill`: a text rendering mode and what it means.
pub fn render_mode_text(mode: u8) -> String {
    let meaning = match mode {
        0 => "fill",
        1 => "stroke",
        2 => "fill, then stroke",
        3 => "invisible",
        4 => "fill and clip",
        5 => "stroke and clip",
        6 => "fill, stroke and clip",
        7 => "clip",
        _ => "invalid",
    };
    format!("{mode} · {meaning}")
}

/// The text state values that nobody changed: character and word spacing, scaling, leading,
/// rise and the fill rendering mode.
pub fn default_values(text: &pdfxray_core::capture::TextState) -> Vec<DefaultValue> {
    let zero = |v: f64| v.abs() < f64::EPSILON;
    let mut found = Vec::new();
    if zero(text.char_spacing) {
        found.push(DefaultValue::new("Tc", "0", "Tc 0"));
    }
    if zero(text.word_spacing) {
        found.push(DefaultValue::new("Tw", "0", "Tw 0"));
    }
    if (text.horizontal_scaling - 100.0).abs() < f64::EPSILON {
        found.push(DefaultValue::new("Tz", "100%", "Tz 100%"));
    }
    if zero(text.leading) {
        found.push(DefaultValue::new("TL", "0", "TL 0"));
    }
    if zero(text.rise) {
        found.push(DefaultValue::new("Ts", "0", "Ts 0"));
    }
    if text.render_mode == 0 {
        found.push(DefaultValue::new("Tr", render_mode_text(0), "Tr fill"));
    }
    found
}

pub(super) fn show(ui: &mut Ui, cx: &Cx<'_>) {
    let Some((_, _, op)) = cx.op() else {
        return;
    };
    let text = &op.gstate.text;
    let is_text = matches!(cx.id, NodeId::Glyph { .. }) || cx.font.is_some() || text.font.is_some();
    if !is_text {
        return;
    }
    let lengths = &cx.lengths;
    let folded = default_values(text);
    let is_folded = |key: &str| folded.iter().any(|item| item.key == key);
    cx.section(ui, TITLE, |ui| {
        PropRow::new("Tf", &lengths.format(text.font_size)).show(ui);
        if !is_folded("Tc") {
            PropRow::new("Tc", &lengths.number(text.char_spacing)).show(ui);
        }
        if !is_folded("Tw") {
            PropRow::new("Tw", &lengths.number(text.word_spacing)).show(ui);
        }
        if !is_folded("Tz") {
            PropRow::new("Tz", &format!("{}%", pdfxray_core::num(text.horizontal_scaling))).show(ui);
        }
        if !is_folded("TL") {
            PropRow::new("TL", &lengths.number(text.leading)).show(ui);
        }
        if !is_folded("Ts") {
            PropRow::new("Ts", &lengths.number(text.rise)).show(ui);
        }
        if !is_folded("Tr") {
            PropRow::new("Tr", &render_mode_text(text.render_mode)).show(ui);
        }
        PropRow::new("Tm", &matrix_text(&Matrix::from(text.tm))).show(ui);
        defaults::show(ui, TITLE, &folded);
    });
}

#[cfg(test)]
mod tests {
    use pdfxray_core::capture::GState;
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_fresh_text_state_folds_everything_but_the_font_and_matrix() {
        let shorts: Vec<String> = default_values(&GState::default().text)
            .into_iter()
            .map(|item| item.short)
            .collect();
        assert_eq!(shorts, ["Tc 0", "Tw 0", "Tz 100%", "TL 0", "Ts 0", "Tr fill"]);
    }

    #[test]
    fn every_rendering_mode_says_what_it_does() {
        let texts: Vec<String> = (0..=8).map(render_mode_text).collect();

        assert_eq!(
            texts,
            [
                "0 · fill",
                "1 · stroke",
                "2 · fill, then stroke",
                "3 · invisible",
                "4 · fill and clip",
                "5 · stroke and clip",
                "6 · fill, stroke and clip",
                "7 · clip",
                "8 · invalid",
            ]
        );
        // Smoke: any other number is invalid too.
        assert_eq!(render_mode_text(255), "255 · invalid");
    }

    #[test]
    fn the_folded_rendering_mode_reads_as_fill() {
        let folded = default_values(&GState::default().text);

        assert_eq!(
            folded.last(),
            Some(&DefaultValue::new("Tr", "0 · fill", "Tr fill"))
        );
        // Smoke: the spacing defaults read as 0.
        assert_eq!(folded.first(), Some(&DefaultValue::new("Tc", "0", "Tc 0")));
    }

    #[test]
    fn a_spacing_a_hair_off_zero_is_not_a_default() {
        // ε of character spacing, word spacing, leading and rise: set, however small.
        let mut text = GState::default().text;
        text.char_spacing = f64::EPSILON;
        text.word_spacing = -f64::EPSILON;
        text.leading = f64::EPSILON;
        text.rise = f64::EPSILON;

        let keys: Vec<&str> = default_values(&text).iter().map(|item| item.key).collect();
        assert_eq!(keys, ["Tz", "Tr"]);
        // Smoke: exactly zero is folded.
        let fresh: Vec<&'static str> = default_values(&GState::default().text)
            .iter()
            .map(|item| item.key)
            .collect();
        assert_eq!(fresh, ["Tc", "Tw", "Tz", "TL", "Ts", "Tr"]);
    }

    #[test]
    fn the_tf_operator_lists_the_font_size_and_matrix_and_folds_the_rest() {
        // minimal-one-page: op 1 is `/F1 18 Tf`. It paints nothing, so only the graphics state
        // tells that it is about text.
        use egui::Role;

        use super::super::tests::{fixture_state, inspector, row, section};
        let harness = inspector(fixture_state(
            "minimal-one-page",
            crate::state::RailItem::Content,
            NodeId::Op { page: 0, ix: 1 },
        ));

        assert_eq!(
            section(&harness, TITLE, "Operator"),
            [
                row(Role::ListItem, "Tf: 18 pt"),
                row(Role::ListItem, "Tm: [1 0 0 1 0 0]"),
                row(Role::Button, "6 default values"),
            ]
        );
        // Smoke: before the font is set (op 0, BT) there is no text state to show.
        let before = inspector(fixture_state(
            "minimal-one-page",
            crate::state::RailItem::Content,
            NodeId::Op { page: 0, ix: 0 },
        ));
        assert!(
            !super::super::tests::widgets(&before).contains(&row(Role::Button, TITLE)),
            "no Text state section for BT"
        );
    }

    #[test]
    fn a_glyph_shown_without_any_tf_still_has_its_text_state() {
        // `Tj` with no `Tf` before it (op 2): the glyph has no font and the graphics state names
        // none. The file is broken that way, and the section shows it as it is.
        use egui::Role;

        use super::super::tests::{inspector, one_page, row, section, state_with};
        let glyph = NodeId::Glyph {
            page: 0,
            op: 2,
            glyph: 0,
        };
        let harness = inspector(state_with(
            one_page("BT 10 10 Td (A) Tj ET"),
            crate::state::RailItem::Content,
            glyph,
        ));

        assert_eq!(
            section(&harness, TITLE, "Context"),
            [
                row(Role::ListItem, "Tf: 0 pt"),
                row(Role::ListItem, "Tm: [1 0 0 1 10 10]"),
                row(Role::Button, "6 default values"),
            ]
        );
        // Smoke: with no font there is no Font section.
        assert!(
            !super::super::tests::widgets(&harness).contains(&row(Role::Button, super::super::font::TITLE)),
            "no Font section without a font"
        );
    }

    #[test]
    fn set_spacing_and_scaling_are_rows_and_the_rest_stays_folded() {
        // text-state: op 11 shows text after `2 Tc`, `5 Tw` and `150 Tz` in an 18 pt font.
        use egui::Role;

        use super::super::tests::{fixture_state, inspector, row, section};
        let harness = inspector(fixture_state(
            "text-state",
            crate::state::RailItem::Content,
            NodeId::Op { page: 0, ix: 11 },
        ));

        assert_eq!(
            section(&harness, TITLE, "Operator"),
            [
                row(Role::ListItem, "Tf: 18 pt"),
                row(Role::ListItem, "Tc: 2"),
                row(Role::ListItem, "Tw: 5"),
                row(Role::ListItem, "Tz: 150%"),
                row(Role::ListItem, "Tm: [1 0 0 1 274.97 240]"),
                row(Role::Button, "3 default values"),
            ]
        );
        // Smoke: the line names the three that are left at their defaults.
        assert_eq!(
            super::super::tests::colour_of(&harness, "3 default values (TL 0, Ts 0, Tr fill)"),
            crate::theme::tokens::TEXT_3
        );
    }

    #[test]
    fn spacing_and_a_rendering_mode_are_shown_when_they_are_set() {
        let mut text = GState::default().text;
        text.char_spacing = 2.0;
        text.render_mode = 3;
        let keys: Vec<&str> = default_values(&text).iter().map(|item| item.key).collect();
        assert_eq!(keys, ["Tw", "Tz", "TL", "Ts"]);
    }
}
