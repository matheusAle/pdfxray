//! The canvas of a preview card, by kind: an image pixel for pixel on a checkerboard, a font in
//! its own program on a dark canvas with its glyph cells, the frame of a font that is not
//! embedded, a shading's bar with its stops, the swatches of a colour space, or another picture.

use egui::epaint::{PathShape, RectShape};
use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Id, Label, Layout, Margin, Pos2, Rect, RichText, Role,
    ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, WidgetInfo,
    pos2, vec2,
};
use pdfxray_core::numeric::{f32_from_f64, f32_from_u32, f32_from_usize, usize_from_f32_trunc};
use pdfxray_core::{CharCode, ColorSpaceVisual, ImageVisual, ObjRef, ShadingVisual, Visual, VisualKind};

use super::facts::{stop_text, swatch_value, swatches_title};
use super::{
    FALLBACK_LABEL, GLYPHS_LABEL, NO_PREVIEW, NOT_EMBEDDED, NOT_EMBEDDED_WHY, Painted, RENDERING, Shown,
    Variant, caption, glyph_label, image_label, swatch_label, text_at,
};
use crate::components::Icon;
use crate::previews::{Bitmap, Mask, Picture};
use crate::state::PreviewScale;
use crate::theme::{fonts, tokens};

/// Space between the canvas's sides and what it holds.
const SIDE: f32 = 24.0;
/// Space above what the canvas holds.
const TOP: f32 = 18.0;
/// Space between a picture and the canvas's top and bottom edges.
const PICTURE_PAD: f32 = 18.0;
/// Space between an image and its caption.
const CAPTION_GAP: f32 = 8.0;
/// Height of a caption line.
const CAPTION_H: f32 = 13.0;
/// The top corners of the inspector's canvas: the card's radius inside its hairline.
const CANVAS_CORNER: u8 = 9;
/// Side of a checkerboard square.
const CHECKER: f32 = 10.0;

/// Size of the specimen on the centre card, and on the inspector card.
const SPECIMEN_PT: f32 = 56.0;
const SPECIMEN_PT_SMALL: f32 = 30.0;
/// A glyph cell: its size, the gap between two, the glyph's size and where its ascent sits.
const CELL: Vec2 = vec2(44.0, 56.0);
const CELL_GAP: f32 = 8.0;
const CELL_GLYPH_PT: f32 = 24.0;
const CELL_ASCENT_Y: f32 = 7.0;
const CELL_CODE_Y: f32 = 38.0;
/// Space between a block of the font canvas and the caption under it, and under a caption.
const BLOCK_GAP: f32 = 18.0;

/// The fallback specimen on the centre card, and on the inspector card.
const FALLBACK_PT: f32 = 48.0;
const FALLBACK_PT_SMALL: f32 = 30.0;
/// The not-embedded frame: inset from the canvas, its padding and where its text starts.
const FRAME_INSET: f32 = 12.0;
const FRAME_PAD: f32 = 16.0;
const FRAME_TEXT_X: f32 = 40.0;
/// The size of the line that says why a missing program matters.
const WHY_PT: f32 = 12.5;

/// The bar of an axial shading: where it starts and how deep it is, centre and inspector.
const BAR_TOP: f32 = 36.0;
const BAR_DEPTH: f32 = 56.0;
const BAR_TOP_SMALL: f32 = 24.0;
const BAR_DEPTH_SMALL: f32 = 36.0;
const BAR_RADIUS: f32 = 6.0;
/// Half the diagonal of a stop marker, and how far below the bar's edge its centre is.
const STOP_HALF: f32 = 6.0;
const STOP_DROP: f32 = 4.0;

/// Swatches: their size on the centre and inspector card, the smallest they shrink to, the gap,
/// and the room of the value under each.
const SWATCH: f32 = 40.0;
const SWATCH_SMALL: f32 = 28.0;
const SWATCH_MIN: f32 = 10.0;
const SWATCH_GAP: f32 = 8.0;
const SWATCH_VALUE_H: f32 = 16.0;
/// Swatches smaller than this have no value under them.
const SWATCH_VALUE_MIN: f32 = 24.0;

/// Draws the canvas of `visual`, `size` points, and what it holds.
pub(super) fn show(ui: &mut Ui, shown: &Shown, visual: &Visual, size: Vec2, variant: Variant) -> Painted {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    // The inspector's canvas is the top of the card: it follows the card's corners there.
    let corners = match variant {
        Variant::Inspector => CornerRadius {
            nw: CANVAS_CORNER,
            ne: CANVAS_CORNER,
            sw: 0,
            se: 0,
        },
        Variant::Centre(_) => CornerRadius::ZERO,
    };
    let fill = if matches!(visual.kind, VisualKind::Font(_)) {
        tokens::FONT_CANVAS
    } else {
        tokens::CHECKER_DARK
    };
    ui.painter().rect_filled(rect, corners, fill);
    if let Shown::Ready(Picture::Bitmap(_)) = shown
        && !is_bar(visual)
    {
        checkerboard(ui, rect, corners);
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = Vec2::ZERO;
    let body = |ui: &mut Ui| contents(ui, shown, visual, size, variant);
    match variant {
        Variant::Centre(_) => {
            ScrollArea::both()
                .id_salt("object-preview-canvas")
                .auto_shrink(false)
                .show(&mut child, body)
                .inner
        }
        Variant::Inspector => body(&mut child),
    }
}

fn contents(ui: &mut Ui, shown: &Shown, visual: &Visual, viewport: Vec2, variant: Variant) -> Painted {
    match (shown, &visual.kind) {
        (Shown::Ready(Picture::Bitmap(bitmap)), VisualKind::Image(image)) => Painted {
            factor: Some(self::image(ui, bitmap, image, visual.obj, viewport, variant)),
        },
        (Shown::Ready(Picture::Bitmap(bitmap)), VisualKind::Shading(shading)) if is_bar(visual) => {
            bar(ui, bitmap, shading, visual.obj, viewport, variant);
            Painted::default()
        }
        (Shown::Ready(Picture::Bitmap(bitmap)), _) => {
            picture(ui, bitmap, visual.obj, viewport, variant);
            Painted::default()
        }
        (Shown::Ready(Picture::Font { specimen, glyphs }), _) => {
            font(ui, specimen.as_ref(), glyphs, visual.obj, viewport, variant);
            Painted::default()
        }
        (Shown::Ready(Picture::Swatches(colors)), VisualKind::ColorSpace(space)) => {
            swatches(ui, colors, space, visual.obj, viewport, variant);
            Painted::default()
        }
        (Shown::NotEmbedded, _) => {
            not_embedded(ui, viewport, variant);
            Painted::default()
        }
        (Shown::Unavailable(reason), _) => {
            unavailable(ui, NO_PREVIEW, reason);
            Painted::default()
        }
        // Swatches only come for a colour space; anything else is still on its way.
        (Shown::Rendering | Shown::Ready(Picture::Swatches(_)), _) => {
            let (rect, _) = ui.allocate_exact_size(viewport, Sense::hover());
            ui.put(
                rect,
                Label::new(
                    RichText::new(RENDERING)
                        .font(fonts::ui(tokens::text::BODY))
                        .color(tokens::TEXT_3),
                ),
            );
            Painted::default()
        }
    }
}

/// How many items `item` wide, `gap` apart, fit in `width`: at least one.
fn per_row(width: f32, item: f32, gap: f32) -> usize {
    usize_from_f32_trunc(((width + gap) / (item + gap)).floor().max(1.0))
}

/// An axial shading with an axis: its picture is a bar along it.
fn is_bar(visual: &Visual) -> bool {
    matches!(&visual.kind, VisualKind::Shading(shading) if shading.axis.is_some())
}

/// The two-tone checkerboard behind pictures, one quad with a repeating 2 x 2 texture.
fn checkerboard(ui: &Ui, rect: Rect, corners: CornerRadius) {
    let id = Id::unique("pdfxray-preview-checkerboard");
    let texture = ui
        .ctx()
        .data_mut(|d| d.get_temp::<TextureHandle>(id))
        .unwrap_or_else(|| {
            let (dark, light) = (tokens::CHECKER_DARK, tokens::CHECKER_LIGHT);
            let image = egui::ColorImage::new([2, 2], vec![dark, light, light, dark]);
            let texture =
                ui.ctx()
                    .load_texture("preview-checkerboard", image, TextureOptions::NEAREST_REPEAT);
            ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
    let uv = Rect::from_min_max(Pos2::ZERO, (rect.size() / (2.0 * CHECKER)).to_pos2());
    ui.painter()
        .add(RectShape::filled(rect, corners, Color32::WHITE).with_texture(texture.id(), uv));
}

/// The whole texture.
fn full_uv() -> Rect {
    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))
}

/// `p` on the grid of physical pixels, so a picture shown pixel for pixel stays sharp.
fn snap(ui: &Ui, p: Pos2) -> Pos2 {
    let ppp = ui.ctx().pixels_per_point();
    pos2((p.x * ppp).round() / ppp, (p.y * ppp).round() / ppp)
}

/// Announces `rect` as the picture `label` for assistive technology.
fn announce(ui: &Ui, rect: Rect, id: impl egui::AsIdSalt, label: &str) {
    let response = ui.interact(rect, ui.make_persistent_id(id), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, label));
}

/// An image, nearest-neighbour: fitted by a whole factor (a fraction only when it must shrink),
/// or one preview pixel per screen pixel. The caption under it states the factor in screen
/// pixels per image pixel. Returns that factor.
fn image(
    ui: &mut Ui,
    bitmap: &Bitmap,
    image: &ImageVisual,
    r: ObjRef,
    viewport: Vec2,
    variant: Variant,
) -> f32 {
    let ppp = ui.ctx().pixels_per_point();
    let (w, h) = (f32_from_u32(image.width), f32_from_u32(image.height));
    let room = viewport - vec2(2.0 * SIDE, 2.0 * PICTURE_PAD + CAPTION_GAP + CAPTION_H);
    let fitted = (room.x / w).min(room.y / h).max(f32::MIN_POSITIVE) * ppp;
    let preview_px = f32_from_u32(bitmap.size.0) / w;
    let factor = match variant {
        Variant::Centre(PreviewScale::Actual) => preview_px,
        _ if fitted >= 1.0 => fitted.floor(),
        _ => fitted,
    };
    let size = vec2(w, h) * factor / ppp;
    let text = caption(image.width, image.height, factor);
    let caption_w = ui
        .painter()
        .layout_no_wrap(text.clone(), fonts::mono(tokens::mono::CAPTION), Color32::WHITE)
        .size()
        .x;
    let content = vec2(
        size.x.max(caption_w) + 2.0 * SIDE,
        size.y + CAPTION_GAP + CAPTION_H + 2.0 * PICTURE_PAD,
    );
    let (area, _) = ui.allocate_exact_size(content.max(viewport), Sense::hover());
    let top = area.min.y + ((area.height() - size.y - CAPTION_GAP - CAPTION_H) / 2.0).max(PICTURE_PAD);
    let left = (area.center().x - size.x / 2.0).max(area.min.x + SIDE);
    let rect = Rect::from_min_size(snap(ui, pos2(left, top)), size);
    announce(ui, rect, ("object-preview", r), &image_label(r));
    ui.painter()
        .image(bitmap.texture.id(), rect, full_uv(), Color32::WHITE);
    ui.painter().rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0, tokens::PIXEL_BOUNDS),
        StrokeKind::Outside,
    );
    text_at(
        ui,
        pos2(rect.min.x, rect.max.y + CAPTION_GAP),
        caption_w + 4.0,
        RichText::new(text)
            .font(fonts::mono(tokens::mono::CAPTION))
            .color(tokens::TEXT_3),
        false,
    );
    factor
}

/// A drawing (a form, a pattern, a page, a shading over its area), smoothed: fitted, never
/// larger than a point per pixel, or one preview pixel per screen pixel.
fn picture(ui: &mut Ui, bitmap: &Bitmap, r: ObjRef, viewport: Vec2, variant: Variant) {
    let ppp = ui.ctx().pixels_per_point();
    let natural = vec2(f32_from_u32(bitmap.size.0), f32_from_u32(bitmap.size.1));
    let room = viewport - Vec2::splat(2.0 * PICTURE_PAD);
    let scale = match variant {
        Variant::Centre(PreviewScale::Actual) => 1.0 / ppp,
        _ => (room.x / natural.x).min(room.y / natural.y).min(1.0),
    };
    let size = natural * scale;
    let (area, _) = ui.allocate_exact_size(
        (size + Vec2::splat(2.0 * PICTURE_PAD)).max(viewport),
        Sense::hover(),
    );
    let rect = Rect::from_center_size(area.center(), size);
    let rect = Rect::from_min_size(snap(ui, rect.min), size);
    announce(ui, rect, ("object-preview", r), &image_label(r));
    ui.painter()
        .image(bitmap.texture.id(), rect, full_uv(), Color32::WHITE);
    ui.painter().rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0, tokens::PIXEL_BOUNDS),
        StrokeKind::Outside,
    );
}

/// Where `mask` lands when its pen starts at `pen` (the left end of the baseline is not known,
/// the top of the glyph box is: `pen.y`) and its em is `em` points.
fn mask_rect(mask: &Mask, pen: Pos2, em: f32) -> Rect {
    let s = em / mask.em;
    let size = vec2(f32_from_u32(mask.bitmap.size.0), f32_from_u32(mask.bitmap.size.1)) * s;
    Rect::from_min_size(pen - Vec2::splat(mask.pad * s), size)
}

/// The width of the ink of `mask` (its advance, the transparent padding left out) at `em`
/// points.
fn glyph_box_w(mask: &Mask, em: f32) -> f32 {
    let w = f32_from_u32(mask.bitmap.size.0);
    (w - 2.0 * mask.pad) * em / mask.em
}

/// The height of the glyph box of `mask` (ascent to descent) at `em` points.
fn glyph_box_h(mask: &Mask, em: f32) -> f32 {
    let h = f32_from_u32(mask.bitmap.size.1);
    (h - 2.0 * mask.pad) * em / mask.em
}

/// An embedded font: the specimen in its own program, in the text colour, then a cell per glyph
/// the file shows with it, its code under it.
fn font(
    ui: &mut Ui,
    specimen: Option<&Mask>,
    glyphs: &[(CharCode, Mask)],
    r: ObjRef,
    viewport: Vec2,
    variant: Variant,
) {
    let ppp = ui.ctx().pixels_per_point();
    let width = viewport.x - 2.0 * SIDE;
    // The specimen's em: its design size, smaller when it would not fit, or one mask pixel per
    // screen pixel.
    let specimen_em = specimen.map(|mask| {
        let advance = glyph_box_w(mask, 1.0);
        match variant {
            Variant::Centre(PreviewScale::Actual) => mask.em / ppp,
            Variant::Centre(PreviewScale::Fit) => SPECIMEN_PT.min(width / advance.max(0.1)),
            Variant::Inspector => SPECIMEN_PT_SMALL.min(width / advance.max(0.1)),
        }
    });
    let mut y = TOP;
    let specimen_at = y;
    if let (Some(mask), Some(em)) = (specimen, specimen_em) {
        y += glyph_box_h(mask, em) + BLOCK_GAP;
    }
    let label_y = y;
    y += CAPTION_H + 5.0;
    let per_row = per_row(width, CELL.x, CELL_GAP);
    let rows = glyphs.len().div_ceil(per_row);
    let cells_h = f32_from_usize(rows) * (CELL.y + CELL_GAP) - CELL_GAP;
    let cells_y = y;
    let specimen_w = match (specimen, specimen_em) {
        (Some(mask), Some(em)) => glyph_box_w(mask, em),
        _ => 0.0,
    };
    let content = vec2(specimen_w + 2.0 * SIDE, cells_y + cells_h.max(0.0) + BLOCK_GAP);
    let (area, _) = ui.allocate_exact_size(content.max(viewport), Sense::hover());
    let origin = area.min;

    if let (Some(mask), Some(em)) = (specimen, specimen_em) {
        let rect = mask_rect(mask, origin + vec2(SIDE, specimen_at), em);
        let rect = Rect::from_min_size(snap(ui, rect.min), rect.size());
        announce(ui, rect, ("object-preview", r), &image_label(r));
        ui.painter()
            .image(mask.bitmap.texture.id(), rect, full_uv(), tokens::SPECIMEN_INK);
    }
    if glyphs.is_empty() {
        return;
    }
    text_at(
        ui,
        origin + vec2(SIDE, label_y),
        width,
        RichText::new(GLYPHS_LABEL)
            .font(fonts::mono(tokens::mono::CAPTION))
            .color(tokens::TEXT_3),
        false,
    );
    let mut block = Rect::NOTHING;
    for (i, (code, mask)) in glyphs.iter().enumerate() {
        let (column, row) = (f32_from_usize(i % per_row), f32_from_usize(i / per_row));
        let cell = Rect::from_min_size(
            origin
                + vec2(
                    SIDE + column * (CELL.x + CELL_GAP),
                    cells_y + row * (CELL.y + CELL_GAP),
                ),
            CELL,
        );
        block = block.union(cell);
        cell_ui(ui, cell, code, mask);
    }
    if specimen.is_none() {
        announce(ui, block, ("object-preview", r), &image_label(r));
    }
}

/// One glyph cell: the glyph in the font's program, centred, and its code under it.
fn cell_ui(ui: &mut Ui, cell: Rect, code: &CharCode, mask: &Mask) {
    ui.painter().rect(
        cell,
        tokens::RADIUS_MD,
        tokens::GLYPH_CELL,
        Stroke::new(1.0, tokens::GLYPH_CELL_HAIRLINE),
        StrokeKind::Inside,
    );
    // The mask is placed with its pen at the origin: its top-left corner is above and left of
    // it by the mask's padding, so the ascent lands `CELL_ASCENT_Y` into the cell.
    let glyph = mask_rect(mask, Pos2::ZERO, CELL_GLYPH_PT);
    let at = pos2(
        cell.center().x - glyph.width() / 2.0,
        cell.min.y + CELL_ASCENT_Y + glyph.min.y,
    );
    let rect = Rect::from_min_size(snap(ui, at), glyph.size());
    ui.painter()
        .with_clip_rect(cell)
        .image(mask.bitmap.texture.id(), rect, full_uv(), tokens::SPECIMEN_INK);
    announce(ui, cell, ("glyph-cell", &code.hex), &glyph_label(code));
    let font = fonts::mono(tokens::mono::TINY);
    let code_w = ui
        .painter()
        .layout_no_wrap(code.hex.clone(), font.clone(), Color32::WHITE)
        .size()
        .x;
    text_at(
        ui,
        pos2(cell.center().x - code_w / 2.0, cell.min.y + CELL_CODE_Y),
        code_w + 2.0,
        RichText::new(&code.hex).font(font).color(tokens::TEXT_3),
        false,
    );
}

/// A font without its program: the amber frame that says so, and a dimmed specimen in the app's
/// own font, labelled as not the file's. The frame hugs what it holds ([`FRAME_PAD`] under the
/// caption) and is centred in the canvas, so no empty band is left under the specimen.
fn not_embedded(ui: &mut Ui, viewport: Vec2, variant: Variant) {
    let (area, _) = ui.allocate_exact_size(viewport, Sense::hover());
    let inspector = variant == Variant::Inspector;
    let title_size = if inspector { 13.0 } else { 14.0 };
    let specimen_size = if inspector { FALLBACK_PT_SMALL } else { FALLBACK_PT };
    let frame_x = area.x_range().shrink(FRAME_INSET);
    let text_w = frame_x.span() - FRAME_TEXT_X - FRAME_PAD;
    let inner_w = frame_x.span() - 2.0 * FRAME_PAD;

    let title = (NOT_EMBEDDED, fonts::semibold(title_size), tokens::WARN);
    let why = (!inspector).then(|| (NOT_EMBEDDED_WHY, fonts::ui(WHY_PT), tokens::TEXT_2));
    let specimen = (
        pdfxray_core::SPECIMEN,
        fonts::ui(specimen_size),
        tokens::FALLBACK_INK,
    );
    let label = (FALLBACK_LABEL, fonts::mono(tokens::mono::CAPTION), tokens::TEXT_3);

    // Where each block starts, from the frame's top edge, measured before anything is painted.
    let height = |(text, font, _): &(&str, FontId, Color32), wrap: f32| {
        ui.painter()
            .layout((*text).to_owned(), font.clone(), Color32::WHITE, wrap)
            .size()
            .y
    };
    let icon_y = FRAME_PAD;
    let title_y = icon_y + 8.0 - title_size * 0.62;
    // The inspector has no room for why: the title says enough.
    let mut y = title_y + height(&title, f32::INFINITY) + if inspector { 12.0 } else { 6.0 };
    let why_y = y;
    if let Some(why) = &why {
        y += height(why, text_w) + BLOCK_GAP;
    }
    let specimen_y = y;
    y += height(&specimen, f32::INFINITY) + 6.0;
    let label_y = y;
    y += height(&label, f32::INFINITY);
    let frame_h = y + FRAME_PAD;

    let top = (area.center().y - frame_h / 2.0).max(area.min.y + FRAME_INSET);
    let frame = Rect::from_x_y_ranges(frame_x, top..=top + frame_h);
    ui.painter().rect(
        frame,
        tokens::RADIUS_LG,
        tokens::WARN_FRAME,
        Stroke::new(1.0, tokens::WARN_FRAME_HAIRLINE),
        StrokeKind::Inside,
    );
    let icon = Rect::from_min_size(frame.min + vec2(FRAME_PAD, icon_y), Vec2::splat(16.0));
    Icon::Warning.paint(ui, icon, 16.0, tokens::WARN);
    let rich = |(text, font, color): (&str, FontId, Color32)| RichText::new(text).font(font).color(color);
    let text_x = frame.min.x + FRAME_TEXT_X;
    text_at(
        ui,
        pos2(text_x, frame.min.y + title_y),
        text_w,
        rich(title),
        false,
    );
    if let Some(why) = why {
        text_at(ui, pos2(text_x, frame.min.y + why_y), text_w, rich(why), true);
    }
    let left = frame.min.x + FRAME_PAD;
    text_at(
        ui,
        pos2(left, frame.min.y + specimen_y),
        inner_w,
        rich(specimen),
        false,
    );
    text_at(ui, pos2(left, frame.min.y + label_y), inner_w, rich(label), false);
}

/// An axial shading: its bar, the stops on its lower edge, and (on the centre card) their values.
fn bar(ui: &mut Ui, bitmap: &Bitmap, shading: &ShadingVisual, r: ObjRef, viewport: Vec2, variant: Variant) {
    let (area, _) = ui.allocate_exact_size(viewport, Sense::hover());
    let small = variant == Variant::Inspector;
    let (top, depth) = if small {
        (BAR_TOP_SMALL, BAR_DEPTH_SMALL)
    } else {
        (BAR_TOP, BAR_DEPTH)
    };
    let rect = Rect::from_min_size(
        area.min + vec2(SIDE, top),
        vec2((area.width() - 2.0 * SIDE).max(16.0), depth),
    );
    announce(ui, rect, ("object-preview", r), &image_label(r));
    ui.painter().add(
        RectShape::filled(rect, BAR_RADIUS, Color32::WHITE).with_texture(bitmap.texture.id(), full_uv()),
    );
    ui.painter().rect_stroke(
        rect,
        BAR_RADIUS,
        Stroke::new(1.0, tokens::SWATCH_HAIRLINE),
        StrokeKind::Inside,
    );
    let last = shading.stops.len().saturating_sub(1);
    let font = fonts::mono(tokens::mono::CAPTION);
    for (i, stop) in shading.stops.iter().enumerate() {
        let x = rect.min.x + rect.width() * f32_from_f64(stop.position.clamp(0.0, 1.0));
        let centre = pos2(x, rect.max.y + STOP_DROP);
        let diamond = vec![
            centre - vec2(0.0, STOP_HALF),
            centre + vec2(STOP_HALF, 0.0),
            centre + vec2(0.0, STOP_HALF),
            centre - vec2(STOP_HALF, 0.0),
        ];
        ui.painter().add(PathShape::convex_polygon(
            diamond,
            tokens::SPECIMEN_INK,
            Stroke::new(1.0, tokens::BG),
        ));
        if small {
            continue;
        }
        let text = stop_text(stop);
        let w = ui
            .painter()
            .layout_no_wrap(text.clone(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let left = match i {
            0 => x - STOP_HALF,
            i if i == last => x + STOP_HALF - w,
            _ => x - w / 2.0,
        };
        text_at(
            ui,
            pos2(left, centre.y + STOP_HALF + 8.0),
            w + 2.0,
            RichText::new(text).font(font.clone()).color(tokens::TEXT_3),
            false,
        );
    }
}

/// The swatches of a colour space, in the colours the engine painted: a palette row with the
/// index under each (the components for other spaces). They shrink to fit unless shown 1:1.
fn swatches(
    ui: &mut Ui,
    colors: &[Color32],
    space: &ColorSpaceVisual,
    r: ObjRef,
    viewport: Vec2,
    variant: Variant,
) {
    let centre = matches!(variant, Variant::Centre(_));
    let width = viewport.x - 2.0 * SIDE;
    let start = if centre { TOP + CAPTION_H + 5.0 } else { TOP };
    let base = if centre { SWATCH } else { SWATCH_SMALL };
    let value_h = |size: f32| {
        if centre && size >= SWATCH_VALUE_MIN {
            SWATCH_VALUE_H
        } else {
            0.0
        }
    };
    let layout = |size: f32| {
        let per_row = per_row(width, size, SWATCH_GAP);
        let rows = colors.len().div_ceil(per_row);
        let height = f32_from_usize(rows) * (size + value_h(size) + SWATCH_GAP) - SWATCH_GAP;
        (per_row, height)
    };
    let room = viewport.y - start - TOP;
    let mut size = base;
    if variant != Variant::Centre(PreviewScale::Actual) {
        while size > SWATCH_MIN && layout(size).1 > room {
            size -= 1.0;
        }
    }
    let (per_row, height) = layout(size);
    let (area, _) = ui.allocate_exact_size(
        vec2(viewport.x, start + height + TOP).max(viewport),
        Sense::hover(),
    );
    if centre {
        text_at(
            ui,
            area.min + vec2(SIDE, TOP),
            width,
            RichText::new(swatches_title(space))
                .font(fonts::mono(tokens::mono::CAPTION))
                .color(tokens::TEXT_3),
            false,
        );
    }
    let radius = (5.0 * size / SWATCH).max(2.0);
    let step = vec2(size + SWATCH_GAP, size + value_h(size) + SWATCH_GAP);
    let mut block = Rect::NOTHING;
    for (i, color) in colors.iter().enumerate() {
        let (column, row) = (f32_from_usize(i % per_row), f32_from_usize(i / per_row));
        let swatch = Rect::from_min_size(
            area.min + vec2(SIDE + column * step.x, start + row * step.y),
            Vec2::splat(size),
        );
        block = block.union(swatch);
        ui.painter().rect(
            swatch,
            radius,
            *color,
            Stroke::new(1.0, tokens::SWATCH_HAIRLINE),
            StrokeKind::Inside,
        );
        announce(ui, swatch, ("swatch", i), &swatch_label(i, *color));
        if value_h(size) > 0.0 {
            text_at(
                ui,
                swatch.left_bottom() + vec2(2.0, 4.0),
                size + SWATCH_GAP,
                RichText::new(swatch_value(space, i))
                    .font(fonts::mono(tokens::mono::TINY))
                    .color(tokens::TEXT_3),
                false,
            );
        }
    }
    if block.is_positive() {
        announce(ui, block, ("object-preview", r), &image_label(r));
    }
}

/// The warning icon, `title` and why, at the top of the canvas.
fn unavailable(ui: &mut Ui, title: &str, reason: &str) {
    Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        ui.horizontal(|ui| {
            Icon::Warning.show(ui, 13.0, tokens::WARN);
            ui.label(
                RichText::new(title)
                    .font(fonts::semibold(tokens::text::BODY))
                    .color(tokens::TEXT),
            );
        });
        ui.add(
            Label::new(
                RichText::new(reason)
                    .font(fonts::ui(tokens::text::BODY))
                    .color(tokens::TEXT_2),
            )
            .wrap(),
        );
    });
}

#[cfg(test)]
mod tests {
    use egui::{CornerRadius, Shape};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use pdfxray_core::numeric::usize_from_u32;
    use pdfxray_core::{ColorSpaceVisual, ImageVisual, ShadingStop, ShadingVisual};
    use pretty_assertions::assert_eq;

    use super::*;

    /// What one drawing call laid out: the area it took, and what it returned.
    struct Drawn<T> {
        area: Rect,
        out: T,
    }

    /// A harness that runs `draw` at `ppp` pixels per point and keeps the area it took.
    fn drawn<'a, T: Default>(ppp: f32, mut draw: impl FnMut(&mut Ui) -> T + 'a) -> Harness<'a, Drawn<T>> {
        let mut harness = Harness::builder()
            .with_size(vec2(1200.0, 1200.0))
            .with_pixels_per_point(ppp)
            .with_context_setup(crate::theme::install)
            .build_ui_state(
                move |ui, drawn: &mut Drawn<T>| {
                    let inner = ui.scope(|ui| draw(ui));
                    drawn.area = inner.response.rect;
                    drawn.out = inner.inner;
                },
                Drawn {
                    area: Rect::NOTHING,
                    out: T::default(),
                },
            );
        harness.run();
        harness
    }

    fn r() -> ObjRef {
        ObjRef::new(5, 0)
    }

    /// A white bitmap of `size` pixels on the GPU of `ctx`.
    fn bitmap(ctx: &egui::Context, size: (u32, u32)) -> Bitmap {
        let (w, h) = (usize_from_u32(size.0), usize_from_u32(size.1));
        let image = egui::ColorImage::new([w, h], vec![Color32::WHITE; w * h]);
        Bitmap {
            texture: ctx.load_texture("canvas-test", image, TextureOptions::NEAREST),
            size,
        }
    }

    fn mask(ctx: &egui::Context, size: (u32, u32), em: f32, pad: f32) -> Mask {
        Mask {
            bitmap: bitmap(ctx, size),
            em,
            pad,
        }
    }

    fn code(hex: &str) -> CharCode {
        CharCode {
            value: u32::from_str_radix(hex, 16).unwrap_or(0),
            hex: hex.to_owned(),
            bytes: 1,
            known: true,
        }
    }

    fn image_visual(width: u32, height: u32) -> ImageVisual {
        ImageVisual {
            width,
            height,
            bits_per_component: Some(8),
            color_space: Some("DeviceRGB".to_owned()),
            image_mask: false,
            soft_mask: false,
        }
    }

    fn palette(n: usize) -> ColorSpaceVisual {
        ColorSpaceVisual {
            family: "Indexed".to_owned(),
            summary: format!("Indexed (Base=DeviceRGB, HiVal={})", n - 1),
            components: 1,
            icc_profile: false,
            swatches: (0..n)
                .map(|i| vec![f64::from(u32::try_from(i).unwrap_or(0))])
                .collect(),
            columns: n,
        }
    }

    /// The rectangle of the node `name` with `role`.
    fn rect_of<S>(harness: &Harness<'_, S>, role: Role, name: &str) -> Rect {
        harness.get_by_role_and_label(role, name).rect()
    }

    /// The rectangle announced as the picture of `r()`.
    fn picture_rect<S>(harness: &Harness<'_, S>) -> Rect {
        rect_of(harness, Role::Image, &image_label(r()))
    }

    /// Every shape of the last frame, groups flattened.
    fn shapes<S>(harness: &Harness<'_, S>) -> Vec<Shape> {
        fn flatten(shape: &Shape, out: &mut Vec<Shape>) {
            match shape {
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| flatten(shape, out)),
                other => out.push(other.clone()),
            }
        }
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            flatten(&clipped.shape, &mut out);
        }
        out
    }

    /// Each text painted as `text`: how many rows it takes and whether it was cut.
    fn layout_of<S>(harness: &Harness<'_, S>, text: &str) -> Vec<(usize, bool)> {
        shapes(harness)
            .iter()
            .filter_map(|shape| match shape {
                Shape::Text(t) if t.galley.text() == text => Some((t.galley.rows.len(), t.galley.elided)),
                _ => None,
            })
            .collect()
    }

    /// The rectangle of the text painted as `text`.
    fn text_rect<S>(harness: &Harness<'_, S>, text: &str) -> Rect {
        shapes(harness)
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(t) if t.galley.text() == text => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no text `{text}`"))
    }

    #[test]
    fn a_row_holds_as_many_whole_items_as_fit_and_at_least_one() {
        // Two 44-point items and their 8-point gap need 96 points; three need 148.
        let fits = [96.0, 95.0, 148.0, 10.0].map(|width| per_row(width, 44.0, 8.0));

        assert_eq!(fits, [2, 1, 3, 1]);
        // Smoke: no gap, no item: 100 / 25 is four.
        assert_eq!(per_row(100.0, 25.0, 0.0), 4);
    }

    #[test]
    fn a_point_lands_on_the_nearest_physical_pixel() {
        let p = pos2(10.3, 20.8);

        let retina = drawn(2.0, |ui| snap(ui, p));

        assert_eq!(retina.state().out, pos2(10.5, 21.0));
        // Smoke: at one pixel per point it lands on whole points.
        assert_eq!(drawn(1.0, |ui| snap(ui, p)).state().out, pos2(10.0, 21.0));
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the factors and positions compared are exact")]
    fn an_image_is_fitted_by_a_whole_factor_on_the_side_with_less_room() {
        // The room is the viewport less 24 a side across, and less 18 + 18 of padding, an 8-point
        // gap and the 13-point caption down.
        let fitted = |pixels: (u32, u32), viewport: Vec2| {
            let harness = drawn(1.0, |ui| {
                let shown = bitmap(ui.ctx(), pixels);
                image(
                    ui,
                    &shown,
                    &image_visual(pixels.0, pixels.1),
                    r(),
                    viewport,
                    Variant::Inspector,
                )
            });
            (harness.state().out, picture_rect(&harness).size())
        };

        // 2 × 1 in 100 × 400: 52 points across for 2 pixels.
        assert_eq!(fitted((2, 1), vec2(100.0, 400.0)), (26.0, vec2(52.0, 26.0)));
        // 1 × 2 in 400 × 100: 43 points down for 2 pixels, 21.5, so ×21.
        assert_eq!(fitted((1, 2), vec2(400.0, 100.0)), (21.0, vec2(21.0, 42.0)));
        // Smoke: an image that fits nowhere is shown by a fraction.
        assert_eq!(fitted((200, 200), vec2(100.0, 400.0)).0, 0.26);
    }

    #[test]
    fn an_image_counts_its_factor_in_screen_pixels() {
        // 2 × 1 in 100 × 400 at two pixels per point: 26 points, 52 screen pixels, a pixel.
        let fitted = drawn(2.0, |ui| {
            let shown = bitmap(ui.ctx(), (2, 1));
            image(
                ui,
                &shown,
                &image_visual(2, 1),
                r(),
                vec2(100.0, 400.0),
                Variant::Inspector,
            )
        });
        // 1:1: a 4 × 2 image previewed at 8 × 4 pixels takes one screen pixel per preview pixel.
        let actual = drawn(2.0, |ui| {
            let shown = bitmap(ui.ctx(), (8, 4));
            image(
                ui,
                &shown,
                &image_visual(4, 2),
                r(),
                vec2(100.0, 400.0),
                Variant::Centre(PreviewScale::Actual),
            )
        });

        assert_eq!(
            [
                (fitted.state().out, picture_rect(&fitted).size()),
                (actual.state().out, picture_rect(&actual).size()),
            ],
            [(52.0, vec2(52.0, 26.0)), (2.0, vec2(4.0, 2.0))]
        );
        // Smoke: the picture is announced as an image that can be read.
        assert!(
            !fitted
                .get_by_role_and_label(Role::Image, &image_label(r()))
                .accesskit_node()
                .is_disabled()
        );
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the factors and positions compared are exact")]
    fn an_image_larger_than_the_canvas_scrolls_to_its_margins_and_its_caption() {
        let harness = drawn(1.0, |ui| {
            let shown = bitmap(ui.ctx(), (300, 200));
            image(
                ui,
                &shown,
                &image_visual(300, 200),
                r(),
                vec2(200.0, 100.0),
                Variant::Centre(PreviewScale::Actual),
            )
        });

        let area = harness.state().area;
        // 24 on each side; 18 above, the image, the 8-point gap, the 13-point caption, 18 below.
        assert_eq!(area.size(), vec2(348.0, 257.0));
        assert_eq!(
            picture_rect(&harness),
            Rect::from_min_size(area.min + vec2(24.0, 18.0), vec2(300.0, 200.0))
        );
        // Smoke: shown 1:1.
        assert_eq!(harness.state().out, 1.0);
    }

    /// The area `picture` takes and where it puts a `pixels` bitmap in `viewport`.
    fn picture_in(ppp: f32, pixels: (u32, u32), viewport: Vec2, variant: Variant) -> (Vec2, Rect) {
        let harness = drawn(ppp, |ui| {
            let shown = bitmap(ui.ctx(), pixels);
            picture(ui, &shown, r(), viewport, variant);
        });
        let area = harness.state().area;
        let at = picture_rect(&harness);
        (area.size(), at.translate(-area.min.to_vec2()))
    }

    #[test]
    fn a_drawing_shrinks_to_fit_its_longer_side_and_sits_in_the_middle() {
        let fit = Variant::Centre(PreviewScale::Fit);
        let square = vec2(236.0, 236.0);

        // 200 × 200 of room inside 18 points of padding: halved either way.
        assert_eq!(
            [
                picture_in(1.0, (400, 100), square, fit),
                picture_in(1.0, (100, 400), square, fit),
            ],
            [
                (square, Rect::from_min_size(pos2(18.0, 93.0), vec2(200.0, 50.0))),
                (square, Rect::from_min_size(pos2(93.0, 18.0), vec2(50.0, 200.0))),
            ]
        );
        // Smoke: a small one is never enlarged.
        assert_eq!(
            picture_in(1.0, (40, 20), square, Variant::Inspector),
            (square, Rect::from_min_size(pos2(98.0, 108.0), vec2(40.0, 20.0)))
        );
    }

    #[test]
    fn a_drawing_shown_one_to_one_takes_a_screen_pixel_per_pixel_and_scrolls_past_its_padding() {
        let actual = Variant::Centre(PreviewScale::Actual);

        // At two pixels per point, 400 × 100 pixels are 200 × 50 points.
        assert_eq!(
            picture_in(2.0, (400, 100), vec2(236.0, 236.0), actual),
            (
                vec2(236.0, 236.0),
                Rect::from_min_size(pos2(18.0, 93.0), vec2(200.0, 50.0))
            )
        );
        // Larger than its canvas: the area is the drawing and 18 points around it.
        assert_eq!(
            picture_in(1.0, (400, 300), vec2(200.0, 200.0), actual),
            (
                vec2(436.0, 336.0),
                Rect::from_min_size(pos2(18.0, 18.0), vec2(400.0, 300.0))
            )
        );
        // Smoke: fitted, the same drawing shrinks into the canvas.
        assert_eq!(
            picture_in(1.0, (400, 300), vec2(200.0, 200.0), Variant::Inspector)
                .1
                .size()
                .round(),
            vec2(164.0, 123.0)
        );
    }

    /// What `font` draws in `viewport`: the area it takes, and the specimen's rectangle in it.
    fn specimen_in(ppp: f32, pixels: (u32, u32), viewport: Vec2, variant: Variant) -> (Vec2, Rect) {
        let harness = drawn(ppp, |ui| {
            let specimen = mask(ui.ctx(), pixels, 100.0, 10.0);
            font(ui, Some(&specimen), &[], r(), viewport, variant);
        });
        let area = harness.state().area;
        (area.size(), picture_rect(&harness).translate(-area.min.to_vec2()))
    }

    #[test]
    fn a_specimen_too_wide_for_its_size_shrinks_to_the_canvas() {
        // 100 pixels per em, 10 of padding: 420 pixels are a 4-em line, 820 an 8-em one. The room
        // is the viewport less 24 a side: 200 points, so 50 points an em, or 25.
        assert_eq!(
            [
                specimen_in(
                    1.0,
                    (420, 100),
                    vec2(248.0, 400.0),
                    Variant::Centre(PreviewScale::Fit)
                )
                .1,
                specimen_in(1.0, (820, 100), vec2(248.0, 160.0), Variant::Inspector).1,
            ],
            [
                Rect::from_min_size(pos2(19.0, 13.0), vec2(210.0, 50.0)),
                Rect::from_min_size(pos2(22.0, 16.0), vec2(205.0, 25.0)),
            ]
        );
        // Smoke: a short one keeps its design size of 56 points.
        assert_eq!(
            specimen_in(
                1.0,
                (120, 100),
                vec2(248.0, 400.0),
                Variant::Centre(PreviewScale::Fit)
            )
            .1
            .size()
            .round(),
            vec2(67.0, 56.0)
        );
    }

    #[test]
    fn a_specimen_fitted_to_the_canvas_does_not_make_it_scroll() {
        // The 4-em line above, fitted to the 248-point canvas: its ink takes the 200 points
        // between the two 24-point sides, and its transparent padding needs no extra room.
        let (area, _) = specimen_in(
            1.0,
            (420, 100),
            vec2(248.0, 400.0),
            Variant::Centre(PreviewScale::Fit),
        );

        // The content is shorter than the canvas too, so the area is the canvas.
        assert_eq!(area, vec2(248.0, 400.0));
        // Smoke: in the Inspector the same line fits its canvas too.
        let (area, _) = specimen_in(1.0, (420, 100), vec2(248.0, 160.0), Variant::Inspector);
        assert_eq!(area, vec2(248.0, 160.0));
    }

    #[test]
    fn a_specimen_shown_one_to_one_takes_a_screen_pixel_per_pixel_and_scrolls_past_its_sides() {
        let actual = Variant::Centre(PreviewScale::Actual);

        // At two pixels per point, a 100-pixel em is 50 points.
        assert_eq!(
            specimen_in(2.0, (420, 100), vec2(248.0, 400.0), actual).1,
            Rect::from_min_size(pos2(19.0, 13.0), vec2(210.0, 50.0))
        );
        // Wider than the canvas: 24 points on each side of its 400-point ink (the padding
        // overhangs). Down: 18, the 80-point glyph box, 18 to the caption, the 13-point caption
        // and 5, then 18.
        assert_eq!(
            specimen_in(1.0, (420, 100), vec2(248.0, 100.0), actual),
            (
                vec2(448.0, 152.0),
                Rect::from_min_size(pos2(14.0, 8.0), vec2(420.0, 100.0))
            )
        );
        // Smoke: a narrow one leaves the canvas as it is.
        assert_eq!(
            specimen_in(1.0, (120, 100), vec2(248.0, 200.0), actual).0,
            vec2(248.0, 200.0)
        );
    }

    #[test]
    fn glyph_cells_fill_rows_under_their_caption_and_the_canvas_scrolls_to_the_last_row() {
        // 104 points of room hold two 44-point cells and their 8-point gap.
        let harness = drawn(1.0, |ui| {
            let glyphs: Vec<(CharCode, Mask)> = ["41", "42", "43"]
                .into_iter()
                .map(|hex| (code(hex), mask(ui.ctx(), (24, 30), 24.0, 2.0)))
                .collect();
            font(
                ui,
                None,
                &glyphs,
                r(),
                vec2(152.0, 100.0),
                Variant::Centre(PreviewScale::Fit),
            );
        });

        let area = harness.state().area;
        let cells: Vec<Rect> = ["Glyph 41", "Glyph 42", "Glyph 43"]
            .map(|name| rect_of(&harness, Role::Image, name).translate(-area.min.to_vec2()))
            .into();
        // The caption takes 18 + 13 + 5 points; then rows of 56-point cells, 8 apart.
        assert_eq!(
            cells,
            [
                Rect::from_min_size(pos2(24.0, 36.0), CELL),
                Rect::from_min_size(pos2(76.0, 36.0), CELL),
                Rect::from_min_size(pos2(24.0, 100.0), CELL),
            ]
        );
        // Two rows, 120 points, and 18 under them.
        assert_eq!(area.size(), vec2(152.0, 174.0));
        // The caption is wider than the room: cut on one line, not wrapped.
        assert_eq!(layout_of(&harness, GLYPHS_LABEL), [(1, true)]);
        // Smoke: without a specimen, the cells are announced as the picture.
        assert_eq!(
            picture_rect(&harness).translate(-area.min.to_vec2()),
            Rect::from_min_max(pos2(24.0, 36.0), pos2(120.0, 156.0))
        );
    }

    #[test]
    fn the_not_embedded_frame_keeps_its_text_inside_its_padding_and_cuts_what_does_not_fit() {
        // A narrow canvas: the frame is 126 points wide, the title and why 70, the rest 94.
        let harness = drawn(1.0, |ui| {
            not_embedded(ui, vec2(150.0, 300.0), Variant::Centre(PreviewScale::Fit));
        });

        let frame = shapes(&harness)
            .iter()
            .find_map(|shape| match shape {
                Shape::Rect(r) if r.fill == tokens::WARN_FRAME => Some(r.rect),
                _ => None,
            })
            .expect("the frame");
        let texts = [
            NOT_EMBEDDED,
            NOT_EMBEDDED_WHY,
            pdfxray_core::SPECIMEN,
            FALLBACK_LABEL,
        ];
        let inside = frame.shrink(FRAME_PAD).x_range();
        let outside: Vec<&str> = texts
            .into_iter()
            .filter(|text| {
                let x = text_rect(&harness, text).x_range();
                x.min < inside.min || x.max > inside.max
            })
            .collect();
        assert_eq!(outside, Vec::<&str>::new(), "the frame {frame:?}");
        // Why wraps; the others are cut on one line.
        let why = layout_of(&harness, NOT_EMBEDDED_WHY);
        assert_eq!(
            texts.map(|text| layout_of(&harness, text)),
            [vec![(1, true)], why.clone(), vec![(1, true)], vec![(1, true)]]
        );
        // Smoke: why takes more than one row and is not cut.
        assert!(why[0].0 > 1 && !why[0].1, "{why:?}");
    }

    #[test]
    fn a_not_embedded_frame_taller_than_its_canvas_starts_at_its_inset() {
        let harness = drawn(1.0, |ui| not_embedded(ui, vec2(400.0, 60.0), Variant::Inspector));

        let area = harness.state().area;
        let frame = shapes(&harness)
            .iter()
            .find_map(|shape| match shape {
                Shape::Rect(r) if r.fill == tokens::WARN_FRAME => Some(r.rect),
                _ => None,
            })
            .expect("the frame");
        assert_eq!(frame.min, area.min + vec2(FRAME_INSET, FRAME_INSET));
        // Smoke: it is taller than the canvas.
        assert!(frame.height() > area.height(), "{frame:?} in {area:?}");
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the factors and positions compared are exact")]
    fn a_stop_between_the_ends_of_a_bar_has_its_values_centred_under_it() {
        let stop = |t: f64, color: [f64; 3]| ShadingStop {
            t,
            position: t,
            color: color.to_vec(),
        };
        let shading = ShadingVisual {
            shading_type: Some(2),
            summary: "axial (type 2), DeviceRGB".to_owned(),
            color_space: Some("DeviceRGB".to_owned()),
            area: None,
            axis: None,
            extend: [false, false],
            function_type: Some(3),
            stops: vec![
                stop(0.0, [1.0, 0.0, 0.0]),
                stop(0.5, [0.0, 1.0, 0.0]),
                stop(1.0, [0.0, 0.0, 1.0]),
            ],
        };
        // A 400-point bar from 24 points in: the middle stop is at 224.
        let harness = drawn(1.0, |ui| {
            let shown = bitmap(ui.ctx(), (400, 1));
            bar(
                ui,
                &shown,
                &shading,
                r(),
                vec2(448.0, 200.0),
                Variant::Centre(PreviewScale::Fit),
            );
        });

        let left = harness.state().area.min.x;
        let x = |name: &str, at: fn(Rect) -> f32| {
            let x = at(rect_of(&harness, Role::Label, name)) - left;
            (x * 100.0).round() / 100.0
        };
        assert_eq!(
            [
                x("0 · 1 0 0", |r| r.left()),
                x(".50 · 0 1 0", |r| r.center().x),
                x("1 · 0 0 1", |r| r.right()),
            ],
            [18.0, 224.0, 430.0]
        );
        // Smoke: the bar is 400 points wide.
        assert_eq!(picture_rect(&harness).width(), 400.0);
    }

    /// Where `swatches` puts `n` palette colours in `viewport`: the area and each swatch.
    fn swatches_in(n: usize, viewport: Vec2, variant: Variant) -> (Harness<'static, Drawn<()>>, Vec<Rect>) {
        let colors: Vec<Color32> = (0..n)
            .map(|i| Color32::from_gray(u8::try_from(i * 40).unwrap_or(255)))
            .collect();
        let space = palette(n);
        let harness = drawn(1.0, move |ui| {
            swatches(ui, &colors, &space, r(), viewport, variant);
        });
        let area = harness.state().area;
        let rects = (0..n)
            .map(|i| {
                let gray = u8::try_from(i * 40).unwrap_or(255);
                let name = swatch_label(i, Color32::from_gray(gray));
                rect_of(&harness, Role::Image, &name).translate(-area.min.to_vec2())
            })
            .collect();
        (harness, rects)
    }

    /// The texts of the labels the harness shows, top to bottom as laid out.
    fn labels<S>(harness: &Harness<'_, S>) -> Vec<String> {
        harness
            .query_all_by_role(Role::Label)
            .filter_map(|node| node.value())
            .collect()
    }

    #[test]
    fn swatches_shrink_a_point_at_a_time_until_they_fit_and_keep_values_down_to_24() {
        // 94 points: 36 above for the title, 18 below, 40 left for 24-point swatches and the
        // 16-point values under them.
        let (exact, rects) = swatches_in(2, vec2(448.0, 94.0), Variant::Centre(PreviewScale::Fit));

        assert_eq!(
            rects,
            [
                Rect::from_min_size(pos2(24.0, 36.0), Vec2::splat(24.0)),
                Rect::from_min_size(pos2(56.0, 36.0), Vec2::splat(24.0)),
            ]
        );
        assert_eq!(labels(&exact), ["INDEXED PALETTE · 2 COLOURS", "0", "1"]);
        // Smoke: in 60 points they stop shrinking at 10, without values.
        let (floor, rects) = swatches_in(2, vec2(448.0, 60.0), Variant::Centre(PreviewScale::Fit));
        assert_eq!(rects[0].size(), Vec2::splat(10.0));
        assert_eq!(labels(&floor), ["INDEXED PALETTE · 2 COLOURS"]);
    }

    #[test]
    fn swatches_fill_rows_and_one_to_one_they_keep_their_size_and_scroll() {
        // 112 points of room hold two 40-point swatches and their 8-point gap; a row is 40, the
        // 16-point value and 8.
        let at = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), Vec2::splat(40.0));
        let rows = [
            at(24.0, 36.0),
            at(72.0, 36.0),
            at(24.0, 100.0),
            at(72.0, 100.0),
            at(24.0, 164.0),
        ];

        let (fitted, fitted_rects) = swatches_in(5, vec2(160.0, 400.0), Variant::Centre(PreviewScale::Fit));
        let (actual, actual_rects) =
            swatches_in(5, vec2(160.0, 100.0), Variant::Centre(PreviewScale::Actual));

        assert_eq!(fitted_rects, rows);
        assert_eq!(actual_rects, rows);
        // One to one, the three rows overflow the canvas: 36 + 184 + 18.
        assert_eq!(actual.state().area.size(), vec2(160.0, 238.0));
        // The title is wider than the room: cut on one line, not wrapped.
        assert_eq!(layout_of(&fitted, "INDEXED PALETTE · 5 COLOURS"), [(1, true)]);
        // Smoke: fitted, the canvas keeps its height.
        assert_eq!(fitted.state().area.size(), vec2(160.0, 400.0));
    }

    #[test]
    fn a_value_wider_than_its_swatch_is_cut_at_the_next_swatch() {
        let space = ColorSpaceVisual {
            family: "Lab".to_owned(),
            summary: "Lab".to_owned(),
            components: 3,
            icc_profile: false,
            swatches: vec![vec![0.25, 0.5, 0.75]],
            columns: 1,
        };
        let harness = drawn(1.0, |ui| {
            swatches(
                ui,
                &[Color32::GRAY],
                &space,
                r(),
                vec2(448.0, 400.0),
                Variant::Centre(PreviewScale::Fit),
            );
        });

        let value = ".25 .50 .75";
        let width = text_rect(&harness, value).width();
        // Cut on one line, in the 48 points from the swatch to the next one.
        assert_eq!(layout_of(&harness, value), [(1, true)]);
        assert!(width > SWATCH && width <= SWATCH + SWATCH_GAP, "{width}");
        // Smoke: the swatch keeps its 40 points.
        assert_eq!(picture_rect(&harness).size(), Vec2::splat(SWATCH));
    }

    #[test]
    fn the_inspector_canvas_rounds_its_top_corners_only() {
        let visual = Visual {
            obj: r(),
            kind: VisualKind::Image(image_visual(2, 2)),
        };
        let canvas = |variant: Variant| {
            let harness = drawn(1.0, |ui| {
                show(ui, &Shown::Rendering, &visual, vec2(300.0, 160.0), variant);
            });
            let area = harness.state().area;
            // The canvas is the last rectangle of its colour over the whole area.
            shapes(&harness)
                .iter()
                .rev()
                .find_map(|shape| match shape {
                    Shape::Rect(r) if r.fill == tokens::CHECKER_DARK && r.rect == area => {
                        Some(r.corner_radius)
                    }
                    _ => None,
                })
                .expect("the canvas")
        };

        assert_eq!(
            canvas(Variant::Inspector),
            CornerRadius {
                nw: CANVAS_CORNER,
                ne: CANVAS_CORNER,
                sw: 0,
                se: 0,
            }
        );
        // Smoke: the centre card's canvas is square.
        assert_eq!(canvas(Variant::Centre(PreviewScale::Fit)), CornerRadius::ZERO);
    }
}
