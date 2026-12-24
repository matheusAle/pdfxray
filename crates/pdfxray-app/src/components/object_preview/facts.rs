//! What a preview card says in words: the line of its header, the chips of its footer, and the
//! rows the inspector lists under it.

use pdfxray_core::{
    ColorSpaceVisual, FontProgram, FontVisual, ImageVisual, ShadingStop, ShadingVisual, Visual, VisualKind,
    num,
};

/// The standard 14 fonts: a viewer has them, so a file may leave them out.
const STANDARD_14: [&str; 14] = [
    "Times-Roman",
    "Times-Bold",
    "Times-Italic",
    "Times-BoldItalic",
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-Oblique",
    "Helvetica-BoldOblique",
    "Courier",
    "Courier-Bold",
    "Courier-Oblique",
    "Courier-BoldOblique",
    "Symbol",
    "ZapfDingbats",
];

/// One fact shown with a preview, as a row under the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    /// `Pixels`.
    pub key: &'static str,
    /// `2 × 2`.
    pub value: String,
    /// Shown in the warning colour.
    pub warn: bool,
}

impl Fact {
    fn new(key: &'static str, value: impl Into<String>) -> Self {
        Self {
            key,
            value: value.into(),
            warn: false,
        }
    }

    const fn warn(mut self, warn: bool) -> Self {
        self.warn = warn;
        self
    }
}

/// A chip of a card's footer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipFact {
    /// `DeviceRGB`.
    pub text: String,
    /// An amber chip with a warning icon.
    pub warn: bool,
}

impl ChipFact {
    fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            warn: false,
        }
    }

    fn warning(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            warn: true,
        }
    }
}

/// The words of a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// The header line of the centre card: `2 × 2 px · 8 bpc · DeviceRGB`.
    pub meta: String,
    /// The footer of the centre card.
    pub chips: Vec<ChipFact>,
    /// The one chip of the inspector card.
    pub chip: ChipFact,
}

/// The header line and the chips of a card of `visual`.
pub fn summary(visual: &Visual) -> Summary {
    match &visual.kind {
        VisualKind::Image(image) => image_summary(image),
        VisualKind::Font(font) => font_summary(font),
        VisualKind::Form(form) => {
            let a = &form.area;
            let area = format!("{} × {} pt", num(a.width()), num(a.height()));
            let mut chips = vec![ChipFact::new("Form XObject"), ChipFact::new(area.clone())];
            if let Some(page) = form.borrows_from {
                chips.push(ChipFact::new(format!("resources of page {}", page + 1)));
            }
            Summary {
                meta: format!("{area} at {}, {}", num(a.x0), num(a.y0)),
                chips,
                chip: ChipFact::new("Form XObject"),
            }
        }
        VisualKind::ColorSpace(space) => {
            let count = swatch_count(space);
            let mut chips = vec![
                ChipFact::new(space.family.clone()),
                ChipFact::new(components(space.components)),
                ChipFact::new(count.clone()),
            ];
            if space.icc_profile {
                chips.push(ChipFact::new("ICC profile stream"));
            }
            Summary {
                meta: format!("{} · {count}", space.summary),
                chips,
                chip: ChipFact::new(format!("{} · {count}", space.family)),
            }
        }
        VisualKind::Shading(shading) => shading_summary(shading),
        VisualKind::Pattern(pattern) => Summary {
            meta: pattern.summary.clone(),
            chips: vec![ChipFact::new(pattern.summary.clone())],
            chip: ChipFact::new(pattern.summary.clone()),
        },
        VisualKind::Page(page) => {
            let page = format!("page {}", page + 1);
            Summary {
                meta: format!("{page}, as on the canvas"),
                chips: vec![ChipFact::new(page.clone())],
                chip: ChipFact::new(page),
            }
        }
    }
}

fn image_summary(image: &ImageVisual) -> Summary {
    let pixels = format!("{} × {} px", image.width, image.height);
    let bits = image
        .bits_per_component
        .map_or_else(|| "bpc from the data".to_owned(), |b| format!("{b} bpc"));
    let space = match (&image.color_space, image.image_mask) {
        (_, true) => "stencil mask".to_owned(),
        (Some(space), false) => space.clone(),
        (None, false) => "colour space from the data".to_owned(),
    };
    let alpha = if image.soft_mask { "SMask" } else { "no SMask" };
    Summary {
        meta: format!("{pixels} · {bits} · {space}"),
        chips: vec![ChipFact::new(space), ChipFact::new(bits), ChipFact::new(alpha)],
        chip: ChipFact::new(pixels),
    }
}

fn font_summary(font: &FontVisual) -> Summary {
    let kind = font.facts.subtype.as_deref().unwrap_or("font");
    let name = font.facts.base_font.as_deref().unwrap_or("unnamed");
    let codes = codes_shown(font.used);
    match font.program {
        FontProgram::Embedded => {
            let format = program_format(font);
            let subset = match &font.facts.subset_prefix {
                Some(tag) => format!("subset {tag}"),
                None => "not subset".to_owned(),
            };
            let bare = name.split_once('+').map_or(name, |(_, rest)| rest);
            Summary {
                meta: format!("embedded ({format}) · {codes}"),
                chips: vec![
                    ChipFact::new(format!("embedded · {format}")),
                    ChipFact::new(bare),
                    ChipFact::new(codes),
                    ChipFact::new(subset),
                ],
                chip: ChipFact::new("embedded"),
            }
        }
        FontProgram::Procedures => Summary {
            meta: format!("glyph procedures (Type 3) · {codes}"),
            chips: vec![
                ChipFact::new("Type 3 · glyph procedures"),
                ChipFact::new(name),
                ChipFact::new(codes),
            ],
            chip: ChipFact::new("glyph procedures"),
        },
        FontProgram::Missing => {
            let mut chips = vec![
                ChipFact::new(format!("{kind} · {name}")),
                ChipFact::warning("not embedded"),
            ];
            if is_standard_14(name) {
                chips.push(ChipFact::new("standard 14 font"));
            }
            Summary {
                meta: format!("{kind} · {name} · not embedded"),
                chips,
                chip: ChipFact::warning("not embedded"),
            }
        }
    }
}

fn shading_summary(shading: &ShadingVisual) -> Summary {
    let name = shading.shading_type.map_or("shading", shading_name);
    let stops = match shading.stops.len() {
        0 => None,
        1 => Some("1 stop".to_owned()),
        n => Some(format!("{n} stops")),
    };
    let mut meta = vec![name.to_owned()];
    meta.extend(stops.clone());
    meta.extend(shading.color_space.clone());
    let kind = shading
        .shading_type
        .map_or_else(|| "type unknown".to_owned(), |t| format!("Type {t} · {name}"));
    let mut chips = vec![ChipFact::new(kind)];
    if matches!(shading.shading_type, Some(2 | 3)) {
        let [start, end] = shading.extend;
        chips.push(ChipFact::new(format!("Extend {start} {end}")));
    }
    if let Some(t) = shading.function_type {
        chips.push(ChipFact::new(format!("Function {t} · {}", function_name(t))));
    }
    Summary {
        meta: meta.join(" · "),
        chips,
        chip: ChipFact::new(stops.map_or_else(|| name.to_owned(), |stops| format!("{name} · {stops}"))),
    }
}

/// What a preview of `visual` is made of, in the inspector's words: the rows under its card.
pub fn facts(visual: &Visual) -> Vec<Fact> {
    match &visual.kind {
        VisualKind::Image(image) => {
            let depth = match (image.image_mask, image.bits_per_component) {
                (true, _) => "1 bit, stencil mask".to_owned(),
                (false, Some(1)) => "1 bit per component".to_owned(),
                (false, Some(bits)) => format!("{bits} bits per component"),
                (false, None) => "set by the image data".to_owned(),
            };
            let space = match (&image.color_space, image.image_mask) {
                (_, true) => "none: paints the fill colour".to_owned(),
                (Some(space), false) => space.clone(),
                (None, false) => "set by the image data".to_owned(),
            };
            let alpha = if image.soft_mask {
                "soft mask (SMask)"
            } else {
                "none (no SMask)"
            };
            vec![
                Fact::new("Pixels", format!("{} × {}", image.width, image.height)),
                Fact::new("Depth", depth),
                Fact::new("Colour space", space),
                Fact::new("Alpha", alpha),
            ]
        }
        VisualKind::Font(font) => font_facts(font),
        VisualKind::Form(form) => {
            let a = &form.area;
            let mut facts = vec![Fact::new(
                "Area",
                format!(
                    "{} × {} pt at {}, {}",
                    num(a.width()),
                    num(a.height()),
                    num(a.x0),
                    num(a.y0)
                ),
            )];
            if let Some(page) = form.borrows_from {
                facts.push(Fact::new("Resources", format!("borrowed from page {}", page + 1)));
            }
            facts
        }
        VisualKind::ColorSpace(space) => {
            let shown = match space.family.as_str() {
                "Indexed" | "I" => format!("Indexed · {}", swatch_count(space)),
                "Separation" => "a tint ramp, paper to full ink".to_owned(),
                "DeviceN" => "each ink, full and half".to_owned(),
                _ if space.components == 1 => "a ramp, black to white".to_owned(),
                _ => format!("{} sample colours", space.swatches.len()),
            };
            let key = if is_indexed(space) { "Palette" } else { "Swatches" };
            vec![
                Fact::new("Space", space.summary.clone()),
                Fact::new("Components", space.components.to_string()),
                Fact::new(key, shown),
            ]
        }
        VisualKind::Shading(shading) => {
            let kind = shading.shading_type.map_or_else(
                || "type unknown".to_owned(),
                |t| format!("Type {t} ({})", shading_name(t)),
            );
            let mut facts = vec![Fact::new("Shading", kind)];
            if let Some(space) = &shading.color_space {
                facts.push(Fact::new("Colour space", space.clone()));
            }
            if let Some(t) = shading.function_type {
                facts.push(Fact::new("Function", format!("{} (type {t})", function_name(t))));
            }
            facts
        }
        VisualKind::Pattern(pattern) => vec![Fact::new("Pattern", pattern.summary.clone())],
        VisualKind::Page(page) => vec![Fact::new(
            "Picture",
            format!("page {}, as on the canvas", page + 1),
        )],
    }
}

fn font_facts(font: &FontVisual) -> Vec<Fact> {
    let program = match font.program {
        FontProgram::Embedded => format!("embedded ({})", program_format(font)),
        FontProgram::Procedures => "glyph procedures (Type 3)".to_owned(),
        FontProgram::Missing => "not embedded".to_owned(),
    };
    let mut facts = vec![Fact::new("Program", program).warn(font.program == FontProgram::Missing)];
    if font.program == FontProgram::Missing
        && let Some(name) = &font.facts.base_font
    {
        let value = if is_standard_14(name) {
            format!("{name} (standard 14)")
        } else {
            name.clone()
        };
        facts.push(Fact::new("Base font", value));
    }
    facts.push(Fact::new("Glyphs shown", codes_shown(font.used)));
    if let Some(encoding) = &font.facts.encoding {
        facts.push(Fact::new("Encoding", encoding.trim_start_matches('/')));
    }
    facts
}

/// `TrueType`, from the descriptor key that holds the program.
fn program_format(font: &FontVisual) -> &str {
    match font.facts.font_file.as_deref() {
        Some("FontFile") => "Type 1",
        Some("FontFile2") => "TrueType",
        Some("FontFile3") => "CFF / OpenType",
        _ => font.facts.subtype.as_deref().unwrap_or("font"),
    }
}

/// `2 distinct codes`.
fn codes_shown(used: usize) -> String {
    match used {
        0 => "none on the pages".to_owned(),
        1 => "1 distinct code".to_owned(),
        n => format!("{n} distinct codes"),
    }
}

fn components(n: usize) -> String {
    if n == 1 {
        "1 component".to_owned()
    } else {
        format!("{n} components")
    }
}

fn is_standard_14(name: &str) -> bool {
    STANDARD_14.contains(&name)
}

/// An `/Indexed` space: its swatches are its palette.
fn is_indexed(space: &ColorSpaceVisual) -> bool {
    matches!(space.family.as_str(), "Indexed" | "I")
}

/// `2 colours` for a palette, `9 swatches` otherwise.
fn swatch_count(space: &ColorSpaceVisual) -> String {
    let n = space.swatches.len();
    match (is_indexed(space), n) {
        (true, 1) => "1 colour".to_owned(),
        (true, _) => format!("{n} colours"),
        (false, 1) => "1 swatch".to_owned(),
        (false, _) => format!("{n} swatches"),
    }
}

/// The caption over the swatches of `space`: `INDEXED PALETTE · 8 COLOURS`.
pub(super) fn swatches_title(space: &ColorSpaceVisual) -> String {
    let what = if is_indexed(space) {
        "Indexed palette".to_owned()
    } else {
        space.family.clone()
    };
    format!("{what} · {}", swatch_count(space)).to_uppercase()
}

/// The text under swatch `i`: its palette index, or its components.
pub(super) fn swatch_value(space: &ColorSpaceVisual, i: usize) -> String {
    if is_indexed(space) {
        return i.to_string();
    }
    space.swatches.get(i).map_or_else(String::new, |values| {
        values.iter().map(|v| short(*v)).collect::<Vec<_>>().join(" ")
    })
}

/// The text under a gradient stop: `0 · .17 .42 .69`.
pub(super) fn stop_text(stop: &ShadingStop) -> String {
    let t = short(stop.t);
    if stop.color.is_empty() {
        return t;
    }
    let color: Vec<String> = stop.color.iter().map(|v| short(*v)).collect();
    format!("{t} · {}", color.join(" "))
}

/// A number the way a gradient caption writes it: whole numbers plain, others with two decimals
/// and no leading zero (`.17`).
fn short(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        return num(v.round());
    }
    let text = format!("{v:.2}");
    match text.strip_prefix("0.") {
        Some(rest) => format!(".{rest}"),
        None => text
            .strip_prefix("-0.")
            .map_or(text.clone(), |rest| format!("-.{rest}")),
    }
}

fn shading_name(t: i64) -> &'static str {
    match t {
        1 => "function-based",
        2 => "axial",
        3 => "radial",
        4 => "free-form mesh",
        5 => "lattice mesh",
        6 => "Coons patch mesh",
        7 => "tensor patch mesh",
        _ => "unknown",
    }
}

fn function_name(t: i64) -> &'static str {
    match t {
        0 => "sampled",
        2 => "exponential",
        3 => "stitching",
        4 => "PostScript",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use pdfxray_core::{ColorSpaceVisual, ImageVisual, ObjRef, ShadingVisual, Visual, VisualKind};
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn an_image_mask_has_no_colour_space_of_its_own() {
        let visual = Visual {
            obj: ObjRef::new(7, 0),
            kind: VisualKind::Image(ImageVisual {
                width: 8,
                height: 1,
                bits_per_component: Some(1),
                color_space: None,
                image_mask: true,
                soft_mask: false,
            }),
        };

        let shown: Vec<(&str, String)> = facts(&visual).into_iter().map(|f| (f.key, f.value)).collect();

        assert_eq!(
            shown,
            [
                ("Pixels", "8 × 1".to_owned()),
                ("Depth", "1 bit, stencil mask".to_owned()),
                ("Colour space", "none: paints the fill colour".to_owned()),
                ("Alpha", "none (no SMask)".to_owned()),
            ]
        );
        // Smoke: the header line says the same in short.
        assert_eq!(summary(&visual).meta, "8 × 1 px · 1 bpc · stencil mask");
    }

    #[test]
    fn gradient_numbers_read_like_the_design() {
        let stop = ShadingStop {
            t: 0.0,
            position: 0.0,
            color: vec![0.17, 0.42, 0.69],
        };

        assert_eq!(stop_text(&stop), "0 · .17 .42 .69");
        assert_eq!(short(0.8), ".80");
        assert_eq!(short(-0.25), "-.25");
        // Smoke: whole numbers stay whole, a stop without colour is its `t`.
        assert_eq!(
            stop_text(&ShadingStop {
                t: 1.0,
                position: 1.0,
                color: Vec::new()
            }),
            "1"
        );
    }

    #[test]
    fn a_number_one_billionth_off_a_whole_one_is_no_longer_whole() {
        // The tolerance is strictly under 1e-9: 1e-9 itself is two decimals.
        assert_eq!(short(1e-9), ".00");
        // Smoke: half of it is noise, and the number is whole.
        assert_eq!(short(5e-10), "0");
    }

    fn page(index: u32) -> Visual {
        Visual {
            obj: ObjRef::new(3, 0),
            kind: VisualKind::Page(index),
        }
    }

    #[test]
    fn a_page_is_named_one_based_on_its_card_and_in_its_row() {
        // Page index 0 is the first page.
        let visual = page(0);

        assert_eq!(
            summary(&visual),
            Summary {
                meta: "page 1, as on the canvas".to_owned(),
                chips: vec![ChipFact::new("page 1")],
                chip: ChipFact::new("page 1"),
            }
        );
        assert_eq!(facts(&visual), [Fact::new("Picture", "page 1, as on the canvas")]);
        // Smoke: the next page is page 2.
        assert_eq!(summary(&page(1)).chip, ChipFact::new("page 2"));
    }

    fn image(bits: Option<u32>) -> Visual {
        Visual {
            obj: ObjRef::new(9, 0),
            kind: VisualKind::Image(ImageVisual {
                width: 4,
                height: 2,
                bits_per_component: bits,
                color_space: Some("DeviceGray".to_owned()),
                image_mask: false,
                soft_mask: true,
            }),
        }
    }

    #[test]
    fn a_one_bit_image_that_is_no_mask_says_one_bit_per_component() {
        // A 4 × 2 DeviceGray image of 1 bit per sample, with a soft mask, not a stencil mask.
        assert_eq!(
            facts(&image(Some(1))),
            [
                Fact::new("Pixels", "4 × 2"),
                Fact::new("Depth", "1 bit per component"),
                Fact::new("Colour space", "DeviceGray"),
                Fact::new("Alpha", "soft mask (SMask)"),
            ]
        );
        // Smoke: 8 bits is plural, and no depth is the data's.
        assert_eq!(
            facts(&image(Some(8)))[1],
            Fact::new("Depth", "8 bits per component")
        );
        assert_eq!(
            facts(&image(None))[1],
            Fact::new("Depth", "set by the image data")
        );
    }

    fn space(family: &str, components: usize, swatches: usize) -> Visual {
        Visual {
            obj: ObjRef::new(5, 0),
            kind: VisualKind::ColorSpace(ColorSpaceVisual {
                family: family.to_owned(),
                summary: format!("{family} (test)"),
                components,
                icc_profile: false,
                swatches: vec![vec![0.5; components]; swatches],
                columns: 4,
            }),
        }
    }

    fn swatches_row(visual: &Visual) -> Fact {
        facts(visual).pop().expect("a swatches row")
    }

    #[test]
    fn a_one_component_space_is_a_ramp_and_the_others_count_their_samples() {
        // CalGray has 1 component and 8 ramp steps; Lab has 3 components and 9 samples.
        let gray = space("CalGray", 1, 8);
        let lab = space("Lab", 3, 9);

        assert_eq!(
            facts(&gray),
            [
                Fact::new("Space", "CalGray (test)"),
                Fact::new("Components", "1"),
                Fact::new("Swatches", "a ramp, black to white"),
            ]
        );
        assert_eq!(swatches_row(&lab), Fact::new("Swatches", "9 sample colours"));
        // Smoke: a palette is a palette, whatever its components.
        assert_eq!(
            swatches_row(&space("Indexed", 1, 2)),
            Fact::new("Palette", "Indexed · 2 colours")
        );
    }

    #[test]
    fn a_palette_counts_colours_and_any_other_space_swatches_one_or_many() {
        let count = |family: &str, n: usize| match &space(family, 3, n).kind {
            VisualKind::ColorSpace(space) => swatch_count(space),
            _ => unreachable!(),
        };

        assert_eq!(
            [
                count("Indexed", 1),
                count("I", 2),
                count("CalRGB", 1),
                count("CalRGB", 9),
                count("CalRGB", 0),
            ],
            ["1 colour", "2 colours", "1 swatch", "9 swatches", "0 swatches"]
        );
        // Smoke: the card's chip and caption say the same.
        assert_eq!(
            summary(&space("Indexed", 1, 1)).chip,
            ChipFact::new("Indexed · 1 colour")
        );
    }

    #[test]
    fn a_font_counts_the_codes_it_shows_in_words() {
        assert_eq!(
            [codes_shown(0), codes_shown(1), codes_shown(3)],
            ["none on the pages", "1 distinct code", "3 distinct codes"]
        );
        // Smoke: a large count is plural too.
        assert_eq!(codes_shown(256), "256 distinct codes");
    }

    fn shading(stops: usize) -> Visual {
        Visual {
            obj: ObjRef::new(6, 0),
            kind: VisualKind::Shading(ShadingVisual {
                shading_type: Some(2),
                summary: "axial (type 2), DeviceRGB".to_owned(),
                color_space: Some("DeviceRGB".to_owned()),
                area: None,
                axis: None,
                extend: [true, false],
                function_type: Some(0),
                stops: vec![
                    ShadingStop {
                        t: 0.0,
                        position: 0.0,
                        color: vec![0.5; 3],
                    };
                    stops
                ],
            }),
        }
    }

    #[test]
    fn a_shading_counts_its_stops_in_its_header_and_chip() {
        // An axial DeviceRGB shading with a sampled function, extended at the start only.
        assert_eq!(
            summary(&shading(1)),
            Summary {
                meta: "axial · 1 stop · DeviceRGB".to_owned(),
                chips: vec![
                    ChipFact::new("Type 2 · axial"),
                    ChipFact::new("Extend true false"),
                    ChipFact::new("Function 0 · sampled"),
                ],
                chip: ChipFact::new("axial · 1 stop"),
            }
        );
        assert_eq!(summary(&shading(2)).meta, "axial · 2 stops · DeviceRGB");
        // Smoke: without stops the header does not count them.
        assert_eq!(summary(&shading(0)).meta, "axial · DeviceRGB");
        assert_eq!(summary(&shading(0)).chip, ChipFact::new("axial"));
    }

    #[test]
    fn shading_and_function_types_have_the_names_of_the_standard() {
        let shadings: Vec<&str> = (0..=8).map(shading_name).collect();
        let functions: Vec<&str> = (0..=5).map(function_name).collect();

        assert_eq!(
            shadings,
            [
                "unknown",
                "function-based",
                "axial",
                "radial",
                "free-form mesh",
                "lattice mesh",
                "Coons patch mesh",
                "tensor patch mesh",
                "unknown",
            ]
        );
        assert_eq!(
            functions,
            [
                "sampled",
                "unknown",
                "exponential",
                "stitching",
                "PostScript",
                "unknown"
            ]
        );
        // Smoke: the inspector row of a shading uses them.
        assert_eq!(facts(&shading(0))[2], Fact::new("Function", "sampled (type 0)"));
    }
}
