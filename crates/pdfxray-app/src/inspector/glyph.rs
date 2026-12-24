//! The GLYPH section: the character code, what Unicode it stands for and where that came from,
//! `ActualText`, the width and advance, and a tile showing the glyph with its font metrics.

use egui::{Galley, Pos2, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use pdfxray_core::numeric::f32_from_f64;
use pdfxray_core::{GlyphInfo, UnicodeSource, num};

use super::structure::Cx;
use crate::components::PropRow;
use crate::theme::{fonts, tokens};
use crate::units::Lengths;

/// Title of the section.
pub const TITLE: &str = "Glyph";

/// `<41>  1 byte`.
pub fn char_code_text(info: &GlyphInfo) -> String {
    if !info.char_code.known {
        return "unknown".to_owned();
    }
    let bytes = info.char_code.bytes;
    format!(
        "<{}>  {bytes} byte{}",
        info.char_code.hex,
        if bytes == 1 { "" } else { "s" }
    )
}

/// `U+0041 'A'  via ToUnicode`.
pub fn unicode_text(info: &GlyphInfo) -> String {
    let Some(text) = info.unicode.as_deref().filter(|t| !t.is_empty()) else {
        return "none".to_owned();
    };
    let points: Vec<String> = info.code_points.iter().map(|c| format!("U+{c:04X}")).collect();
    let source = match info.unicode_source {
        UnicodeSource::ToUnicode => "via ToUnicode",
        UnicodeSource::Encoding => "via encoding",
        UnicodeSource::None => "",
    };
    format!("{} '{text}'  {source}", points.join(" "))
        .trim_end()
        .to_owned()
}

/// `722 /1000 · 18.77 pt`.
pub fn width_text(info: &GlyphInfo, lengths: &Lengths) -> String {
    format!(
        "{} /1000 · {}",
        num(info.width_units),
        lengths.format(info.width_pt)
    )
}

/// `[18.77 0] pt`.
pub fn advance_text(info: &GlyphInfo, lengths: &Lengths) -> String {
    format!(
        "[{} {}] {}",
        lengths.number(info.advance[0]),
        lengths.number(info.advance[1]),
        lengths.unit.label()
    )
}

pub(super) fn show(ui: &mut Ui, cx: &Cx<'_>) {
    let Some(info) = &cx.glyph else {
        return;
    };
    cx.section(ui, TITLE, |ui| {
        PropRow::new("Char code", &char_code_text(info)).show(ui);
        PropRow::new("Unicode", &unicode_text(info)).show(ui);
        match &info.actual_text {
            Some(actual) => {
                let suffix = if actual.inherited { "  (inherited)" } else { "" };
                PropRow::new("ActualText", &format!("{}{suffix}", actual.text)).show(ui);
            }
            None => {
                PropRow::new("ActualText", "—  (inherits none)").show(ui);
            }
        }
        PropRow::new("Width", &width_text(info, &cx.lengths)).show(ui);
        PropRow::new("Advance", &advance_text(info, &cx.lengths)).show(ui);
        tile(ui, info);
    });
}

/// Where to put `galley` so the baseline of its first line lies on `baseline` and the text is
/// centred on `centre_x`: the line box reaches below the baseline by the font's descent, so
/// aligning its bottom would lift the text by that much.
fn on_baseline(galley: &Galley, centre_x: f32, baseline: f32) -> Pos2 {
    let ascent = galley
        .rows
        .first()
        .and_then(|row| row.glyphs.first())
        .map_or_else(|| galley.size().y, |glyph| glyph.pos.y);
    pos2(centre_x - galley.size().x / 2.0, baseline - ascent)
}

/// The glyph drawn large between its ascent and descent lines, with the metrics beside it.
fn tile(ui: &mut Ui, info: &GlyphInfo) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let (rect, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
        ui.painter().rect(
            rect,
            tokens::RADIUS_MD,
            tokens::BG,
            Stroke::new(1.0, tokens::BORDER_STRONG),
            StrokeKind::Inside,
        );
        let ascent = info.font.as_ref().and_then(|f| f.ascent_em).unwrap_or(0.8);
        let descent = info.font.as_ref().and_then(|f| f.descent_em).unwrap_or(-0.2);
        let span = (ascent - descent).max(0.1);
        let inner = rect.shrink(8.0);
        let baseline = inner.min.y + inner.height() * f32_from_f64(ascent / span);
        for (y, color) in [
            (inner.min.y, tokens::TEXT_3.gamma_multiply(0.5)),
            (baseline, tokens::PINK.gamma_multiply(0.7)),
            (inner.max.y, tokens::TEXT_3.gamma_multiply(0.5)),
        ] {
            ui.painter().hline(rect.x_range(), y, Stroke::new(1.0, color));
        }
        let shown = info.unicode.as_deref().filter(|t| !t.is_empty()).unwrap_or("?");
        let galley = ui
            .painter()
            .layout_no_wrap(shown.to_owned(), fonts::semibold(34.0), tokens::TEXT);
        let origin = on_baseline(&galley, rect.center().x, baseline);
        ui.painter().galley(origin, galley, tokens::TEXT);
        ui.add_space(6.0);
        // The metrics are grouped beside the tile and centred on it.
        let bbox = info.font.as_ref().and_then(|f| f.font_bbox);
        let line_h = ui
            .painter()
            .layout_no_wrap(
                "ascent".to_owned(),
                fonts::mono(tokens::mono::SMALL),
                tokens::TEXT_3,
            )
            .size()
            .y;
        let lines = if bbox.is_some() { 3.0 } else { 2.0 };
        let gap = 2.0;
        let metrics_h = lines * line_h + (lines - 1.0) * gap;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = gap;
            // Each metric is as tall as its text, so they sit together.
            ui.spacing_mut().interact_size.y = 0.0;
            ui.add_space(((rect.height() - metrics_h) / 2.0).max(0.0));
            let line = |ui: &mut Ui, key: &str, value: String| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(key)
                            .font(fonts::mono(tokens::mono::SMALL))
                            .color(tokens::TEXT_3),
                    );
                    ui.label(
                        RichText::new(value)
                            .font(fonts::mono(tokens::mono::SMALL))
                            .color(tokens::TEXT_2),
                    );
                });
            };
            line(ui, "ascent", format!("{ascent:+.2} em"));
            line(ui, "descent", format!("{descent:+.2} em"));
            if let Some(b) = bbox {
                line(
                    ui,
                    "bbox",
                    format!("[{} {} {} {}]", num(b[0]), num(b[1]), num(b[2]), num(b[3])),
                );
            }
        });
    });
    ui.add_space(4.0);
}

#[cfg(test)]
// The geometry compared is exact by design: whole points, laid out by the same f32 arithmetic.
#[allow(clippy::float_cmp)]
mod tests {
    use egui::{Rect, Shape};
    use pdfxray_core::NodeId;
    use pretty_assertions::assert_eq;

    use super::*;

    /// The `H` minimal-one-page starts with (Helvetica), with the font's metrics set to `ascent`
    /// and `descent` em and a box when `bbox` is set.
    fn glyph(ascent: Option<f64>, descent: Option<f64>, bbox: bool) -> GlyphInfo {
        let doc = crate::test_support::fixture("minimal-one-page");
        let mut info = doc
            .glyph_info(&NodeId::Glyph {
                page: 0,
                op: 3,
                glyph: 0,
            })
            .unwrap();
        let font = info.font.as_mut().unwrap();
        font.ascent_em = ascent;
        font.descent_em = descent;
        font.font_bbox = bbox.then_some([-166.0, -225.0, 1000.0, 931.0]);
        info
    }

    /// What `tile` paints: the 64-point tile, the y of its three lines, and each text with
    /// where it is painted.
    struct Painted {
        tile: Rect,
        lines: Vec<f32>,
        texts: Vec<(String, Rect)>,
    }

    fn painted(info: GlyphInfo) -> Painted {
        fn walk(shape: &Shape, out: &mut Painted) {
            match shape {
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
                Shape::Rect(rect) if rect.fill == tokens::BG => out.tile = rect.rect,
                Shape::LineSegment { points, .. } => out.lines.push(points[0].y),
                Shape::Text(text) => out.texts.push((
                    text.galley.text().to_owned(),
                    Rect::from_min_size(text.pos, text.galley.size()),
                )),
                _ => {}
            }
        }
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(340.0, 120.0))
            .with_context_setup(crate::theme::install)
            .build_ui(move |ui| tile(ui, &info));
        harness.run();
        let mut out = Painted {
            tile: Rect::NOTHING,
            lines: Vec::new(),
            texts: Vec::new(),
        };
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    #[test]
    fn the_baseline_divides_the_tile_as_the_ascent_divides_the_em() {
        // Ascent 0.6 and descent -0.2: the baseline is ¾ of the way down the 48 points inside
        // the tile's 8-point margins.
        let shown = painted(glyph(Some(0.6), Some(-0.2), true));
        let top = shown.tile.min.y + 8.0;

        assert_eq!(shown.lines, [top, top + 36.0, top + 48.0]);
        // Smoke: the metrics say the same numbers.
        let texts: Vec<&str> = shown.texts.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "H",
                "ascent",
                "+0.60 em",
                "descent",
                "-0.20 em",
                "bbox",
                "[-166 -225 1000 931]"
            ]
        );
    }

    #[test]
    fn a_font_without_metrics_is_drawn_with_ascent_0_8_and_descent_minus_0_2() {
        let shown = painted(glyph(None, None, false));
        let top = shown.tile.min.y + 8.0;

        // 0.8 of a 1 em span: the baseline is 38.4 points into the 48.
        assert_eq!(shown.lines, [top, top + 38.4, top + 48.0]);
        let texts: Vec<&str> = shown.texts.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(texts, ["H", "ascent", "+0.80 em", "descent", "-0.20 em"]);
        // Smoke: a font's own descent is used when it has one.
        let own = painted(glyph(None, Some(-0.3), false));
        assert_eq!(own.texts[4].0, "-0.30 em");
    }

    /// Where `shown` puts the glyph's centre across, and the room above and below its metrics.
    fn placement(shown: &Painted) -> (f32, f32, f32) {
        let (glyph, first, last) = (shown.texts[0].1, shown.texts[1].1, shown.texts.last().unwrap().1);
        (
            glyph.center().x - shown.tile.center().x,
            first.min.y - shown.tile.min.y,
            shown.tile.max.y - last.max.y,
        )
    }

    #[test]
    fn the_glyph_is_centred_on_the_tile_and_the_metrics_beside_it() {
        // Three lines of metrics: ascent, descent and bbox.
        let (across, above, below) = placement(&painted(glyph(Some(0.6), Some(-0.2), true)));

        assert_eq!(across, 0.0);
        assert!(
            (above - below).abs() <= 0.5,
            "{above} above the metrics, {below} below"
        );
        // Smoke: two lines, without a bbox, are centred too.
        let (_, above, below) = placement(&painted(glyph(Some(0.6), Some(-0.2), false)));
        assert!(
            (above - below).abs() <= 0.5,
            "{above} above the two lines, {below} below"
        );
    }
}
