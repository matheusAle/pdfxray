use crate::rules::{DeviceStroke, in_device};

/// The coverage above which an aliased pixel is painted (pdfxray patch): half of it, as a
/// sample at the pixel's centre would decide.
const ALIASING_THRESHOLD: u8 = 127;
use crate::{Renderer, convert_fill_rule};
use hayro_interpret::{DrawMode, DrawProps, FillRule, Paint, StrokeProps};
use kurbo::{Affine, BezPath, Point, Rect, Shape};

/// A solid-colour fill held back by one call (pdfxray patch).
pub(crate) struct PendingFill {
    path: BezPath,
    props: DrawProps<'static>,
    fill_rule: FillRule,
}

impl Renderer<'_> {
    pub(super) fn set_stroke_properties(&mut self, stroke_props: &StrokeProps, is_text: bool) {
        let stroke = self.stroke_properties(stroke_props, is_text);
        self.ctx.set_stroke(stroke);
    }

    /// The stroke [`Self::set_stroke_properties`] sets, in the units of the current transform.
    fn stroke_properties(&self, stroke_props: &StrokeProps, is_text: bool) -> kurbo::Stroke {
        let threshold = if is_text { 0.25 } else { 1.0 };

        // Best-effort attempt to ensure a line width of at least 1.0, as required by the PDF
        // specification. If we are stroking text, we reduce the threshold as it will otherwise
        // lead to very bold-looking text at low resolutions.
        let min_factor = max_factor(self.ctx.transform());
        let mut line_width = stroke_props.line_width.max(0.01 / min_factor);
        let transformed_width = line_width * min_factor;

        // Only enforce line width if not inside of pattern or type 3 glyph.
        if transformed_width < threshold && !self.inside_pattern && !self.in_type3_glyph {
            line_width /= transformed_width;
            line_width *= threshold;
        }

        kurbo::Stroke {
            width: line_width as f64,
            join: stroke_props.line_join,
            miter_limit: stroke_props.miter_limit as f64,
            start_cap: stroke_props.line_cap,
            end_cap: stroke_props.line_cap,
            dash_pattern: stroke_props.dash_array.iter().map(|n| *n as f64).collect(),
            dash_offset: stroke_props.dash_offset as f64,
        }
    }

    /// Whether `props` draw a shape the rules alias (pdfxray patch): opaque, a solid colour,
    /// normal blending, no soft mask, outside any transparency group.
    fn aliased(&self, props: &DrawProps<'_>) -> bool {
        self.rules().is_some_and(|rules| rules.alias_opaque_paths())
            && self.group_depth == 0
            && props.soft_mask.is_none()
            && props.blend_mode == hayro_interpret::BlendMode::Normal
            && matches!(&props.paint, Paint::Color(c) if c.to_rgba().to_rgba8()[3] == 255)
    }

    /// The fill's overlap (pdfxray patch): `path`, just filled with the current paint and
    /// transform, stroked as wide as the rules' overlap on each side of its edge.
    fn grow_fill(&mut self, path: &BezPath) {
        let Some(rules) = self.rules() else {
            return;
        };
        let overlap = rules.fill_overlap();
        let factor = f64::from(max_factor(self.ctx.transform()));
        if overlap > 0.0 && factor > 0.0 {
            self.ctx.set_stroke(kurbo::Stroke::new(2.0 * overlap / factor));
            self.ctx.stroke_path(path);
        }
    }

    /// A fill that encloses no area, drawn as the rules say (pdfxray patch): a 1 pixel line at
    /// their opacity. False, drawing nothing, for a fill with area or rules that leave it be.
    fn fill_thin(&mut self, path: &BezPath, props: &DrawProps<'_>) -> bool {
        let Some(alpha) = self.rules().and_then(|rules| rules.thin_fill_alpha()) else {
            return false;
        };
        let device = props.transform * path.clone();
        let bounds = device.bounding_box();
        let extent = bounds.width().max(bounds.height());
        if extent <= 0.0 || device.area().abs() > 1e-6 * extent.max(1.0) {
            return false;
        }
        self.thin_line(path, props, alpha)
    }

    /// The stroke hayro-interpret draws in place of a fill whose bounds have no width or no
    /// height (pdf.js issue 4260): a two-point path, 0.001 wide, bevel-joined and butt-capped.
    fn is_fill_stand_in(path: &BezPath, stroke_props: &StrokeProps) -> bool {
        stroke_props.line_width == 0.001
            && stroke_props.line_join == kurbo::Join::Bevel
            && stroke_props.line_cap == kurbo::Cap::Butt
            && stroke_props.dash_array.is_empty()
            && path.elements().len() == 2
    }

    /// `path` stroked one device pixel wide at `alpha` of its paint (pdfxray patch).
    fn thin_line(&mut self, path: &BezPath, props: &DrawProps<'_>, alpha: f32) -> bool {
        let factor = f64::from(max_factor(&props.transform));
        if factor <= 0.0 {
            return false;
        }
        self.apply_draw_props(props);
        let clip_path = self.set_paint(&props.paint, || path.bounding_box(), true);
        if let Some(clip_path) = clip_path.as_ref() {
            self.push_clip_path_inner(clip_path, FillRule::NonZero);
        }
        self.ctx.push_layer(None, None, Some(alpha), None, None);
        self.ctx.set_stroke(kurbo::Stroke::new(1.0 / factor));
        self.ctx.stroke_path(path);
        self.ctx.pop_layer();
        if clip_path.is_some() {
            self.ctx.pop_clip();
        }
        true
    }

    pub(super) fn stroke_path(
        &mut self,
        path: &BezPath,
        props: DrawProps<'_>,
        stroke_props: &StrokeProps,
        is_text: bool,
    ) {
        // pdfxray patch: a fill without area that the interpreter turned into a stroke is drawn
        // as the rules draw such fills.
        if !is_text
            && Self::is_fill_stand_in(path, stroke_props)
            && let Some(alpha) = self.rules().and_then(|rules| rules.thin_fill_alpha())
            && self.thin_line(path, &props, alpha)
        {
            return;
        }
        self.apply_draw_props(&props);
        let mut stroke = self.stroke_properties(stroke_props, is_text);
        // pdfxray patch: the rules place the stroke and set its width and dashes in device
        // space, from the width the PDF asks for; a glyph's outline is left as it is.
        let mut black = false;
        let adjusted = match self.rules() {
            Some(rules) if !is_text => {
                let factor = f64::from(max_factor(&props.transform));
                in_device(path, props.transform, |device| {
                    let mut device_stroke = DeviceStroke {
                        width: f64::from(stroke_props.line_width) * factor,
                        user_width: f64::from(stroke_props.line_width),
                        dashes: stroke.dash_pattern.iter().map(|d| d * factor).collect(),
                        dash_offset: stroke.dash_offset * factor,
                        black: false,
                    };
                    rules.stroke(device, &mut device_stroke);
                    if factor > 0.0 {
                        stroke.width = device_stroke.width / factor;
                        stroke.dash_pattern = device_stroke.dashes.iter().map(|d| d / factor).collect();
                        stroke.dash_offset = device_stroke.dash_offset / factor;
                    }
                    black = device_stroke.black;
                })
            }
            _ => None,
        };
        let path = adjusted.as_ref().unwrap_or(path);
        self.ctx.set_stroke(stroke);

        let clip_path = self.set_paint(&props.paint, || path.bounding_box(), true);
        if black {
            self.ctx.set_paint(vello_cpu::color::palette::css::BLACK);
        }
        if let Some(clip_path) = clip_path.as_ref() {
            self.push_clip_path_inner(clip_path, FillRule::NonZero);
        }
        let aliased = !is_text && self.aliased(&props);
        if aliased {
            self.ctx.set_aliasing_threshold(Some(ALIASING_THRESHOLD));
        }
        self.ctx.stroke_path(path);
        if aliased {
            self.ctx.set_aliasing_threshold(None);
        }
        if clip_path.is_some() {
            self.ctx.pop_clip();
        }
    }

    pub(super) fn fill_path(&mut self, path: &BezPath, props: DrawProps<'_>, fill_rule: FillRule) {
        // pdfxray patch: a solid fill waits for the next call, which tells the rules whether
        // the same path is stroked right after it.
        if self.rules().is_some()
            && props.soft_mask.is_none()
            && let Paint::Color(color) = &props.paint
        {
            self.flush_fill(None);
            self.pending_fill = Some(PendingFill {
                path: path.clone(),
                props: DrawProps {
                    transform: props.transform,
                    paint: Paint::Color(color.clone()),
                    soft_mask: None,
                    blend_mode: props.blend_mode,
                },
                fill_rule,
            });
            return;
        }
        self.paint_fill(path, props, fill_rule, false);
    }

    /// Draws the fill held back by [`Self::fill_path`], if any. `stroke` is the path and
    /// transform of the stroke drawn next, when the next call is a stroke (pdfxray patch).
    pub(crate) fn flush_fill(&mut self, stroke: Option<(&BezPath, Affine)>) {
        let Some(fill) = self.pending_fill.take() else {
            return;
        };
        let stroked = stroke.is_some_and(|(path, transform)| {
            transform == fill.props.transform && path.elements() == fill.path.elements()
        });
        self.paint_fill(&fill.path, fill.props, fill.fill_rule, stroked);
    }

    fn paint_fill(
        &mut self,
        path: &BezPath,
        props: DrawProps<'_>,
        fill_rule: FillRule,
        stroked: bool,
    ) {
        // pdfxray patch: the rules place the fill in device space.
        let adjusted = self.rules().and_then(|rules| {
            in_device(path, props.transform, |device| rules.fill(device, stroked))
        });
        let path = adjusted.as_ref().unwrap_or(path);
        if self.fill_thin(path, &props) {
            return;
        }
        self.ctx.set_fill_rule(convert_fill_rule(fill_rule));
        self.apply_draw_props(&props);

        let clip_path = self.set_paint(&props.paint, || path.bounding_box(), false);
        if let Some(clip_path) = clip_path.as_ref() {
            self.push_clip_path_inner(clip_path, fill_rule);
        }

        let aliased = self.aliased(&props);
        if aliased {
            self.ctx.set_aliasing_threshold(Some(ALIASING_THRESHOLD));
        }
        self.ctx.fill_path(path);
        self.grow_fill(path);
        if aliased {
            self.ctx.set_aliasing_threshold(None);
        }

        if clip_path.is_some() {
            self.ctx.pop_clip();
        }
    }

    pub(super) fn draw_path<'a>(
        &mut self,
        path: &BezPath,
        props: DrawProps<'a>,
        draw_mode: &DrawMode,
    ) {
        match draw_mode {
            DrawMode::Fill(f) => {
                Self::fill_path(self, path, props, *f);
            }
            DrawMode::Stroke(s) => {
                Self::stroke_path(self, path, props, s, false);
            }
            DrawMode::FillAndStroke(f, s) => {
                Self::fill_path(self, path, props.clone(), *f);
                // pdfxray patch: the fill is drawn before its stroke, knowing it is stroked.
                self.flush_fill(Some((path, props.transform)));
                Self::stroke_path(self, path, props, s, false);
            }
            DrawMode::Invisible => {}
        }
    }

    pub(super) fn draw_rect<'a>(
        &mut self,
        rect: &Rect,
        props: DrawProps<'a>,
        draw_mode: &DrawMode,
    ) {
        if self.rules().is_some() {
            // pdfxray patch: a rectangle is a path to the rules.
            return self.draw_path(&rect.to_path(0.1), props, draw_mode);
        }
        match draw_mode {
            DrawMode::Fill(fill_rule) => {
                self.ctx.set_fill_rule(convert_fill_rule(*fill_rule));
                self.apply_draw_props(&props);

                let clip_path = self.set_paint(&props.paint, || *rect, false);
                if let Some(clip_path) = clip_path.as_ref() {
                    self.push_clip_path_inner(clip_path, *fill_rule);
                }

                self.ctx.fill_rect(rect);

                if clip_path.is_some() {
                    self.ctx.pop_clip();
                }
            }
            DrawMode::Stroke(s) => {
                let path = rect.to_path(0.1);
                Self::stroke_path(self, &path, props, s, false);
            }
            DrawMode::FillAndStroke(fill_rule, stroke_props) => {
                self.draw_rect(rect, props.clone(), &DrawMode::Fill(*fill_rule));
                let path = rect.to_path(0.1);
                Self::stroke_path(self, &path, props, stroke_props, false);
            }
            DrawMode::Invisible => {}
        }
    }
}

pub(crate) fn max_factor(transform: &Affine) -> f32 {
    let scale_skew_transform = {
        let c = transform.as_coeffs();
        Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
    };

    let x_advance = scale_skew_transform * Point::new(1.0, 0.0);
    let y_advance = scale_skew_transform * Point::new(0.0, 1.0);

    x_advance
        .to_vec2()
        .length()
        .max(y_advance.to_vec2().length()) as f32
}
