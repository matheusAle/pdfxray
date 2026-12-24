//! The path builder: the current path in user space, as path-construction operators extend it,
//! and the clip a `W`/`W*` makes of it when the path ends.
//!
//! The path is held as a `kurbo` path so curve bounds are exact; only page-space boxes leave
//! this module.

use kurbo::{Affine, BezPath, PathEl, Point as KPoint, Shape};

use super::geom::from_kurbo;
use crate::{Matrix, Rect};

/// The current path and the pending clip.
#[derive(Default)]
pub(super) struct PathBuilder {
    path: BezPath,
    /// Current point, for `v`.
    last: KPoint,
    /// Start of the current subpath, where `h` returns.
    start: KPoint,
    /// A `W`/`W*` waits for the path-painting operator that ends the path.
    clip_pending: bool,
}

impl PathBuilder {
    /// Applies a path-construction operator (`m l c v y h re`) with numeric operands `v`.
    /// Operators without enough operands, or that need a current point and have none, are
    /// ignored, as the engine ignores them.
    pub(super) fn construct(&mut self, operator: &str, v: &[f64]) {
        let pt = |i: usize| {
            KPoint::new(
                v.get(i).copied().unwrap_or(0.0),
                v.get(i + 1).copied().unwrap_or(0.0),
            )
        };
        let started = !self.path.elements().is_empty();
        match operator {
            "m" if v.len() >= 2 => {
                self.path.move_to(pt(0));
                self.last = pt(0);
                self.start = pt(0);
            }
            "l" if v.len() >= 2 && started => {
                self.path.line_to(pt(0));
                self.last = pt(0);
            }
            "c" if v.len() >= 6 && started => {
                self.path.curve_to(pt(0), pt(2), pt(4));
                self.last = pt(4);
            }
            "v" if v.len() >= 4 && started => {
                self.path.curve_to(self.last, pt(0), pt(2));
                self.last = pt(2);
            }
            "y" if v.len() >= 4 && started => {
                self.path.curve_to(pt(0), pt(2), pt(2));
                self.last = pt(2);
            }
            "h" => self.close_subpath(),
            "re" if v.len() >= 4 => {
                let (left, bottom, width, height) = (v[0], v[1], v[2], v[3]);
                self.path.move_to((left, bottom));
                self.path.line_to((left + width, bottom));
                self.path.line_to((left + width, bottom + height));
                self.path.line_to((left, bottom + height));
                self.path.close_path();
                self.last = KPoint::new(left, bottom);
                self.start = KPoint::new(left, bottom);
            }
            _ => {}
        }
    }

    /// Closes the current subpath unless it is empty or already closed (`h`, and the closing
    /// half of `s`, `b`, `b*`).
    pub(super) fn close_subpath(&mut self) {
        let elements = self.path.elements();
        if !elements.is_empty() && elements.last() != Some(&PathEl::ClosePath) {
            self.path.close_path();
            self.last = self.start;
        }
    }

    /// `W` / `W*`: the path clips once it ends.
    pub(super) fn clip(&mut self) {
        self.clip_pending = true;
    }

    /// Ends the path (a path-painting operator or `n`). Returns the page-space box of the clip
    /// it makes under `ctm`, when a `W`/`W*` was pending, the path is not empty and its box is
    /// finite.
    pub(super) fn end(&mut self, ctm: Matrix) -> Option<Rect> {
        let clips = std::mem::take(&mut self.clip_pending) && !self.path.elements().is_empty();
        let clip = if clips {
            // The path is discarded below, so it is moved to page space in place.
            self.path.apply_affine(Affine::new(ctm.to_array()));
            from_kurbo(self.path.bounding_box())
        } else {
            None
        };
        self.path.truncate(0);
        clip
    }

    /// Starts a Form `XObject`'s stream with no path and no pending clip.
    pub(super) fn reset(&mut self) {
        self.path.truncate(0);
        self.clip_pending = false;
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_clipping_rectangle_ends_as_its_page_space_box() {
        let mut path = PathBuilder::default();
        path.construct("re", &[10.0, 20.0, 30.0, 40.0]);
        path.clip();

        let clip = path.end(Matrix::from([2.0, 0.0, 0.0, 2.0, 5.0, 0.0]));

        assert_eq!(clip, Some(Rect::new(25.0, 40.0, 85.0, 120.0)));
        // smoke: the path is gone and the clip was consumed
        assert_eq!(path.end(Matrix::IDENTITY), None);
    }

    #[test]
    fn a_curve_clip_is_bounded_by_its_extrema_and_lines_need_a_current_point() {
        let mut path = PathBuilder::default();
        path.construct("l", &[50.0, 50.0]);
        path.construct("m", &[0.0, 0.0]);
        path.construct("c", &[0.0, 10.0, 10.0, 10.0, 10.0, 0.0]);
        path.construct("h", &[]);
        path.clip();

        let clip = path.end(Matrix::IDENTITY);

        assert_eq!(clip, Some(Rect::new(0.0, 0.0, 10.0, 7.5)));
        // smoke: without `W` a path makes no clip
        path.construct("re", &[0.0, 0.0, 1.0, 1.0]);
        assert_eq!(path.end(Matrix::IDENTITY), None);
    }

    #[test]
    fn reset_drops_the_path_and_a_pending_clip() {
        let mut path = PathBuilder::default();
        path.construct("re", &[0.0, 0.0, 5.0, 5.0]);
        path.clip();

        path.reset();
        path.construct("m", &[1.0, 1.0]);
        path.construct("l", &[2.0, 3.0]);

        assert_eq!(
            path.end(Matrix::IDENTITY),
            None,
            "the clip did not survive the reset"
        );
        // smoke: a new clip after the reset works
        path.construct("re", &[1.0, 1.0, 1.0, 1.0]);
        path.clip();
        assert_eq!(path.end(Matrix::IDENTITY), Some(Rect::new(1.0, 1.0, 2.0, 2.0)));
    }

    /// The clip box of `ops` applied to a fresh builder, rounded to 1e-6 so a curve extremum
    /// computed by root finding compares as the exact value it approximates.
    fn clip_of(ops: &[(&str, &[f64])]) -> Option<[f64; 4]> {
        let mut path = PathBuilder::default();
        for (operator, operands) in ops {
            path.construct(operator, operands);
        }
        path.clip();
        let round = |v: f64| (v * 1e6).round() / 1e6;
        path.end(Matrix::IDENTITY)
            .map(|r| [round(r.x0), round(r.y0), round(r.x1), round(r.y1)])
    }

    #[test]
    fn v_starts_its_curve_at_the_point_m_l_or_h_left() {
        // Every case ends with `9 15 0 15 v`: from the current point P the curve is
        // (P, P, (9, 15), (0, 15)). With P = (0, 5) it is monotone in y and bulges right to
        // x = 4 (27 t^2 (1 - t) peaks at t = 2/3); any other P gives another box.
        let curve: &[f64] = &[9.0, 15.0, 0.0, 15.0];

        let after_m = clip_of(&[("m", &[0.0, 5.0]), ("v", curve)]);
        let after_l = clip_of(&[("m", &[0.0, 0.0]), ("l", &[0.0, 5.0]), ("v", curve)]);
        // `h` returns to the subpath start (0, 5), not to the last point (-10, 5).
        let after_h = clip_of(&[("m", &[0.0, 5.0]), ("l", &[-10.0, 5.0]), ("h", &[]), ("v", curve)]);

        assert_eq!(
            [after_m, after_l, after_h],
            [
                Some([0.0, 5.0, 4.0, 15.0]),
                Some([0.0, 0.0, 4.0, 15.0]),
                Some([-10.0, 5.0, 4.0, 15.0]),
            ]
        );
        // Smoke: `h` on an empty path, or twice in a row, adds nothing.
        assert_eq!(
            clip_of(&[
                ("h", &[]),
                ("m", &[0.0, 5.0]),
                ("h", &[]),
                ("h", &[]),
                ("v", curve)
            ]),
            Some([0.0, 5.0, 4.0, 15.0])
        );
    }

    #[test]
    fn curves_need_all_their_operands_and_a_current_point() {
        // Before `m` there is no current point: full `c`, `v` and `y` are ignored. After it,
        // short ones are ignored too; the closing `y` has exactly its four operands and runs
        // straight to (30, 10).
        let full: &[f64] = &[0.0, 0.0, 30.0, 10.0, 30.0, 10.0];
        let short: &[f64] = &[50.0, 50.0];

        let clip = clip_of(&[
            ("c", full),
            ("v", &full[2..]),
            ("y", &full[2..]),
            ("m", &[0.0, 0.0]),
            ("c", short),
            ("v", short),
            ("y", short),
            ("y", &[30.0, 10.0, 30.0, 10.0]),
        ]);

        assert_eq!(clip, Some([0.0, 0.0, 30.0, 10.0]));
        // Smoke: a full `c` after `m` is a curve; its first control point is its first
        // operand pair (0, 0), so this one is the straight line to (30, 10).
        assert_eq!(
            clip_of(&[("m", &[0.0, 0.0]), ("c", full)]),
            Some([0.0, 0.0, 30.0, 10.0])
        );
    }

    #[test]
    fn ending_or_resetting_a_path_forgets_its_points() {
        // A path ended by a painting operator (no `W`) leaves nothing behind for the next one.
        let mut ended = PathBuilder::default();
        ended.construct("m", &[10.0, 10.0]);
        ended.construct("l", &[20.0, 20.0]);
        let unclipped = ended.end(Matrix::IDENTITY);
        ended.construct("re", &[50.0, 50.0, 10.0, 10.0]);
        ended.clip();
        let after_end = ended.end(Matrix::IDENTITY);
        // A form starts from an empty path even when the invoker left one under construction:
        // there is no current point, so a lone `l` is ignored.
        let mut reset = PathBuilder::default();
        reset.construct("re", &[0.0, 0.0, 5.0, 5.0]);
        reset.reset();
        reset.construct("l", &[9.0, 9.0]);
        reset.construct("re", &[10.0, 10.0, 1.0, 1.0]);
        reset.clip();
        let after_reset = reset.end(Matrix::IDENTITY);

        assert_eq!(
            (unclipped, after_end, after_reset),
            (
                None,
                Some(Rect::new(50.0, 50.0, 60.0, 60.0)),
                Some(Rect::new(10.0, 10.0, 11.0, 11.0))
            )
        );
        // Smoke: after `end` there is no current point, so a lone `l` is ignored.
        ended.construct("l", &[99.0, 99.0]);
        ended.construct("re", &[1.0, 1.0, 1.0, 1.0]);
        ended.clip();
        assert_eq!(ended.end(Matrix::IDENTITY), Some(Rect::new(1.0, 1.0, 2.0, 2.0)));
    }
}
