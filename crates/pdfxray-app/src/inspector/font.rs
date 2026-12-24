//! The FONT section: which font the node was set in and how it is embedded.

use egui::Ui;

use super::Action;
use super::structure::Cx;
use crate::components::PropRow;
use pdfxray_core::{FontFacts, NodeId};

/// Title of the section.
pub const TITLE: &str = "Font";

/// `/F1  →  41 0 R`.
pub fn resource_text(font: &FontFacts) -> String {
    match (&font.resource, font.obj) {
        (Some(name), Some(obj)) => format!("/{name}  →  {obj}"),
        (Some(name), None) => format!("/{name}"),
        (None, Some(obj)) => obj.to_string(),
        (None, None) => "(none)".to_owned(),
    }
}

/// `subset · FontFile3 44 0 R`, `full · FontFile2`, or `not embedded`.
pub fn embedded_text(font: &FontFacts) -> String {
    if !font.embedded {
        return "not embedded".to_owned();
    }
    let kind = if font.subset_prefix.is_some() {
        "subset"
    } else {
        "full"
    };
    let program = match (&font.font_file, font.font_file_obj) {
        (Some(key), Some(obj)) => format!(" · {key} {obj}"),
        (Some(key), None) => format!(" · {key}"),
        _ => String::new(),
    };
    format!("{kind}{program}")
}

/// `/Type0 · CIDFontType0`.
pub fn subtype_text(font: &FontFacts) -> String {
    let base = font
        .subtype
        .as_deref()
        .map_or_else(String::new, |s| format!("/{s}"));
    match &font.cid_subtype {
        Some(cid) => format!("{base} · {cid}"),
        None => base,
    }
}

pub(super) fn show(ui: &mut Ui, cx: &Cx<'_>, action: &mut Action) {
    let Some(font) = &cx.font else {
        return;
    };
    cx.section(ui, TITLE, |ui| {
        let row = PropRow::new("Resource", &resource_text(font))
            .link(font.obj.is_some())
            .show(ui);
        if row.followed {
            action.navigate = font.obj.map(NodeId::Object);
        }
        if let Some(base) = &font.base_font {
            PropRow::new("BaseFont", base).show(ui);
        }
        PropRow::new("Subtype", &subtype_text(font)).show(ui);
        let embedded = embedded_text(font);
        let row = PropRow::new("Embedded", &embedded)
            .link(font.font_file_obj.is_some())
            .warn(!font.embedded)
            .show(ui);
        if row.followed {
            action.navigate = font.font_file_obj.map(NodeId::Object);
        }
        if let Some(encoding) = &font.encoding {
            PropRow::new("Encoding", encoding).show(ui);
        }
    });
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::super::tests::{colour_of, fixture_state, inspector};
    use crate::state::RailItem;
    use crate::theme::tokens;
    use pdfxray_core::NodeId;

    #[test]
    fn a_font_that_is_not_embedded_says_so_in_the_warning_colour() {
        // minimal-one-page sets its text (op 3) in Helvetica, one of the standard 14: no program
        // is embedded.
        let harness = inspector(fixture_state(
            "minimal-one-page",
            RailItem::Content,
            NodeId::Op { page: 0, ix: 3 },
        ));

        assert_eq!(colour_of(&harness, "not embedded"), tokens::WARN);
        // Smoke: the rows around it are plain values.
        assert_eq!(
            [colour_of(&harness, "Helvetica"), colour_of(&harness, "/Type1")],
            [tokens::TEXT, tokens::TEXT]
        );
    }
}
