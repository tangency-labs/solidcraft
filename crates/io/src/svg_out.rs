//! Writing a sketch as an SVG drawing: millimetres (or centimetres or inches) at 1:1.
//!
//! The file's `width` and `height` carry the unit and its `viewBox` is the same size without one,
//! so one user unit is one unit of length and the drawing opens at its real size in a program that
//! reads the physical size (a CNC router's software, a laser cutter's, a drawing program). The
//! drawing's lower left corner is the origin, the Y axis points down as SVG wants (so the picture
//! is the sketch as it looks on screen), and a closed profile is one `<path>` ending in `Z` with
//! its holes as further sub-paths, so the receiving program sees a closed contour.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::fmt::Write as _;

use cad_values::{Loop2, Seg2, Vec2};
use solidcraft_geom::prelude::*;

use crate::{IoError, Result};

/// The distance within which a curve drawn as a polyline follows the curve, in the sketch's
/// millimetres. The same sampling the DXF writer uses for free-form curves.
const FLATTEN_TOL: f64 = 0.01;

/// A line this thin (as a share of a millimetre) is drawn so a viewer shows it.
const STROKE_MM: f64 = 0.1;

/// One thing in the drawing, in the sketch's own millimetres with Y up.
#[derive(Clone, Debug)]
pub enum SvgShape<'a> {
    /// A straight line.
    Line(Vec2, Vec2),
    /// A full circle: centre, radius.
    Circle(Vec2, f64),
    /// A counter-clockwise arc about `c` from `a` to `b`; the same point twice is a full circle.
    Arc {
        /// The centre.
        c: Vec2,
        /// Where the arc starts.
        a: Vec2,
        /// Where the arc ends.
        b: Vec2,
    },
    /// One curve's exact pieces end to end (an ellipse, a conic or a spline), closed with `Z`
    /// when it ends where it starts. Cubic pieces are written as SVG cubics, parabolas as
    /// quadratics and elliptic conics as elliptical arcs; only what SVG has no exact form for (a
    /// hyperbola, a Bézier above cubic) is drawn as lines.
    Curve(Vec<Seg2>),
    /// A closed profile: the outline and the holes cut out of it.
    Region {
        /// The outline.
        outer: &'a Loop2,
        /// The holes.
        holes: Vec<&'a Loop2>,
    },
}

/// The units a drawing is written in: the suffix of `width` and `height` and how many of them are
/// in a millimetre. `None` for a unit SVG has no name for.
pub fn svg_unit(name: &str) -> Option<(&'static str, f64)> {
    match name.to_ascii_lowercase().as_str() {
        "mm" => Some(("mm", 1.0)),
        "cm" => Some(("cm", 0.1)),
        "in" | "inch" => Some(("in", 1.0 / 25.4)),
        _ => None,
    }
}

/// The corners of the box round what is drawn.
struct Bounds {
    min: Vec2,
    max: Vec2,
    any: bool,
}

impl Bounds {
    fn new() -> Self {
        Bounds { min: Vec2::new(f64::MAX, f64::MAX), max: Vec2::new(f64::MIN, f64::MIN), any: false }
    }

    fn add(&mut self, p: Vec2) {
        self.min = Vec2::new(self.min.x.min(p.x), self.min.y.min(p.y));
        self.max = Vec2::new(self.max.x.max(p.x), self.max.y.max(p.y));
        self.any = true;
    }

    /// An arc's ends and each of the compass points it passes through.
    fn add_arc(&mut self, c: Vec2, r: f64, start: f64, sweep: f64) {
        self.add(c + Vec2::from_angle(start) * r);
        self.add(c + Vec2::from_angle(start + sweep) * r);
        for k in 0..4 {
            let at = f64::from(k) * FRAC_PI_2;
            if (at - start).rem_euclid(TAU) <= sweep {
                self.add(c + Vec2::from_angle(at) * r);
            }
        }
    }

    fn add_loop(&mut self, lp: &Loop2) {
        self.add_segs(&lp.segs);
    }

    fn add_segs(&mut self, segs: &[Seg2]) {
        for s in segs {
            match *s {
                Seg2::Line { a, b } => {
                    self.add(a);
                    self.add(b);
                }
                Seg2::Arc { center, radius, start, sweep } => {
                    if sweep >= 0.0 {
                        self.add_arc(center, radius, start, sweep);
                    } else {
                        self.add_arc(center, radius, start + sweep, -sweep);
                    }
                }
                _ => s.polyline(FLATTEN_TOL).into_iter().for_each(|p| self.add(p)),
            }
        }
    }
}

/// The start angle and counter-clockwise sweep of the arc about `c` from `a` to `b`; the same
/// point twice is a full turn.
fn arc_angles(c: Vec2, a: Vec2, b: Vec2) -> (f64, f64) {
    let start = (a - c).angle();
    let sweep = ((b - c).angle() - start).rem_euclid(TAU);
    (start, if sweep < 1e-12 { TAU } else { sweep })
}

/// A number with at most four decimals and no trailing zeros; `-0` is `0`.
fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".to_string() } else { s.to_string() }
}

/// Where a sketch point lands on the page: from the drawing's lower left, Y flipped, in the unit.
struct Page {
    left: f64,
    top: f64,
    k: f64,
}

impl Page {
    fn xy(&self, p: Vec2) -> String {
        format!("{} {}", num((p.x - self.left) * self.k), num((self.top - p.y) * self.k))
    }

    fn len(&self, v: f64) -> String {
        num(v * self.k)
    }

    /// An arc's `A` command to `to`; SVG's sweep flag is 1 for clockwise on the page, which is a
    /// clockwise turn here too once Y is flipped, so a counter-clockwise sketch arc is 0.
    fn arc_to(&self, r: f64, sweep: f64, to: Vec2) -> String {
        let large = u8::from(sweep.abs() > PI);
        let flag = u8::from(sweep < 0.0);
        format!("A{r} {r} 0 {large} {flag} {to}", r = self.len(r), to = self.xy(to))
    }

    /// One closed loop as sub-path data.
    fn loop_d(&self, lp: &Loop2) -> String {
        let mut d = self.segs_d(&lp.segs);
        if !d.is_empty() {
            d.push('Z');
        }
        d
    }

    /// Pieces end to end as sub-path data: a move to the first piece's start, then each piece.
    fn segs_d(&self, segs: &[Seg2]) -> String {
        let mut d = String::new();
        if let Some(first) = segs.first() {
            let _ = write!(d, "M{}", self.xy(first.start()));
        }
        for s in segs {
            self.piece_d(s, &mut d);
        }
        d
    }

    /// One piece from its start (where the path already is) to its end, exactly where SVG has a
    /// form for it: lines, circular arcs, cubics, parabolas (`Q`) and elliptic conics (`A`).
    fn piece_d(&self, s: &Seg2, d: &mut String) {
        match *s {
            Seg2::Line { b, .. } => {
                let _ = write!(d, "L{}", self.xy(b));
            }
            Seg2::Arc { center, radius, start, sweep } => {
                if (sweep.abs() - TAU).abs() < 1e-9 {
                    // A full circle is two half turns: SVG cannot draw one from a point to itself.
                    let way = if sweep >= 0.0 { PI } else { -PI };
                    let mid = center + Vec2::from_angle(start + way) * radius;
                    let _ = write!(d, "{}{}", self.arc_to(radius, way, mid), self.arc_to(radius, way, start_point(center, radius, start)));
                } else {
                    let end = center + Vec2::from_angle(start + sweep) * radius;
                    let _ = write!(d, "{}", self.arc_to(radius, sweep, end));
                }
            }
            Seg2::Cubic { p1, p2, p3, .. } => {
                let _ = write!(d, "C{} {} {}", self.xy(p1), self.xy(p2), self.xy(p3));
            }
            Seg2::Conic { apex, b, w, .. } if w == 1.0 => {
                let _ = write!(d, "Q{} {}", self.xy(apex), self.xy(b));
            }
            _ => match self.elliptic_arc(s) {
                Some(arc) => d.push_str(&arc),
                None => {
                    for p in s.polyline(FLATTEN_TOL).into_iter().skip(1) {
                        let _ = write!(d, "L{}", self.xy(p));
                    }
                }
            },
        }
    }

    /// An elliptic conic piece as an `A` command to its end. A rational quadratic with weight
    /// `w < 1` is the arc `centre + U cos t + V sin t`, `t` from `-acos w` to `acos w`, with
    /// `centre = m - (apex - m) w²/(1 - w²)` (`m` the chord's midpoint), `U = (m - centre)/w` and
    /// `V = (b - m)/sin(acos w)`; SVG wants that ellipse's semi-axes and the turn of its first
    /// axis, which come from the conjugate pair `U`, `V`. None for anything else.
    fn elliptic_arc(&self, s: &Seg2) -> Option<String> {
        let Seg2::Conic { a, apex, b, w } = *s else { return None };
        if !(w > 1e-9 && w < 1.0 - 1e-9) {
            return None;
        }
        let m = (a + b) * 0.5;
        let centre = m - (apex - m) * (w * w / (1.0 - w * w));
        let half = w.acos();
        let (u, v) = ((m - centre) * (1.0 / w), (b - m) * (1.0 / half.sin()));
        // The semi-axes are the singular values of [U V]: r² = (p ± sqrt(p² - 4q²)) / 2.
        let (p, q) = (u.len2() + v.len2(), u.cross(v));
        let root = (p * p - 4.0 * q * q).max(0.0).sqrt();
        let (rx, ry) = (((p + root) * 0.5).sqrt(), ((p - root) * 0.5).max(0.0).sqrt());
        // The longest radius `U cos t + V sin t` is at tan 2t = 2 U.V / (|U|² - |V|²).
        let t = 0.5 * (2.0 * u.dot(v)).atan2(u.len2() - v.len2());
        let axis = u * t.cos() + v * t.sin();
        if !(centre.is_finite() && rx.is_finite() && ry > 1e-12 * rx && axis.len2() > 0.0 && q != 0.0) {
            return None;
        }
        // The page's Y points down, so the axis's turn changes sign, and a counter-clockwise arc
        // here (U x V > 0: t grows counter-clockwise) has SVG's sweep flag 0, as in `arc_to`. The
        // arc turns 2 acos w < half a turn, so it is never SVG's large arc.
        let rotation = -axis.angle().to_degrees();
        Some(format!("A{} {} {} 0 {} {}", self.len(rx), self.len(ry), num(rotation), u8::from(q < 0.0), self.xy(b)))
    }
}

fn start_point(center: Vec2, radius: f64, start: f64) -> Vec2 {
    center + Vec2::from_angle(start) * radius
}

/// The shapes as an SVG document in `unit` (`per_mm` of them in a millimetre, from [`svg_unit`]).
/// Refused when there is nothing to draw, when a number is not finite, or when the drawing has no
/// width or no height (an SVG of zero size draws nothing).
pub fn write_svg(shapes: &[SvgShape<'_>], unit: &str, per_mm: f64) -> Result<String> {
    let mut b = Bounds::new();
    for shape in shapes {
        match shape {
            SvgShape::Line(p, q) => {
                b.add(*p);
                b.add(*q);
            }
            SvgShape::Circle(c, r) => {
                b.add(*c + Vec2::new(*r, *r));
                b.add(*c - Vec2::new(*r, *r));
            }
            SvgShape::Arc { c, a, b: end } => {
                let (start, sweep) = arc_angles(*c, *a, *end);
                b.add_arc(*c, c.dist(*a), start, sweep);
            }
            SvgShape::Curve(segs) => b.add_segs(segs),
            SvgShape::Region { outer, holes } => {
                b.add_loop(outer);
                holes.iter().for_each(|h| b.add_loop(h));
            }
        }
    }
    if !b.any {
        return Err(IoError::Invalid("nothing to export: the sketch has no visible curves".into()));
    }
    let (w, h) = ((b.max.x - b.min.x) * per_mm, (b.max.y - b.min.y) * per_mm);
    if !(w.is_finite() && h.is_finite() && per_mm.is_finite() && per_mm > 0.0) {
        return Err(IoError::Invalid("the sketch has a coordinate that is not a finite number".into()));
    }
    if w <= 0.0 || h <= 0.0 {
        return Err(IoError::Invalid("the visible curves have no width or no height, so the SVG would have no size".into()));
    }
    let page = Page { left: b.min.x, top: b.max.y, k: per_mm };
    let (ws, hs) = (num(w), num(h));
    let mut out = String::new();
    let _ = writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(out, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{ws}{unit}\" height=\"{hs}{unit}\" viewBox=\"0 0 {ws} {hs}\">");
    let _ = writeln!(out, "<g fill=\"none\" stroke=\"#000000\" stroke-width=\"{}\">", page.len(STROKE_MM));
    for shape in shapes {
        match shape {
            SvgShape::Line(p, q) => {
                let _ = writeln!(out, "<path d=\"M{}L{}\"/>", page.xy(*p), page.xy(*q));
            }
            SvgShape::Circle(c, r) => {
                let _ = writeln!(
                    out,
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"/>",
                    num((c.x - page.left) * page.k),
                    num((page.top - c.y) * page.k),
                    page.len(*r)
                );
            }
            SvgShape::Arc { c, a, b: end } => {
                let (start, sweep) = arc_angles(*c, *a, *end);
                let r = c.dist(*a);
                if (sweep - TAU).abs() < 1e-9 {
                    let _ = writeln!(
                        out,
                        "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"/>",
                        num((c.x - page.left) * page.k),
                        num((page.top - c.y) * page.k),
                        page.len(r)
                    );
                } else {
                    let _ = writeln!(out, "<path d=\"M{}{}\"/>", page.xy(*a), page.arc_to(r, sweep, *c + Vec2::from_angle(start + sweep) * r));
                }
            }
            SvgShape::Curve(segs) => {
                let mut d = page.segs_d(segs);
                let closed =
                    segs.first().zip(segs.last()).is_some_and(|(first, last)| first.start().dist(last.end()) <= 1e-9 * (1.0 + first.start().len()));
                if closed && !d.is_empty() {
                    d.push('Z');
                }
                if !d.is_empty() {
                    let _ = writeln!(out, "<path d=\"{d}\"/>");
                }
            }
            SvgShape::Region { outer, holes } => {
                let mut d = page.loop_d(outer);
                for hole in holes {
                    d.push_str(&page.loop_d(hole));
                }
                let _ = writeln!(out, "<path d=\"{d}\"/>");
            }
        }
    }
    let _ = writeln!(out, "</g>");
    let _ = writeln!(out, "</svg>");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Loop2 {
        let c = [Vec2::new(0.0, 0.0), Vec2::new(w, 0.0), Vec2::new(w, h), Vec2::new(0.0, h)];
        Loop2 { segs: (0..4).map(|i| Seg2::Line { a: c[i], b: c[(i + 1) % 4] }).collect() }
    }

    #[test]
    fn a_rectangle_is_one_closed_path_at_its_size_in_millimetres() {
        let outer = rect(30.0, 20.0);
        let svg = write_svg(&[SvgShape::Region { outer: &outer, holes: vec![] }], "mm", 1.0).unwrap();
        assert!(svg.contains("width=\"30mm\" height=\"20mm\" viewBox=\"0 0 30 20\""), "{svg}");
        // Y is flipped: the sketch's lower left (0, 0) is the page's (0, 20).
        assert!(svg.contains("<path d=\"M0 20L30 20L30 0L0 0L0 20Z\"/>"), "{svg}");
    }

    #[test]
    fn a_hole_is_a_second_sub_path_of_the_same_closed_contour() {
        let outer = rect(30.0, 20.0);
        let hole = Loop2::circle(Vec2::new(10.0, 10.0), 4.0);
        let svg = write_svg(&[SvgShape::Region { outer: &outer, holes: vec![&hole] }], "mm", 1.0).unwrap();
        let path = svg.lines().find(|l| l.starts_with("<path")).unwrap();
        assert_eq!(path.matches('Z').count(), 2, "{path}");
        assert_eq!(path.matches('M').count(), 2, "{path}");
        // The full circle is two half turns: 4 mm radius at the page's (10, 10).
        assert_eq!(path.matches("A4 4 0 0 0").count(), 2, "{path}");
    }

    #[test]
    fn units_scale_the_size_and_the_view_box_together() {
        let outer = rect(25.4, 50.8);
        let (name, k) = svg_unit("IN").unwrap();
        let svg = write_svg(&[SvgShape::Region { outer: &outer, holes: vec![] }], name, k).unwrap();
        assert!(svg.contains("width=\"1in\" height=\"2in\" viewBox=\"0 0 1 2\""), "{svg}");
        assert_eq!(svg_unit("cm"), Some(("cm", 0.1)));
        assert_eq!(svg_unit("furlong"), None);
    }

    #[test]
    fn a_counter_clockwise_arc_keeps_its_bulge_and_the_bounds_include_it() {
        // A half circle about the origin from (10, 0) over the top to (-10, 0).
        let arc = SvgShape::Arc { c: Vec2::new(0.0, 0.0), a: Vec2::new(10.0, 0.0), b: Vec2::new(-10.0, 0.0) };
        let svg = write_svg(&[arc], "mm", 1.0).unwrap();
        // Its top (0, 10) is in the bounds: 20 wide and 10 high; it starts at the page's (20, 10).
        assert!(svg.contains("width=\"20mm\" height=\"10mm\""), "{svg}");
        assert!(svg.contains("<path d=\"M20 10A10 10 0 0 0 0 10\"/>"), "{svg}");
    }

    #[test]
    fn a_circle_is_a_circle_and_the_same_point_twice_is_a_full_circle() {
        let svg = write_svg(&[SvgShape::Circle(Vec2::new(5.0, 5.0), 2.0)], "mm", 1.0).unwrap();
        assert!(svg.contains("width=\"4mm\" height=\"4mm\""), "{svg}");
        assert!(svg.contains("<circle cx=\"2\" cy=\"2\" r=\"2\"/>"), "{svg}");
        let full = SvgShape::Arc { c: Vec2::new(0.0, 0.0), a: Vec2::new(3.0, 0.0), b: Vec2::new(3.0, 0.0) };
        assert!(write_svg(&[full], "mm", 1.0).unwrap().contains("<circle cx=\"3\" cy=\"3\" r=\"3\"/>"));
    }

    #[test]
    fn nothing_to_draw_and_a_drawing_with_no_size_are_refused() {
        assert!(write_svg(&[], "mm", 1.0).unwrap_err().to_string().contains("no visible curves"));
        let flat = SvgShape::Line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0));
        assert!(write_svg(&[flat], "mm", 1.0).unwrap_err().to_string().contains("no width or no height"));
        let bad = SvgShape::Line(Vec2::new(0.0, 0.0), Vec2::new(f64::NAN, 5.0));
        assert!(write_svg(&[bad], "mm", 1.0).is_err());
    }

    #[test]
    fn what_is_written_reads_back_at_the_same_size() {
        let outer = rect(30.0, 20.0);
        let svg = write_svg(&[SvgShape::Region { outer: &outer, holes: vec![] }, SvgShape::Circle(Vec2::new(10.0, 10.0), 4.0)], "mm", 1.0).unwrap();
        let geom = crate::read_svg(&svg).unwrap();
        assert!(!geom.is_empty());
        let (min, max) = crate::svg_sheet(&svg).unwrap();
        assert!((max.x - min.x - 30.0).abs() < 1e-6 && (max.y - min.y - 20.0).abs() < 1e-6, "{min:?} {max:?}");
    }

    /// The path data of the one `<path>` in `svg`.
    fn path_d(svg: &str) -> &str {
        let start = svg.find(" d=\"").unwrap() + 4;
        &svg[start..start + svg[start..].find('"').unwrap()]
    }

    /// The numbers after each `cmd` in path data.
    fn commands(d: &str, cmd: char) -> Vec<Vec<f64>> {
        d.split(cmd)
            .skip(1)
            .map(|rest| {
                let end = rest.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(rest.len());
                rest[..end].split_whitespace().map(|n| n.parse().unwrap()).collect()
            })
            .collect()
    }

    /// An ellipse's four quarter conics, `a` by `b` turned `turn` about `c`, counter-clockwise.
    fn ellipse(c: Vec2, a: f64, b: f64, turn: f64) -> Vec<Seg2> {
        let (u, v) = (Vec2::from_angle(turn) * a, Vec2::from_angle(turn).perp() * b);
        let corners = [c + u, c + v, c - u, c - v];
        (0..4)
            .map(|i| {
                let (p, q) = (corners[i], corners[(i + 1) % 4]);
                Seg2::Conic { a: p, apex: p + q - c, b: q, w: std::f64::consts::FRAC_1_SQRT_2 }
            })
            .collect()
    }

    #[test]
    fn a_spline_piece_is_one_cubic_not_lines() {
        let (p0, p1, p2, p3) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 20.0), Vec2::new(30.0, -20.0), Vec2::new(40.0, 0.0));
        let svg = write_svg(&[SvgShape::Curve(vec![Seg2::Cubic { p0, p1, p2, p3 }])], "mm", 1.0).unwrap();
        let d = path_d(&svg);
        assert!(!d.contains('L') && !d.contains('Z'), "{d}");
        let [c] = commands(d, 'C').try_into().unwrap();
        // The page's origin is the drawing's lower left with Y down: x - left, top - y.
        let (left, top) = (0.0, commands(d, 'M')[0][1]);
        let page = |p: Vec2| [p.x - left, top - p.y];
        let want: Vec<f64> = [p1, p2, p3].into_iter().flat_map(page).collect();
        assert!(c.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-4), "{c:?} {want:?}");
    }

    #[test]
    fn an_ellipse_is_four_elliptical_arcs_on_its_own_axes() {
        let turn = 30f64.to_radians();
        for reversed in [false, true] {
            let mut segs = ellipse(Vec2::new(50.0, 40.0), 20.0, 10.0, turn);
            if reversed {
                segs.reverse();
                segs.iter_mut().for_each(|s| *s = s.reversed());
            }
            let svg = write_svg(&[SvgShape::Curve(segs.clone())], "mm", 1.0).unwrap();
            let d = path_d(&svg);
            assert!(!d.contains('L') && d.ends_with('Z'), "{d}");
            let arcs = commands(d, 'A');
            assert_eq!(arcs.len(), 4, "{d}");
            let [x0, y0] = commands(d, 'M')[0][..] else { panic!("{d}") };
            let (left, top) = (segs[0].start().x - x0, segs[0].start().y + y0);
            for (arc, seg) in arcs.iter().zip(&segs) {
                let [rx, ry, rotation, large, sweep, x, y] = arc[..] else { panic!("{arc:?}") };
                assert!((rx - 20.0).abs() < 1e-4 && (ry - 10.0).abs() < 1e-4, "{arc:?}");
                // The axis turns the other way on a page whose Y points down.
                assert!(((rotation + 30.0).rem_euclid(180.0)).min(180.0 - (rotation + 30.0).rem_euclid(180.0)) < 1e-4, "{arc:?}");
                assert_eq!((large, sweep), (0.0, f64::from(u8::from(reversed))), "{arc:?}");
                let end = seg.end();
                assert!((x - (end.x - left)).abs() < 1e-4 && (y - (top - end.y)).abs() < 1e-4, "{arc:?} {end:?}");
            }
        }
    }

    #[test]
    fn a_parabola_is_a_quadratic_and_a_hyperbola_stays_lines() {
        let (a, apex, b) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(20.0, 0.0));
        let svg = write_svg(&[SvgShape::Curve(vec![Seg2::Conic { a, apex, b, w: 1.0 }])], "mm", 1.0).unwrap();
        let d = path_d(&svg);
        assert_eq!(commands(d, 'Q').len(), 1, "{d}");
        assert!(!d.contains('L'), "{d}");
        // SVG has no exact form for a hyperbola.
        let svg = write_svg(&[SvgShape::Curve(vec![Seg2::Conic { a, apex, b, w: 2.0 }])], "mm", 1.0).unwrap();
        assert!(commands(path_d(&svg), 'L').len() > 2, "{svg}");
    }
}
