//! hayro against `PDFium` over the generated fixtures.
//!
//! Needs the `PDFium` library: run `cargo xtask pdfium fetch` first. Without it every test
//! prints a skip message and passes; `PDFXRAY_PDFIUM=required` turns a missing library into a
//! failure (CI sets it). `PDFXRAY_DIFF_DIR=<dir>` also writes the two renders and the diff of
//! every fixture as PNGs for looking at.

#![cfg(feature = "pdfium")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::float_cmp,
    clippy::cast_precision_loss
)]

use std::path::PathBuf;

use pdfxray_core::{Document, EngineError};
use pdfxray_fixtures::{Fixture, PdfVersion, PdfWriter, Trailer};
use pdfxray_render::pdfium::{PdfiumError, PdfiumRenderer};
use pdfxray_render::{Diff, RenderError, RenderSpec, RenderedPage, Viewer, diff, render_page};
use pretty_assertions::assert_eq;

/// Per-channel difference that still counts as the same pixel: anti-aliasing and gamma
/// differences between the two rasterisers stay below this on edges.
const TOLERANCE: u8 = 48;

/// The library, or `None` (after saying so) when it is not installed and not required.
#[expect(clippy::print_stderr, reason = "tells the developer why the test was skipped")]
fn renderer() -> Option<PdfiumRenderer> {
    match PdfiumRenderer::load(None) {
        Ok(renderer) => Some(renderer),
        Err(error) => {
            assert!(
                std::env::var("PDFXRAY_PDFIUM").as_deref() != Ok("required"),
                "PDFXRAY_PDFIUM=required but PDFium is unavailable: {error}"
            );
            eprintln!("SKIPPED: {error}");
            None
        }
    }
}

fn open(name: &str) -> Document {
    Document::open(pdfxray_fixtures::pdf_path(name)).unwrap()
}

fn hayro(doc: &Document, page: u32) -> RenderedPage {
    render_page(doc, page, &RenderSpec::new(1.0)).unwrap()
}

/// Fixtures both engines can open: everything except the encrypted stub.
fn fixtures() -> Vec<&'static Fixture> {
    pdfxray_fixtures::all()
        .iter()
        .filter(|f| f.name != "encrypted-stub")
        .collect()
}

fn dump(name: &str, hayro: &RenderedPage, pdfium: &RenderedPage, d: &Diff) {
    let Some(dir) = std::env::var_os("PDFXRAY_DIFF_DIR").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let save = |suffix: &str, rgba: &[u8], w: u32, h: u32| {
        image::save_buffer(
            dir.join(format!("{name}.{suffix}.png")),
            rgba,
            w,
            h,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    };
    save("hayro", &hayro.rgba, hayro.width, hayro.height);
    save("pdfium", &pdfium.rgba, pdfium.width, pdfium.height);
    save("diff", &d.image, d.width, d.height);
}

/// Fixtures `PDFium` cannot render at all, with why. The test asserts this list is exact, so a
/// `PDFium` that starts recovering them (or a fixture that stops being broken) shows up.
///
/// `broken-xref-offsets` has every cross-reference offset shifted; hayro rebuilds the table by
/// scanning the file, `PDFium` opens the document but finds no page.
const PDFIUM_REJECTS: &[&str] = &["broken-xref-offsets"];

/// Renders page 0 of `name` with both engines at scale 1 and diffs them.
fn compare(renderer: &PdfiumRenderer, name: &str) -> (RenderedPage, RenderedPage, Diff) {
    let doc = open(name);
    let (ours, theirs) = (hayro(&doc, 0), renderer.render_page(&doc, 0, 1.0).unwrap());
    let d = diff(&ours, &theirs, TOLERANCE);
    dump(name, &ours, &theirs, &d);
    (ours, theirs, d)
}

fn blank(like: &RenderedPage) -> RenderedPage {
    RenderedPage {
        rgba: vec![255; like.rgba.len()],
        ..like.clone()
    }
}

#[test]
fn every_fixture_renders_with_the_same_geometry_and_prints_its_diff() {
    let Some(renderer) = renderer() else { return };
    eprintln!(
        "PDFium {} from {}",
        renderer.version(),
        renderer.library().display()
    );
    eprintln!(
        "{:<26} {:>9} {:>10} {:>9} {:>5} {:>8}",
        "fixture", "size", "differing", "fraction", "max", "mean"
    );
    let mut compared = 0;
    let mut rejected = Vec::new();
    for fixture in fixtures() {
        let doc = open(fixture.name);
        let theirs = match renderer.render_page(&doc, 0, 1.0) {
            Ok(theirs) => theirs,
            Err(e @ PdfiumError::Render(_)) => {
                eprintln!("{:<26} PDFium rejects the page: {e}", fixture.name);
                rejected.push(fixture.name);
                continue;
            }
            Err(e) => panic!("{}: {e}", fixture.name),
        };
        let ours = hayro(&doc, 0);

        assert_eq!(
            (theirs.width, theirs.height),
            (ours.width, ours.height),
            "{}",
            fixture.name
        );
        assert_eq!(theirs.page_to_pixel, ours.page_to_pixel, "{}", fixture.name);
        assert_eq!(
            theirs.rgba.len(),
            (ours.width * ours.height * 4) as usize,
            "{}",
            fixture.name
        );
        assert!(
            theirs.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255),
            "{} has transparent pixels",
            fixture.name
        );

        let d = diff(&ours, &theirs, TOLERANCE);
        dump(fixture.name, &ours, &theirs, &d);
        eprintln!(
            "{:<26} {:>9} {:>10} {:>8.3}% {:>5} {:>8.3}",
            fixture.name,
            format!("{}x{}", d.width, d.height),
            d.differing_pixels,
            d.differing_fraction() * 100.0,
            d.max_channel_delta,
            d.mean_delta
        );
        assert_eq!((d.width, d.height), (ours.width, ours.height), "{}", fixture.name);
        compared += 1;
    }
    assert_eq!(rejected, PDFIUM_REJECTS);
    // smoke: every fixture but the encrypted stub was either compared or listed as rejected
    assert_eq!(compared + rejected.len(), pdfxray_fixtures::all().len() - 1);
    assert!(compared >= 20, "only {compared} fixtures compared");
}

/// Share of pixels that may differ (beyond [`TOLERANCE`]) per fixture, with the measurement it
/// was derived from (macOS arm64, `PDFium` 158.0.8125.0).
///
/// * `minimal-one-page`: one line of Helvetica. The engines hint and anti-alias glyphs
///   differently (measured 0.82%); 5% leaves room for the fallback font a Linux CI machine
///   substitutes for Helvetica.
/// * `graphics-state`: shapes, strokes, a shading, alpha and Multiply, no text (measured 0.002%).
/// * `images`: sampled and masked images (measured 0%).
const SIMPLE: &[(&str, f64)] = &[
    ("minimal-one-page", 0.05),
    ("graphics-state", 0.001),
    ("images", 0.0),
];

#[test]
fn simple_fixtures_agree_within_their_documented_thresholds() {
    let Some(renderer) = renderer() else { return };
    for &(name, limit) in SIMPLE {
        let (ours, theirs, d) = compare(&renderer, name);

        assert!(
            d.differing_fraction() <= limit,
            "{name}: {:.4}% of pixels differ, limit {:.4}%",
            d.differing_fraction() * 100.0,
            limit * 100.0
        );
        // The limit must not be vacuous: both pages carry ink, and the diff against a blank
        // page is far larger than the diff between the two engines.
        let ink = |page: &RenderedPage| diff(page, &blank(page), TOLERANCE).differing_pixels;
        assert!(
            ink(&ours) > 100 && ink(&theirs) > 100,
            "{name} rendered (nearly) blank"
        );
        assert!(
            ink(&theirs) > 2 * d.differing_pixels,
            "{name}: engines differ as much as PDFium differs from white paper"
        );
    }
}

/// A one-page 100x100 file whose content draws the transparency-group form `/Fm`.
fn group_document(group: &str, form_content: &str, page_content: &str) -> Document {
    const GS: &str = "/ExtGState << /Mul << /BM /Multiply >> >>";
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R \
         /Resources << /XObject << /Fm 5 0 R >> >> >>",
    );
    w.stream(4, "", page_content.as_bytes());
    w.stream(
        5,
        &format!("/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Group << /S /Transparency {group} >> /Resources << {GS} >>"),
        form_content.as_bytes(),
    );
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("group.pdf", w.into_output().unwrap().bytes).unwrap()
}

fn pixel(page: &RenderedPage, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * page.width + x) * 4) as usize;
    [page.rgba[i], page.rgba[i + 1], page.rgba[i + 2]]
}

/// hayro does not implement blending against the backdrop of a non-isolated group (its README
/// lists "blending and isolation"), `PDFium` does. Cyan multiplied onto a yellow backdrop is
/// green per the PDF specification; hayro leaves it cyan.
#[test]
fn hayro_gap_non_isolated_group_blend_is_visible_in_the_diff() {
    let Some(renderer) = renderer() else { return };
    let page = "1 1 0 rg 0 0 100 100 re f /Fm Do";
    let form = "/Mul gs 0 1 1 rg 20 20 60 60 re f";

    let gap = group_document("/I false", form, page);
    let (ours, theirs) = (hayro(&gap, 0), renderer.render_page(&gap, 0, 1.0).unwrap());
    let d = diff(&ours, &theirs, TOLERANCE);

    assert_eq!(
        pixel(&theirs, 50, 50),
        [0, 255, 0],
        "PDFium multiplies against the backdrop"
    );
    assert_eq!(
        pixel(&ours, 50, 50),
        [0, 255, 255],
        "hayro paints the group as if isolated"
    );
    // exactly the 60 x 60 square differs, and the diff marks it red
    assert_eq!(d.differing_pixels, 3600);
    assert_eq!(d.max_channel_delta, 255);
    let at = |x: usize, y: usize| &d.image[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4];
    assert_eq!(at(50, 50), [255, 0, 0, 255]);
    // outside the square nothing differs: the diff shows hayro's yellow as gray (Rec. 601 luma 225)
    assert_eq!(at(10, 10), [225, 225, 225, 255]);

    // control: the same drawing in an isolated group blends against nothing in both engines
    let control = group_document("/I true", form, page);
    let (ours, theirs) = (
        hayro(&control, 0),
        renderer.render_page(&control, 0, 1.0).unwrap(),
    );
    assert_eq!(diff(&ours, &theirs, TOLERANCE).differing_pixels, 0);
    assert_eq!(pixel(&theirs, 50, 50), [0, 255, 255]);
}

#[test]
fn renders_scale_with_the_page_and_reject_bad_input() {
    let Some(renderer) = renderer() else { return };
    let doc = open("minimal-one-page");

    let double = renderer.render_page(&doc, 0, 2.0).unwrap();
    assert_eq!((double.width, double.height), (400, 200));
    let hayro_double = render_page(&doc, 0, &RenderSpec::new(2.0)).unwrap();
    assert_eq!(double.page_to_pixel, hayro_double.page_to_pixel);
    assert_eq!(
        (hayro_double.width, hayro_double.height),
        (double.width, double.height)
    );

    assert_eq!(
        renderer.render_page(&doc, 0, 0.0).unwrap_err(),
        PdfiumError::Geometry(RenderError::InvalidScale)
    );
    assert_eq!(
        renderer.render_page(&doc, 0, f32::NAN).unwrap_err(),
        PdfiumError::Geometry(RenderError::InvalidScale)
    );
    assert_eq!(
        renderer.render_page(&doc, 7, 1.0).unwrap_err(),
        PdfiumError::Geometry(RenderError::NoSuchPage { page: 7, count: 1 })
    );
    let encrypted = open("encrypted-stub");
    assert_eq!(
        renderer.render_page(&encrypted, 0, 1.0).unwrap_err(),
        PdfiumError::Geometry(RenderError::Engine(EngineError::Encrypted))
    );
}

#[test]
fn loader_reports_version_and_checks_explicit_paths() {
    let Some(renderer) = renderer() else { return };

    let parts: Vec<&str> = renderer.version().split('.').collect();
    assert_eq!(parts.len(), 4, "{}", renderer.version());
    assert!(
        parts.iter().all(|p| p.parse::<u32>().is_ok()),
        "{}",
        renderer.version()
    );
    // the library bound first is the one a repeated load hands back
    let again = PdfiumRenderer::load(Some(renderer.library())).unwrap();
    assert_eq!(again.library(), renderer.library());
    assert_eq!(again.version(), renderer.version());
    // an explicit path is always checked, even when a library is already bound
    let missing = PathBuf::from("/definitely/not/pdfium");
    assert_eq!(
        PdfiumRenderer::load(Some(&missing)).unwrap_err(),
        PdfiumError::NotFound {
            searched: vec![missing]
        }
    );
    let other = std::env::temp_dir().join(format!("pdfxray-other-lib-{}", std::process::id()));
    std::fs::write(&other, b"not the library").unwrap();
    let error = PdfiumRenderer::load(Some(&other)).unwrap_err();
    std::fs::remove_file(&other).unwrap();
    assert_eq!(
        error,
        PdfiumError::AlreadyLoaded {
            loaded: renderer.library().to_path_buf(),
            requested: other
        }
    );
}

/// A one-page 100x100 file painting `content`.
fn painting(content: &str) -> Document {
    painting_on(100, content)
}

/// A one-page file `side` points square painting `content`, with Helvetica as `/F1` and a
/// Type 3 font as `/T3`.
fn painting_on(side: u32, content: &str) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {side} {side}] /Contents 4 0 R \
             /Resources << /Font << /F1 5 0 R /T3 6 0 R >> >> >>"
        ),
    );
    w.stream(4, "", content.as_bytes());
    w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    w.object(
        6,
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] \
         /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 7 0 R >> \
         /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 \
         /Widths [1000] /Resources << >> >>",
    );
    // `a`: a diamond, so its edges are slanted and no rule puts it on whole pixels.
    w.stream(
        7,
        "",
        b"1000 0 0 0 1000 1000 d1 500 100 m 900 500 l 500 900 l 100 500 l h f",
    );
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("painting.pdf", w.into_output().unwrap().bytes).unwrap()
}

/// Columns 9..21 of row 45: across both edges of the rectangle x 10.4 .. 20.2.
fn across_the_edges(page: &RenderedPage) -> Vec<[u8; 3]> {
    (9..21).map(|x| pixel(page, x, 45)).collect()
}

/// How far a partly covered edge pixel may differ, per channel, between Chrome's emulation
/// and `PDFium`: the two rasterisers turn the same coverage into a level one apart (measured
/// 102 vs 101 at 60 % cover, 204 vs 205 at 20 %, `PDFium` 158.0.8125.0).
const EDGE_TOLERANCE: u8 = 2;

#[test]
fn chrome_emulation_places_rectangles_as_pdfium_does() {
    let Some(renderer) = renderer() else { return };
    // Blue over x 10.4 .. 20.2, page y 10 .. 90 (rows 10 .. 90), painted in several ways. Row
    // 45 (page y 54 .. 55) is clear of the dashes of the `B` case. `exact` where the two
    // agree to the level; elsewhere an edge pixel is partly covered.
    let open = "10.4 10 m 20.2 10 l 20.2 90 l 10.4 90 l";
    let cases = [
        ("re f", "10.4 10 9.8 80 re f".to_owned(), true),
        (
            "dashed B",
            "1 0 0 RG 1 w [2 18] 0 d 10.4 10 9.8 80 re B".to_owned(),
            false,
        ),
        ("open f", format!("{open} f"), false),
        (
            "five points back at the start f",
            format!("{open} 10.4 10 l f"),
            true,
        ),
        ("open clip", format!("{open} W n 0 0 100 100 re f"), false),
        ("closed clip", format!("{open} h W n 0 0 100 100 re f"), true),
    ];

    let mut rows = Vec::new();
    for (name, content, exact) in &cases {
        let doc = painting(&format!("0 0 1 rg {content}"));
        let spec = RenderSpec {
            viewer: Some(Viewer::Chrome),
            ..RenderSpec::new(1.0)
        };
        let ours = across_the_edges(&render_page(&doc, 0, &spec).unwrap());
        let theirs = across_the_edges(&renderer.render_page(&doc, 0, 1.0).unwrap());

        if *exact {
            assert_eq!(ours, theirs, "{name}");
        } else {
            let close = ours
                .iter()
                .flatten()
                .zip(theirs.iter().flatten())
                .all(|(a, b)| a.abs_diff(*b) <= EDGE_TOLERANCE);
            assert!(close, "{name}: Chrome {ours:?} vs PDFium {theirs:?}");
        }
        rows.push(theirs);
    }

    // PDFium fills the closed rectangles on whole pixels, columns 10 to 19, and grows the
    // closed clip out to column 20.
    let blue = [0, 0, 255];
    let white = [255, 255, 255];
    let mut whole = vec![white];
    whole.extend([blue; 10]);
    whole.push(white);
    assert_eq!(rows[0], whole);
    assert_eq!(rows[3], whole);
    let mut grown = vec![white];
    grown.extend([blue; 11]);
    assert_eq!(rows[5], grown);
    // Smoke: the comparison is not vacuous; PDFium leaves the open path's edges partly covered.
    assert!(
        ![blue, white].contains(&rows[2][1]) && ![blue, white].contains(&rows[2][11]),
        "open f: {:?}",
        rows[2]
    );
}

/// The page painted by Chrome's emulation at `scale` pixels a point.
fn chrome(doc: &Document, scale: f32) -> RenderedPage {
    let spec = RenderSpec {
        viewer: Some(Viewer::Chrome),
        ..RenderSpec::new(scale)
    };
    render_page(doc, 0, &spec).unwrap()
}

#[test]
fn chrome_emulation_fills_rectangles_as_pdfium_does_at_96_dpi() {
    let Some(renderer) = renderer() else { return };
    // A 99 pt page is 132 px at 96 DPI, so PDFium's bitmap is the page at exactly 4/3 px a
    // point (a 100 pt page would be squeezed into 133 px). Blue over page y 10 .. 89, so row
    // 60 crosses it. Each x span in points, then the columns PDFium fills.
    let scale = 96.0 / 72.0;
    let cases = [
        // 12 .. 24 px, a hair past each in f32: still 12 columns.
        ("9 10 9 80 re f", 12..24),
        // 48 .. 72 px.
        ("36 10 18 80 re f", 48..72),
        // 2.73 .. 8.73 px: 6 columns, column 2 the least covered (27 %) goes.
        ("2.05 10 4.5 80 re f", 3..9),
        // 0.47 .. 3.47 px: 3 columns, column 3 the least covered (47 %) goes.
        ("0.35 10 2.25 80 re f", 0..3),
    ];

    for (content, blue) in cases {
        let doc = painting_on(99, &format!("0 0 1 rg {content}"));
        let theirs = renderer.render_page(&doc, 0, scale).unwrap();
        let ours = chrome(&doc, scale);
        let row = |page: &RenderedPage| (0..page.width).map(|x| pixel(page, x, 60)).collect::<Vec<_>>();

        let expected: Vec<[u8; 3]> = (0..132)
            .map(|x| {
                if blue.contains(&x) {
                    [0, 0, 255]
                } else {
                    [255, 255, 255]
                }
            })
            .collect();
        assert_eq!((theirs.width, ours.width), (132, 132), "{content}");
        assert_eq!(row(&theirs), expected, "PDFium: {content}");
        assert_eq!(row(&ours), expected, "Chrome: {content}");
    }
    // Smoke: pdfxray's own drawing leaves the fractional rectangles' edges partly covered.
    let doc = painting_on(99, "0 0 1 rg 2.05 10 4.5 80 re f");
    let own = render_page(&doc, 0, &RenderSpec::new(scale)).unwrap();
    assert_ne!(pixel(&own, 2, 60), [255, 255, 255]);
}

/// The steps at which `draw` changes: `draw(k)` for k 0 to 20, and each k whose picture differs
/// from the one before.
fn changes(draw: impl Fn(u32) -> RenderedPage) -> Vec<u32> {
    let pictures: Vec<Vec<u8>> = (0..=20).map(|k| draw(k).rgba).collect();
    (1..=20u32)
        .filter(|&k| pictures[k as usize] != pictures[k as usize - 1])
        .collect()
}

/// A one-glyph run for the glyph-step test: its name, the scale it is drawn at, and the text
/// operators that set its font, size and matrix, with `X` and `Y` where its origin goes.
type Run = (&'static str, f32, &'static str);

/// The runs the glyph-step test moves: Helvetica's `o` at 6, 10, 14, 20 and 40 px an em, then
/// runs whose size across is not their size down (horizontal scaling, a stretched or squashed
/// text matrix), one drawn at scale 2, and a Type 3 glyph.
const RUNS: [Run; 11] = [
    ("6 px", 1.0, "/F1 6 Tf X Y Td (o)"),
    ("10 px", 1.0, "/F1 10 Tf X Y Td (o)"),
    ("14 px", 1.0, "/F1 14 Tf X Y Td (o)"),
    ("20 px", 1.0, "/F1 20 Tf X Y Td (o)"),
    ("40 px", 1.0, "/F1 40 Tf X Y Td (o)"),
    // 20 px down, 10 across.
    ("20 pt at 50 Tz", 1.0, "/F1 20 Tf 50 Tz X Y Td (o)"),
    // 10 px down, 20 across.
    ("10 pt, 2 0 0 1 Tm", 1.0, "/F1 10 Tf 2 0 0 1 X Y Tm (o)"),
    // 10 px across, 30 down.
    ("10 pt, 1 0 0 3 Tm", 1.0, "/F1 10 Tf 1 0 0 3 X Y Tm (o)"),
    // 40 px across, 10 down.
    ("40 pt, 1 0 0 0.25 Tm", 1.0, "/F1 40 Tf 1 0 0 0.25 X Y Tm (o)"),
    // 10 pt at 2 px a point: 20 px an em.
    ("10 pt at scale 2", 2.0, "/F1 10 Tf X Y Td (o)"),
    ("Type 3 at 20 pt", 1.0, "/T3 20 Tf X Y Td (a)"),
];

#[test]
fn chrome_emulation_moves_a_glyph_at_the_steps_pdfium_does() {
    let Some(renderer) = renderer() else { return };
    // Each run stepped across one device pixel in 0.05 px steps: across from x 30, and up from
    // y 50 (down the bitmap). The two engines draw different Helvetica substitutes, so their
    // pictures differ; where each picture changes says where each places the glyph.
    let at = |(_, scale, show): Run, across: bool, k: u32| {
        let step = f64::from(k) * 0.05 / f64::from(scale);
        let (x, y) = if across {
            (30.0 + step, 50.0)
        } else {
            (30.0, 50.0 + step)
        };
        let show = show
            .replace('X', &format!("{x:.4}"))
            .replace('Y', &format!("{y:.4}"));
        painting(&format!("0 g BT {show} Tj ET"))
    };

    let mut ours = Vec::new();
    let mut theirs = Vec::new();
    for run in RUNS {
        let (name, scale, _) = run;
        for across in [true, false] {
            let axis = if across { "x" } else { "y" };
            ours.push((name, axis, changes(|k| chrome(&at(run, across, k), scale))));
            theirs.push((
                name,
                axis,
                changes(|k| renderer.render_page(&at(run, across, k), 0, scale).unwrap()),
            ));
        }
    }

    assert_eq!(ours, theirs);
    // Where the glyph moves across, by its size across: every fifth of a pixel at 6 px, a
    // quarter at 10 (50 Tz, 1 0 0 3), a half at 20 (2 0 0 1, and 10 pt at scale 2), a whole pixel at 40
    // (1 0 0 0.25). Down at 6 px it moves every half pixel. A Type 3 glyph moves at every step.
    let across = |name: &str| {
        ours.iter()
            .find(|(n, axis, _)| *n == name && *axis == "x")
            .map(|(_, _, steps)| steps.clone())
            .unwrap()
    };
    assert_eq!(across("6 px"), [4, 8, 12, 16, 20]);
    assert_eq!(across("20 pt at 50 Tz"), [5, 10, 15, 20]);
    assert_eq!(across("10 pt, 2 0 0 1 Tm"), [10, 20]);
    assert_eq!(across("10 pt, 1 0 0 3 Tm"), [5, 10, 15, 20]);
    assert_eq!(across("40 pt, 1 0 0 0.25 Tm"), [20]);
    assert_eq!(across("10 pt at scale 2"), [10, 20]);
    assert_eq!(across("Type 3 at 20 pt"), (1..=20).collect::<Vec<_>>());
    assert_eq!(ours[1], ("6 px", "y", vec![10, 20]));
    // Smoke: pdfxray's own drawing moves the glyph at every step.
    let own = changes(|k| render_page(&at(RUNS[3], true, k), 0, &RenderSpec::new(1.0)).unwrap());
    assert_eq!(own, (1..=20).collect::<Vec<_>>());
}
