//! `Document::visual`: which objects can be pictured, and the facts a preview of each needs.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pdfxray_core::{
    CharCode, ColorSpaceVisual, Document, FontProgram, FontVisual, FormVisual, ImageVisual, ObjRef,
    PatternVisual, Point, Rect, SPECIMEN, ShadingStop, ShadingVisual, Visual, VisualKind,
};
use pdfxray_fixtures::gallery::{
    GALLERY_BROKEN_FONT, GALLERY_CONTENT, GALLERY_EMBEDDED_FONT, GALLERY_FORM, GALLERY_ICC, GALLERY_IMAGE,
    GALLERY_INDEXED, GALLERY_MASK, GALLERY_MISSING_FONT, GALLERY_PAGE, GALLERY_PATTERN, GALLERY_SEPARATION,
    GALLERY_SHADING, object_gallery,
};
use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};
use pretty_assertions::assert_eq;

fn fixture(name: &str) -> Document {
    Document::open(pdfxray_fixtures::pdf_path(name)).unwrap()
}

fn gallery() -> Document {
    Document::from_bytes("gallery", object_gallery().unwrap()).unwrap()
}

fn kind(doc: &Document, n: u32) -> VisualKind {
    doc.visual(ObjRef::new(n, 0))
        .unwrap_or_else(|| panic!("{n} 0 obj has no visual"))
        .kind
}

fn font(doc: &Document, n: u32) -> FontVisual {
    match kind(doc, n) {
        VisualKind::Font(font) => *font,
        other => panic!("{n} 0 obj is not a font: {other:?}"),
    }
}

fn hex(codes: &[pdfxray_core::CharCode]) -> Vec<String> {
    codes.iter().map(|c| c.hex.clone()).collect()
}

#[test]
fn an_image_tells_its_pixels_depth_and_colour_space() {
    let doc = fixture("images");

    let visual = doc.visual(ObjRef::new(5, 0));

    assert_eq!(
        visual,
        Some(Visual {
            obj: ObjRef::new(5, 0),
            kind: VisualKind::Image(ImageVisual {
                width: 2,
                height: 2,
                bits_per_component: Some(8),
                color_space: Some("DeviceRGB".to_owned()),
                image_mask: false,
                soft_mask: false,
            }),
        })
    );
}

#[test]
fn an_image_mask_is_one_bit_without_a_colour_space() {
    let doc = gallery();

    assert_eq!(
        kind(&doc, GALLERY_MASK),
        VisualKind::Image(ImageVisual {
            width: 8,
            height: 1,
            bits_per_component: Some(1),
            color_space: None,
            image_mask: true,
            soft_mask: false,
        })
    );
}

#[test]
fn a_form_covers_its_bbox_after_its_matrix() {
    let images = fixture("images");
    let gallery = gallery();

    // `/BBox [0 0 100 100] /Matrix [1 0 0 1 200 20]`, own resources.
    assert_eq!(
        kind(&images, 6),
        VisualKind::Form(FormVisual {
            area: Rect::new(200.0, 20.0, 300.0, 120.0),
            borrows_from: None,
        })
    );
    // `/BBox [0 0 50 50] /Matrix [2 0 0 2 10 10]`, no resources: it borrows those of page 1.
    assert_eq!(
        kind(&gallery, GALLERY_FORM),
        VisualKind::Form(FormVisual {
            area: Rect::new(10.0, 10.0, 110.0, 110.0),
            borrows_from: Some(0),
        })
    );
}

#[test]
fn an_embedded_font_gets_the_specimen_and_the_codes_the_page_shows() {
    let doc = gallery();

    let font = font(&doc, GALLERY_EMBEDDED_FONT);

    assert_eq!(font.program, FontProgram::Embedded);
    let specimen: Vec<String> = SPECIMEN.bytes().map(|b| format!("{b:02X}")).collect();
    assert_eq!(hex(&font.sample), specimen);
    // `(Hi) Tj`.
    assert_eq!(hex(&font.glyphs), ["48", "69"]);
    assert_eq!(font.used, 2);
    // Smoke: the facts are the inspector's.
    assert_eq!(font.facts.base_font.as_deref(), Some("Inter-Regular"));
}

#[test]
fn a_font_without_a_program_says_so_and_a_subset_gets_no_specimen() {
    let doc = gallery();

    let missing = font(&doc, GALLERY_MISSING_FONT);
    let subset = font(&doc, GALLERY_BROKEN_FONT);

    assert_eq!(missing.program, FontProgram::Missing);
    assert_eq!(missing.sample, []);
    assert_eq!(hex(&missing.glyphs), ["48", "6F"]);
    // The program is there (whether it reads is the renderer's business), but a subset may lack
    // the specimen's characters: only the code the page shows is listed.
    assert_eq!(subset.program, FontProgram::Embedded);
    assert_eq!(subset.sample, []);
    assert_eq!(hex(&subset.glyphs), ["78"]);
}

#[test]
fn a_type3_font_draws_its_procedures_for_the_codes_shown() {
    let doc = fixture("type3-font");

    let font = font(&doc, 5);

    assert_eq!(font.program, FontProgram::Procedures);
    assert_eq!(font.sample, []);
    assert_eq!(hex(&font.glyphs), ["61", "62"]);
    assert_eq!(font.used, 2);
}

#[test]
fn colour_spaces_get_swatches_in_their_own_components() {
    let doc = gallery();

    let indexed = kind(&doc, GALLERY_INDEXED);
    let separation = kind(&doc, GALLERY_SEPARATION);

    assert_eq!(
        indexed,
        VisualKind::ColorSpace(ColorSpaceVisual {
            family: "Indexed".to_owned(),
            summary: "Indexed (Base=DeviceRGB, HiVal=1)".to_owned(),
            components: 1,
            icc_profile: false,
            swatches: vec![vec![0.0], vec![1.0]],
            columns: 2,
        })
    );
    let VisualKind::ColorSpace(separation) = separation else {
        panic!("not a colour space: {separation:?}");
    };
    assert_eq!(separation.family, "Separation");
    // A tint ramp from paper to full ink.
    assert_eq!(separation.swatches.len(), 9);
    assert_eq!(separation.swatches.first(), Some(&vec![0.0]));
    assert_eq!(separation.swatches.last(), Some(&vec![1.0]));
}

#[test]
fn an_icc_profile_stream_previews_as_an_iccbased_space() {
    let doc = gallery();

    let VisualKind::ColorSpace(icc) = kind(&doc, GALLERY_ICC) else {
        panic!("not a colour space");
    };

    assert_eq!(
        (
            icc.family.as_str(),
            icc.summary.as_str(),
            icc.components,
            icc.icc_profile
        ),
        ("ICCBased", "ICCBased (N=3, Alternate=DeviceRGB)", 3, true)
    );
    // Primaries, secondaries, white and black.
    assert_eq!(icc.swatches.len(), 8);
    assert_eq!(icc.swatches[0], [1.0, 0.0, 0.0]);
}

#[test]
fn a_shading_and_a_pattern_tell_the_area_worth_showing() {
    let doc = gallery();

    assert_eq!(
        kind(&doc, GALLERY_SHADING),
        VisualKind::Shading(ShadingVisual {
            shading_type: Some(2),
            summary: "axial (type 2), DeviceRGB".to_owned(),
            color_space: Some("DeviceRGB".to_owned()),
            // The axis (0,0)-(100,0), half its length deep.
            area: Some(Rect::new(0.0, -25.0, 100.0, 25.0)),
            axis: Some((Point::new(0.0, 0.0), Point::new(100.0, 0.0))),
            extend: [true, true],
            function_type: Some(2),
            // Red at the start, blue at the end.
            stops: vec![
                ShadingStop {
                    t: 0.0,
                    position: 0.0,
                    color: vec![1.0, 0.0, 0.0],
                },
                ShadingStop {
                    t: 1.0,
                    position: 1.0,
                    color: vec![0.0, 0.0, 1.0],
                },
            ],
        })
    );
    assert_eq!(
        kind(&doc, GALLERY_PATTERN),
        VisualKind::Pattern(PatternVisual {
            pattern_type: Some(1),
            summary: "Tiling, coloured".to_owned(),
            uncoloured: false,
            // Three 20-point steps across and down from the tile's corner.
            area: Some(Rect::new(0.0, 0.0, 60.0, 60.0)),
        })
    );
}

#[test]
fn a_page_is_its_page_and_other_objects_have_no_picture() {
    let doc = gallery();

    assert_eq!(kind(&doc, GALLERY_PAGE), VisualKind::Page(0));
    // The catalog, the page tree and the content stream: nothing to picture.
    for n in [1, 2, GALLERY_CONTENT] {
        assert_eq!(doc.visual(ObjRef::new(n, 0)), None, "{n} 0 obj");
    }
    // Smoke: an image of the same file does have one.
    assert!(doc.visual(ObjRef::new(GALLERY_IMAGE, 0)).is_some());
}

/// A one-page file whose object 4 is `shading`.
fn with_shading(shading: &str) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Shading << /Sh1 4 0 R >> >> >>",
    );
    w.object(4, shading);
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("shading", w.into_output().unwrap().bytes).unwrap()
}

fn shading(doc: &Document) -> ShadingVisual {
    match kind(doc, 4) {
        VisualKind::Shading(shading) => shading,
        other => panic!("not a shading: {other:?}"),
    }
}

#[test]
fn a_stitching_function_has_a_stop_at_each_bound() {
    // Over t in [2 4]: white to grey until 3, then grey (reversed by /Encode) to black.
    let doc = with_shading(
        "<< /ShadingType 3 /ColorSpace /DeviceGray /Coords [0 0 0 0 0 50] /Domain [2 4] \
         /Function << /FunctionType 3 /Domain [2 4] /Bounds [3] /Encode [0 1 1 0] /Functions [\
         << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0.5] /N 1 >> \
         << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [0.5] /N 1 >>] >> >>",
    );

    let radial = shading(&doc);

    let stops: Vec<(f64, f64, Vec<f64>)> = radial
        .stops
        .iter()
        .map(|s| (s.t, s.position, s.color.clone()))
        .collect();
    assert_eq!(
        stops,
        [
            (2.0, 0.0, vec![1.0]),
            (3.0, 0.5, vec![0.5]),
            (4.0, 1.0, vec![0.0])
        ]
    );
    assert_eq!(radial.function_type, Some(3));
    // Smoke: a radial shading has no axis to run a bar along, and extends nowhere by default.
    assert_eq!((radial.axis, radial.extend), (None, [false, false]));
}

#[test]
fn an_array_of_functions_gives_one_component_each_and_a_sampled_one_none() {
    let split = with_shading(
        "<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 10 0] /Extend [false true] /Function [\
         << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 2 >> \
         << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [1] /N 1 >> \
         << /FunctionType 2 /Domain [0 1] /C0 [0.25] /C1 [0.75] /N 1 >>] >>",
    );
    let sampled = with_shading(
        "<< /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 10 0] /Function << /FunctionType 4 \
         /Domain [0 1] /Range [0 1] >> >>",
    );

    let split = shading(&split);
    let sampled = shading(&sampled);

    let colors: Vec<Vec<f64>> = split.stops.iter().map(|s| s.color.clone()).collect();
    assert_eq!(colors, [vec![0.0, 1.0, 0.25], vec![1.0, 1.0, 0.75]]);
    assert_eq!(split.extend, [false, true]);
    assert_eq!(split.function_type, Some(2));
    // The ends of a PostScript function are known, its colours are not.
    let ends: Vec<(f64, usize)> = sampled.stops.iter().map(|s| (s.t, s.color.len())).collect();
    assert_eq!(ends, [(0.0, 0), (1.0, 0)]);
    // Smoke: the axis runs from the first point to the second.
    assert_eq!(split.axis, Some((Point::new(0.0, 0.0), Point::new(10.0, 0.0))));
}

// ---- one-off files for the edges of each kind -------------------------------------------------

/// A one-page file: the page's `/Resources` hold `resources`, its content stream is `content`,
/// and `objects` writes the objects from 5 on.
fn page_with(resources: &str, content: &[u8], objects: impl FnOnce(&mut PdfWriter)) -> Document {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << {resources} >> >>"
        ),
    );
    w.stream(4, "", content);
    objects(&mut w);
    w.finish_table(&Trailer::new(1)).unwrap();
    Document::from_bytes("visual", w.into_output().unwrap().bytes).unwrap()
}

/// A file whose objects 5, 6, ... are `objects`, in order, named by no page.
fn with_objects(objects: &[&str]) -> Document {
    page_with("", b"", |w| {
        for (n, object) in (5..).zip(objects) {
            w.object(n, *object);
        }
    })
}

fn color_space(doc: &Document, n: u32) -> ColorSpaceVisual {
    match kind(doc, n) {
        VisualKind::ColorSpace(space) => space,
        other => panic!("{n} 0 obj is not a colour space: {other:?}"),
    }
}

/// The swatches of a one-component space: paper to full ink in eight steps.
fn ramp() -> Vec<Vec<f64>> {
    (0..=8).map(|i| vec![f64::from(i) / 8.0]).collect()
}

/// `[/Indexed 5 0 R 0 <00>]` (object 5 names itself as its base) taken apart five levels deep.
const SELF_INDEXED: &str = "Indexed (Base=Indexed (Base=Indexed (Base=Indexed (Base=Indexed (Base=…, \
                            HiVal=0), HiVal=0), HiVal=0), HiVal=0), HiVal=0)";
/// `[/ICCBased 7 0 R]` whose profile's `/Alternate` is that same array, five levels deep.
const SELF_ICC: &str = "ICCBased (N=1, Alternate=ICCBased (N=1, Alternate=ICCBased (N=1, \
                        Alternate=ICCBased (N=1, Alternate=ICCBased (N=1, Alternate=…)))))";

/// Object 5 is an `/Indexed` space whose base is itself; object 6 an `/ICCBased` space whose
/// profile (object 7, one component) names object 6 as its alternate; object 8 a 1 x 1 image and
/// object 9 an axial shading (0,0)-(10,0), both in object 5.
fn self_naming_spaces() -> Document {
    page_with("", b"", |w| {
        w.object(5, "[/Indexed 5 0 R 0 <00>]");
        w.object(6, "[/ICCBased 7 0 R]");
        w.stream(7, "/N 1 /Alternate 6 0 R", b"stub profile");
        w.stream(
            8,
            "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace 5 0 R",
            &[0],
        );
        w.object(
            9,
            "<< /ShadingType 2 /ColorSpace 5 0 R /Coords [0 0 10 0] \
             /Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [0] /N 1 >> >>",
        );
    })
}

#[test]
fn colour_spaces_that_name_themselves_preview_five_levels_deep() {
    let doc = self_naming_spaces();

    assert_eq!(
        color_space(&doc, 5),
        ColorSpaceVisual {
            family: "Indexed".to_owned(),
            summary: SELF_INDEXED.to_owned(),
            components: 1,
            icc_profile: false,
            swatches: vec![vec![0.0]],
            columns: 1,
        }
    );
    assert_eq!(
        color_space(&doc, 6),
        ColorSpaceVisual {
            family: "ICCBased".to_owned(),
            summary: SELF_ICC.to_owned(),
            components: 1,
            icc_profile: false,
            swatches: ramp(),
            columns: 9,
        }
    );
    // The profile stream on its own reads as the array that uses it, one level down already.
    assert_eq!(
        color_space(&doc, 7),
        ColorSpaceVisual {
            family: "ICCBased".to_owned(),
            summary: SELF_ICC.to_owned(),
            components: 1,
            icc_profile: true,
            swatches: ramp(),
            columns: 9,
        }
    );
    assert_eq!(
        kind(&doc, 8),
        VisualKind::Image(ImageVisual {
            width: 1,
            height: 1,
            bits_per_component: Some(8),
            color_space: Some(SELF_INDEXED.to_owned()),
            image_mask: false,
            soft_mask: false,
        })
    );
    // Smoke: the shading in that space keeps every other fact.
    assert_eq!(
        kind(&doc, 9),
        VisualKind::Shading(ShadingVisual {
            shading_type: Some(2),
            summary: format!("axial (type 2), {SELF_INDEXED}"),
            color_space: Some(SELF_INDEXED.to_owned()),
            area: Some(Rect::new(0.0, -2.5, 10.0, 2.5)),
            axis: Some((Point::new(0.0, 0.0), Point::new(10.0, 0.0))),
            extend: [false, false],
            function_type: Some(2),
            stops: vec![
                ShadingStop {
                    t: 0.0,
                    position: 0.0,
                    color: vec![0.0],
                },
                ShadingStop {
                    t: 1.0,
                    position: 1.0,
                    color: vec![0.0],
                },
            ],
        })
    );
}

#[test]
fn a_stream_with_n_is_an_icc_profile_only_without_a_type_or_a_length1() {
    // Three streams with /N 3 and no /Subtype: an embedded file, a TrueType program and a profile.
    let doc = page_with("", b"", |w| {
        w.stream(5, "/Type /EmbeddedFile /N 3", b"data");
        w.stream(6, "/N 3 /Length1 4", b"glyf");
        w.stream(7, "/N 3", b"stub profile");
    });

    assert_eq!(doc.visual(ObjRef::new(5, 0)), None);
    assert_eq!(doc.visual(ObjRef::new(6, 0)), None);
    // Smoke: the bare one is a three-component profile.
    assert_eq!(
        (color_space(&doc, 7).summary, color_space(&doc, 7).icc_profile),
        ("ICCBased (N=3)".to_owned(), true)
    );
}

#[test]
fn font_previews_list_known_codes() {
    let doc = gallery();

    let font = font(&doc, GALLERY_EMBEDDED_FONT);

    let known = |value: u8| CharCode {
        value: u32::from(value),
        hex: format!("{value:02X}"),
        bytes: 1,
        known: true,
    };
    assert_eq!(font.sample, SPECIMEN.bytes().map(known).collect::<Vec<_>>());
    // `(Hi) Tj`.
    assert_eq!(font.glyphs, [known(b'H'), known(b'i')]);
    // Smoke: the font without a program lists the codes its page shows, known as well.
    assert_eq!(
        self::font(&doc, GALLERY_MISSING_FONT).glyphs,
        [known(b'H'), known(b'o')]
    );
}

#[test]
fn an_image_needs_a_width_and_a_height_of_at_least_one_pixel() {
    let doc = page_with("", b"", |w| {
        let image = "/Type /XObject /Subtype /Image /BitsPerComponent 8 /ColorSpace /DeviceGray";
        w.stream(5, &format!("{image} /Width 0 /Height 1"), b"");
        w.stream(6, &format!("{image} /Width 1 /Height 0"), b"");
        w.stream(7, &format!("{image} /Width 1 /Height 1"), &[0]);
    });

    assert_eq!(doc.visual(ObjRef::new(5, 0)), None);
    assert_eq!(doc.visual(ObjRef::new(6, 0)), None);
    // Smoke: one pixel is enough.
    assert_eq!(
        kind(&doc, 7),
        VisualKind::Image(ImageVisual {
            width: 1,
            height: 1,
            bits_per_component: Some(8),
            color_space: Some("DeviceGray".to_owned()),
            image_mask: false,
            soft_mask: false,
        })
    );
}

#[test]
fn an_indexed_palette_shows_at_most_256_swatches_in_rows_of_16() {
    // A /HiVal of 300 (more than the 255 the format allows) and one of 2.
    let doc = with_objects(&[
        "[/Indexed /DeviceRGB 300 <00>]",
        "[/Indexed /DeviceRGB 2 <FF000000FF000000FF>]",
    ]);

    let big = color_space(&doc, 5);
    let small = color_space(&doc, 6);

    assert_eq!(
        (big.swatches, big.columns),
        ((0..256).map(|i| vec![f64::from(i)]).collect::<Vec<_>>(), 16)
    );
    // Smoke: a short palette shows every entry on one row.
    assert_eq!(
        (small.swatches, small.columns),
        (vec![vec![0.0], vec![1.0], vec![2.0]], 3)
    );
}

#[test]
fn a_devicen_space_shows_each_ink_full_then_half() {
    let doc = with_objects(&["[/DeviceN [/Cyan /Magenta /Spot] /DeviceCMYK \
         << /FunctionType 4 /Domain [0 1 0 1 0 1] /Range [0 1 0 1 0 1 0 1] >>]"]);

    assert_eq!(
        color_space(&doc, 5),
        ColorSpaceVisual {
            family: "DeviceN".to_owned(),
            summary: "DeviceN (Colorants=/Cyan /Magenta /Spot, Alternate=DeviceCMYK)".to_owned(),
            components: 3,
            icc_profile: false,
            swatches: vec![
                vec![1.0, 0.0, 0.0],
                vec![0.0, 1.0, 0.0],
                vec![0.0, 0.0, 1.0],
                vec![0.5, 0.0, 0.0],
                vec![0.0, 0.5, 0.0],
                vec![0.0, 0.0, 0.5],
            ],
            columns: 3,
        }
    );
}

#[test]
fn a_lab_space_shows_greys_then_both_ends_of_a_and_b() {
    let doc = with_objects(&["[/Lab << /WhitePoint [0.9505 1 1.089] /Range [-100 100 -100 100] >>]"]);

    assert_eq!(
        color_space(&doc, 5),
        ColorSpaceVisual {
            family: "Lab".to_owned(),
            summary: "Lab (WhitePoint=[0.9505 1 1.089], Range=[-100 100 -100 100])".to_owned(),
            components: 3,
            icc_profile: false,
            swatches: vec![
                vec![100.0, 0.0, 0.0],
                vec![70.0, 0.0, 0.0],
                vec![40.0, 0.0, 0.0],
                vec![10.0, 0.0, 0.0],
                vec![55.0, 70.0, 0.0],
                vec![55.0, -70.0, 0.0],
                vec![55.0, 0.0, 70.0],
                vec![55.0, 0.0, -70.0],
            ],
            columns: 8,
        }
    );
}

#[test]
fn a_function_based_shading_covers_its_domain_after_its_matrix() {
    // /Domain [0 2 0 1] scaled by 10 and moved by (5, 5); no /BBox.
    let doc = with_shading(
        "<< /ShadingType 1 /ColorSpace /DeviceGray /Domain [0 2 0 1] /Matrix [10 0 0 10 5 5] \
         /Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >> >>",
    );

    assert_eq!(
        shading(&doc),
        ShadingVisual {
            shading_type: Some(1),
            summary: "function-based (type 1), DeviceGray".to_owned(),
            color_space: Some("DeviceGray".to_owned()),
            area: Some(Rect::new(5.0, 5.0, 25.0, 15.0)),
            axis: None,
            extend: [false, false],
            function_type: Some(2),
            // Smoke: only axial and radial shadings have stops along t.
            stops: Vec::new(),
        }
    );
}

/// The area of an axial or radial shading with `coords` and a grey ramp.
fn area_of(shading_type: u8, coords: &str) -> Option<Rect> {
    shading(&with_shading(&format!(
        "<< /ShadingType {shading_type} /ColorSpace /DeviceGray /Coords [{coords}] \
         /Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >> >>"
    )))
    .area
}

#[test]
fn an_axial_shading_covers_its_axis_and_a_quarter_of_its_length_each_side() {
    // A 40-point axis across from (10,20), and one 40 points up from the same point.
    let across = area_of(2, "10 20 50 20");
    let up = area_of(2, "10 20 10 60");

    assert_eq!(across, Some(Rect::new(10.0, 10.0, 50.0, 30.0)));
    assert_eq!(up, Some(Rect::new(0.0, 20.0, 20.0, 60.0)));
    // Smoke: an axis of no length covers nothing.
    assert_eq!(area_of(2, "10 20 10 20"), None);
}

#[test]
fn a_radial_shading_covers_both_circles_whichever_comes_first() {
    // A circle of radius 10 at the origin and one of radius 20 at (100,100), in both orders.
    let small_first = area_of(3, "0 0 10 100 100 20");
    let large_first = area_of(3, "100 100 20 0 0 10");

    let both = Some(Rect::new(-10.0, -10.0, 120.0, 120.0));
    assert_eq!((small_first, large_first), (both, both));
    // Smoke: a negative radius counts as its size.
    assert_eq!(
        area_of(3, "0 0 -10 0 0 5"),
        Some(Rect::new(-10.0, -10.0, 10.0, 10.0))
    );
}

/// The colours of an axial shading's stops over `/Domain` `domain`, with `function`.
fn stops_of(domain: &str, function: &str) -> Vec<(f64, f64, Vec<f64>)> {
    shading(&with_shading(&format!(
        "<< /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 10 0] /Domain [{domain}] \
         /Function {function} >>"
    )))
    .stops
    .into_iter()
    .map(|s| (s.t, s.position, s.color))
    .collect()
}

/// An exponential function from `c0` to `c1` over [0 1].
fn ramp_fn(c0: f64, c1: f64) -> String {
    format!("<< /FunctionType 2 /Domain [0 1] /C0 [{c0}] /C1 [{c1}] /N 1 >>")
}

#[test]
fn bounds_on_the_ends_of_the_domain_add_no_stops_and_pick_the_function_they_start() {
    // Four flat greys 0.1 .. 0.4; /Bounds [0 0.5 1] puts two bounds on the ends of /Domain [0 1].
    let flat: Vec<String> = [0.1, 0.2, 0.3, 0.4].map(|c| ramp_fn(c, c)).into();
    let function = format!(
        "<< /FunctionType 3 /Domain [0 1] /Bounds [0 0.5 1] /Encode [0 1 0 1 0 1 0 1] /Functions [{}] >>",
        flat.join(" ")
    );

    let stops = stops_of("0 1", &function);

    // A bound starts the function after it: t = 0 is the second, t = 0.5 the third, and t = 1,
    // the start of an empty last interval, the fourth.
    assert_eq!(
        stops,
        [
            (0.0, 0.0, vec![0.2]),
            (0.5, 0.5, vec![0.3]),
            (1.0, 1.0, vec![0.4])
        ]
    );
    // Smoke: without the bounds on the ends, the first and last functions paint them.
    let inner = format!(
        "<< /FunctionType 3 /Domain [0 1] /Bounds [0.5] /Encode [0 1 0 1] /Functions [{} {}] >>",
        flat[0], flat[3]
    );
    assert_eq!(
        stops_of("0 1", &inner),
        [
            (0.0, 0.0, vec![0.1]),
            (0.5, 0.5, vec![0.4]),
            (1.0, 1.0, vec![0.4])
        ]
    );
}

#[test]
fn a_stitching_function_maps_its_interval_onto_the_encode_range() {
    // Over [0 3]: [0 1] runs the identity over [0 1]; [1 3] runs it over [0 0.5].
    let identity = ramp_fn(0.0, 1.0);
    let function = format!(
        "<< /FunctionType 3 /Domain [0 3] /Bounds [1] /Encode [0 1 0 0.5] /Functions [{identity} {identity}] >>"
    );

    let stops = stops_of("0 3", &function);

    assert_eq!(
        stops,
        [
            (0.0, 0.0, vec![0.0]),
            (1.0, 1.0 / 3.0, vec![0.0]),
            (3.0, 1.0, vec![0.5])
        ]
    );
}

#[test]
fn a_reversed_function_domain_still_spans_both_ends() {
    // /Domain [1 0] is written backwards; t from 0 to 1 still runs the ramp from 0 to 1.
    let backwards = "<< /FunctionType 2 /Domain [1 0] /C0 [0] /C1 [1] /N 1 >>";

    let stops = stops_of("0 1", backwards);

    assert_eq!(stops, [(0.0, 0.0, vec![0.0]), (1.0, 1.0, vec![1.0])]);
    // Smoke: written the right way round, the same.
    assert_eq!(stops_of("0 1", &ramp_fn(0.0, 1.0)), stops);
}

#[test]
fn a_stitching_interval_one_epsilon_wide_is_still_interpolated() {
    // The last interval runs from 1 to the next float after 1, encoded onto [0 1] of a ramp.
    let end = 1.0 + f64::EPSILON;
    let identity = ramp_fn(0.0, 1.0);
    let function = format!(
        "<< /FunctionType 3 /Domain [0 {end:?}] /Bounds [1] /Encode [0 1 0 1] /Functions [{identity} {identity}] >>"
    );

    let stops = stops_of(&format!("0 {end:?}"), &function);

    assert_eq!(
        stops,
        [
            (0.0, 0.0, vec![0.0]),
            (1.0, 1.0 / end, vec![0.0]),
            (end, 1.0, vec![1.0])
        ]
    );
}

/// `inner` wrapped in `levels` stitching functions of one interval each.
fn stitched(inner: &str, levels: usize) -> String {
    (0..levels).fold(inner.to_owned(), |f, _| {
        format!("<< /FunctionType 3 /Domain [0 1] /Bounds [] /Encode [0 1] /Functions [{f}] >>")
    })
}

/// `inner` wrapped in `levels` arrays.
fn arrayed(inner: &str, levels: usize) -> String {
    (0..levels).fold(inner.to_owned(), |f, _| format!("[{f}]"))
}

#[test]
fn functions_are_evaluated_four_levels_deep_and_no_deeper() {
    let identity = ramp_fn(0.0, 1.0);
    let colours = |function: &str| -> Vec<Vec<f64>> {
        stops_of("0 1", function).into_iter().map(|(.., c)| c).collect()
    };

    // The ramp under four stitching functions, then under four arrays: evaluated.
    assert_eq!(colours(&stitched(&identity, 4)), [vec![0.0], vec![1.0]]);
    assert_eq!(colours(&arrayed(&identity, 4)), [vec![0.0], vec![1.0]]);
    // One level more and the colours are unknown.
    let unknown: [Vec<f64>; 2] = [vec![], vec![]];
    assert_eq!(colours(&stitched(&identity, 5)), unknown);
    assert_eq!(colours(&arrayed(&identity, 5)), unknown);
    // Smoke: the bare ramp.
    assert_eq!(colours(&identity), [vec![0.0], vec![1.0]]);
}

#[test]
fn a_tiling_pattern_with_no_step_tiles_by_its_bbox_and_tells_it_is_uncoloured() {
    // /PaintType 2, a 10 x 20 cell, /XStep and /YStep 0.
    let doc = page_with("", b"", |w| {
        w.stream(
            5,
            "/Type /Pattern /PatternType 1 /PaintType 2 /TilingType 1 /BBox [0 0 10 20] \
             /XStep 0 /YStep 0 /Resources << >>",
            b"0 0 5 5 re f",
        );
        w.object(
            6,
            "<< /Type /Pattern /PatternType 2 /PaintType 2 /Shading << /ShadingType 2 \
             /ColorSpace /DeviceGray /Coords [0 0 40 0] /Function << /FunctionType 2 /Domain [0 1] \
             /C0 [0] /C1 [1] /N 1 >> >> >>",
        );
    });

    assert_eq!(
        kind(&doc, 5),
        VisualKind::Pattern(PatternVisual {
            pattern_type: Some(1),
            summary: "Tiling, uncoloured".to_owned(),
            uncoloured: true,
            area: Some(Rect::new(0.0, 0.0, 30.0, 60.0)),
        })
    );
    // Smoke: /PaintType means nothing to a shading pattern.
    assert_eq!(
        kind(&doc, 6),
        VisualKind::Pattern(PatternVisual {
            pattern_type: Some(2),
            summary: "Shading pattern, axial (type 2), DeviceGray".to_owned(),
            uncoloured: false,
            area: Some(Rect::new(0.0, -10.0, 40.0, 10.0)),
        })
    );
}

#[test]
fn a_form_whose_bbox_has_no_area_has_no_picture() {
    let doc = page_with("", b"", |w| {
        let form = "/Type /XObject /Subtype /Form /Resources << >>";
        w.stream(5, &format!("{form} /BBox [0 0 0 10]"), b"");
        w.stream(6, &format!("{form} /BBox [0 0 10 0]"), b"");
        w.stream(7, &format!("{form} /BBox [0 0 10 10]"), b"");
    });

    assert_eq!(doc.visual(ObjRef::new(5, 0)), None);
    assert_eq!(doc.visual(ObjRef::new(6, 0)), None);
    // Smoke: a 10 x 10 box does.
    assert_eq!(
        kind(&doc, 7),
        VisualKind::Form(FormVisual {
            area: Rect::new(0.0, 0.0, 10.0, 10.0),
            borrows_from: None,
        })
    );
}

// ---- font facts, read through a font's preview --------------------------------------------------

fn facts(doc: &Document, n: u32) -> pdfxray_core::FontFacts {
    font(doc, n).facts
}

/// Ascent and descent of a font, in em.
fn metrics(doc: &Document, n: u32) -> (Option<f64>, Option<f64>) {
    let facts = facts(doc, n);
    (facts.ascent_em, facts.descent_em)
}

#[test]
fn a_type3_font_scales_its_box_and_widths_by_its_font_matrix() {
    // Glyph space is 1/500 em: the box's top 500 and bottom -100 are 1 and -0.2 em, and widths
    // 500 0 250 for codes 65..67 are 1000 0 500 thousandths. The box's x0 (600) is above its top.
    let doc = with_objects(&[
        "<< /Type /Font /Subtype /Type3 /FontBBox [600 -100 1000 500] /FontMatrix [0.002 0 0 0.002 0 0] \
         /CharProcs << >> /Encoding << /Differences [] >> /FirstChar 65 /LastChar 67 /Widths [500 0 250] >>",
    ]);

    let facts = facts(&doc, 5);

    assert_eq!((facts.ascent_em, facts.descent_em), (Some(1.0), Some(-0.2)));
    let widths: Vec<Option<f64>> = (64..=68).map(|code| facts.width_units(code)).collect();
    assert_eq!(widths, [None, Some(1000.0), Some(0.0), Some(500.0), Some(0.0)]);
    // Smoke: the codes the table gives a width.
    assert_eq!(facts.defined_codes(), [65, 67]);
}

#[test]
fn a_flat_type3_font_with_no_width_scale_has_no_metrics_and_zero_widths() {
    // A box with no height, and a font matrix that scales x by 0.
    let doc = with_objects(&[
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 0] /FontMatrix [0 0 0 0.001 0 0] \
         /CharProcs << >> /Encoding << /Differences [] >> /FirstChar 65 /LastChar 65 /Widths [500] >>",
    ]);

    let facts = facts(&doc, 5);

    assert_eq!((facts.ascent_em, facts.descent_em), (None, None));
    // Code 66 is past the table: the missing width, 0, scaled like the others.
    assert_eq!(
        (facts.width_units(65), facts.width_units(66)),
        (Some(0.0), Some(0.0))
    );
    // Smoke: a zero width is not a defined character.
    assert_eq!(facts.defined_codes(), Vec::<u32>::new());
}

#[test]
fn descriptor_metrics_need_a_positive_ascent_and_a_descent_else_the_box_is_used() {
    // Three fonts whose descriptors share /FontBBox [0 -300 1000 900]: ascent 0, descent 0, both.
    let font = |metrics: &str| {
        format!(
            "<< /Type /Font /Subtype /TrueType /BaseFont /Unknown \
             /FontDescriptor << /Type /FontDescriptor {metrics} /FontBBox [0 -300 1000 900] >> >>"
        )
    };
    let doc = with_objects(&[
        &font("/Ascent 0 /Descent -200"),
        &font("/Ascent 800 /Descent 0"),
        &font("/Ascent 800 /Descent -200"),
    ]);

    assert_eq!(metrics(&doc, 5), (Some(0.9), Some(-0.3)));
    assert_eq!(metrics(&doc, 6), (Some(0.9), Some(-0.3)));
    // Smoke: with both, the descriptor's own values.
    assert_eq!(metrics(&doc, 7), (Some(0.8), Some(-0.2)));
}

#[test]
fn an_encoding_dictionary_counts_its_differences() {
    let doc = with_objects(&[
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /BaseEncoding /MacRomanEncoding >> >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica \
         /Encoding << /BaseEncoding /MacRomanEncoding /Differences [65 /a /b] >> >>",
    ]);

    assert_eq!(
        facts(&doc, 5).encoding.as_deref(),
        Some("custom (/MacRomanEncoding + 0 differences)")
    );
    // Smoke: two names after a code are two differences.
    assert_eq!(
        facts(&doc, 6).encoding.as_deref(),
        Some("custom (/MacRomanEncoding + 2 differences)")
    );
}

#[test]
fn widths_without_a_first_char_start_at_code_0() {
    let doc = with_objects(&["<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Widths [300 400] >>"]);

    let facts = facts(&doc, 5);

    let widths: Vec<Option<f64>> = (0..=2).map(|code| facts.width_units(code)).collect();
    assert_eq!(widths, [Some(300.0), Some(400.0), Some(0.0)]);
    // Smoke: both are defined characters.
    assert_eq!(facts.defined_codes(), [0, 1]);
}

#[test]
fn a_w_array_of_widths_gives_consecutive_cids_one_width_each() {
    // /W [10 [500 600 700]]: CIDs 10, 11 and 12; every other CID takes /DW 1000.
    let doc = with_objects(&[
        "<< /Type /Font /Subtype /Type0 /BaseFont /Ming /Encoding /Identity-H /DescendantFonts [6 0 R] >>",
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Ming /DW 1000 /W [10 [500 600 700]] \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >>",
    ]);

    let facts = facts(&doc, 5);

    let widths: Vec<Option<f64>> = (9..=13).map(|cid| facts.width_units(cid)).collect();
    assert_eq!(
        widths,
        [Some(1000.0), Some(500.0), Some(600.0), Some(700.0), Some(1000.0)]
    );
    // Smoke: two bytes per code, as the Identity encoding says.
    assert_eq!(facts.code_bytes(), Some(2));
}

#[test]
fn code_0_counts_as_shown_only_on_a_page_whose_codes_are_exact() {
    // Helvetica shows `<00>` and `A`; the second page's content ends in bytes no tokenizer reads,
    // which degrades the page, and a degraded page reports a code it could not read as 0.
    let shown = b"BT /F1 12 Tf 10 10 Td (\\000A) Tj ET";
    let page = |content: &[u8]| {
        page_with("/Font << /F1 5 0 R >>", content, |w| {
            w.object(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
        })
    };
    let exact = page(shown);
    let degraded = page(&[&shown[..], b" ] >> garbage"].concat());

    let exact_font = font(&exact, 5);
    let degraded_font = font(&degraded, 5);

    assert_eq!(
        (hex(&exact_font.glyphs), exact_font.used),
        (vec!["00".to_owned(), "41".to_owned()], 2)
    );
    assert_eq!(
        (hex(&degraded_font.glyphs), degraded_font.used),
        (vec!["41".to_owned()], 1)
    );
    // Smoke: the second page is degraded, the first is not.
    assert_eq!(
        exact.captured(0).unwrap().alignment,
        pdfxray_core::capture::Alignment::Exact
    );
    assert!(
        matches!(
            degraded.captured(0).unwrap().alignment,
            pdfxray_core::capture::Alignment::Degraded { .. }
        ),
        "{:?}",
        degraded.captured(0).unwrap().alignment
    );
}

#[test]
fn a_w_entry_whose_cids_run_past_the_largest_integer_keeps_the_widths_that_fit() {
    // /W gives CID 1 the width 500, then two widths from CID 9223372036854775807 (i64::MAX): the
    // first fits, the second's CID cannot be represented and is dropped.
    let font = |w: &str| {
        with_objects(&[
            "<< /Type /Font /Subtype /Type0 /BaseFont /Ming /Encoding /Identity-H /DescendantFonts [6 0 R] >>",
            &format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Ming /DW 1000 /W [{w}] >>"),
        ])
    };
    let huge = font("1 [500] 9223372036854775807 [1 2]");

    let facts = facts(&huge, 5);

    let widths: Vec<Option<f64>> = (0..=2).map(|cid| facts.width_units(cid)).collect();
    assert_eq!(widths, [Some(1000.0), Some(500.0), Some(1000.0)]);
    assert_eq!(facts.code_bytes(), Some(2));
    // Smoke: without the entry at the end, the widths of the small CIDs are the same.
    let plain = self::facts(&font("1 [500]"), 5);
    let plain_widths: Vec<Option<f64>> = (0..=2).map(|cid| plain.width_units(cid)).collect();
    assert_eq!(plain_widths, widths);
}
