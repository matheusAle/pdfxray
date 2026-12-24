//! The visual diff over the fixture pairs: the pixel grid, the three modes, registration, the
//! geometry refusal, and the header scope the export reads from core.

#![allow(clippy::unwrap_used, clippy::float_cmp)]

use std::collections::HashMap;

use pdfxray_core::{Document, HeaderScope, NodeId, ScopeSource};
use pdfxray_render::annotate::{self, CONFLICT_RING, Grid, Palette, TagShow, TagView};
use pdfxray_render::composite::{self, Comparator, CompositeError, Fit, Mode, Registration, Request, Steps};
use pdfxray_render::{Overlay, PixelGrid, RenderError, RenderSpec, render_page};
use pretty_assertions::assert_eq;

fn open(name: &str) -> Document {
    Document::open(pdfxray_fixtures::pdf_path(name)).unwrap()
}

fn pair(name: &str) -> (Document, Document) {
    let (a, b) = pdfxray_fixtures::pairs::pair(name);
    (Document::open(a).unwrap(), Document::open(b).unwrap())
}

fn request(mode: Mode) -> Request {
    Request {
        mode,
        scale: 1.0,
        fit: Fit::Refuse,
        registration: None,
        comparator: Comparator::same_engine(),
        steps: composite::Steps::NONE,
    }
}

#[test]
fn a_page_drawn_into_a_larger_grid_is_moved_by_its_offset_and_keeps_its_pixels() {
    let doc = open("minimal-one-page");
    let plain = render_page(&doc, 0, &RenderSpec::new(1.0)).unwrap();
    let grid = PixelGrid {
        width: plain.width + 5,
        height: plain.height + 3,
        offset: (5.0, 3.0),
    };

    let moved = render_page(
        &doc,
        0,
        &RenderSpec {
            grid: Some(grid),
            ..RenderSpec::new(1.0)
        },
    )
    .unwrap();

    assert_eq!((moved.width, moved.height), (plain.width + 5, plain.height + 3));
    let px = |page: &pdfxray_render::RenderedPage, x: u32, y: u32| {
        let at = ((y * page.width + x) * 4) as usize;
        page.rgba[at..at + 4].to_vec()
    };
    let differing = (0..plain.height)
        .flat_map(|y| (0..plain.width).map(move |x| (x, y)))
        .filter(|&(x, y)| px(&plain, x, y) != px(&moved, x + 5, y + 3))
        .count();
    assert_eq!(differing, 0);
    assert_eq!(
        moved.page_to_pixel.to_pixel(pdfxray_core::Point::new(0.0, 0.0)).x,
        plain.page_to_pixel.to_pixel(pdfxray_core::Point::new(0.0, 0.0)).x + 5.0
    );
    // Smoke: the page is not blank, so the comparison compared ink.
    assert!(plain.rgba.chunks(4).any(|p| p != [255, 255, 255, 255]));
}

#[test]
fn renumbered_objects_overlay_onto_one_grid_without_a_differing_pixel() {
    let (a, b) = pair("renumber-objects");

    let overlay = composite::composite((&a, 0), (&b, 0), &request(Mode::Overlay)).unwrap();
    let side = composite::composite((&a, 0), (&b, 0), &request(Mode::SideBySide)).unwrap();

    let visual = *overlay.delta.unwrap().visual().unwrap();
    assert_eq!((visual.differing_pixels, visual.anti_aliased), (0, 0));
    assert_eq!((overlay.a.bounds, overlay.registration), (overlay.b.bounds, None));
    assert!(side.width > 2 * overlay.width, "two pages and a gutter");
    // Side by side, pages of one size are on one grid anyway, so they are scored too.
    assert_eq!(side.delta.map(|d| d.differing_pixels()), Some(0));
    // Smoke: shared ink is darker than either tint alone, so there is ink at all.
    assert!(overlay.rgba.chunks(4).any(|p| p[0] < 100 && p[2] < 200));
}

#[test]
fn registration_is_opt_in_and_removes_the_offset_the_pairing_reports() {
    let (a, b) = pair("global-shift-2pt");
    let offset = pdfxray_core::diff::pair(&a, &b).offset.unwrap();
    let registered = Request {
        registration: Some(Registration {
            dx: offset.dx,
            dy: offset.dy,
        }),
        ..request(Mode::Mask)
    };

    let raw = composite::composite((&a, 0), (&b, 0), &request(Mode::Mask)).unwrap();
    let fixed = composite::composite((&a, 0), (&b, 0), &registered).unwrap();

    assert!(raw.delta.unwrap().differing_pixels() > 1000, "{:?}", raw.delta);
    assert_eq!(fixed.delta.unwrap().differing_pixels(), 0);
    assert_eq!(fixed.registration, registered.registration);
    assert_eq!((offset.dx, offset.dy), (2.0, -2.0));
    // Smoke: unregistered, nothing says it was.
    assert_eq!(raw.registration, None);
}

#[test]
fn a_size_mismatch_is_refused_with_the_reason_unless_scaling_b_is_asked_for() {
    let (a, b) = (open("minimal-one-page"), open("tagged-simple"));

    let refused = composite::composite((&a, 0), (&b, 0), &request(Mode::Overlay)).unwrap_err();
    let scaled = composite::composite(
        (&a, 0),
        (&b, 0),
        &Request {
            fit: Fit::ScaleBToA,
            ..request(Mode::Overlay)
        },
    )
    .unwrap();
    let side = composite::composite((&a, 0), (&b, 0), &request(Mode::SideBySide));

    let CompositeError::Geometry(why) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(
        why,
        "the pages differ in size: A is 200.0 x 100.0 pt, B is 200.0 x 200.0 pt"
    );
    assert_eq!(scaled.b_scale, Some(0.5));
    assert_eq!((scaled.width, scaled.height), (200, 100));
    // Smoke: side by side needs no common grid, so it is not refused.
    assert!(side.is_ok());
}

#[test]
fn an_encrypted_side_gets_no_visual_diff_and_says_why() {
    let (a, b) = (open("minimal-one-page"), open("encrypted-stub"));

    let error = composite::composite((&a, 0), (&b, 0), &request(Mode::SideBySide)).unwrap_err();

    assert_eq!(
        error,
        CompositeError::Render {
            side: 'B',
            error: RenderError::Engine(pdfxray_core::EngineError::Encrypted),
        }
    );
    // Smoke: the message names the side and the reason.
    assert!(error.to_string().contains("side B cannot be drawn"), "{error}");
}

#[test]
fn the_legend_gets_a_band_of_its_own_below_the_pages() {
    let (a, b) = pair("move-paragraph-3pt");
    let mut picture = composite::composite((&a, 1), (&b, 1), &request(Mode::Overlay)).unwrap();
    let height = picture.height;
    let legend = annotate::change_legend(Mode::Overlay, annotate::ChangeShow::default(), None, &[], [0; 4]);

    let shapes = picture.annotate(1.0, &Palette::DESIGN, &[], &legend);

    assert!(picture.height > height);
    assert_eq!(picture.rgba.len(), (picture.width * picture.height * 4) as usize);
    let block = shapes
        .iter()
        .find_map(|s| match s.shape {
            Overlay::Frame { rect, .. } => Some(rect),
            _ => None,
        })
        .unwrap();
    assert!(block.y0 >= f64::from(height), "{block:?} overlaps the pages");
    // Smoke: every legend row is drawn.
    let texts = shapes
        .iter()
        .filter(|s| matches!(s.shape, Overlay::Text { .. }))
        .count();
    assert_eq!(texts, legend.rows.len());
}

#[test]
fn header_scopes_come_from_core_so_an_export_draws_the_conflict_ring() {
    let doc = open("table-scope-conflict");
    let tags = doc.tag_boxes(0);
    let scopes: HashMap<NodeId, HeaderScope> = doc.header_scopes(0).into_iter().collect();
    let scope_of = |id: &NodeId| scopes.get(id);
    let view = TagView {
        page: 0,
        tags: &tags,
        artifacts: &[],
        order: None,
        show: TagShow {
            labels: true,
            ..TagShow::default()
        },
        scope_of: &scope_of,
        in_focus: &|_, _| true,
    };

    let shapes = annotate::layout(
        &Grid::page(&doc, 0, 1.0, 1.0).unwrap(),
        &Palette::DESIGN,
        &[annotate::tag_scene(&view)],
        None,
    );

    assert!(
        scopes.values().any(|s| s.source == ScopeSource::Conflict),
        "{scopes:?}"
    );
    assert!(scopes.keys().all(|id| tags.iter().any(|t| &t.id == id)));
    let rings = shapes
        .iter()
        .filter(|s| {
            matches!(&s.shape, Overlay::Frame { stroke: Some(line), fill: None, .. }
                if line.width == CONFLICT_RING && line.ink.rgba == Palette::DESIGN.warn)
        })
        .count();
    let conflicts = scopes
        .values()
        .filter(|s| s.source == ScopeSource::Conflict)
        .count();
    assert_eq!(rings, conflicts);
    // Smoke: a page without tables has no header scopes.
    assert_eq!(open("minimal-one-page").header_scopes(0), Vec::new());
}

#[test]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the pixel bounds of a small picture"
)]
fn each_side_is_cut_at_its_own_step() {
    // graphics-state paints on page 1 from op 3 on; with A cut before anything paints, the
    // left half of a side-by-side is a blank page and the right half is B whole.
    let doc = open("graphics-state");
    let whole = composite::composite((&doc, 0), (&doc, 0), &request(Mode::SideBySide)).unwrap();
    let cut = |steps: Steps| {
        composite::composite(
            (&doc, 0),
            (&doc, 0),
            &Request {
                steps,
                ..request(Mode::SideBySide)
            },
        )
        .unwrap()
    };
    // The pixels of one side's page, inside the bounds the composite reports for it.
    let half = |c: &composite::Composite, right: bool| -> Vec<u8> {
        let bounds = if right { c.b.bounds } else { c.a.bounds };
        let width = c.width as usize;
        let (x0, x1) = (bounds.x0.ceil() as usize, bounds.x1.floor() as usize);
        let (y0, y1) = (bounds.y0.ceil() as usize, bounds.y1.floor() as usize);
        (y0..y1)
            .flat_map(|y| c.rgba[(y * width + x0) * 4..(y * width + x1) * 4].to_vec())
            .collect()
    };
    let a_cut = cut(Steps { a: Some(2), b: None });
    let b_cut = cut(Steps { a: None, b: Some(2) });
    let both_cut = cut(Steps {
        a: Some(2),
        b: Some(2),
    });

    assert_ne!(half(&a_cut, false), half(&whole, false), "A is cut");
    assert_eq!(half(&a_cut, true), half(&whole, true), "B stays whole");
    assert_eq!(half(&b_cut, false), half(&whole, false), "A stays whole");
    assert_ne!(half(&b_cut, true), half(&whole, true), "B is cut");
    // Both cut at once: each half is its own cut.
    assert_eq!(half(&both_cut, false), half(&a_cut, false), "A cut with B");
    assert_eq!(half(&both_cut, true), half(&b_cut, true), "B cut with A");
    // Smoke: a blank page is one colour.
    let blank = half(&a_cut, false);
    assert!(
        blank.chunks(4).all(|px| px == &blank[..4]),
        "nothing painted on A before op 3"
    );
}

/// A one-page document of `/MediaBox [0 0 width height]` (and `crop`, a `/CropBox`, when given)
/// painting `content`.
fn one_page(width: f32, height: f32, crop: Option<&str>, content: &str) -> Document {
    let mut w = pdfxray_fixtures::PdfWriter::new(pdfxray_fixtures::PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    let crop = crop.map(|c| format!(" /CropBox {c}")).unwrap_or_default();
    w.object(
        3,
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}]{crop} /Contents 4 0 R >>"),
    );
    w.stream(4, "", content.as_bytes());
    w.finish_table(&pdfxray_fixtures::Trailer::new(1)).unwrap();
    Document::from_bytes("one-page", w.into_output().unwrap().bytes).unwrap()
}

#[test]
fn b_is_scaled_by_the_smaller_of_the_width_and_height_ratios_and_drawn_at_it() {
    // A is page-boxes page 2, 300 x 400 pt; B is minimal-one-page, 200 x 100 pt. Widths ask
    // for 1.5, heights for 4: B is drawn at 1.5 into A's 300 x 400 grid.
    let (a, b) = (open("page-boxes"), open("minimal-one-page"));
    let scale_b = |fit| {
        composite::composite(
            (&a, 1),
            (&b, 0),
            &Request {
                fit,
                ..request(Mode::Overlay)
            },
        )
    };

    let scaled = scale_b(Fit::ScaleBToA).unwrap();

    let page_a = render_page(&a, 1, &RenderSpec::new(1.0)).unwrap();
    let page_b = render_page(
        &b,
        0,
        &RenderSpec {
            grid: Some(PixelGrid::of(&page_a)),
            ..RenderSpec::new(1.5)
        },
    )
    .unwrap();
    let expected = composite::compose(
        Mode::Overlay,
        &page_a,
        &page_b,
        None,
        Some(1.5),
        &Comparator::same_engine(),
    );
    assert_eq!(
        (scaled.b_scale, scaled.width, scaled.height),
        (Some(1.5), 300, 400)
    );
    assert!(
        scaled == expected,
        "the composite is not B drawn at 1.5 into A's grid"
    );
    // Smoke: without the request, the same pair is refused with the sizes.
    assert_eq!(
        scale_b(Fit::Refuse).unwrap_err(),
        CompositeError::Geometry(
            "the pages differ in size: A is 300.0 x 400.0 pt, B is 200.0 x 100.0 pt".to_owned()
        )
    );
}

#[test]
fn pages_within_one_point_of_each_other_share_a_grid_and_further_apart_are_refused() {
    // A is 100 x 100 pt. B is one point wider, one point taller, then a tenth of a point more.
    // Both paint a 20 x 20 pt square 10 pt from the bottom-left corner; pages are aligned at the
    // top-left, so on the taller B the square is a pixel lower: a row of 20 px only B has and
    // one only A has.
    let a = one_page(100.0, 100.0, None, "0 g 10 10 20 20 re f");
    let verdict = |width, height| {
        let b = one_page(width, height, None, "0 g 10 10 20 20 re f");
        composite::score_pages((&a, 0), (&b, 0), 1.0, &composite_how())
            .map(|s| s.differing_pixels)
            .map_err(|e| e.to_string())
    };

    let verdicts = [
        verdict(101.0, 100.0),
        verdict(100.0, 101.0),
        verdict(101.1, 100.0),
        verdict(100.0, 101.1),
    ];

    let refused = |b: &str| {
        Err(format!(
            "the pages differ in size: A is 100.0 x 100.0 pt, B is {b} pt; not overlaid (scaling B \
             onto A is a separate, explicit choice)"
        ))
    };
    assert_eq!(
        verdicts,
        [Ok(0), Ok(40), refused("101.1 x 100.0"), refused("100.0 x 101.1")]
    );
    // Smoke: the same size is never refused.
    assert_eq!(verdict(100.0, 100.0), Ok(0));
}

/// The default perceptual comparison.
fn composite_how() -> pdfxray_render::score::Perceptual {
    pdfxray_render::score::Perceptual::default()
}

#[test]
fn registration_moves_b_by_the_offset_on_a_page_whose_crop_box_is_not_at_the_origin() {
    // One page on both sides: /CropBox [10 10 90 90] on a 100 x 100 pt page, so page-space
    // (0, 0) is pixel (-10, 90), and a black 20 x 20 pt square at page (30, 30), pixels 20..40
    // x 40..60. Registered by 3 pt right, B is drawn 3 px left: 3 columns of the square are
    // B's alone and 3 A's alone.
    let doc = one_page(100.0, 100.0, Some("[10 10 90 90]"), "0 g 30 30 20 20 re f");
    let registration = Some(Registration { dx: 3.0, dy: 0.0 });
    let mask = |registration| {
        composite::composite(
            (&doc, 0),
            (&doc, 0),
            &Request {
                registration,
                ..request(Mode::Mask)
            },
        )
        .unwrap()
    };

    let registered = mask(registration);

    let page_a = render_page(&doc, 0, &RenderSpec::new(1.0)).unwrap();
    let page_b = render_page(
        &doc,
        0,
        &RenderSpec {
            grid: Some(PixelGrid {
                offset: (-3.0, 0.0),
                ..PixelGrid::of(&page_a)
            }),
            ..RenderSpec::new(1.0)
        },
    )
    .unwrap();
    let visual = *registered.delta.unwrap().visual().unwrap();
    assert_eq!(
        (visual.differing_pixels, visual.ink_added, visual.ink_removed),
        (120, 60, 60)
    );
    assert!(
        registered
            == composite::compose(
                Mode::Mask,
                &page_a,
                &page_b,
                registration,
                None,
                &Comparator::same_engine()
            ),
        "the composite is not B moved 3 px left"
    );
    // Smoke: unregistered, the page matches itself.
    assert_eq!(mask(None).delta.map(|d| d.differing_pixels()), Some(0));
}
