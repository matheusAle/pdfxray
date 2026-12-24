//! Viewer emulation: one page drawn with each viewer's pixel rounding, at one device pixel per
//! point so a point of the page is a pixel of the bitmap (y flipped: page y 30 is pixel row 70).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::cast_possible_truncation)]

use pdfxray_core::Document;
use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};
use pdfxray_render::{
    AcrobatPrefs, Display, Emulation, RenderSpec, RenderedPage, Viewer, ViewerZoom, render_page,
};
use pretty_assertions::assert_eq;

/// A 100 × 100 pt page painting `content`, with Helvetica as `/F1` and a black 2 × 2 image as
/// `/Im1`.
fn page(content: &str) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> /XObject << /Im1 6 0 R >> \
         /ExtGState << /Half << /ca 0.5 >> >> >> >>",
    );
    w.stream(4, "", content.as_bytes());
    w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    w.stream(
        6,
        "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
        &[0, 0, 0, 0],
    );
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("emulate", w.into_output().unwrap().bytes).unwrap()
}

/// `doc`'s page at one pixel per point, rounded as `viewer` rounds.
fn draw(doc: &Document, viewer: Option<Viewer>) -> RenderedPage {
    let spec = RenderSpec {
        viewer,
        ..RenderSpec::new(1.0)
    };
    render_page(doc, 0, &spec).unwrap()
}

/// The grey level of pixel `(x, y)`: 0 black, 255 white.
fn grey(page: &RenderedPage, x: u32, y: u32) -> u8 {
    page.rgba[((y * page.width + x) * 4) as usize]
}

/// The grey levels of pixels `x0..x1` of row `y`.
fn row(page: &RenderedPage, y: u32, xs: std::ops::Range<u32>) -> Vec<u8> {
    xs.map(|x| grey(page, x, y)).collect()
}

/// The grey levels of pixels `y0..y1` of column `x`.
fn column(page: &RenderedPage, x: u32, ys: std::ops::Range<u32>) -> Vec<u8> {
    ys.map(|y| grey(page, x, y)).collect()
}

#[test]
fn acrobat_adjusts_a_thin_stroke_to_a_whole_pixel_and_pdfium_does_not() {
    // A 0.5 pt line whose centre is at pixel row 49.7: drawn at least a pixel wide, it covers
    // 49.2 .. 50.2 unless something moves it.
    let doc = page("0 G 0.5 w 10 50.3 m 90 50.3 l S");

    let own = draw(&doc, None);
    let chrome = draw(&doc, Some(Viewer::Chrome));
    let acrobat = draw(&doc, Some(Viewer::Acrobat));

    // Acrobat centres it on row 49: one black row, nothing below.
    assert_eq!(column(&acrobat, 50, 48..52), [255, 0, 255, 255]);
    // pdfxray and PDFium leave it across two rows, grey.
    let spread = column(&own, 50, 48..52);
    assert!(
        spread[1] > 0 && spread[1] < 128 && spread[2] > 128 && spread[2] < 255,
        "{spread:?}"
    );
    assert_eq!(column(&chrome, 50, 48..52), spread);
}

#[test]
fn pdfium_grows_a_rectangular_clip_out_to_whole_pixels() {
    // A black page clipped to x 20.4 .. 50.4, rows 70 .. 90.
    let doc = page("q 20.4 10 30 20 re W n 0 g 0 0 100 100 re f Q");

    let own = draw(&doc, None);
    let chrome = draw(&doc, Some(Viewer::Chrome));
    let acrobat = draw(&doc, Some(Viewer::Acrobat));

    // PDFium clips to 20 .. 51: both edge columns are solid.
    assert_eq!(row(&chrome, 80, 19..22), [255, 0, 0]);
    assert_eq!(row(&chrome, 80, 49..52), [0, 0, 255]);
    // pdfxray covers 60 % of column 20 and 40 % of column 50.
    let left = row(&own, 80, 19..22);
    let right = row(&own, 80, 49..52);
    assert!(
        left[0] == 255 && left[1] > 64 && left[1] < 160 && left[2] == 0,
        "{left:?}"
    );
    assert!(
        right[0] == 0 && right[1] > 96 && right[1] < 192 && right[2] == 255,
        "{right:?}"
    );
    // Smoke: Acrobat does not snap a clip half a pixel from the grid.
    assert_eq!(row(&acrobat, 80, 19..22), left);
}

#[test]
fn pdfium_puts_an_axis_aligned_image_on_whole_pixels() {
    // A black image over x 60.3 .. 90.2: PDFium makes it 30 px from 60, so column 90 is empty.
    let doc = page("q 29.9 0 0 10 60.3 20 cm /Im1 Do Q");

    let own = draw(&doc, None);
    let chrome = draw(&doc, Some(Viewer::Chrome));

    assert_eq!(row(&chrome, 75, 59..62), [255, 0, 0]);
    assert_eq!(row(&chrome, 75, 89..91), [0, 255]);
    // pdfxray draws column 60 (70 % covered) and column 90 (20 % covered) in part.
    let own_edges = [grey(&own, 60, 75), grey(&own, 90, 75)];
    assert_ne!(own_edges, [0, 255], "pdfxray leaves the image where it is");
    // Smoke: the image's rows are whole in both, 70 .. 80.
    assert_eq!(column(&chrome, 75, 69..81).first(), Some(&255));
    assert_eq!(column(&chrome, 75, 70..80), vec![0; 10]);
}

/// `I` drawn one glyph at a time at each of `xs`, on baseline `y`, by `viewer`: what its run
/// should look like.
fn glyphs_at(xs: &[f64], y: f64, viewer: Option<Viewer>) -> RenderedPage {
    let shows = xs
        .iter()
        .map(|x| format!("BT /F1 20 Tf {x} {y} Td (I) Tj ET"))
        .collect::<Vec<_>>()
        .join(" ");
    draw(&page(&shows), viewer)
}

#[test]
fn chrome_puts_each_glyph_on_a_third_of_a_pixel_and_acrobat_rounds_each_advance() {
    // Four `I`s from x 10.4, 30.3, 5.4 pt apart (Helvetica's I is 5.56 pt at 20 pt, less 0.16
    // of character spacing): at 10.4, 15.8, 21.2, 26.6, on pixel row 69.7.
    let doc = page("BT /F1 20 Tf -0.16 Tc 10.4 30.3 Td (IIII) Tj ET");

    let chrome = draw(&doc, Some(Viewer::Chrome));
    let edge = draw(&doc, Some(Viewer::Edge));
    let acrobat = draw(&doc, Some(Viewer::Acrobat));

    // PDFium floors each x to a third of a pixel on its own (31, 47, 63 and 79 thirds) and
    // rounds y to the nearest pixel (row 70, page y 30).
    let thirds = [31.0 / 3.0, 47.0 / 3.0, 21.0, 79.0 / 3.0];
    assert_eq!(chrome.rgba, glyphs_at(&thirds, 30.0, None).rgba);
    // Acrobat starts on the grid and adds the rounded advance, 5, each time: 10, 15, 20, 25.
    let rounded = [10.0, 15.0, 20.0, 25.0];
    assert_eq!(acrobat.rgba, glyphs_at(&rounded, 30.0, None).rgba);
    // Edge is Chromium's viewer.
    assert_eq!(edge.rgba, chrome.rgba);
    // Smoke: neither where the glyphs fall, nor on half or whole pixels.
    assert_ne!(chrome.rgba, glyphs_at(&[10.4, 15.8, 21.2, 26.6], 30.3, None).rgba);
    assert_ne!(chrome.rgba, glyphs_at(&[10.0, 15.5, 21.0, 26.5], 30.0, None).rgba);
    assert_ne!(chrome.rgba, glyphs_at(&[10.0, 16.0, 21.0, 27.0], 30.0, None).rgba);
}

#[test]
fn an_emulated_display_draws_the_page_at_its_device_pixels() {
    let doc = page("0 g 10 10 80 80 re f");
    let emulation = Emulation {
        viewer: Some(Viewer::Chrome),
        display: Display {
            width: 1920,
            height: 1080,
            dpi: 144,
        },
        zoom: ViewerZoom::Percent(125),
        acrobat: AcrobatPrefs::default(),
    };
    let scale = emulation.scale_for((100.0, 100.0));

    let drawn = render_page(
        &doc,
        0,
        &RenderSpec {
            viewer: emulation.viewer,
            ..RenderSpec::new(scale)
        },
    )
    .unwrap();

    // 125 % at 150 % scaling: 2.5 device pixels per point, a 250 px page.
    assert!((scale - 2.5).abs() < f32::EPSILON, "{scale}");
    assert_eq!((drawn.width, drawn.height), (250, 250));
    assert_eq!(grey(&drawn, 125, 125), 0);
    // Smoke: the margin is white.
    assert_eq!(grey(&drawn, 10, 10), 255);
}

/// The colour of pixel `(x, y)`.
fn rgb(page: &RenderedPage, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * page.width + x) * 4) as usize;
    [page.rgba[i], page.rgba[i + 1], page.rgba[i + 2]]
}

/// `doc`'s page at one pixel per point as Acrobat draws it with `acrobat` preferences.
fn acrobat_with(doc: &Document, acrobat: AcrobatPrefs) -> RenderedPage {
    let spec = RenderSpec {
        viewer: Some(Viewer::Acrobat),
        acrobat,
        ..RenderSpec::new(1.0)
    };
    render_page(doc, 0, &spec).unwrap()
}

#[test]
fn pdfium_draws_a_fill_without_area_as_a_faint_one_pixel_line() {
    // A black fill there and back along row 49 (page y 50.5): it encloses nothing.
    let doc = page("0 g 10 50.5 m 90 50.5 l h f");
    // One there and back across the page, its bounds not flat: the same, on a slant.
    let slant = page("0 g 10 10 m 90 90 l h f");

    let chrome = draw(&doc, Some(Viewer::Chrome));
    let own = draw(&doc, None);
    let acrobat = draw(&doc, Some(Viewer::Acrobat));

    // A quarter of black over white, one row.
    let faint = grey(&chrome, 50, 49);
    assert!((180..=200).contains(&faint), "{faint}");
    assert_eq!(column(&chrome, 50, 47..52), [255, 255, faint, 255, 255]);
    // pdfxray (as pdf.js does) and Acrobat draw it as a solid hairline.
    assert_eq!(grey(&own, 50, 49), 0);
    assert_eq!(grey(&acrobat, 50, 49), 0);
    let on_slant = draw(&slant, Some(Viewer::Chrome));
    let darkest = (0..100).map(|y| grey(&on_slant, 50, y)).min().unwrap();
    assert!((150..=230).contains(&darkest), "faint on a slant too: {darkest}");
}

#[test]
fn acrobat_enhances_thin_lines_to_black_and_without_line_weights_thins_every_stroke() {
    // A red 0.5 pt line centred on row 49.7, and a blue 6 pt one centred on row 80.
    let doc = page("1 0 0 RG 0.5 w 10 50.3 m 90 50.3 l S 0 0 1 RG 6 w 10 20 m 90 20 l S");

    let started = acrobat_with(&doc, AcrobatPrefs::default());
    let plain = acrobat_with(
        &doc,
        AcrobatPrefs {
            enhance_thin_lines: false,
            line_weights: true,
            ..AcrobatPrefs::default()
        },
    );
    let no_weights = acrobat_with(
        &doc,
        AcrobatPrefs {
            enhance_thin_lines: false,
            line_weights: false,
            ..AcrobatPrefs::default()
        },
    );

    // As Acrobat starts, the thin red line is a solid black row; the thick one keeps 6 px.
    assert_eq!(rgb(&started, 50, 49), [0, 0, 0]);
    assert_eq!(rgb(&started, 50, 50), [255, 255, 255]);
    let blue = (74..=86).filter(|&y| rgb(&started, 50, y) == [0, 0, 255]).count();
    assert_eq!(blue, 6);
    // Without Enhance thin lines, the thin line keeps its red.
    assert_eq!(rgb(&plain, 50, 49), [255, 0, 0]);
    // Without Line Weights, the 6 pt line is one blue row.
    let thin_blue = (74..=86)
        .filter(|&y| rgb(&no_weights, 50, y) == [0, 0, 255])
        .count();
    assert_eq!(thin_blue, 1);
    // Smoke: Chrome keeps both lines in their colours, the thin one a grey-ish red pixel wide.
    let chrome = draw(&doc, Some(Viewer::Chrome));
    assert_ne!(rgb(&chrome, 50, 49), [0, 0, 0]);
    let chrome_blue = (74..=86).filter(|&y| rgb(&chrome, 50, y) == [0, 0, 255]).count();
    assert_eq!(chrome_blue, 6);
}

/// `JetBrains` Mono (OFL), a TrueType font with hinting instructions.
const MONO: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");

/// A 100 × 100 pt page painting `content` with `JetBrains` Mono embedded as `/F2`.
fn mono_page(content: &str) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R \
         /Resources << /Font << /F2 5 0 R >> >> >>",
    );
    w.stream(4, "", content.as_bytes());
    let widths = vec!["600"; 95].join(" ");
    w.object(
        5,
        format!(
            "<< /Type /Font /Subtype /TrueType /BaseFont /JetBrainsMono-Regular /FirstChar 32 \
             /LastChar 126 /Widths [{widths}] /Encoding /WinAnsiEncoding /FontDescriptor 6 0 R >>"
        ),
    );
    w.object(
        6,
        "<< /Type /FontDescriptor /FontName /JetBrainsMono-Regular /Flags 33 \
         /FontBBox [-1000 -300 1000 1020] /ItalicAngle 0 /Ascent 1020 /Descent -300 \
         /CapHeight 730 /StemV 80 /FontFile2 7 0 R >>",
    );
    w.stream(7, &format!("/Length1 {}", MONO.len()), MONO);
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("mono", w.into_output().unwrap().bytes).unwrap()
}

/// `doc`'s page at 96 DPI and 100 % (4/3 px a point), as `viewer` draws it.
fn at_96_dpi(doc: &Document, viewer: Option<Viewer>) -> RenderedPage {
    let spec = RenderSpec {
        viewer,
        ..RenderSpec::new(96.0 / 72.0)
    };
    render_page(doc, 0, &spec).unwrap()
}

/// Of the pixels text inks, the share only partly covered (mid greys): the blur of its edges.
fn blur(page: &RenderedPage) -> f64 {
    let greys: Vec<u8> = page.rgba.chunks(4).map(|px| px[0]).collect();
    let inked = greys.iter().filter(|g| **g < 250).count();
    let partial = greys.iter().filter(|g| (64..192).contains(*g)).count();
    #[allow(clippy::cast_precision_loss)]
    let share = partial as f64 / inked.max(1) as f64;
    share
}

#[test]
fn acrobat_and_chrome_hint_upright_text_so_its_stems_land_on_whole_pixels() {
    // At 96 DPI, 4/3 px a point: 9 pt text (12 px an em) from a fraction of a pixel, and
    // 7.5 pt text (10 px an em) from x 10.5, y 50.5 pt (pixel 14, 66) whose 0.6 em advance is
    // 6 px, so each glyph starts on a whole pixel: on PDFium's thirds of a pixel, where it
    // leaves them.
    let doc = mono_page("BT /F2 9 Tf 10.3 50.4 Td (Hamburgefonstiv 0123) Tj ET");
    let on_grid = mono_page("BT /F2 7.5 Tf 10.5 50.5 Td (Hamburgefonstiv 0123) Tj ET");

    let own = at_96_dpi(&doc, None);
    let acrobat = at_96_dpi(&doc, Some(Viewer::Acrobat));
    let chrome = at_96_dpi(&on_grid, Some(Viewer::Chrome));
    let own_on_grid = at_96_dpi(&on_grid, None);

    // Hinted, fewer of the text's pixels are half covered: its edges are sharper. Acrobat
    // starts the run on the grid; PDFium hints each glyph at its own step, so its stems land on
    // whole pixels when the glyphs start on them.
    let (own_blur, acrobat_blur) = (blur(&own), blur(&acrobat));
    let (own_on_grid_blur, chrome_blur) = (blur(&own_on_grid), blur(&chrome));
    assert!(
        acrobat_blur < own_blur * 0.9,
        "Acrobat {acrobat_blur:.3} vs pdfxray {own_blur:.3}"
    );
    assert!(
        chrome_blur < own_on_grid_blur * 0.9,
        "Chrome {chrome_blur:.3} vs pdfxray {own_on_grid_blur:.3}"
    );
    // Acrobat's font hints and Chrome's autohinter fit the glyphs differently.
    assert_ne!(at_96_dpi(&on_grid, Some(Viewer::Acrobat)).rgba, chrome.rgba);
    // Smoke: turned text is not hinted, so it is as blurry as pdfxray's own.
    let turned = mono_page("BT /F2 9 Tf 0.9 0.42 -0.42 0.9 20 40 Tm (Hamburgefonstiv) Tj ET");
    let (own_turned, acrobat_turned) = (
        blur(&at_96_dpi(&turned, None)),
        blur(&at_96_dpi(&turned, Some(Viewer::Acrobat))),
    );
    assert!(
        (acrobat_turned - own_turned).abs() < 0.05,
        "{acrobat_turned:.3} vs {own_turned:.3}"
    );
}

#[test]
fn acrobat_on_the_gpu_leaves_no_seam_between_opaque_fills_that_share_an_edge() {
    // Two black squares meeting at x 50.5: each covers half of pixel column 50.
    let opaque = page("0 g 20 20 30.5 60 re f 50.5 20 30 60 re f");
    // The same at half opacity: not batched on the GPU, painted in order.
    let translucent = page("/Half gs 0 g 20 20 30.5 60 re f 50.5 20 30 60 re f");
    let gdi = AcrobatPrefs {
        gpu: false,
        ..AcrobatPrefs::default()
    };

    let seam = |page: &RenderedPage| grey(page, 50, 50);

    // Painted one after the other, each half-covered pixel lets a quarter of the white through.
    let own = seam(&draw(&opaque, None));
    assert!((50..=80).contains(&own), "{own}");
    // PDFium fills a rectangle on whole pixels, the first to column 50, the second from it.
    assert_eq!(seam(&draw(&opaque, Some(Viewer::Chrome))), 0);
    // Acrobat's GDI path paints in order too (its 0.01 px overlap barely shows).
    let on_gdi = seam(&acrobat_with(&opaque, gdi));
    assert!(on_gdi.abs_diff(own) <= 3, "{on_gdi} vs {own}");
    // On the GPU the two squares resolve sample by sample: the column is solid.
    assert_eq!(seam(&acrobat_with(&opaque, AcrobatPrefs::default())), 0);
    // Smoke: translucent shapes keep the seam on the GPU too, and the squares' insides match.
    let half_gpu = acrobat_with(&translucent, AcrobatPrefs::default());
    assert!(seam(&half_gpu) > grey(&half_gpu, 40, 50), "a lighter seam stays");
    assert_eq!(grey(&acrobat_with(&opaque, AcrobatPrefs::default()), 40, 50), 0);
}

const WHITE: [u8; 3] = [255, 255, 255];
const BLUE: [u8; 3] = [0, 0, 255];
const RED: [u8; 3] = [255, 0, 0];

/// The colours of pixels `x0..x1` of row `y`.
fn rgb_row(page: &RenderedPage, y: u32, xs: std::ops::Range<u32>) -> Vec<[u8; 3]> {
    xs.map(|x| rgb(page, x, y)).collect()
}

/// Columns 8..22 of a row through a blue fill over x 10.4 .. 20.2 left where it falls: white,
/// white, column 10 60 % blue, columns 11 to 19 blue, column 20 20 % blue, white.
const BLUE_BETWEEN_PIXELS: [[u8; 3]; 14] = [
    WHITE,
    WHITE,
    [102, 102, 255],
    BLUE,
    BLUE,
    BLUE,
    BLUE,
    BLUE,
    BLUE,
    BLUE,
    BLUE,
    BLUE,
    [204, 204, 255],
    WHITE,
];

/// The same row with the fill on whole pixels, columns 10 to 19.
const BLUE_ON_WHOLE_PIXELS: [[u8; 3]; 14] = [
    WHITE, WHITE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, WHITE, WHITE,
];

#[test]
fn chrome_fills_a_lone_rectangle_on_whole_pixels() {
    // A blue rectangle over x 10.4 .. 20.2, rows 10 .. 90: 9.8 px wide, so 10 px in PDFium.
    let doc = page("0 0 1 rg 10.4 10 9.8 80 re f");

    let own = draw(&doc, None);
    let chrome = draw(&doc, Some(Viewer::Chrome));
    let edge = draw(&doc, Some(Viewer::Edge));

    // PDFium covers columns 10 to 19 fully (column 10 was 60 % covered, 20 only 20 %).
    assert_eq!(rgb_row(&chrome, 50, 8..22), BLUE_ON_WHOLE_PIXELS);
    assert_eq!(edge.rgba, chrome.rgba);
    // pdfxray leaves both edge columns partly covered.
    assert_eq!(rgb_row(&own, 50, 8..22), BLUE_BETWEEN_PIXELS);
    // Smoke: a rectangle already on whole pixels is drawn the same by both.
    let whole = page("0 0 1 rg 10 10 10 80 re f");
    assert_eq!(draw(&whole, Some(Viewer::Chrome)).rgba, draw(&whole, None).rgba);
}

/// The four corners of x 10.4 .. 20.2, page y 10 .. 90, drawn with lines and left open.
const OPEN_CORNERS: &str = "10.4 10 m 20.2 10 l 20.2 90 l 10.4 90 l";

/// The same corners and a fifth back at the start, also left open.
const BACK_AT_START: &str = "10.4 10 m 20.2 10 l 20.2 90 l 10.4 90 l 10.4 10 l";

#[test]
fn chrome_puts_a_rectangle_on_whole_pixels_only_when_its_path_is_closed() {
    // Blue filled over the rectangle, and blue over the whole page clipped to it, drawn with
    // its four corners left open, closed with `h`, and back at the start.
    let fill = |path: &str| draw(&page(&format!("0 0 1 rg {path} f")), Some(Viewer::Chrome));
    let clip = |path: &str| {
        let content = format!("0 0 1 rg {path} W n 0 0 100 100 re f");
        draw(&page(&content), Some(Viewer::Chrome))
    };
    // A clip grown out to whole pixels covers columns 10 to 20.
    let grown = [
        WHITE, WHITE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, WHITE,
    ];

    // Left open, PDFium draws the path where it falls, its edge columns partly covered.
    assert_eq!(rgb_row(&fill(OPEN_CORNERS), 45, 8..22), BLUE_BETWEEN_PIXELS);
    assert_eq!(rgb_row(&clip(OPEN_CORNERS), 45, 8..22), BLUE_BETWEEN_PIXELS);
    // Closed either way, it is a rectangle: filled on whole pixels, clipped grown out.
    let closed = format!("{OPEN_CORNERS} h");
    assert_eq!(rgb_row(&fill(&closed), 45, 8..22), BLUE_ON_WHOLE_PIXELS);
    assert_eq!(rgb_row(&fill(BACK_AT_START), 45, 8..22), BLUE_ON_WHOLE_PIXELS);
    assert_eq!(rgb_row(&clip(&closed), 45, 8..22), grown);
    assert_eq!(rgb_row(&clip(BACK_AT_START), 45, 8..22), grown);
    // Smoke: pdfxray's own drawing of the open path is the same as Chrome's.
    let open_page = page(&format!("0 0 1 rg {OPEN_CORNERS} f"));
    assert_eq!(draw(&open_page, None).rgba, fill(OPEN_CORNERS).rgba);
}

/// A blue fill and a red 1 pt stroke dashed 2 on, 18 off, painting `path` by `operator`.
fn dashed(path: &str, operator: &str) -> Document {
    page(&format!("0 0 1 rg 1 0 0 RG 1 w [2 18] 0 d {path} {operator}"))
}

#[test]
fn chrome_leaves_a_rectangle_filled_and_stroked_in_one_go_where_it_falls() {
    // The rectangle x 10.4 .. 20.2, page y 10 .. 90, painted by `B` and by `f`. Its dashes run
    // from (10.4, 10) along the bottom (9.8), up the right side and down the left: on the right
    // side at page y 20.2, 40.2, 60.2 and 80.2 (2 long), on the left at 87.6, 67.6, 47.6 and
    // 27.6 (down to). Row 45 (page y 54 .. 55) has no dash: the fill's edges show there.
    let rect = "10.4 10 9.8 80 re";
    // The same rectangle drawn with five points back at the start and closed with `h`: hayro
    // hands it over as a path, not a rectangle, and to PDFium's rules it is still a rectangle.
    let lines = "10.4 10 m 20.2 10 l 20.2 90 l 10.4 90 l 10.4 10 l h";

    let chrome = draw(&dashed(rect, "B"), Some(Viewer::Chrome));
    let lines_chrome = draw(&dashed(lines, "B"), Some(Viewer::Chrome));

    // PDFium leaves the fill of `B` between pixels, as pdfxray draws it.
    assert_eq!(rgb_row(&chrome, 45, 8..22), BLUE_BETWEEN_PIXELS);
    assert_eq!(rgb_row(&lines_chrome, 45, 8..22), BLUE_BETWEEN_PIXELS);
    assert_eq!(
        rgb_row(&draw(&dashed(lines, "f"), Some(Viewer::Chrome)), 45, 8..22),
        BLUE_ON_WHOLE_PIXELS
    );
    assert_eq!(chrome.rgba, draw(&dashed(rect, "B"), None).rgba);
    // Row 38 (page y 61 .. 62) is inside a right-hand dash, 1 px wide over x 19.7 .. 20.7, drawn
    // over the fill: 30 % red over the blue of column 19 (76, 0, 179), and 70 % red over column
    // 20's 20 % blue (0.7 × 255 + 0.3 × 204 = 239 red, 0.3 × 204 = 61 green, 0.3 × 255 = 76
    // blue). PDFium itself gives (77, 0, 178) and (239, 60, 76).
    assert_eq!(
        rgb_row(&chrome, 38, 18..22),
        [BLUE, [76, 0, 179], [239, 61, 76], WHITE]
    );
    // Smoke: filled without the stroke, the rectangle covers whole pixels.
    let filled = draw(&dashed(rect, "f"), Some(Viewer::Chrome));
    assert_eq!(rgb_row(&filled, 45, 8..22), BLUE_ON_WHOLE_PIXELS);
}

#[test]
fn acrobat_fills_a_rectangle_the_same_whether_or_not_the_same_path_is_stroked_next() {
    // The dashed rectangle of the test above painted by `B`, and painted as a fill, a fill off
    // the page (200, 200), then a stroke: the fill is not followed by a stroke of its path.
    let rect = "10.4 10 9.8 80 re";
    let in_one_go = dashed(rect, "B");
    let apart = dashed(rect, &format!("f 200 200 1 1 re f {rect} S"));

    let acrobat = draw(&in_one_go, Some(Viewer::Acrobat));

    // Acrobat draws both alike: its edge columns are a third and two thirds white, from its
    // multisampling.
    assert_eq!(acrobat.rgba, draw(&apart, Some(Viewer::Acrobat)).rgba);
    assert_eq!(
        rgb_row(&acrobat, 45, 8..22),
        [
            WHITE,
            WHITE,
            [85, 85, 255],
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            [170, 170, 255],
            WHITE,
        ]
    );
    // Smoke: Chrome puts the fill that is not stroked on whole pixels, and not the other.
    assert_eq!(
        rgb_row(&draw(&apart, Some(Viewer::Chrome)), 45, 8..22),
        BLUE_ON_WHOLE_PIXELS
    );
    assert_eq!(
        rgb_row(&draw(&in_one_go, Some(Viewer::Chrome)), 45, 8..22),
        BLUE_BETWEEN_PIXELS
    );
}

#[test]
fn chrome_draws_the_last_fill_of_the_page() {
    // A red line along the bottom, then, last on the page, a blue rectangle over x 30.4 .. 69.6
    // (39.2 px: 40 px, its outer span 30 .. 70), rows 30 .. 70.
    let doc = page("1 0 0 RG 2 w 5 5 m 95 5 l S 0 0 1 rg 30.4 30 39.2 40 re f");

    let chrome = draw(&doc, Some(Viewer::Chrome));

    assert_eq!(rgb_row(&chrome, 50, 28..32), [WHITE, WHITE, BLUE, BLUE]);
    assert_eq!(rgb_row(&chrome, 50, 68..72), [BLUE, BLUE, WHITE, WHITE]);
    assert_eq!(rgb(&chrome, 50, 95), RED);
    // Smoke: a page without content is white.
    let blank = draw(&page(""), Some(Viewer::Chrome));
    assert!(blank.rgba.iter().all(|&v| v == 255), "a blank page");
}

/// A 100 × 100 pt page painting `content`, with `/Mask` an `ExtGState` whose luminosity soft
/// mask is a transparency group painting `mask`.
fn masked_page(content: &str, mask: &str) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R \
         /Resources << /ExtGState << /Mask << /SMask << /S /Luminosity /G 5 0 R >> >> >> >> >>",
    );
    w.stream(4, "", content.as_bytes());
    w.stream(
        5,
        "/Type /XObject /Subtype /Form /BBox [0 0 100 100] \
         /Group << /S /Transparency /CS /DeviceGray >>",
        mask.as_bytes(),
    );
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("masked", w.into_output().unwrap().bytes).unwrap()
}

#[test]
fn chrome_draws_the_last_fill_of_a_soft_mask() {
    // A blue square over 10 .. 90 under a mask whose content ends with a white fill: over
    // x 0 .. 50 (opaque on columns 0 to 49, nothing elsewhere), and over x 0 .. 50.4.
    let square = "/Mask gs 0 0 1 rg 10 10 80 80 re f";
    let whole = masked_page(square, "1 g 0 0 50 100 re f");
    let between = masked_page(square, "1 g 0 0 50.4 100 re f");

    let chrome = draw(&whole, Some(Viewer::Chrome));

    // Columns 10 to 49 show the square, as pdfxray draws them.
    let mut expected = vec![WHITE; 10];
    expected.extend([BLUE; 40]);
    expected.extend([WHITE; 50]);
    assert_eq!(rgb_row(&chrome, 50, 0..100), expected);
    assert_eq!(chrome.rgba, draw(&whole, None).rgba);
    // The mask's own fill is placed by PDFium's rules too: 50.4 px wide, it covers 51 pixels,
    // so column 50 is opaque where pdfxray's is 40 % so.
    assert_eq!(
        rgb_row(&draw(&between, Some(Viewer::Chrome)), 50, 48..52),
        [BLUE, BLUE, BLUE, WHITE]
    );
    assert_eq!(
        rgb_row(&draw(&between, None), 50, 48..52),
        [BLUE, BLUE, [153, 153, 255], WHITE]
    );
    // Smoke: without the mask, the square goes on past column 50.
    let unmasked = draw(&page("0 0 1 rg 10 10 80 80 re f"), Some(Viewer::Chrome));
    assert_eq!(rgb_row(&unmasked, 50, 48..52), [BLUE; 4]);
}

#[test]
fn chrome_paints_a_lone_fill_under_a_stroke_of_another_path_that_follows_it() {
    // A blue rectangle over x 20.4 .. 79.6 (59.2 px: 60 px, 20 .. 80), rows 20 .. 80, then a red
    // 10 pt line across it over rows 45 .. 55.
    let doc = page("0 0 1 rg 20.4 20 59.2 60 re f 1 0 0 RG 10 w 10 50 m 90 50 l S");

    let chrome = draw(&doc, Some(Viewer::Chrome));

    // The line is on top of the rectangle, which is on whole pixels.
    let mut line = vec![WHITE; 2];
    line.extend([RED; 80]);
    line.extend([WHITE; 2]);
    assert_eq!(rgb_row(&chrome, 50, 8..92), line);
    assert_eq!(rgb_row(&chrome, 30, 19..22), [WHITE, BLUE, BLUE]);
    assert_eq!(rgb_row(&chrome, 30, 78..81), [BLUE, BLUE, WHITE]);
    // Smoke: painted the other way round, the rectangle covers the line.
    let reversed = page("1 0 0 RG 10 w 10 50 m 90 50 l S 0 0 1 rg 20.4 20 59.2 60 re f");
    assert_eq!(
        rgb_row(&draw(&reversed, Some(Viewer::Chrome)), 50, 18..22),
        [RED, RED, BLUE, BLUE]
    );
}

#[test]
fn chrome_paints_a_lone_fill_under_text_and_an_image_that_follow_it() {
    // A blue square over x 10.4 .. 89.6 (79.2 px: 80 px, 10 .. 90), rows 10 .. 90, then the
    // black image over x 40 .. 60, then a red 40 pt `I` from x 20, baseline 40 (its stem over
    // columns 23 to 27 in row 45).
    let square = "0 0 1 rg 10.4 10 79.2 80 re f";
    let marks = "q 20 0 0 20 40 40 cm /Im1 Do Q 1 0 0 rg BT /F1 40 Tf 20 40 Td (I) Tj ET";
    let doc = page(&format!("{square} {marks}"));

    let chrome = draw(&doc, Some(Viewer::Chrome));

    // The square is on whole pixels, and the glyph's stem, red with mixed edges, is on it.
    assert_eq!(
        rgb_row(&chrome, 45, 9..30),
        [
            WHITE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            BLUE,
            [92, 0, 163],
            RED,
            RED,
            RED,
            [133, 0, 122],
            BLUE,
            BLUE,
        ]
    );
    // The image is over the square.
    let mut expected = vec![BLUE; 5];
    expected.extend([[0, 0, 0]; 20]);
    expected.extend([BLUE; 5]);
    assert_eq!(rgb_row(&chrome, 50, 35..65), expected);
    // Smoke: with the square painted last, it covers both.
    let covered = draw(&page(&format!("{marks} {square}")), Some(Viewer::Chrome));
    assert_eq!(rgb_row(&covered, 45, 21..30), [BLUE; 9]);
    assert_eq!(rgb_row(&covered, 50, 35..65), [BLUE; 30]);
}

/// A blank page whose `/Annots` lists a red form field, then a blue square over the same spot.
fn widget_then_square() -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Annots [5 0 R 6 0 R] >>",
    );
    w.stream(4, "", b"");
    w.object(
        5,
        "<< /Type /Annot /Subtype /Widget /FT /Btn /T (field) /Rect [20 20 80 80] /F 4 /AP << /N 7 0 R >> >>",
    );
    w.object(
        6,
        "<< /Type /Annot /Subtype /Square /Rect [20 20 80 80] /F 4 /AP << /N 8 0 R >> >>",
    );
    w.stream(
        7,
        "/Type /XObject /Subtype /Form /BBox [0 0 60 60]",
        b"1 0 0 rg 0 0 60 60 re f",
    );
    w.stream(
        8,
        "/Type /XObject /Subtype /Form /BBox [0 0 60 60]",
        b"0 0 1 rg 0 0 60 60 re f",
    );
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("annots", w.into_output().unwrap().bytes).unwrap()
}

#[test]
fn acrobat_paints_form_fields_after_every_other_annotation() {
    let doc = widget_then_square();

    let own = draw(&doc, None);
    let chrome = draw(&doc, Some(Viewer::Chrome));
    let acrobat = draw(&doc, Some(Viewer::Acrobat));

    // pdfxray and PDFium paint `/Annots` in its order: the square, last, is on top.
    assert_eq!(rgb(&own, 50, 50), [0, 0, 255]);
    assert_eq!(rgb(&chrome, 50, 50), [0, 0, 255]);
    // Acrobat paints the form field last.
    assert_eq!(rgb(&acrobat, 50, 50), [255, 0, 0]);
    // Smoke: on GDI as on the GPU, and the page outside them is blank.
    let gdi = acrobat_with(
        &doc,
        AcrobatPrefs {
            gpu: false,
            ..AcrobatPrefs::default()
        },
    );
    assert_eq!(rgb(&gdi, 50, 50), [255, 0, 0]);
    assert_eq!(rgb(&acrobat, 5, 5), [255, 255, 255]);
}

#[test]
fn chrome_fills_a_rectangle_on_whole_points_at_96_dpi_on_their_pixels() {
    // x 9 .. 18 pt at 96 DPI is 12 .. 24 px, but the f32 scale (1.3333334) puts the edges a
    // hair past both (9 and 18 pt times 1.3333334, about 12.0000004 .. 24.0000007), which rounded out would cover column 24 too.
    let doc = page("0 0 1 rg 9 10 9 80 re f");

    let chrome = at_96_dpi(&doc, Some(Viewer::Chrome));

    let mut expected = vec![WHITE; 2];
    expected.extend([BLUE; 12]);
    expected.extend([WHITE; 2]);
    assert_eq!(rgb_row(&chrome, 60, 10..26), expected);
    // Smoke: pdfxray's own drawing of it is the same.
    assert_eq!(rgb_row(&at_96_dpi(&doc, None), 60, 10..26), expected);
}

/// The row a held-back blue fill over x 10.4 .. 89.6 (on whole pixels, 10 .. 90) leaves across
/// columns 8..92 when it is drawn on columns `blue`.
fn blue_over(blue: std::ops::Range<usize>) -> Vec<[u8; 3]> {
    (8..92)
        .map(|x| if blue.contains(&x) { BLUE } else { WHITE })
        .collect()
}

/// A red 2 pt line along page y 5 (rows 94 and 95), from x 5 to 95.
const RED_LINE: &str = "1 0 0 RG 2 w 5 5 m 95 5 l S";

#[test]
fn chrome_draws_a_held_fill_before_the_clip_that_follows_it() {
    // The blue fill, then a clip to x 0 .. 50 (by `re`, and by an open path, which is not a
    // rectangle to hayro) around the red line: the fill is outside the clip.
    let fill = "0 0 1 rg 10.4 10 79.2 80 re f";
    let clips = ["0 0 50 100 re", "0 0 m 50 0 l 50 100 l 0 100 l"];

    for clip in clips {
        let doc = page(&format!("{fill} q {clip} W n {RED_LINE} Q"));

        let chrome = draw(&doc, Some(Viewer::Chrome));

        assert_eq!(rgb_row(&chrome, 50, 8..92), blue_over(10..90), "{clip}");
        // The line is clipped at column 50.
        assert_eq!(
            rgb_row(&chrome, 94, 3..53),
            [[WHITE; 2].as_slice(), &[RED; 45], &[WHITE; 3]].concat(),
            "{clip}"
        );
    }
    // Smoke: the fill painted inside the clip is cut at column 50.
    let inside = page(&format!("q {} W n {fill} Q", clips[0]));
    assert_eq!(
        rgb_row(&draw(&inside, Some(Viewer::Chrome)), 50, 8..92),
        blue_over(10..50)
    );
}

#[test]
fn chrome_draws_a_held_fill_before_its_clip_is_popped() {
    // The blue fill inside a clip to x 0 .. 50, then, after `Q`, the red line.
    let doc = page(&format!(
        "q 0 0 50 100 re W n 0 0 1 rg 10.4 10 79.2 80 re f Q {RED_LINE}"
    ));

    let chrome = draw(&doc, Some(Viewer::Chrome));

    // The fill stays cut at column 50; the line, outside the clip, runs its whole length.
    assert_eq!(rgb_row(&chrome, 50, 8..92), blue_over(10..50));
    assert_eq!(
        rgb_row(&chrome, 94, 3..97),
        [[WHITE; 2].as_slice(), &[RED; 90], &[WHITE; 2]].concat()
    );
    // Smoke: pdfxray's own drawing cuts the fill at the same column.
    assert_eq!(rgb_row(&draw(&doc, None), 50, 48..52), [BLUE, BLUE, WHITE, WHITE]);
}

/// A 100 × 100 pt page painting `content`, with `/Half` (50 % fill opacity) and `/Fm`, a
/// transparency group over the page painting `form`.
fn group_page(content: &str, form: &str) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R \
         /Resources << /XObject << /Fm 5 0 R >> /ExtGState << /Half << /ca 0.5 >> >> >> >>",
    );
    w.stream(4, "", content.as_bytes());
    w.stream(
        5,
        "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Group << /S /Transparency >>",
        form.as_bytes(),
    );
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("group", w.into_output().unwrap().bytes).unwrap()
}

#[test]
fn chrome_draws_a_held_fill_before_the_transparency_group_that_follows_it() {
    // The blue fill, then a group at 50 % opacity painting a red square over x 0 .. 5, page
    // y 0 .. 5 (rows 95 .. 100): only the group is half transparent.
    let doc = group_page(
        "0 0 1 rg 10.4 10 79.2 80 re f /Half gs /Fm Do",
        "1 0 0 rg 0 0 5 5 re f",
    );

    let chrome = draw(&doc, Some(Viewer::Chrome));

    assert_eq!(rgb_row(&chrome, 50, 8..92), blue_over(10..90));
    let half_red = rgb(&chrome, 2, 97);
    assert_eq!(half_red, rgb(&draw(&doc, None), 2, 97));
    assert!(
        half_red[0] == 255 && (120..=135).contains(&half_red[1]) && half_red[1] == half_red[2],
        "half red over white: {half_red:?}"
    );
    // Smoke: a fill inside the group is half transparent.
    let inside = group_page("/Half gs /Fm Do", "0 0 1 rg 10.4 10 79.2 80 re f");
    let faded = rgb(&draw(&inside, Some(Viewer::Chrome)), 50, 50);
    assert!(
        (120..=135).contains(&faded[0]) && faded[0] == faded[1] && faded[2] == 255,
        "half blue over white: {faded:?}"
    );
}

/// A 100 × 100 pt page painting `content`, with `/T3` a Type 3 font whose `a` (1000 units
/// wide) is the rectangle 104 .. 594 × 100 .. 900 in glyph space, filled.
fn type3_page(content: &str) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R \
         /Resources << /Font << /T3 5 0 R >> >> >>",
    );
    w.stream(4, "", content.as_bytes());
    w.object(
        5,
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] \
         /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 6 0 R >> \
         /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 \
         /Widths [1000] /Resources << >> >>",
    );
    w.stream(6, "", b"1000 0 0 0 1000 1000 d1 104 100 490 800 re f");
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("type3", w.into_output().unwrap().bytes).unwrap()
}

#[test]
fn chrome_leaves_a_stroked_type3_glyph_as_its_content_draws_it() {
    // `a` at 20 pt from (10, 30), on a whole pixel: its rectangle covers x 12.08 .. 21.88,
    // page y 32 .. 48, and is drawn with text render mode 1 (stroke).
    let doc = type3_page("0 0 1 rg 0 0 1 RG BT /T3 20 Tf 1 Tr 10 30 Td (a) Tj ET");

    let own = draw(&doc, None);
    let chrome = draw(&doc, Some(Viewer::Chrome));

    // Column 12 is 92 % covered and column 21 88 %: not snapped.
    assert_eq!(chrome.rgba, own.rgba);
    let edges = [rgb(&chrome, 12, 60), rgb(&chrome, 21, 60)];
    assert!(
        edges.iter().all(|c| c[0] > 0 && c[0] < 64 && c[2] == 255),
        "partly covered edges: {edges:?}"
    );
    assert_eq!(rgb_row(&chrome, 60, 13..21), [BLUE; 8]);
    // Smoke: filled (mode 0) it is left alone too, and the same rectangle filled on the page
    // is snapped.
    let filled = type3_page("0 0 1 rg BT /T3 20 Tf 10 30 Td (a) Tj ET");
    assert_eq!(draw(&filled, Some(Viewer::Chrome)).rgba, draw(&filled, None).rgba);
    let on_page = page("0 0 1 rg 12.08 32 9.8 16 re f");
    assert_eq!(
        rgb_row(&draw(&on_page, Some(Viewer::Chrome)), 60, 11..23),
        [[WHITE].as_slice(), &[BLUE; 10], &[WHITE]].concat()
    );
}

/// One Helvetica `I` set by `show` (font, size and matrix, the origin in it), as `viewer` draws
/// it.
fn one_glyph(show: &str, viewer: Option<Viewer>) -> RenderedPage {
    draw(&page(&format!("BT {show} (I) Tj ET")), viewer)
}

#[test]
fn chrome_steps_stretched_text_in_thirds_too() {
    // Each run from x 10.8, on pixel row 70: 10 pt stretched twice across (20 px across, 10
    // down), and 20 pt at 50 % scaling (10 px across, 20 down). PDFium floors both to the third
    // at 10.667, whatever their size; halves would give 10.5 and quarters 10.75.
    let third = 32.0 / 3.0;
    let runs = [
        (
            "/F1 10 Tf 2 0 0 1 10.8 30 Tm",
            format!("/F1 10 Tf 2 0 0 1 {third} 30 Tm"),
        ),
        (
            "/F1 20 Tf 50 Tz 10.8 30 Td",
            format!("/F1 20 Tf 50 Tz {third} 30 Td"),
        ),
    ];

    for (run, placed) in &runs {
        let chrome = one_glyph(run, Some(Viewer::Chrome));

        // As pdfxray draws the glyph on the third PDFium puts it on.
        assert_eq!(chrome.rgba, one_glyph(placed, None).rgba, "{run}");
        // Smoke: not where it falls, nor on the quarter a size rule would pick.
        assert_ne!(chrome.rgba, one_glyph(run, None).rgba, "{run}");
        let quarter = run.replace("10.8", "10.75");
        assert_ne!(chrome.rgba, one_glyph(&quarter, None).rgba, "{run}");
    }
}

#[test]
fn chrome_and_acrobat_leave_a_type3_run_where_it_falls() {
    // Two `a`s from x 10.3, baseline 30.3 (pixel row 69.7): between pixels, and at 20 px an em
    // between PDFium's third-of-a-pixel steps too.
    let doc = type3_page("0 0 1 rg BT /T3 20 Tf 10.3 30.3 Td (aa) Tj ET");
    let gdi = AcrobatPrefs {
        gpu: false,
        ..AcrobatPrefs::default()
    };

    let own = draw(&doc, None);
    let chrome = draw(&doc, Some(Viewer::Chrome));

    assert_eq!(chrome.rgba, own.rgba);
    // Acrobat drawing one sample a pixel (GDI) leaves it too.
    assert_eq!(acrobat_with(&doc, gdi).rgba, own.rgba);
    // Smoke: a Helvetica run at the same place is moved.
    let helvetica = page("0 0 1 rg BT /F1 20 Tf 10.3 30.3 Td (II) Tj ET");
    assert_ne!(
        draw(&helvetica, Some(Viewer::Chrome)).rgba,
        draw(&helvetica, None).rgba
    );
}

#[test]
fn acrobat_hints_text_the_same_on_the_gpu_as_on_gdi() {
    // At 96 DPI, 9 pt JetBrains Mono (12 px an em) from x 10.5, y 50.5 pt (pixel 14, 66): a
    // run of `I`s and one of `H`s, whose hinted stems and bars fall on whole pixels. On the GPU
    // the page is drawn on 3 × 3 samples a pixel; text is still hinted at 12 px an em there.
    let doc = mono_page("BT /F2 9 Tf 10.5 50.5 Td (IIII) Tj 0 -20 Td (HHHH) Tj ET");
    let at = |gpu| {
        let spec = RenderSpec {
            viewer: Some(Viewer::Acrobat),
            acrobat: AcrobatPrefs {
                gpu,
                ..AcrobatPrefs::default()
            },
            ..RenderSpec::new(96.0 / 72.0)
        };
        render_page(&doc, 0, &spec).unwrap()
    };

    let (gpu, gdi) = (at(true), at(false));

    assert_eq!(gpu.rgba, gdi.rgba);
    // Smoke: hinting shows; pdfxray's own, unhinted drawing of the text differs.
    assert_ne!(gdi.rgba, at_96_dpi(&doc, None).rgba);
}
