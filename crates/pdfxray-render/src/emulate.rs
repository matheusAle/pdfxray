//! Viewer and display emulation: a page drawn on the device pixels of a given screen, rounded
//! the way a given Windows viewer rounds what lands between them.
//!
//! An [`Emulation`] is a [`Display`] (its size in device pixels and its DPI), the zoom the viewer
//! shows the page at ([`ViewerZoom`]), and optionally a [`Viewer`]. The display and zoom set the
//! scale, `zoom × DPI / 72` device pixels per point: what the viewer draws, not what pdfxray would
//! draw on this Mac. The viewer sets the rules that place geometry on that pixel grid, following
//! `docs/pdf-rendering-rounding-windows.md`:
//!
//! * **Chrome and Edge** draw with `PDFium`. Positions stay floats, with no overlap. A glyph
//!   starts on a third of a pixel across and on a whole pixel down ([`pdfium_glyph_origin`]):
//!   measured from `PDFium` itself, where the document's section 2.9 says each is rounded. An
//!   axis-aligned rectangle (a closed path: `PDFium` draws one left open after its fourth
//!   corner as any other shape) filled on its own, not stroked with the same path as the `B`
//!   operators do, covers whole pixels ([`filled_rect`]): shapes that meet between two pixels
//!   leave no seam. A closed rectangular clip grows out to whole pixels (`GetOuterRect`). An
//!   axis-aligned image covers a whole number of pixels, `ceil` of its size, starting at the
//!   floor or ceiling of its edge, whichever moves it less (`MatchFloatRange`). Thin lines: no
//!   stroke is narrower than one device pixel, a fill that encloses no area is a 1 pixel line
//!   at a quarter of its opacity, a segment that goes nowhere is nudged a pixel to the right,
//!   and a dash cycle under 0.1 px draws solid (a dash under a millionth becomes 0.1 px).
//! * **Acrobat** draws with Adobe's AGM. A coordinate within 0.0001 px of a whole pixel snaps to
//!   it (`SnapToPureTolerance`). Fills reach 0.01 px past their edges (`PixelOverlap`). Stroke
//!   adjustment puts a straight stroke's edges on the nearest pixel boundaries, at least a
//!   pixel apart, so a thin line is 1 px inside a pixel row and 2 px when it straddles two. A
//!   text run starts on the pixel grid and each glyph advance is rounded, unless it would round
//!   to zero. Its Page Display preferences ([`AcrobatPrefs`]): *Enhance thin lines* draws a
//!   stroke under 1 pt as a solid 1 px black line, and with *Line Weights* off every stroke is
//!   1 px.
//!
//! Paint order (the document's section 7). Both engines paint the content stream in its order,
//! as pdfxray does, then the annotations. `PDFium` paints the annotations in `/Annots` order;
//! Acrobat paints form fields (widget annotations) after every other annotation, which the
//! emulation does by drawing a copy of the page whose `/Annots` lists them last. Acrobat's GPU
//! path (*Use 2D graphics acceleration*, on as it starts) batches opaque, solid-colour shapes
//! and resolves their overlaps on a multisampled depth buffer instead of compositing them one
//! after the other: emulated by drawing the page [`GPU_SAMPLES`] times larger with those shapes
//! aliased (each sample covered or not) and averaging it down, the rules still placing geometry
//! on whole device pixels. Shapes that share an edge then leave no seam, where painting in order
//! lets the background show through the half-covered pixels between them. Translucent shapes,
//! blended ones, soft-masked ones, anything inside a transparency group, and text stay painted
//! in order, as on its GDI path (the preference off).
//!
//! Both hint upright text to the pixel grid (`crate::hinting`): Acrobat with the font's own
//! hints, as `CoolType` does, `PDFium` with the autohinter, as its `FreeType` does. A font skrifa
//! cannot read (a bare CFF program, a Type 1 font) and turned or squeezed text stay unhinted.
//!
//! What is not emulated, because the document gives no values for it, hayro does not have it, or
//! it is the viewer's own code: Acrobat's discrete resolution table and its feature thresholds
//! (dash conversion among them), integer rasteriser precision, `CoolType`'s own hinter and its
//! dynamic anti-aliasing (`ClearType`-like subpixel text among it), anti-aliasing and
//! blending arithmetic (every viewer here is drawn with pdfxray's), knockout groups, the GPU's
//! colour-managed shaders and the seams where its output meets GDI's, and of `PDFium`: its
//! 64-level nesting limit (hayro stops at 50), its endpoint snapping under the `SA` flag (hayro
//! does not read it), its knockout of a path's semi-transparent stroke over its own fill, its
//! legacy truncating rectangles, and its whole-pixel fill of a rectangle filled with `f` and
//! then stroked with `S` on the same path (hayro's interpreter draws `B` the same way, a fill
//! then a stroke, so that fill is drawn where it falls, as `B`'s is).
//!
//! Type 3 glyphs stay where their run puts them under every viewer: measured for `PDFium`,
//! assumed for Acrobat, whose text grid is only known for outline fonts.

use std::fmt;

use hayro::hayro_interpret::font::OutlineGlyph;
use hayro::{DeviceStroke, PixelRules};

use crate::hinting::{Hinter, Hinting};
use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Vec2};

/// A Windows PDF viewer whose pixel rounding can be emulated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Viewer {
    /// Google Chrome's built-in viewer.
    Chrome,
    /// Microsoft Edge's built-in viewer, Chromium's.
    Edge,
    /// Adobe Acrobat and Acrobat Reader.
    Acrobat,
}

/// The engine behind a [`Viewer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Engine {
    /// Chromium's `PDFium`.
    Pdfium,
    /// Adobe's AGM and `CoolType`.
    Adobe,
}

impl Viewer {
    /// Every viewer, in the order a picker lists them.
    pub const ALL: [Self; 3] = [Self::Chrome, Self::Edge, Self::Acrobat];

    /// The viewer's name, as people call it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Chrome => "Chrome",
            Self::Edge => "Edge",
            Self::Acrobat => "Acrobat",
        }
    }

    /// The engine it draws pages with.
    pub const fn engine(self) -> Engine {
        match self {
            Self::Chrome | Self::Edge => Engine::Pdfium,
            Self::Acrobat => Engine::Adobe,
        }
    }

    /// The rules it places geometry on device pixels with; `acrobat` are Acrobat's
    /// preferences, which the other viewers do not have.
    pub(crate) fn rules(self, acrobat: AcrobatPrefs) -> Rules {
        match self.engine() {
            Engine::Pdfium => Rules::Pdfium(PdfiumRules::new()),
            Engine::Adobe => Rules::Adobe(AdobeRules::new(acrobat)),
        }
    }
}

impl Engine {
    /// The engine's name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Pdfium => "PDFium",
            Self::Adobe => "Adobe AGM",
        }
    }
}

/// The density of a Windows display at 100 % scaling, in dots per inch.
pub const BASE_DPI: u32 = 96;

/// Points per inch: PDF user space.
const POINTS_PER_INCH: f64 = 72.0;

/// A screen: its size in device pixels and its density.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Display {
    /// Width in device pixels.
    pub width: u32,
    /// Height in device pixels.
    pub height: u32,
    /// Dots per inch: 96 at Windows' 100 % scaling, 120 at 125 %, 144 at 150 %.
    pub dpi: u32,
}

impl Default for Display {
    /// A 1920 × 1080 screen at 100 %.
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            dpi: BASE_DPI,
        }
    }
}

impl Display {
    /// Windows' display scaling: the DPI over 96, 1.25 at 120 DPI.
    pub fn scale_factor(self) -> f64 {
        f64::from(self.dpi) / f64::from(BASE_DPI)
    }

    /// Device pixels per point at `zoom` (1 is 100 %).
    pub fn pixels_per_point(self, zoom: f64) -> f64 {
        zoom * f64::from(self.dpi) / POINTS_PER_INCH
    }
}

/// How the emulated viewer zooms the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewerZoom {
    /// A zoom percentage: 100 shows a point as `DPI / 72` device pixels.
    Percent(u32),
    /// The page's width fills the screen's.
    FitWidth,
    /// The whole page fits the screen.
    FitPage,
}

impl Default for ViewerZoom {
    fn default() -> Self {
        Self::Percent(100)
    }
}

impl fmt::Display for ViewerZoom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Percent(p) => write!(f, "{p}%"),
            Self::FitWidth => f.write_str("fit width"),
            Self::FitPage => f.write_str("fit page"),
        }
    }
}

/// Acrobat's Page Display preferences that change how thin lines are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AcrobatPrefs {
    /// *Enhance thin lines*: a stroke under 1 pt (one user unit) is a solid 1 px black line.
    pub enhance_thin_lines: bool,
    /// *Line Weights* (Ctrl+5): strokes at their own width; off, every stroke is 1 px.
    pub line_weights: bool,
    /// *Use 2D graphics acceleration*: the GPU path, which batches opaque, solid-colour shapes
    /// and resolves their overlaps on a multisampled depth buffer, so shapes that share an edge
    /// leave no seam. Off, the GDI path paints every shape in order, as `PDFium` does.
    pub gpu: bool,
}

impl Default for AcrobatPrefs {
    /// All on, as Acrobat starts on a machine with a GPU.
    fn default() -> Self {
        Self {
            enhance_thin_lines: true,
            line_weights: true,
            gpu: true,
        }
    }
}

/// How many samples a side Acrobat's GPU path is emulated with: 3 × 3 per device pixel, near the
/// 8 of the multisampling it uses.
pub const GPU_SAMPLES: u32 = 3;

impl Viewer {
    /// The samples a side of each device pixel `viewer` draws opaque shapes with: more than one
    /// on Acrobat's GPU path, one otherwise.
    pub(crate) const fn samples(self, acrobat: AcrobatPrefs) -> u32 {
        match self.engine() {
            Engine::Adobe if acrobat.gpu => GPU_SAMPLES,
            Engine::Adobe | Engine::Pdfium => 1,
        }
    }
}

/// A display, the zoom a viewer shows the page at on it, and the viewer whose rounding is
/// emulated (`None`: pdfxray's own, on that display's pixels).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Emulation {
    /// The viewer, if any.
    pub viewer: Option<Viewer>,
    /// The screen.
    pub display: Display,
    /// The viewer's zoom.
    pub zoom: ViewerZoom,
    /// Acrobat's preferences, for when the viewer is Acrobat.
    pub acrobat: AcrobatPrefs,
}

impl Emulation {
    /// The viewer's zoom for a page of `page` points (width, height as drawn), 1 being 100 %.
    ///
    /// The fit zooms take the whole screen as the viewer's page area: viewers' own toolbars,
    /// scroll bars and margins are not modelled. Enter the size of the area the page gets to
    /// account for them.
    pub fn zoom_for(&self, (width, height): (f32, f32)) -> f64 {
        let at_100 = self.display.pixels_per_point(1.0);
        let across = f64::from(self.display.width) / (f64::from(width) * at_100);
        let down = f64::from(self.display.height) / (f64::from(height) * at_100);
        match self.zoom {
            ViewerZoom::Percent(p) => f64::from(p) / 100.0,
            ViewerZoom::FitWidth => across,
            ViewerZoom::FitPage => across.min(down),
        }
    }

    /// Device pixels per point for a page of `page` points: the scale to draw it at.
    pub fn scale_for(&self, page: (f32, f32)) -> f32 {
        // A few device pixels per point at most: well within f32.
        #[expect(clippy::cast_possible_truncation, reason = "a small positive scale")]
        let scale = self.display.pixels_per_point(self.zoom_for(page)) as f32;
        scale
    }
}

/// The tolerance under which Acrobat snaps a coordinate to a whole pixel
/// (`SnapToPureTolerance`).
pub const ADOBE_SNAP_TOLERANCE: f64 = 0.0001;

/// How far Acrobat lets a fill reach past its edge, in device pixels (`PixelOverlap`).
pub const ADOBE_PIXEL_OVERLAP: f64 = 0.01;

/// Whether `page` lists a widget annotation (a form field) before another annotation in its
/// `/Annots`: Acrobat then paints them in another order than the array's, form fields last.
pub(crate) fn widgets_out_of_place(page: &hayro::hayro_syntax::page::Page<'_>) -> bool {
    use hayro::hayro_syntax::object::dict::keys::{ANNOTS, SUBTYPE};
    use hayro::hayro_syntax::object::{Array, Dict, Name};
    let Some(annots) = page.raw().get::<Array<'_>>(ANNOTS) else {
        return false;
    };
    let widgets: Vec<bool> = annots
        .iter::<Dict<'_>>()
        .map(|annot| {
            annot
                .get::<Name<'_>>(SUBTYPE)
                .is_some_and(|s| s.as_ref() == b"Widget")
        })
        .collect();
    widgets.windows(2).any(|pair| pair[0] && !pair[1])
}

/// The rules of a viewer, as [`Viewer::rules`] gives them.
pub(crate) enum Rules {
    /// Chrome's and Edge's.
    Pdfium(PdfiumRules),
    /// Acrobat's.
    Adobe(AdobeRules),
}

impl Rules {
    fn get(&self) -> &dyn PixelRules {
        match self {
            Self::Pdfium(rules) => rules,
            Self::Adobe(rules) => rules,
        }
    }
}

impl PixelRules for Rules {
    fn fill(&self, path: &mut BezPath, stroked: bool) {
        self.get().fill(path, stroked);
    }

    fn fill_overlap(&self) -> f64 {
        self.get().fill_overlap()
    }

    fn thin_fill_alpha(&self) -> Option<f32> {
        self.get().thin_fill_alpha()
    }

    fn stroke(&self, path: &mut BezPath, stroke: &mut DeviceStroke) {
        self.get().stroke(path, stroke);
    }

    fn clip(&self, path: &mut BezPath) {
        self.get().clip(path);
    }

    fn glyph_origins(&self, origins: &mut [Point]) {
        self.get().glyph_origins(origins);
    }

    fn image(&self, transform: Affine, width: u32, height: u32) -> Affine {
        self.get().image(transform, width, height)
    }

    fn glyph_outline(&self, glyph: &OutlineGlyph, device: Affine) -> Option<BezPath> {
        self.get().glyph_outline(glyph, device)
    }

    fn alias_opaque_paths(&self) -> bool {
        self.get().alias_opaque_paths()
    }
}

/// `inner`'s rules on a page drawn `factor` times larger than the device, so each device pixel
/// is `factor` × `factor` samples: geometry is handed to `inner` at device size, so it snaps and
/// rounds to whole device pixels, and comes back at sample size.
pub(crate) struct Supersampled<'a> {
    pub(crate) inner: &'a dyn PixelRules,
    pub(crate) factor: f64,
}

impl Supersampled<'_> {
    fn on_device(&self, path: &mut BezPath, adjust: impl FnOnce(&mut BezPath)) {
        *path = Affine::scale(1.0 / self.factor) * path.clone();
        adjust(path);
        *path = Affine::scale(self.factor) * path.clone();
    }
}

impl PixelRules for Supersampled<'_> {
    fn active(&self) -> bool {
        self.inner.active()
    }

    fn fill(&self, path: &mut BezPath, stroked: bool) {
        self.on_device(path, |device| self.inner.fill(device, stroked));
    }

    fn fill_overlap(&self) -> f64 {
        self.inner.fill_overlap() * self.factor
    }

    fn thin_fill_alpha(&self) -> Option<f32> {
        self.inner.thin_fill_alpha()
    }

    fn stroke(&self, path: &mut BezPath, stroke: &mut DeviceStroke) {
        let k = self.factor;
        stroke.width /= k;
        stroke.dash_offset /= k;
        for dash in &mut stroke.dashes {
            *dash /= k;
        }
        self.on_device(path, |device| self.inner.stroke(device, stroke));
        stroke.width *= k;
        stroke.dash_offset *= k;
        for dash in &mut stroke.dashes {
            *dash *= k;
        }
    }

    fn alias_opaque_paths(&self) -> bool {
        self.inner.alias_opaque_paths()
    }

    fn clip(&self, path: &mut BezPath) {
        self.on_device(path, |device| self.inner.clip(device));
    }

    fn glyph_origins(&self, origins: &mut [Point]) {
        let k = self.factor;
        for origin in origins.iter_mut() {
            *origin = Point::new(origin.x / k, origin.y / k);
        }
        self.inner.glyph_origins(origins);
        for origin in origins.iter_mut() {
            *origin = Point::new(origin.x * k, origin.y * k);
        }
    }

    fn glyph_outline(&self, glyph: &OutlineGlyph, device: Affine) -> Option<BezPath> {
        self.inner
            .glyph_outline(glyph, Affine::scale(1.0 / self.factor) * device)
    }

    fn image(&self, transform: Affine, width: u32, height: u32) -> Affine {
        let k = self.factor;
        Affine::scale(k)
            * self
                .inner
                .image(Affine::scale(1.0 / k) * transform, width, height)
    }
}

/// The opacity `PDFium` draws a fill that encloses no area with, as a 1 pixel line: a quarter
/// (`alpha >> 2`).
pub const PDFIUM_THIN_FILL_ALPHA: f32 = 0.25;

/// The shortest dash cycle `PDFium` draws dashed, in device pixels; a shorter one is solid.
pub const PDFIUM_MIN_DASH_CYCLE: f64 = 0.1;

/// `PDFium`'s rounding, and its glyphs autohinted.
pub(crate) struct PdfiumRules {
    hinter: Hinter,
}

impl PdfiumRules {
    fn new() -> Self {
        Self {
            hinter: Hinter::new(Hinting::Auto),
        }
    }
}

impl PixelRules for PdfiumRules {
    fn glyph_outline(&self, glyph: &OutlineGlyph, device: Affine) -> Option<BezPath> {
        self.hinter.outline(glyph, device)
    }

    fn thin_fill_alpha(&self) -> Option<f32> {
        Some(PDFIUM_THIN_FILL_ALPHA)
    }

    fn fill(&self, path: &mut BezPath, stroked: bool) {
        if stroked {
            return;
        }
        if let Some(rect) = axis_rect(path) {
            *path = filled_rect(rect).to_path(0.1);
        }
    }

    fn stroke(&self, path: &mut BezPath, stroke: &mut DeviceStroke) {
        stroke.width = stroke.width.max(1.0);
        nudge_degenerate_segments(path);
        collapse_dashes(stroke);
    }

    fn clip(&self, path: &mut BezPath) {
        if let Some(rect) = axis_rect(path) {
            *path = outer_rect(rect).to_path(0.1);
        }
    }

    fn glyph_origins(&self, origins: &mut [Point]) {
        for origin in origins {
            *origin = pdfium_glyph_origin(*origin);
        }
    }

    fn image(&self, transform: Affine, width: u32, height: u32) -> Affine {
        on_axes(transform, width, height, |(start, length)| {
            match_float_range(start, length)
        })
    }
}

/// Acrobat's rounding, with its preferences, and its glyphs hinted by their own hints.
pub(crate) struct AdobeRules {
    prefs: AcrobatPrefs,
    hinter: Hinter,
}

impl AdobeRules {
    fn new(prefs: AcrobatPrefs) -> Self {
        Self {
            prefs,
            hinter: Hinter::new(Hinting::FontHints),
        }
    }
}

impl PixelRules for AdobeRules {
    fn glyph_outline(&self, glyph: &OutlineGlyph, device: Affine) -> Option<BezPath> {
        self.hinter.outline(glyph, device)
    }

    fn alias_opaque_paths(&self) -> bool {
        self.prefs.gpu
    }

    fn fill(&self, path: &mut BezPath, _stroked: bool) {
        map_points(path, snap_to_device);
    }

    fn fill_overlap(&self) -> f64 {
        ADOBE_PIXEL_OVERLAP
    }

    fn stroke(&self, path: &mut BezPath, stroke: &mut DeviceStroke) {
        let thin = self.prefs.enhance_thin_lines && stroke.user_width < 1.0;
        if thin || !self.prefs.line_weights {
            // A hairline: stroke adjustment makes it the one pixel it falls in.
            stroke.width = 0.0;
            stroke.black |= thin;
        }
        stroke_adjust(path, stroke);
    }

    fn clip(&self, path: &mut BezPath) {
        map_points(path, snap_to_device);
    }

    fn glyph_origins(&self, origins: &mut [Point]) {
        text_grid(origins);
    }

    fn image(&self, transform: Affine, width: u32, height: u32) -> Affine {
        on_axes(transform, width, height, |(start, length)| {
            let end = snap(start + length);
            let start = snap(start);
            (start, end - start)
        })
    }
}

/// `v` moved onto the whole pixel it is within [`ADOBE_SNAP_TOLERANCE`] of, if any.
pub fn snap(v: f64) -> f64 {
    let whole = v.round();
    if (v - whole).abs() < ADOBE_SNAP_TOLERANCE {
        whole
    } else {
        v
    }
}

fn snap_to_device(p: Point) -> Point {
    Point::new(snap(p.x), snap(p.y))
}

/// How far off a whole pixel a device coordinate may be and still count as on it. Scales are
/// `f32`s (96 DPI is 1.3333334 px a point), so an edge drawn on a whole pixel arrives a hair
/// past it, which `floor` and `ceil` would take for a pixel more.
const DEVICE_NOISE: f64 = 1e-4;

/// `v` rounded down to a whole pixel, `DEVICE_NOISE` below one counting as on it.
fn floor_px(v: f64) -> f64 {
    (v + DEVICE_NOISE).floor()
}

/// `v` rounded up to a whole pixel, `DEVICE_NOISE` above one counting as on it.
fn ceil_px(v: f64) -> f64 {
    (v - DEVICE_NOISE).ceil()
}

/// The whole pixels `PDFium` fills for the axis-aligned rectangle `rect` (device space): its
/// rectangle fill, unlike other paths, is not anti-aliased. Each axis spans the rectangle's
/// length rounded up, one pixel at least: the outer whole-pixel rectangle, less the edge pixel
/// it covers least when that is a pixel too many (the far edge on a tie).
pub fn filled_rect(rect: Rect) -> Rect {
    let rect = rect.abs();
    let axis = |low: f64, high: f64| {
        let (mut from, mut to) = (floor_px(low), ceil_px(high));
        let length = ceil_px(high - low).max(1.0);
        if to - from >= length + 1.0 {
            if low - from > to - high {
                from += 1.0;
            } else {
                to -= 1.0;
            }
        }
        if to <= from {
            to = from + 1.0;
        }
        (from, to)
    };
    let (x0, x1) = axis(rect.x0, rect.x1);
    let (y0, y1) = axis(rect.y0, rect.y1);
    Rect::new(x0, y0, x1, y1)
}

/// Where `PDFium` draws a glyph whose origin falls on `origin` (device space, y down): across,
/// down to the third of a pixel at or before it; down the page, to the nearest pixel boundary
/// (a half rounds down the page). The same at every size.
pub fn pdfium_glyph_origin(origin: Point) -> Point {
    Point::new(
        floor_px(origin.x * PDFIUM_GLYPH_STEPS) / PDFIUM_GLYPH_STEPS,
        floor_px(origin.y + 0.5),
    )
}

/// How many positions within a pixel `PDFium` draws a glyph at across the page.
const PDFIUM_GLYPH_STEPS: f64 = 3.0;

/// The smallest whole-pixel rectangle around `rect` (`PDFium`'s `GetOuterRect`).
pub fn outer_rect(rect: Rect) -> Rect {
    let rect = rect.abs();
    Rect::new(
        floor_px(rect.x0),
        floor_px(rect.y0),
        ceil_px(rect.x1),
        ceil_px(rect.y1),
    )
}

/// The whole-pixel span `PDFium` gives the range `start..start + length` (`MatchFloatRange`): it
/// is `ceil(length)` pixels long and starts at the floor or the ceiling of `start`, whichever
/// leaves its two ends nearer to the range's (the floor on a tie).
pub fn match_float_range(start: f64, length: f64) -> (f64, f64) {
    let end = start + length;
    let length = ceil_px(length);
    let error = |s: f64| (s - start).abs() + (s + length - end).abs();
    let (down, up) = (start.floor(), start.ceil());
    let start = if error(up) < error(down) { up } else { down };
    (start, length)
}

/// The pixel boundaries stroke adjustment puts the edges of a stroke `width` pixels wide,
/// centred on coordinate `c`: each edge on its nearest boundary, the centre where it is. A
/// stroke that would close up, narrower than a pixel there, covers the pixels it touches: one
/// inside a pixel, two across a boundary. A coordinate within the snapping tolerance of a
/// boundary is on it.
pub fn adjusted_edges(c: f64, width: f64) -> (f64, f64) {
    let half = width.max(0.0) / 2.0;
    let (low, high) = (snap(c - half), snap(c + half));
    if high.round() - low.round() >= 1.0 {
        return (low.round(), high.round());
    }
    let (low, high) = (low.floor(), high.ceil());
    if high > low { (low, high) } else { (low, low + 1.0) }
}

/// Acrobat's stroke adjustment of `path`, in device space. A straight segment along an axis
/// has its edges put on pixel boundaries ([`adjusted_edges`]): the stroke is as many whole
/// pixels wide as the widest of those spans, one at least, and each such coordinate is moved to
/// the middle of its span. So a thin line inside a pixel row is 1 px, and 2 px when it straddles
/// two rows: the line weight jumps as the zoom moves it. The other coordinates, and a path with curves,
/// keep their place but for the snapping tolerance; a curve's stroke is one pixel wide at least.
pub fn stroke_adjust(path: &mut BezPath, stroke: &mut DeviceStroke) {
    let width = stroke.width.max(0.0);
    if !is_polyline(path) {
        stroke.width = width.max(1.0);
        map_points(path, snap_to_device);
        return;
    }
    let (along_x, along_y) = axis_coordinates(path);
    let span = |c: f64| {
        let (low, high) = adjusted_edges(c, width);
        high - low
    };
    let points: Vec<Point> = path
        .elements()
        .iter()
        .filter_map(|el| match el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => Some(*p),
            _ => None,
        })
        .collect();
    let widest = points
        .iter()
        .zip(along_x.iter().zip(&along_y))
        .flat_map(|(p, (x, y))| [x.then(|| span(p.x)), y.then(|| span(p.y))])
        .flatten()
        .fold(None, |widest: Option<f64>, s| {
            Some(widest.map_or(s, |w| w.max(s)))
        });
    let Some(widest) = widest else {
        stroke.width = width.max(1.0);
        map_points(path, snap_to_device);
        return;
    };
    let adjusted = widest.max(1.0);
    let place = |c: f64, fixed: bool| {
        if fixed {
            adjusted_edges(c, width).0 + adjusted / 2.0
        } else {
            snap(c)
        }
    };
    let mut n = 0;
    for el in path.elements_mut() {
        if let PathEl::MoveTo(p) | PathEl::LineTo(p) = el {
            *p = Point::new(place(p.x, along_x[n]), place(p.y, along_y[n]));
            n += 1;
        }
    }
    stroke.width = adjusted;
}

/// For each point of a polyline (its `MoveTo` and `LineTo` points, in order): whether a
/// vertical segment runs through it (its x is a stroke's centre across x), and whether a
/// horizontal one does (its y).
fn axis_coordinates(path: &BezPath) -> (Vec<bool>, Vec<bool>) {
    let (mut along_x, mut along_y) = (Vec::new(), Vec::new());
    let mut points: Vec<Point> = Vec::new();
    let mut start = 0;
    for el in path.elements() {
        match el {
            PathEl::MoveTo(p) => {
                start = points.len();
                points.push(*p);
                along_x.push(false);
                along_y.push(false);
            }
            PathEl::LineTo(p) => {
                points.push(*p);
                along_x.push(false);
                along_y.push(false);
                let last = points.len() - 1;
                if last > 0 {
                    mark_axis(&points, (last - 1, last), &mut along_x, &mut along_y);
                }
            }
            PathEl::ClosePath => {
                if let Some(last) = points.len().checked_sub(1) {
                    mark_axis(&points, (last, start), &mut along_x, &mut along_y);
                }
            }
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        }
    }
    (along_x, along_y)
}

/// Marks the segment from point `a` to point `b` of `points`: its x when it is vertical, its y
/// when it is horizontal.
fn mark_axis(points: &[Point], (a, b): (usize, usize), along_x: &mut [bool], along_y: &mut [bool]) {
    let (p, q) = (points[a], points[b]);
    if (p.x - q.x).abs() < 1e-9 && (p.y - q.y).abs() >= 1e-9 {
        along_x[a] = true;
        along_x[b] = true;
    }
    if (p.y - q.y).abs() < 1e-9 && (p.x - q.x).abs() >= 1e-9 {
        along_y[a] = true;
        along_y[b] = true;
    }
}

/// `PDFium`'s nudge of a segment that goes nowhere (a `LineTo` the point it starts from): its
/// end moves one pixel to the right, so the line is not lost.
pub fn nudge_degenerate_segments(path: &mut BezPath) {
    let mut previous: Option<Point> = None;
    for el in path.elements_mut() {
        match el {
            PathEl::LineTo(p) => {
                if previous == Some(*p) {
                    p.x += 1.0;
                }
                previous = Some(*p);
            }
            PathEl::MoveTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => previous = Some(*p),
            PathEl::ClosePath => {}
        }
    }
}

/// `PDFium`'s dashes: a cycle shorter than [`PDFIUM_MIN_DASH_CYCLE`] is drawn solid, and a dash
/// or gap under a millionth becomes 0.1.
pub fn collapse_dashes(stroke: &mut DeviceStroke) {
    if stroke.dashes.is_empty() {
        return;
    }
    if stroke.dashes.iter().sum::<f64>() < PDFIUM_MIN_DASH_CYCLE {
        stroke.dashes.clear();
        stroke.dash_offset = 0.0;
        return;
    }
    for dash in &mut stroke.dashes {
        if *dash < 1e-6 {
            *dash = 0.1;
        }
    }
}

/// Acrobat's text placement for one run: its first glyph on the pixel grid, and each glyph
/// after it one rounded advance further, the advance kept unrounded when it would round to zero.
/// The rounding error of each advance carries on to the glyphs after it.
pub fn text_grid(origins: &mut [Point]) {
    let Some(first) = origins.first().copied() else {
        return;
    };
    let mut previous = first;
    let mut placed = Point::new(first.x.round(), first.y.round());
    for origin in origins.iter_mut() {
        let advance = *origin - previous;
        previous = *origin;
        placed += Vec2::new(zero_guard(advance.x), zero_guard(advance.y));
        *origin = placed;
    }
}

/// `v` rounded, or `v` itself when it would round to zero.
fn zero_guard(v: f64) -> f64 {
    let rounded = v.round();
    if rounded == 0.0 { v } else { rounded }
}

/// Every point of `path`, control points included, moved by `f`.
fn map_points(path: &mut BezPath, f: impl Fn(Point) -> Point) {
    for el in path.elements_mut() {
        *el = match *el {
            PathEl::MoveTo(p) => PathEl::MoveTo(f(p)),
            PathEl::LineTo(p) => PathEl::LineTo(f(p)),
            PathEl::QuadTo(a, p) => PathEl::QuadTo(f(a), f(p)),
            PathEl::CurveTo(a, b, p) => PathEl::CurveTo(f(a), f(b), f(p)),
            PathEl::ClosePath => PathEl::ClosePath,
        };
    }
}

/// Whether `path` has straight segments only.
fn is_polyline(path: &BezPath) -> bool {
    path.elements()
        .iter()
        .all(|el| matches!(el, PathEl::MoveTo(_) | PathEl::LineTo(_) | PathEl::ClosePath))
}

/// The rectangle `path` is, if it is one closed subpath of straight segments on two x and two
/// y values: four different corners closed with `h`, or five whose last is back on the first. `PDFium`
/// draws a rectangle left open after its fourth corner as any other shape.
fn axis_rect(path: &BezPath) -> Option<Rect> {
    let elements = path.elements();
    let mut points = Vec::with_capacity(5);
    for (i, el) in elements.iter().enumerate() {
        match el {
            PathEl::MoveTo(p) if i == 0 => points.push(*p),
            PathEl::LineTo(p) if i > 0 => points.push(*p),
            PathEl::ClosePath if i + 1 == elements.len() => {}
            _ => return None,
        }
    }
    let closed = match points.as_slice() {
        [first, .., last] if points.len() == 5 => first.distance(*last) < 1e-9,
        _ => matches!(elements.last(), Some(PathEl::ClosePath)),
    };
    if !closed {
        return None;
    }
    let bounds = path.bounding_box();
    let on_edge = |v: f64, a: f64, b: f64| (v - a).abs() < 1e-9 || (v - b).abs() < 1e-9;
    let corners = points
        .iter()
        .all(|p| on_edge(p.x, bounds.x0, bounds.x1) && on_edge(p.y, bounds.y0, bounds.y1));
    // Four different corners, the first possibly repeated to close it; every side along an
    // axis. A path back on a corner it already visited encloses nothing.
    let distinct =
        (1..points.len().min(4)).all(|i| points[..i].iter().all(|q| points[i].distance(*q) >= 1e-9));
    let sides = points
        .windows(2)
        .all(|w| (w[0].x - w[1].x).abs() < 1e-9 || (w[0].y - w[1].y).abs() < 1e-9);
    (corners && distinct && sides && (4..=5).contains(&points.len()) && bounds.area() > 0.0).then_some(bounds)
}

/// `transform` (an image's `width` × `height` sample grid to device space) with each axis's
/// device span `(start, length)` replaced by `place`'s, when the image is axis-aligned
/// (upright, flipped or turned a quarter). Any other image keeps its transform.
fn on_axes(transform: Affine, width: u32, height: u32, place: impl Fn((f64, f64)) -> (f64, f64)) -> Affine {
    // x' = sx·u + kx·v + tx and y' = ky·u + sy·v + ty for sample (u, v).
    let [sx, ky, kx, sy, tx, ty] = transform.as_coeffs();
    let (columns, rows) = (f64::from(width), f64::from(height));
    if columns <= 0.0 || rows <= 0.0 {
        return transform;
    }
    let tiny = 1e-9 * sx.abs().max(ky.abs()).max(kx.abs()).max(sy.abs());
    // One device axis, along which `samples` samples step `step` pixels each from `offset`: the
    // new step and offset once `place` has moved its span.
    let axis = |step: f64, samples: f64, offset: f64| -> (f64, f64) {
        let (start, length) = place((offset + step.min(0.0) * samples, step.abs() * samples));
        let step = step.signum() * length / samples;
        (step, if step < 0.0 { start + length } else { start })
    };
    if ky.abs() <= tiny && kx.abs() <= tiny {
        let (sx, tx) = axis(sx, columns, tx);
        let (sy, ty) = axis(sy, rows, ty);
        Affine::new([sx, 0.0, 0.0, sy, tx, ty])
    } else if sx.abs() <= tiny && sy.abs() <= tiny {
        let (kx, tx) = axis(kx, rows, tx);
        let (ky, ty) = axis(ky, columns, ty);
        Affine::new([0.0, ky, kx, 0.0, tx, ty])
    } else {
        transform
    }
}

// Rounding lands on whole pixels and exact binary fractions: equality is what is tested.
#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_display_and_zoom_set_device_pixels_per_point() {
        let display = Display {
            width: 1920,
            height: 1080,
            dpi: 120,
        };
        let letter = (612.0, 792.0);
        let at = |zoom| Emulation {
            viewer: None,
            display,
            zoom,
            acrobat: AcrobatPrefs::default(),
        };

        assert_eq!(display.scale_factor(), 1.25);
        // 100 % at 125 %: a point is 120 / 72 device pixels.
        assert_eq!(at(ViewerZoom::Percent(100)).scale_for(letter), 120.0 / 72.0);
        assert_eq!(at(ViewerZoom::Percent(200)).scale_for(letter), 240.0 / 72.0);
        // Fit width: 612 pt across 1920 px; fit page: 792 pt down 1080 px is tighter.
        assert!((f64::from(at(ViewerZoom::FitWidth).scale_for(letter)) - 1920.0 / 612.0).abs() < 1e-5);
        assert!((f64::from(at(ViewerZoom::FitPage).scale_for(letter)) - 1080.0 / 792.0).abs() < 1e-5);
        // Smoke: the default is a 1920 × 1080 screen at 96 DPI and 100 %.
        assert_eq!(Emulation::default().scale_for(letter), 96.0 / 72.0);
        assert_eq!(ViewerZoom::FitWidth.to_string(), "fit width");
    }

    #[test]
    fn acrobat_snaps_only_within_a_ten_thousandth_of_a_pixel() {
        assert_eq!(snap(10.00005), 10.0);
        assert_eq!(snap(9.99995), 10.0);
        assert_eq!(snap(10.0002), 10.0002);
        // Exactly a ten-thousandth off is not within it (0.0001 is the tolerance itself).
        assert_eq!(snap(ADOBE_SNAP_TOLERANCE), ADOBE_SNAP_TOLERANCE);
        assert_eq!(snap(-ADOBE_SNAP_TOLERANCE), -ADOBE_SNAP_TOLERANCE);
        // Smoke: half a pixel stays.
        assert_eq!(snap(10.5), 10.5);
    }

    #[test]
    fn pdfium_grows_a_rectangle_out_to_whole_pixels() {
        assert_eq!(
            outer_rect(Rect::new(10.2, 3.7, 20.1, 8.0)),
            Rect::new(10.0, 3.0, 21.0, 8.0)
        );
        let mut clip = Rect::new(10.2, 3.7, 20.1, 8.5).to_path(0.1);
        PdfiumRules::new().clip(&mut clip);
        assert_eq!(clip.bounding_box(), Rect::new(10.0, 3.0, 21.0, 9.0));
        // Smoke: a clip that is not a rectangle is left as it is.
        let mut triangle = BezPath::new();
        triangle.move_to((0.5, 0.5));
        triangle.line_to((9.5, 0.5));
        triangle.line_to((0.5, 9.5));
        triangle.close_path();
        let before = triangle.clone();
        PdfiumRules::new().clip(&mut triangle);
        assert_eq!(triangle, before);
    }

    #[test]
    fn pdfium_fills_a_rectangle_on_whole_pixels_its_length_rounded_up() {
        // x 10.4 .. 20.2 is 9.8 long: 10 px. The outer 10 .. 21 is one too many; column 10 is
        // 60 % covered and column 20 only 20 %, so column 20 goes. y 5.7 .. 6.0 is one pixel.
        assert_eq!(
            filled_rect(Rect::new(10.4, 5.7, 20.2, 6.0)),
            Rect::new(10.0, 5.0, 20.0, 6.0)
        );
        // 0.5 .. 10.5 on both axes: 10 px, the two edge pixels half covered; the far one goes.
        assert_eq!(
            filled_rect(Rect::new(0.5, 0.5, 10.5, 10.5)),
            Rect::new(0.0, 0.0, 10.0, 10.0)
        );
        // 20 .. 50.5 is 30.5 long: 31 px, all of its outer span 20 .. 51. 50.5 .. 80.5 is 30
        // long: a tie again, so the far pixel goes.
        assert_eq!(
            filled_rect(Rect::new(20.0, 50.5, 50.5, 80.5)),
            Rect::new(20.0, 50.0, 51.0, 80.0)
        );
        // No length, or a sliver, is one pixel; a sliver across a pixel boundary keeps the pixel
        // it covers more of (6.95 .. 7.1: 0.05 of pixel 6, 0.1 of pixel 7).
        assert_eq!(
            filled_rect(Rect::new(3.0, 3.3, 3.0, 3.3)),
            Rect::new(3.0, 3.0, 4.0, 4.0)
        );
        assert_eq!(
            filled_rect(Rect::new(7.2, 6.95, 7.25, 7.1)),
            Rect::new(7.0, 7.0, 8.0, 8.0)
        );
        // Smoke: a rectangle already on whole pixels is unchanged.
        let whole = Rect::new(4.0, 8.0, 12.0, 9.0);
        assert_eq!(filled_rect(whole), whole);
    }

    #[test]
    fn pdfium_fills_a_rectangle_on_whole_pixels_unless_the_same_path_is_stroked() {
        let rect = Rect::new(10.4, 5.7, 20.2, 6.0);
        let mut alone = rect.to_path(0.1);
        let mut stroked = rect.to_path(0.1);

        PdfiumRules::new().fill(&mut alone, false);
        PdfiumRules::new().fill(&mut stroked, true);

        assert_eq!(alone, filled_rect(rect).to_path(0.1));
        assert_eq!(stroked, rect.to_path(0.1));
        // Smoke: a path that is not a rectangle is left as it is either way.
        let mut triangle = BezPath::new();
        triangle.move_to((0.5, 0.5));
        triangle.line_to((9.5, 0.5));
        triangle.line_to((0.5, 9.5));
        triangle.close_path();
        let before = triangle.clone();
        PdfiumRules::new().fill(&mut triangle, false);
        assert_eq!(triangle, before);
        PdfiumRules::new().fill(&mut triangle, true);
        assert_eq!(triangle, before);
    }

    /// The path through `points`, closed with `h` when `close` is set.
    fn polyline(points: &[(f64, f64)], close: bool) -> BezPath {
        let mut path = BezPath::new();
        path.move_to(points[0]);
        for &p in &points[1..] {
            path.line_to(p);
        }
        if close {
            path.close_path();
        }
        path
    }

    /// `path` as `PDFium`'s rules fill it (not stroked) and clip to it.
    fn filled_and_clipped(path: &BezPath) -> (BezPath, BezPath) {
        let (mut fill, mut clip) = (path.clone(), path.clone());
        PdfiumRules::new().fill(&mut fill, false);
        PdfiumRules::new().clip(&mut clip);
        (fill, clip)
    }

    #[test]
    fn pdfium_takes_a_path_for_a_rectangle_only_when_it_is_closed() {
        // x 10.4 .. 20.2, y 10 .. 90 in device pixels, its corners in either direction.
        let corners = [(10.4, 10.0), (20.2, 10.0), (20.2, 90.0), (10.4, 90.0)];
        let back = [
            (10.4, 10.0),
            (20.2, 10.0),
            (20.2, 90.0),
            (10.4, 90.0),
            (10.4, 10.0),
        ];
        let counter = [(10.4, 10.0), (10.4, 90.0), (20.2, 90.0), (20.2, 10.0)];
        // Filled on whole pixels (10 .. 20, 9.8 px rounded up); clipped grown out (10 .. 21).
        let snapped = (
            Rect::new(10.0, 10.0, 20.0, 90.0).to_path(0.1),
            Rect::new(10.0, 10.0, 21.0, 90.0).to_path(0.1),
        );

        // Four corners closed with `h`, five back at the start with or without `h`, and the
        // other way round: all rectangles.
        assert_eq!(filled_and_clipped(&polyline(&corners, true)), snapped);
        assert_eq!(filled_and_clipped(&polyline(&back, false)), snapped);
        assert_eq!(filled_and_clipped(&polyline(&back, true)), snapped);
        assert_eq!(filled_and_clipped(&polyline(&counter, true)), snapped);
        // Four corners left open: a shape like any other, filled and clipped where it is.
        let open = polyline(&corners, false);
        assert_eq!(filled_and_clipped(&open), (open.clone(), open.clone()));
        // Smoke: five points whose last is not the first (back down the left side to y 50) are
        // not closed either, even with every side along an axis.
        let short = [
            (10.4, 10.0),
            (20.2, 10.0),
            (20.2, 90.0),
            (10.4, 90.0),
            (10.4, 50.0),
        ];
        let short = polyline(&short, false);
        assert_eq!(filled_and_clipped(&short), (short.clone(), short.clone()));
    }

    #[test]
    fn acrobat_snaps_a_fill_the_same_whether_or_not_it_is_stroked() {
        // Corners within a ten-thousandth of a pixel of the grid, and one half a pixel off.
        let rect = Rect::new(10.00005, 5.5, 19.99995, 8.0);
        let mut alone = rect.to_path(0.1);
        let mut stroked = rect.to_path(0.1);
        let acrobat = AdobeRules::new(AcrobatPrefs::default());

        acrobat.fill(&mut alone, false);
        acrobat.fill(&mut stroked, true);

        assert_eq!(alone, Rect::new(10.0, 5.5, 20.0, 8.0).to_path(0.1));
        assert_eq!(stroked, alone);
        // Smoke: PDFium, unlike Acrobat, tells the two apart.
        let (mut pdfium_alone, mut pdfium_stroked) = (rect.to_path(0.1), rect.to_path(0.1));
        PdfiumRules::new().fill(&mut pdfium_alone, false);
        PdfiumRules::new().fill(&mut pdfium_stroked, true);
        assert_ne!(pdfium_alone, pdfium_stroked);
    }

    #[test]
    fn match_float_range_keeps_the_span_and_moves_the_start_least() {
        // 10.3 .. 15.6: 6 px long (ceil 5.3); from 10 it ends at 16, from 11 at 17.
        assert_eq!(match_float_range(10.3, 5.3), (10.0, 6.0));
        // 10.8 .. 13.0: 3 px; from 11 the start moves 0.2 and the end 1.0, from 10 0.8 and 0.2.
        assert_eq!(match_float_range(10.8, 2.2), (10.0, 3.0));
        // 10.9 .. 14.8: 4 px; from 11 it ends at 15 (0.1 + 0.2), from 10 at 14 (0.9 + 0.8).
        assert_eq!(match_float_range(10.9, 3.9), (11.0, 4.0));
        // 10.5 .. 12.5: 2 px; from 10 or from 11 both ends move 0.5, a tie, so the floor.
        assert_eq!(match_float_range(10.5, 2.0), (10.0, 2.0));
        // Smoke: a range already on whole pixels stays.
        assert_eq!(match_float_range(4.0, 3.0), (4.0, 3.0));
    }

    #[test]
    fn pdfium_puts_an_axis_aligned_image_on_whole_pixels_and_keeps_its_orientation() {
        // A 4 × 2 image drawn upside down (as a PDF image is), 10.5 × 5.25 px from (3.3, 20.6).
        let drawn = Affine::new([2.625, 0.0, 0.0, -2.625, 3.3, 25.85]);

        let placed = PdfiumRules::new().image(drawn, 4, 2);

        // x: 3.3 .. 13.8 becomes 11 px from 3; y: 20.6 .. 25.85 becomes 6 px from 20.
        assert_eq!(placed.as_coeffs(), [2.75, 0.0, 0.0, -3.0, 3.0, 26.0]);
        let corner = placed * Point::new(0.0, 2.0);
        assert_eq!(corner, Point::new(3.0, 20.0));
        // Smoke: a rotated image keeps its transform.
        let turned = Affine::rotate(0.3).then_translate(Vec2::new(5.0, 5.0));
        assert_eq!(PdfiumRules::new().image(turned, 4, 2), turned);
    }

    /// A solid stroke `width` px wide, `user_width` units in user space.
    fn device_stroke(width: f64, user_width: f64) -> DeviceStroke {
        DeviceStroke {
            width,
            user_width,
            dashes: Vec::new(),
            dash_offset: 0.0,
            black: false,
        }
    }

    /// A horizontal line from x 10.2 to 30.9 at `y`.
    fn horizontal(y: f64) -> BezPath {
        let mut line = BezPath::new();
        line.move_to((10.2, y));
        line.line_to((30.9, y));
        line
    }

    /// The y of `line`'s points.
    fn ys(line: &BezPath) -> Vec<f64> {
        line.elements()
            .iter()
            .filter_map(|el| match el {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => Some(p.y),
                _ => None,
            })
            .collect()
    }

    /// Acrobat with *Enhance thin lines* off and *Line Weights* on: stroke adjustment alone.
    fn adjust_only() -> AdobeRules {
        AdobeRules::new(AcrobatPrefs {
            enhance_thin_lines: false,
            line_weights: true,
            ..AcrobatPrefs::default()
        })
    }

    /// `stroke` adjusted by `rules` on a horizontal line at `y`: its width, its y and whether it
    /// turned black.
    fn adjusted(rules: &AdobeRules, y: f64, mut stroke: DeviceStroke) -> (f64, f64, bool) {
        let mut line = horizontal(y);
        rules.stroke(&mut line, &mut stroke);
        (stroke.width, ys(&line)[0], stroke.black)
    }

    #[test]
    fn stroke_adjustment_makes_a_thin_line_one_pixel_inside_a_row_and_two_across_rows() {
        // 0.6 px centred in row 4: its edges round to 4 and 5, one pixel.
        assert_eq!(
            adjusted(&adjust_only(), 4.5, device_stroke(0.6, 1.5)),
            (1.0, 4.5, false)
        );
        // The same line on the boundary of rows 4 and 5 would close up: it covers both.
        assert_eq!(
            adjusted(&adjust_only(), 5.0, device_stroke(0.6, 1.5)),
            (2.0, 5.0, false)
        );
        // 1.33 px (1 pt at 96 DPI): 1 px in a row, 2 px across two.
        assert_eq!(adjusted(&adjust_only(), 4.5, device_stroke(1.33, 1.0)).0, 1.0);
        assert_eq!(adjusted(&adjust_only(), 5.0, device_stroke(1.33, 1.0)).0, 2.0);
        // A hairline (width 0) is the pixel it falls in.
        assert_eq!(
            adjusted(&adjust_only(), 4.7, device_stroke(0.0, 0.0)),
            (1.0, 4.5, false)
        );
        // x runs along the line: its ends keep their place.
        let mut line = horizontal(4.7);
        adjust_only().stroke(&mut line, &mut device_stroke(0.6, 1.5));
        assert_eq!(line.elements()[1], PathEl::LineTo(Point::new(30.9, 4.5)));
        // Smoke: a curve keeps its shape, only coordinates within the tolerance snap, and its
        // stroke is a pixel wide at least.
        let mut curve = BezPath::new();
        curve.move_to((0.3, 0.3));
        curve.curve_to((4.3, 0.3), (8.3, 4.3), (8.00002, 8.3));
        let mut stroke = device_stroke(0.4, 0.3);
        adjust_only().stroke(&mut curve, &mut stroke);
        assert_eq!(
            curve.elements()[1],
            PathEl::CurveTo((4.3, 0.3).into(), (8.3, 4.3).into(), (8.0, 8.3).into())
        );
        assert_eq!(stroke.width, 1.0);
    }

    #[test]
    fn acrobat_enhances_thin_lines_and_without_line_weights_draws_every_stroke_one_pixel() {
        let enhanced = AdobeRules::new(AcrobatPrefs::default());
        // 0.9 pt is under one user unit: a solid black pixel row, even on a row boundary.
        assert_eq!(
            adjusted(&enhanced, 5.0, device_stroke(1.2, 0.9)),
            (1.0, 5.5, true)
        );
        // 1 pt is not thin: adjusted as it is, in its own colour.
        assert_eq!(
            adjusted(&enhanced, 5.0, device_stroke(1.33, 1.0)),
            (2.0, 5.0, false)
        );
        // Line Weights off: a 4 px stroke is one pixel too, in its colour.
        let no_weights = AdobeRules::new(AcrobatPrefs {
            enhance_thin_lines: false,
            line_weights: false,
            ..AcrobatPrefs::default()
        });
        assert_eq!(
            adjusted(&no_weights, 4.5, device_stroke(4.0, 3.0)),
            (1.0, 4.5, false)
        );
        // Smoke: with both as Acrobat starts, a 4 px stroke keeps 4 px.
        assert_eq!(adjusted(&enhanced, 4.5, device_stroke(4.0, 3.0)).0, 4.0);
    }

    #[test]
    fn pdfium_clamps_strokes_to_a_pixel_nudges_dots_and_collapses_tiny_dashes() {
        let mut line = horizontal(4.7);
        let mut stroke = device_stroke(0.13, 0.1);

        PdfiumRules::new().stroke(&mut line, &mut stroke);

        // A 0.1 pt line at 96 DPI is a full pixel wide, where it is: no snapping.
        assert_eq!(stroke.width, 1.0);
        assert_eq!(ys(&line), [4.7, 4.7]);
        // A segment that goes nowhere ends a pixel to the right.
        let mut dot = BezPath::new();
        dot.move_to((3.0, 3.0));
        dot.line_to((3.0, 3.0));
        nudge_degenerate_segments(&mut dot);
        assert_eq!(dot.elements()[1], PathEl::LineTo(Point::new(4.0, 3.0)));
        // A dash cycle under 0.1 px is solid; a vanishing dash becomes 0.1 px.
        let mut fine = DeviceStroke {
            dashes: vec![0.04, 0.04],
            dash_offset: 0.02,
            ..device_stroke(1.0, 1.0)
        };
        collapse_dashes(&mut fine);
        assert_eq!((fine.dashes.len(), fine.dash_offset), (0, 0.0));
        let mut dotted = DeviceStroke {
            dashes: vec![0.0, 3.0],
            ..device_stroke(1.0, 1.0)
        };
        collapse_dashes(&mut dotted);
        assert_eq!(dotted.dashes, [0.1, 3.0]);
        // Smoke: a stroke wider than a pixel keeps its width, and zero-area fills are a
        // quarter-opacity line.
        let mut wide = device_stroke(2.6, 2.0);
        PdfiumRules::new().stroke(&mut horizontal(4.7), &mut wide);
        assert_eq!(wide.width, 2.6);
        assert_eq!(PdfiumRules::new().thin_fill_alpha(), Some(0.25));
    }

    #[test]
    fn acrobat_rounds_each_advance_so_the_error_carries_along_the_run() {
        // Advances of 7.4 px from 10.3: rounded to 7 each, so the run falls behind 0.4 px a glyph.
        let mut origins = [10.3, 17.7, 25.1, 32.5].map(|x| Point::new(x, 50.6));

        text_grid(&mut origins);

        assert_eq!(origins.map(|p| p.x), [10.0, 17.0, 24.0, 31.0]);
        assert_eq!(origins.map(|p| p.y), [51.0; 4]);
        // An advance under half a pixel is kept as it is rather than stacking the glyphs.
        let mut tight = [Point::new(0.0, 0.0), Point::new(0.3, 0.0)];
        text_grid(&mut tight);
        assert_eq!(tight[1].x, 0.3);
        // Smoke: PDFium places each origin on its own, so nothing carries: on the third of a
        // pixel at or before it, and on the nearest pixel down the page.
        let mut pdfium = [10.3, 17.7, 25.1, 32.5].map(|x| Point::new(x, 50.6));
        PdfiumRules::new().glyph_origins(&mut pdfium);
        assert_eq!(pdfium.map(|p| p.x), [10.0, 53.0 / 3.0, 25.0, 97.0 / 3.0]);
        assert_eq!(pdfium.map(|p| p.y), [51.0; 4]);
    }

    #[test]
    fn pdfium_floors_a_glyph_to_a_third_across_and_rounds_it_down_the_page() {
        // x 10.74 is 32.22 thirds: 32/3. y 50.2 rounds to 50, 50.6 to 51.
        assert_eq!(
            pdfium_glyph_origin(Point::new(10.74, 50.2)),
            Point::new(32.0 / 3.0, 50.0)
        );
        assert_eq!(
            pdfium_glyph_origin(Point::new(10.3, 50.6)),
            Point::new(10.0, 51.0)
        );
        // A half pixel down the page goes down to the next pixel; just under it stays.
        assert_eq!(
            pdfium_glyph_origin(Point::new(10.34, 50.5)),
            Point::new(31.0 / 3.0, 51.0)
        );
        assert_eq!(
            pdfium_glyph_origin(Point::new(10.0, 50.49)),
            Point::new(10.0, 50.0)
        );
        // A hair under a third, or under a half, is on it (f32 scales add such noise).
        assert_eq!(
            pdfium_glyph_origin(Point::new(10.333_333_3, 50.499_999_9)),
            Point::new(31.0 / 3.0, 51.0)
        );
        // Smoke: an origin on whole pixels stays.
        let whole = Point::new(12.0, 40.0);
        assert_eq!(pdfium_glyph_origin(whole), whole);
    }

    #[test]
    fn pdfium_takes_a_hair_off_a_whole_pixel_for_the_pixel_itself() {
        // 9 .. 18 pt at 96 DPI, 1.3333334 px a point: 12.0000003 .. 24.0000006 px and the like.
        let noisy = Rect::new(12.000_000_3, 13.999_999_7, 24.000_000_6, 120.000_000_4);
        let whole = Rect::new(12.0, 14.0, 24.0, 120.0);

        assert_eq!(filled_rect(noisy), whole);
        assert_eq!(outer_rect(noisy), whole);
        assert_eq!(match_float_range(12.000_000_3, 12.000_000_3), (12.0, 12.0));
        // A rectangle given from its far corner is the same rectangle.
        let flipped = Rect::new(24.000_000_6, 120.000_000_4, 12.000_000_3, 13.999_999_7);
        assert_eq!(filled_rect(flipped), whole);
        assert_eq!(outer_rect(flipped), whole);
        // Smoke: a thousandth of a pixel is not noise; it takes the next pixel.
        let past = Rect::new(12.0, 14.0, 24.001, 120.0);
        assert_eq!(outer_rect(past), Rect::new(12.0, 14.0, 25.0, 120.0));
        assert_eq!(match_float_range(12.0, 12.001), (12.0, 13.0));
    }

    #[test]
    fn each_viewer_names_its_engine() {
        assert_eq!(
            Viewer::ALL.map(|v| (v.name(), v.engine().name())),
            [("Chrome", "PDFium"), ("Edge", "PDFium"), ("Acrobat", "Adobe AGM")]
        );
        // Smoke: Acrobat's fills overlap; PDFium's do not.
        let prefs = AcrobatPrefs::default();
        assert_eq!(Viewer::Acrobat.rules(prefs).fill_overlap(), ADOBE_PIXEL_OVERLAP);
        assert_eq!(Viewer::Chrome.rules(prefs).fill_overlap(), 0.0);
        assert_eq!(Viewer::Acrobat.rules(prefs).thin_fill_alpha(), None);
    }

    #[test]
    fn only_acrobat_on_the_gpu_draws_more_than_one_sample_a_pixel() {
        let gpu = AcrobatPrefs::default();
        let gdi = AcrobatPrefs {
            gpu: false,
            ..AcrobatPrefs::default()
        };

        let samples = Viewer::ALL.map(|v| (v.name(), v.samples(gpu), v.samples(gdi)));

        assert_eq!(
            samples,
            [("Chrome", 1, 1), ("Edge", 1, 1), ("Acrobat", GPU_SAMPLES, 1)]
        );
        // Smoke: the same viewers alias opaque paths, the ones drawn on samples.
        let aliased = Viewer::ALL.map(|v| {
            (
                v.rules(gpu).alias_opaque_paths(),
                v.rules(gdi).alias_opaque_paths(),
            )
        });
        assert_eq!(aliased, [(false, false), (false, false), (true, false)]);
    }

    /// Whether Acrobat finds a form field out of place on a page whose `/Annots` is `annots`
    /// (the page has none when `None`). Objects 5 and 8 are widgets, 6 and 7 squares.
    fn out_of_place(annots: Option<&str>) -> bool {
        use std::sync::Arc;

        use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};

        let mut w = PdfWriter::new(PdfVersion::V1_7);
        w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
        w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        let annots = annots.map_or(String::new(), |a| format!(" /Annots {a}"));
        w.object(
            3,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R{annots} >>"),
        );
        w.stream(4, "", b"");
        for (num, subtype) in [(5, "Widget"), (6, "Square"), (7, "Square"), (8, "Widget")] {
            w.object(
                num,
                format!("<< /Type /Annot /Subtype /{subtype} /Rect [20 20 80 80] >>"),
            );
        }
        w.finish_table(&Trailer::new(1)).unwrap();
        let pdf = hayro::hayro_syntax::Pdf::new(Arc::new(w.into_output().unwrap().bytes)).unwrap();
        widgets_out_of_place(&pdf.pages()[0])
    }

    #[test]
    fn acrobat_reorders_annotations_only_when_a_form_field_comes_before_another_annotation() {
        // A widget then a square; a square then a widget; two squares; two widgets.
        let orders = ["[5 0 R 6 0 R]", "[6 0 R 5 0 R]", "[6 0 R 7 0 R]", "[5 0 R 8 0 R]"];

        let out = orders.map(|annots| out_of_place(Some(annots)));

        assert_eq!(out, [true, false, false, false]);
        // Smoke: a page without annotations, or with an empty list, has nothing to reorder.
        assert_eq!([out_of_place(None), out_of_place(Some("[]"))], [false, false]);
    }

    #[test]
    fn supersampled_rules_reach_as_far_past_a_fill_in_samples_as_the_viewer_does_in_pixels() {
        // Acrobat on 3 × 3 samples a pixel: its 0.01 px overlap is 0.03 samples.
        let acrobat = AdobeRules::new(AcrobatPrefs::default());
        let on_samples = Supersampled {
            inner: &acrobat,
            factor: 3.0,
        };

        let overlap = on_samples.fill_overlap();

        assert!((overlap - 0.03).abs() < 1e-12, "{overlap}");
        // Smoke: PDFium's fills reach no further on samples than on pixels.
        let pdfium = PdfiumRules::new();
        let pdfium_on_samples = Supersampled {
            inner: &pdfium,
            factor: 3.0,
        };
        assert_eq!(pdfium_on_samples.fill_overlap(), 0.0);
    }

    #[test]
    fn a_hairline_on_a_pixel_boundary_covers_the_pixel_after_it() {
        // Width 0 on boundary 5: both edges close up on 5, so the line takes pixel 5.
        assert_eq!(adjusted_edges(5.0, 0.0), (5.0, 6.0));
        // Width 0 inside pixel 4: that pixel.
        assert_eq!(adjusted_edges(4.7, 0.0), (4.0, 5.0));
        // Smoke: a 2 px stroke centred on boundary 5 keeps its edges on 4 and 6.
        assert_eq!(adjusted_edges(5.0, 2.0), (4.0, 6.0));
    }

    /// For each point of the polyline through `points` (closed with `h` when `close` is set):
    /// whether a vertical segment runs through it, and whether a horizontal one does.
    fn marks(points: &[(f64, f64)], close: bool) -> (Vec<bool>, Vec<bool>) {
        axis_coordinates(&polyline(points, close))
    }

    #[test]
    fn a_segment_runs_along_an_axis_only_within_a_billionth_of_a_pixel() {
        // A horizontal line, a vertical one, a diagonal and a dot that goes nowhere.
        assert_eq!(
            marks(&[(10.2, 4.7), (30.9, 4.7)], false),
            (vec![false, false], vec![true, true])
        );
        assert_eq!(
            marks(&[(4.7, 10.2), (4.7, 30.9)], false),
            (vec![true, true], vec![false, false])
        );
        assert_eq!(
            marks(&[(10.2, 4.7), (30.9, 20.3)], false),
            (vec![false, false], vec![false, false])
        );
        assert_eq!(
            marks(&[(10.2, 4.7), (10.2, 4.7)], false),
            (vec![false, false], vec![false, false])
        );
        // A billionth across is off the axis: neither vertical nor horizontal.
        assert_eq!(
            marks(&[(0.0, 0.0), (1e-9, 10.0)], false),
            (vec![false, false], vec![false, false])
        );
        assert_eq!(
            marks(&[(0.0, 0.0), (10.0, 1e-9)], false),
            (vec![false, false], vec![false, false])
        );
        // A billionth along it is a segment on the axis.
        assert_eq!(
            marks(&[(5.0, 0.0), (5.0, 1e-9)], false),
            (vec![true, true], vec![false, false])
        );
        assert_eq!(
            marks(&[(0.0, 5.0), (1e-9, 5.0)], false),
            (vec![false, false], vec![true, true])
        );
        // Smoke: `h` marks the side back to the start, here a right triangle's vertical leg.
        assert_eq!(
            marks(&[(0.0, 0.0), (10.0, 10.0), (0.0, 10.0)], true),
            (vec![true, false, true], vec![false, true, true])
        );
    }

    #[test]
    fn stroke_adjustment_moves_each_corner_of_a_polyline_on_the_axes_its_segments_run_along() {
        // A 0.6 px stroke right along y 4.7 from x 10.2, then down x 30.9 to y 20.3. Column
        // 30.9 straddles pixels 30 and 31, so the stroke is 2 px wide: x 30.9 moves to 31, the
        // middle of 30 .. 32, and y 4.7 to 5, the middle of 4 .. 6. The ends along the
        // segments, x 10.2 and y 20.3, keep their place.
        let mut path = polyline(&[(10.2, 4.7), (30.9, 4.7), (30.9, 20.3)], false);
        let mut stroke = device_stroke(0.6, 1.5);

        adjust_only().stroke(&mut path, &mut stroke);

        assert_eq!(path, polyline(&[(10.2, 5.0), (31.0, 5.0), (31.0, 20.3)], false));
        assert_eq!(stroke.width, 2.0);
        // Smoke: either segment alone is 1 px, centred in the pixel it falls in.
        let mut across = horizontal(4.7);
        let mut across_stroke = device_stroke(0.6, 1.5);
        adjust_only().stroke(&mut across, &mut across_stroke);
        assert_eq!(
            (across, across_stroke.width),
            (polyline(&[(10.2, 4.5), (30.9, 4.5)], false), 1.0)
        );
        let mut down = polyline(&[(4.7, 10.2), (4.7, 30.9)], false);
        let mut down_stroke = device_stroke(0.6, 1.5);
        adjust_only().stroke(&mut down, &mut down_stroke);
        assert_eq!(
            (down, down_stroke.width),
            (polyline(&[(4.5, 10.2), (4.5, 30.9)], false), 1.0)
        );
    }

    #[test]
    fn pdfium_keeps_a_dash_cycle_of_a_tenth_of_a_pixel_and_a_dash_of_a_millionth() {
        // A cycle of exactly 0.1 px (0.05 on, 0.05 off), and a dash of exactly a millionth.
        let mut tenth = DeviceStroke {
            dashes: vec![0.05, 0.05],
            dash_offset: 0.02,
            ..device_stroke(1.0, 1.0)
        };
        let mut millionth = DeviceStroke {
            dashes: vec![1e-6, 3.0],
            ..device_stroke(1.0, 1.0)
        };

        collapse_dashes(&mut tenth);
        collapse_dashes(&mut millionth);

        assert_eq!((tenth.dashes, tenth.dash_offset), (vec![0.05, 0.05], 0.02));
        assert_eq!(millionth.dashes, [1e-6, 3.0]);
        // Smoke: a hair under either, the cycle is solid and the dash becomes 0.1 px.
        let mut shorter = DeviceStroke {
            dashes: vec![0.05, 0.049_999],
            dash_offset: 0.02,
            ..device_stroke(1.0, 1.0)
        };
        let mut thinner = DeviceStroke {
            dashes: vec![0.9e-6, 3.0],
            ..device_stroke(1.0, 1.0)
        };
        collapse_dashes(&mut shorter);
        collapse_dashes(&mut thinner);
        assert_eq!((shorter.dashes, shorter.dash_offset), (vec![], 0.0));
        assert_eq!(thinner.dashes, [0.1, 3.0]);
    }

    #[test]
    fn pdfium_takes_a_path_for_a_rectangle_only_when_its_corners_and_sides_are_on_its_bounds() {
        // Closed paths over 0 .. 10 × 0 .. 10 unless said: a bowtie through the four corners;
        // two bowties a billionth tall and a billionth wide; a triangle with a point midway up
        // its side; four corners whose last is a billionth right of the left edge, and four whose
        // last is a billionth left of the right edge (over -10 .. 0); a flat rectangle without
        // height.
        let closed: [&[(f64, f64)]; 7] = [
            &[(0.0, 0.0), (10.0, 10.0), (10.0, 0.0), (0.0, 10.0)],
            &[(0.0, 0.0), (10.0, 1e-9), (10.0, 0.0), (0.0, 1e-9)],
            &[(0.0, 0.0), (1e-9, 10.0), (0.0, 10.0), (1e-9, 0.0)],
            &[(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (10.0, 10.0)],
            &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (1e-9, 10.0)],
            &[(0.0, 0.0), (-10.0, 0.0), (-10.0, 10.0), (-1e-9, 10.0)],
            &[(0.0, 0.0), (10.0, 0.0), (10.0, 0.0), (0.0, 0.0)],
        ];
        // Five points, left open, the last 6e-10 right of and 8e-10 above the first: exactly a
        // billionth from it, so it is not back at the start.
        let short = polyline(
            &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (6e-10, 8e-10)],
            false,
        );

        let rects = closed.map(|points| axis_rect(&polyline(points, true)));

        assert_eq!(rects, [None; 7]);
        assert_eq!(axis_rect(&short), None);
        // Smoke: a rectangle a billionth tall is one, and so are five points back on the first.
        let thin = polyline(&[(0.0, 0.0), (10.0, 0.0), (10.0, 1e-9), (0.0, 1e-9)], true);
        assert_eq!(axis_rect(&thin), Some(Rect::new(0.0, 0.0, 10.0, 1e-9)));
        let back = polyline(
            &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)],
            false,
        );
        assert_eq!(axis_rect(&back), Some(Rect::new(0.0, 0.0, 10.0, 10.0)));
    }

    #[test]
    fn a_path_back_on_a_corner_it_already_visited_is_not_a_rectangle() {
        // `10 10 m 90 10 l 10 10 l 10 90 l h`: every point is a corner of the 80 x 80 bounds and
        // every side lies along an axis, but it goes out and back twice and encloses nothing.
        // PDFium leaves it unpainted, so the rectangle rule must not cover it.
        let back_and_forth = polyline(&[(10.0, 10.0), (90.0, 10.0), (10.0, 10.0), (10.0, 90.0)], true);

        // Five points back on the first, but over a corner already visited: (90, 10) twice.
        let five = polyline(
            &[
                (10.0, 10.0),
                (90.0, 10.0),
                (90.0, 90.0),
                (90.0, 10.0),
                (10.0, 10.0),
            ],
            false,
        );

        assert_eq!([axis_rect(&back_and_forth), axis_rect(&five)], [None, None]);
        // Smoke: the same corners taken round the rectangle are one.
        let round = polyline(&[(10.0, 10.0), (90.0, 10.0), (90.0, 90.0), (10.0, 90.0)], true);
        assert_eq!(axis_rect(&round), Some(Rect::new(10.0, 10.0, 90.0, 90.0)));
    }

    #[test]
    fn pdfium_keeps_the_transform_of_an_image_without_samples_or_off_the_axes() {
        // A 4 × 2 image drawn 10.5 × 5.25 px from (3.3, 20.6), upside down.
        let drawn = Affine::new([2.625, 0.0, 0.0, -2.625, 3.3, 25.85]);
        // The same, sheared across; and turned a quarter, then sheared down.
        let sheared = Affine::new([2.625, 0.0, 0.5, -2.625, 3.3, 25.85]);
        let turned_sheared = Affine::new([0.0, 2.625, 2.625, 0.5, 3.3, 20.6]);
        let pdfium = PdfiumRules::new();

        let kept = [
            pdfium.image(drawn, 0, 2),
            pdfium.image(drawn, 4, 0),
            pdfium.image(sheared, 4, 2),
            pdfium.image(turned_sheared, 4, 2),
        ];

        assert_eq!(kept, [drawn, drawn, sheared, turned_sheared]);
        // Smoke: with its samples and on the axes, it is placed on whole pixels.
        assert_eq!(
            pdfium.image(drawn, 4, 2),
            Affine::new([2.75, 0.0, 0.0, -3.0, 3.0, 26.0])
        );
    }

    #[test]
    fn pdfium_takes_an_image_for_axis_aligned_within_a_billionth_of_its_scale() {
        // A 1 × 1 image a pixel across at (3.3, 20.4), its other terms exactly a billionth:
        // upright (ky, then kx) and turned a quarter (sx, then sy).
        let pdfium = PdfiumRules::new();
        let upright = [
            Affine::new([1.0, 1e-9, 0.0, -1.0, 3.3, 21.4]),
            Affine::new([1.0, 0.0, 1e-9, -1.0, 3.3, 21.4]),
        ];
        let turned = [
            Affine::new([1e-9, 1.0, 1.0, 0.0, 3.3, 20.6]),
            Affine::new([0.0, 1.0, 1.0, 1e-9, 3.3, 20.6]),
        ];
        // 1000 px across: 5e-7 is within a billionth of that scale.
        let large = Affine::new([1000.0, 0.0, 5e-7, -1000.0, 3.3, 1025.85]);

        // Placed on whole pixels, the billionth dropped.
        assert_eq!(
            upright.map(|t| pdfium.image(t, 1, 1)),
            [Affine::new([1.0, 0.0, 0.0, -1.0, 3.0, 21.0]); 2]
        );
        assert_eq!(
            turned.map(|t| pdfium.image(t, 1, 1)),
            [Affine::new([0.0, 1.0, 1.0, 0.0, 3.0, 21.0]); 2]
        );
        assert_eq!(
            pdfium.image(large, 1, 1),
            Affine::new([1000.0, 0.0, 0.0, -1000.0, 3.0, 1026.0])
        );
        // A 4 × 2 image turned a quarter, 5.25 px across and 10.5 down from (3.3, 20.6):
        // 6 px from 3 and 11 px from 20.
        let quarter = Affine::new([0.0, 2.625, 2.625, 0.0, 3.3, 20.6]);
        assert_eq!(
            pdfium.image(quarter, 4, 2),
            Affine::new([0.0, 2.75, 3.0, 0.0, 3.0, 20.0])
        );
        // Smoke: 2e-6 off at that scale is past the tolerance; the image keeps its transform.
        let skewed = Affine::new([1000.0, 0.0, 2e-6, -1000.0, 3.3, 1025.85]);
        assert_eq!(pdfium.image(skewed, 1, 1), skewed);
    }
}
