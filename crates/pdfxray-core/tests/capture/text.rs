//! Synthetic pages: text.

use pretty_assertions::assert_eq;

use super::*;

#[test]
fn text_state_operators_move_glyph_origins() {
    // Helvetica: A=667 B=667 C=722 H=722 x=500 space=278.
    let page = synth(
        b"BT /F1 10 Tf 12 TL 20 150 Td (AB) Tj T* (C) Tj 1 Tc 2 Tw (A B) Tj 0 Tc 0 Tw 50 Tz (H) Tj \
          100 Tz 5 Ts (x) Tj 0 Ts [(A) -500 (B) 250 (C)] TJ ET",
        "",
        &[],
    );

    let all = glyphs(&page);

    assert_eq!(text(&all), "ABCA BHxABC");
    assert_points(
        &origins(&all),
        &[
            (20.0, 150.0),
            (26.67, 150.0),
            (20.0, 138.0),
            (27.22, 138.0),
            (34.89, 138.0),
            (40.67, 138.0),
            (48.34, 138.0),
            (51.95, 143.0),
            (56.95, 138.0),
            (68.62, 138.0),
            (72.79, 138.0),
        ],
    );
    // 50 % horizontal scaling halves the advance of "H".
    assert!(close(all[6].advance, 3.61));
    assert_eq!(all[6].item.gstate.text.horizontal_scaling, 50.0);
    // Tc/Tw show up in the state of the items they affect.
    assert_eq!(
        (
            all[3].item.gstate.text.char_spacing,
            all[3].item.gstate.text.word_spacing
        ),
        (1.0, 2.0)
    );
    // The text matrix ends after the last glyph.
    let tj = page.ops.iter().rfind(|o| o.operator == "TJ").unwrap();
    assert_matrix(tj.gstate.text.tm, [1.0, 0.0, 0.0, 1.0, 80.01, 138.0]);
    assert_eq!(tj.operands, vec!["[(A) -500 (B) 250 (C)]".to_owned()]);
    assert_eq!(tj.item_count, 3);
    assert_eq!(page.alignment, Alignment::Exact);
    // Smoke: glyph_index restarts per operator.
    assert_eq!(
        all.iter().map(|g| g.index).collect::<Vec<_>>(),
        [0, 1, 0, 0, 1, 2, 0, 0, 0, 1, 2]
    );
}

#[test]
fn quote_operators_move_to_the_next_line_and_set_spacing() {
    let page = synth(
        b"BT /F1 10 Tf 14 TL 20 100 Td (A) ' 3 1 (B) \" 0 -20 TD (C) Tj T* (H) Tj ET",
        "",
        &[],
    );

    let all = glyphs(&page);

    assert_eq!(text(&all), "ABCH");
    assert_points(
        &origins(&all),
        &[(20.0, 86.0), (20.0, 72.0), (20.0, 52.0), (20.0, 32.0)],
    );
    // `"` set word and character spacing before showing; the item already sees them.
    assert_eq!(
        (
            all[1].item.gstate.text.word_spacing,
            all[1].item.gstate.text.char_spacing
        ),
        (3.0, 1.0)
    );
    // `TD` set the leading to 20, which `T*` then used.
    assert_eq!(all[3].item.gstate.text.leading, 20.0);
    assert_eq!(
        page.ops.iter().map(|o| o.operator.as_str()).collect::<Vec<_>>()[4..7],
        ["'", "\"", "TD"]
    );
    assert_eq!(page.alignment, Alignment::Exact);
}

#[test]
fn rotated_text_matrix_rotates_glyph_boxes() {
    let page = synth(b"BT /F1 10 Tf 0 1 -1 0 100 100 Tm (H) Tj ET", "", &[]);

    let all = glyphs(&page);

    assert_eq!(all.len(), 1);
    assert_points(&origins(&all), &[(100.0, 100.0)]);
    // Text space x runs up the page: the H box (0..7.22 x -2.07..7.18) turns 90 degrees.
    assert_rect(all[0].item.bbox, [92.82, 100.0, 102.07, 107.22]);
    assert!(close(all[0].advance, 7.22));
    assert_matrix(all[0].item.gstate.text.tm, [0.0, 1.0, -1.0, 0.0, 100.0, 100.0]);
}

#[test]
fn invisible_text_is_captured_with_its_boxes() {
    let page = synth(b"BT /F1 10 Tf 20 100 Td 3 Tr (Hid) Tj ET", "", &[]);

    let all = glyphs(&page);

    assert_eq!(text(&all), "Hid");
    assert!(all.iter().all(|g| g.item.gstate.text.render_mode == 3));
    assert_points(&origins(&all), &[(20.0, 100.0), (27.22, 100.0), (29.44, 100.0)]);
    assert_rect(all[0].item.bbox, [20.0, 97.93, 27.22, 107.18]);
    assert_eq!(page.alignment, Alignment::Exact);
}

#[test]
fn stroked_text_boxes_include_half_the_line_width() {
    let page = synth(b"BT /F1 10 Tf 2 w 1 Tr 20 100 Td (H) Tj ET", "", &[]);

    let all = glyphs(&page);

    assert_eq!(all.len(), 1);
    assert_rect(all[0].item.bbox, [19.0, 96.93, 28.22, 108.18]);
    assert_eq!(all[0].item.gstate.text.render_mode, 1);
}

#[test]
fn clip_only_text_becomes_a_clip_at_et() {
    let page = synth(
        b"BT /F1 10 Tf 20 150 Td 7 Tr (Hi) Tj ET 0 0 200 200 re f",
        "",
        &[],
    );

    let all = glyphs(&page);
    let clips = kinds_of(&page, |k| matches!(k, PaintKind::Clip));
    let filled = fills(&page);

    assert_eq!(text(&all), "Hi");
    assert!(all.iter().all(|g| g.item.gstate.text.render_mode == 7));
    assert_eq!(clips.len(), 1);
    assert_rect(clips[0].bbox, [20.0, 147.93, 29.44, 157.18]);
    assert_eq!(page.ops[clips[0].op as usize].operator, "ET");
    assert_eq!(filled.len(), 1);
    assert_rect(filled[0].bbox, [0.0, 0.0, 200.0, 200.0]);
    assert_eq!(filled[0].clip, Some(clips[0].bbox));
}

#[test]
fn type3_glyphs_get_declared_boxes_and_widths_from_the_font() {
    let page = synth(
        b"BT /T3 10 Tf 20 100 Td (ab) Tj ET",
        "/Font << /T3 6 0 R /F1 5 0 R >>",
        &[
            (
                6,
                Obj::Plain(
                    "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 10 10] /FontMatrix [0.1 0 0 0.1 0 0] \
                     /CharProcs << /a 7 0 R /b 7 0 R >> \
                     /Encoding << /Type /Encoding /Differences [97 /a /b] >> /FirstChar 97 /LastChar 98 /Widths [10 12] >>",
                ),
            ),
            (7, Obj::Stream("", b"10 0 0 0 10 10 d1 0 0 10 10 re f")),
        ],
    );

    let all = glyphs(&page);

    assert_eq!(all.iter().map(|g| g.code).collect::<Vec<_>>(), vec![97, 98]);
    assert_points(&origins(&all), &[(20.0, 100.0), (30.0, 100.0)]);
    assert_rect(all[0].item.bbox, [20.0, 100.0, 30.0, 110.0]);
    // The box is the glyph's own `d1` box (0..10 in glyph space, 0.1 per unit), not its advance.
    assert_rect(all[1].item.bbox, [30.0, 100.0, 40.0, 110.0]);
    assert!(close(all[1].advance, 12.0));
    assert_eq!(all[0].item.gstate.text.font.as_deref(), Some("T3"));
    // The glyph procedure itself stays opaque: no extra paint items from its `re f`.
    assert_eq!(page.items.len(), 2);
}

#[test]
fn font_state_survives_q_and_q_restores_it() {
    // The Tf inside q/Q must not leak: after Q the string is read with the outer font again.
    let page = synth(
        b"BT /F1 10 Tf 20 100 Td q /F2 20 Tf Q (A) Tj ET",
        "/Font << /F1 5 0 R /F2 6 0 R >>",
        &[(
            6,
            Obj::Plain("<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>"),
        )],
    );

    let all = glyphs(&page);

    assert_eq!(all.len(), 1);
    assert_eq!(all[0].item.gstate.text.font.as_deref(), Some("F1"));
    assert!(close(all[0].advance, 6.67));
    // Helvetica metrics (descent 207), not the Courier ones (157), prove the font was restored.
    assert_rect(all[0].item.bbox, [20.0, 97.93, 26.67, 107.18]);
}

/// The glyph boxes of `page`, rounded to hundredths of a point.
fn glyph_boxes(page: &CapturedPage) -> Vec<[f64; 4]> {
    let round = |v: f64| (v * 100.0).round() / 100.0;
    glyphs(page)
        .iter()
        .map(|g| {
            let b = g.item.bbox;
            [round(b.x0), round(b.y0), round(b.x1), round(b.y1)]
        })
        .collect()
}

/// One `BT /<font> 10 Tf 20 <y> Td <string> Tj ET` per `(font, y)`, for a string of `codes`.
fn rows(fonts: &[(&str, u32)], codes: &str) -> Vec<u8> {
    use std::fmt::Write as _;
    let mut content = String::new();
    for (font, y) in fonts {
        let _ = write!(content, "BT /{font} 10 Tf 20 {y} Td {codes} Tj ET ");
    }
    content.into_bytes()
}

#[test]
fn standard_font_glyph_boxes_use_each_familys_ascender_and_descender() {
    // A space has no outline, so its box is the font's ascender and descender alone (Adobe
    // core AFM values, 1/1000 em): Times 683/-217, Courier 629/-157, Symbol 1010/-293,
    // ZapfDingbats 820/-143, Arial as Helvetica 718/-207. Space widths: 250, 600, 250, 278, 278.
    let fonts = [("T", 20), ("C", 50), ("S", 80), ("Z", 110), ("A", 140)];
    let page = synth(
        &rows(&fonts, "( )"),
        "/Font << /T 6 0 R /C 7 0 R /S 8 0 R /Z 9 0 R /A 10 0 R >>",
        &[
            (
                6,
                Obj::Plain("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>"),
            ),
            (
                7,
                Obj::Plain("<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>"),
            ),
            (
                8,
                Obj::Plain("<< /Type /Font /Subtype /Type1 /BaseFont /Symbol >>"),
            ),
            (
                9,
                Obj::Plain("<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>"),
            ),
            (
                10,
                Obj::Plain("<< /Type /Font /Subtype /TrueType /BaseFont /Arial >>"),
            ),
        ],
    );

    assert_eq!(
        glyph_boxes(&page),
        [
            [20.0, 17.83, 22.5, 26.83],
            [20.0, 48.43, 26.0, 56.29],
            [20.0, 77.07, 22.5, 90.1],
            [20.0, 108.57, 22.78, 118.2],
            [20.0, 137.93, 22.78, 147.18],
        ]
    );
    // Smoke: every row was drawn where the walker tracked it.
    assert_eq!(page.alignment, Alignment::Exact);
}

#[test]
fn font_descriptor_metrics_bound_glyph_boxes_and_the_font_bbox_stands_in_for_unusable_ones() {
    // Non-embedded TrueType fonts showing a space (width 250). N: Ascent 700, Descent -200.
    // Z: Ascent 0, so the /FontBBox [0 -300 1000 900] gives 900 / -300. D: Descent 0, the
    // same /FontBBox applies. P: a positive Descent 200 still lies below the baseline.
    let font = |n: u32| {
        format!(
            "<< /Type /Font /Subtype /TrueType /BaseFont /Demo /FirstChar 32 /LastChar 32 \
             /Widths [250] /FontDescriptor {n} 0 R >>"
        )
    };
    let descriptor = |ascent: i32, descent: i32| {
        format!(
            "<< /Type /FontDescriptor /FontName /Demo /Flags 32 /FontBBox [0 -300 1000 900] \
             /Ascent {ascent} /Descent {descent} >>"
        )
    };
    let (f6, f7, f8, f9) = (font(10), font(11), font(12), font(13));
    let (d10, d11, d12, d13) = (
        descriptor(700, -200),
        descriptor(0, -200),
        descriptor(700, 0),
        descriptor(700, 200),
    );
    let page = synth(
        &rows(&[("N", 20), ("Z", 50), ("D", 80), ("P", 110)], "( )"),
        "/Font << /N 6 0 R /Z 7 0 R /D 8 0 R /P 9 0 R >>",
        &[
            (6, Obj::Plain(&f6)),
            (7, Obj::Plain(&f7)),
            (8, Obj::Plain(&f8)),
            (9, Obj::Plain(&f9)),
            (10, Obj::Plain(&d10)),
            (11, Obj::Plain(&d11)),
            (12, Obj::Plain(&d12)),
            (13, Obj::Plain(&d13)),
        ],
    );

    assert_eq!(
        glyph_boxes(&page),
        [
            [20.0, 18.0, 22.5, 27.0],
            [20.0, 47.0, 22.5, 59.0],
            [20.0, 77.0, 22.5, 89.0],
            [20.0, 108.0, 22.5, 117.0],
        ]
    );
    // Smoke: the fonts were the ones selected, each by its own name.
    assert_eq!(
        glyphs(&page)
            .iter()
            .map(|g| g.item.gstate.text.font.clone())
            .collect::<Vec<_>>(),
        ["N", "Z", "D", "P"].map(|f| Some(f.to_owned()))
    );
}

/// A Type 3 font with glyph space at 1/10 of text space, one glyph `/a` for code 1 (width 10,
/// one em), drawn by `proc_ref`, and the given `/FontBBox`.
fn type3_font(bbox: &str, proc_ref: u32) -> String {
    format!(
        "<< /Type /Font /Subtype /Type3 /FontBBox {bbox} /FontMatrix [0.1 0 0 0.1 0 0] \
         /CharProcs << /a {proc_ref} 0 R >> /Encoding << /Type /Encoding /Differences [1 /a] >> \
         /FirstChar 1 /LastChar 1 /Widths [10] >>"
    )
}

#[test]
fn type3_glyphs_without_a_d1_box_take_their_height_from_the_font_bbox() {
    // The glyph procedure starts with `d0`, so it declares no box. The /FontBBox y range,
    // through the font matrix, is the glyph's height: [-5 -2 10 8] and the inverted
    // [0 8 10 -2] both give -2..8 (ISO 32000-2 7.9.5 allows either corner order); an all-zero
    // /FontBBox says nothing and the default -200..800 thousandths applies.
    let (a, b, c) = (
        type3_font("[-5 -2 10 8]", 9),
        type3_font("[0 8 10 -2]", 9),
        type3_font("[0 0 0 0]", 9),
    );
    let page = synth(
        &rows(&[("A", 20), ("B", 50), ("C", 80)], "<01>"),
        "/Font << /A 6 0 R /B 7 0 R /C 8 0 R >>",
        &[
            (6, Obj::Plain(&a)),
            (7, Obj::Plain(&b)),
            (8, Obj::Plain(&c)),
            (9, Obj::Stream("", b"10 0 d0 0 0 10 10 re f")),
        ],
    );

    assert_eq!(
        glyph_boxes(&page),
        [
            [20.0, 18.0, 30.0, 28.0],
            [20.0, 48.0, 30.0, 58.0],
            [20.0, 78.0, 30.0, 88.0]
        ]
    );
    // Smoke: the advance is the /Widths entry, one em at 10 pt.
    assert_eq!(
        glyphs(&page)
            .iter()
            .map(|g| (g.advance * 1e6).round() / 1e6)
            .collect::<Vec<_>>(),
        [10.0, 10.0, 10.0]
    );
}

#[test]
fn a_d1_among_the_first_four_operators_of_a_glyph_procedure_declares_the_glyph_box() {
    // Glyph /a declares 0 0 5 5 with `d1` as its fourth operator; glyph /b has it fifth, which
    // is too late, so /b falls back to the font's -2..8 height and its one-em advance.
    let font = "<< /Type /Font /Subtype /Type3 /FontBBox [0 -2 10 8] /FontMatrix [0.1 0 0 0.1 0 0] \
                /CharProcs << /a 7 0 R /b 8 0 R >> /Encoding << /Type /Encoding /Differences [1 /a /b] >> \
                /FirstChar 1 /LastChar 2 /Widths [10 10] >>";
    let page = synth(
        b"BT /T3 10 Tf 20 100 Td <0102> Tj ET",
        "/Font << /T3 6 0 R >>",
        &[
            (6, Obj::Plain(font)),
            (7, Obj::Stream("", b"0 g 0 G 1 w 10 0 0 0 5 5 d1 0 0 5 5 re f")),
            (
                8,
                Obj::Stream("", b"0 g 0 G 1 w 2 w 10 0 0 0 5 5 d1 0 0 5 5 re f"),
            ),
        ],
    );

    assert_eq!(
        glyph_boxes(&page),
        [[20.0, 100.0, 25.0, 105.0], [30.0, 98.0, 40.0, 108.0]]
    );
    // Smoke: both glyphs advance by their /Widths, whatever their box.
    assert_points(&origins(&glyphs(&page)), &[(20.0, 100.0), (30.0, 100.0)]);
}

/// A Type 0 font with `/Identity-H` codes over a `CIDFontType2` descendant (default width 500).
const IDENTITY_H_FONT: [(u32, Obj<'static>); 4] = [
    (
        6,
        Obj::Plain(
            "<< /Type /Font /Subtype /Type0 /BaseFont /Demo /Encoding /Identity-H /DescendantFonts [7 0 R] >>",
        ),
    ),
    (
        7,
        Obj::Plain("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Demo /FontDescriptor 8 0 R /DW 500 >>"),
    ),
    (
        8,
        Obj::Plain(
            "<< /Type /FontDescriptor /FontName /Demo /Flags 4 /FontBBox [0 -200 1000 800] \
             /Ascent 800 /Descent -200 /FontFile2 9 0 R >>",
        ),
    ),
    (9, Obj::Stream("/Length1 4", b"abcd")),
];

#[test]
fn identity_h_reads_two_byte_codes_and_a_stray_last_byte_as_code_zero() {
    // <4E2D4E>: one two-byte code, then a single byte no two-byte code can start with.
    let page = synth(
        b"BT /C0 10 Tf 20 100 Td <4E2D4E> Tj ET",
        "/Font << /C0 6 0 R >>",
        &IDENTITY_H_FONT,
    );

    let codes: Vec<_> = glyphs(&page).iter().map(|g| g.code).collect();

    assert_eq!(codes, [0x4E2D, 0]);
    assert_eq!(page.alignment, Alignment::Exact);
    // Smoke: an even string is all two-byte codes.
    let even = synth(
        b"BT /C0 10 Tf 20 100 Td <4E2D0041> Tj ET",
        "/Font << /C0 6 0 R >>",
        &IDENTITY_H_FONT,
    );
    assert_eq!(
        glyphs(&even).iter().map(|g| g.code).collect::<Vec<_>>(),
        [0x4E2D, 0x41]
    );
}

#[test]
fn fill_and_clip_text_becomes_a_clip_at_et() {
    // Mode 4 fills the glyphs and adds them to the clip; the later fill is clipped to the
    // union of the two glyph boxes.
    let page = synth(
        b"BT /F1 10 Tf 20 150 Td 4 Tr (Hi) Tj ET 0 0 200 200 re f",
        "",
        &[],
    );

    let items: Vec<_> = page
        .items
        .iter()
        .map(|i| {
            let kind = match i.kind {
                PaintKind::Glyph { .. } => "glyph",
                PaintKind::Clip => "clip",
                PaintKind::Fill => "fill",
                _ => "other",
            };
            (kind, page.ops[i.op as usize].operator.as_str())
        })
        .collect();

    assert_eq!(
        items,
        [("glyph", "Tj"), ("glyph", "Tj"), ("clip", "ET"), ("fill", "f")]
    );
    assert_rect(page.items[2].bbox, [20.0, 147.93, 29.44, 157.18]);
    assert_eq!(page.items[3].clip, Some(page.items[2].bbox));
    // Smoke: mode 3 (invisible, no clip) leaves the fill unclipped.
    let invisible = synth(
        b"BT /F1 10 Tf 20 150 Td 3 Tr (Hi) Tj ET 0 0 200 200 re f",
        "",
        &[],
    );
    assert_eq!(
        fills(&invisible).iter().map(|f| f.clip).collect::<Vec<_>>(),
        [None]
    );
}

#[test]
fn a_type3_font_without_first_char_advances_as_the_engine_draws_it() {
    // /FirstChar and /LastChar are missing (both are required, ISO 32000-2 Table 110). The
    // engine then has no widths and draws every glyph at the same origin; the walker must
    // follow it rather than index /Widths from code 0.
    let font = "<< /Type /Font /Subtype /Type3 /FontBBox [0 -2 10 8] /FontMatrix [0.1 0 0 0.1 0 0] \
                /CharProcs << /a 7 0 R >> /Encoding << /Type /Encoding /Differences [1 /a /a] >> \
                /Widths [10 12] >>";
    let page = synth(
        b"BT /T3 10 Tf 20 100 Td <0102> Tj <01> Tj ET",
        "/Font << /T3 6 0 R >>",
        &[
            (6, Obj::Plain(font)),
            (7, Obj::Stream("", b"10 0 d0 0 0 10 10 re f")),
        ],
    );

    let all = glyphs(&page);

    assert_eq!(all.iter().map(|g| g.advance).collect::<Vec<_>>(), [0.0, 0.0, 0.0]);
    assert_eq!(page.alignment, Alignment::Exact);
    // Smoke: the engine put all three glyphs at the line start.
    assert_points(&origins(&all), &[(20.0, 100.0), (20.0, 100.0), (20.0, 100.0)]);
}

#[test]
fn a_text_operator_with_extra_strings_shows_the_last_one_as_the_engine_does() {
    // `(a) (bc) Tj` has one operand too many. The engine shows (bc), as it takes the last
    // operands of every operator (see `extra_operands_follow_the_last_n_rule`).
    let page = synth(b"BT /F1 10 Tf 20 100 Td (a) (bc) Tj ET", "", &[]);

    let all = glyphs(&page);

    assert_eq!(
        all.iter().map(|g| (g.code, g.unicode)).collect::<Vec<_>>(),
        [(98, "b"), (99, "c")]
    );
    assert_eq!(page.alignment, Alignment::Exact);
    // `1 0 2 (bc) "` has a number too many: the engine takes the last three, so the spacings are
    // 0 and 2 and the string is (bc).
    let quote = synth(b"BT /F1 10 Tf 12 TL 20 100 Td 1 0 2 (bc) \" ET", "", &[]);
    let spacing = &quote.ops[4].gstate.text;
    assert_eq!(
        (
            text(&glyphs(&quote)),
            quote.alignment,
            spacing.word_spacing,
            spacing.char_spacing
        ),
        ("bc".to_owned(), Alignment::Exact, 0.0, 2.0)
    );
    // Smoke: with one string the same operator shows it.
    let single = synth(b"BT /F1 10 Tf 20 100 Td (bc) Tj ET", "", &[]);
    assert_eq!(text(&glyphs(&single)), "bc");
}

#[test]
fn a_font_reference_out_of_range_is_not_reported_as_another_object() {
    // `6 70000 R` has a generation above 65535 and `-6 0 R` a negative object number (ISO
    // 32000-2 7.3.10 and 7.5.4); neither resolves, and the engine falls back to Helvetica.
    // Object 6 is a Courier font the page never uses.
    let courier = [(
        6,
        Obj::Plain("<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>"),
    )];
    let content = b"BT /G 10 Tf 20 100 Td (A) Tj ET";

    let refs: Vec<_> = ["6 70000 R", "-6 0 R"]
        .iter()
        .map(|r| {
            let page = synth(content, &format!("/Font << /G {r} >>"), &courier);
            page.ops[1].gstate.text.font_ref
        })
        .collect();

    assert_eq!(refs, [None, None]);
    // Smoke: a reference in range is reported as written.
    let page = synth(content, "/Font << /G 6 0 R >>", &courier);
    assert_eq!(page.ops[1].gstate.text.font_ref, Some(ObjRef::new(6, 0)));
}
