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
    /// One curve's exact pieces end to end (a spline, a conic or an ellipse), closed with `Z`
    /// when it ends where it starts. Cubic pieces are written as SVG cubics and parabolas as
    /// quadratics, elliptic conics as elliptical arcs; the rest (hyperbolic conics, Béziers above
    /// cubic) as lines.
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

/// The decimals of a coordinate or length, as the DXF writer gives. An arc is written
/// by its ends and radius, so a half turn's centre moves by the square root of the radius times
/// their rounding: at four decimals, a tenth of a millimetre for a hole in an inch drawing.
const PLACES: usize = 9;

fn num(v: f64) -> String {
    decimals(v, PLACES)
}

/// A number with at most `places` decimals and no trailing zeros; `-0` is `0`.
fn decimals(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".to_string() } else { s.to_string() }
}

/// Where a sketch point lands on the page: from the drawing's lower left, Y flipped, in the unit.
struct Page {
    left: f64,
    top: f64,
    k: f64,
    /// The most decimals a coordinate is written with.
    places: usize,
}

impl Page {
    fn xy(&self, p: Vec2) -> String {
        format!("{} {}", decimals((p.x - self.left) * self.k, self.places), decimals((self.top - p.y) * self.k, self.places))
    }

    fn len(&self, v: f64) -> String {
        decimals(v * self.k, self.places)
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
    /// form for it: lines, circular arcs, cubics (`C`) and parabolas (`Q`).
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
            Seg2::Conic { apex, b, w: 1.0, .. } => {
                let _ = write!(d, "Q{} {}", self.xy(apex), self.xy(b));
            }
            _ => {
                if let Some(arc) = self.elliptic_arc(s) {
                    d.push_str(&arc);
                    return;
                }
                // SVG has no rational curves: a hyperbolic conic, an elliptic one the kernel
                // cannot certify as an ellipse, and a Bézier above cubic stay sampled.
                for p in s.polyline(FLATTEN_TOL).into_iter().skip(1) {
                    let _ = write!(d, "L{}", self.xy(p));
                }
            }
        }
    }

    /// An elliptic conic piece as an `A` command to its end, on the ellipse the kernel reads the
    /// conic as ([`solidcraft_kernel::curves::conic_ellipse_arc`]). None for anything else.
    fn elliptic_arc(&self, s: &Seg2) -> Option<String> {
        let Seg2::Conic { a, apex, b, w } = *s else { return None };
        let arc = solidcraft_kernel::curves::conic_ellipse_arc(a, apex, b, w)?;
        let rx = arc.major.len();
        let sweep = arc.end - arc.start;
        if !(rx.is_finite() && rx > 0.0 && sweep.is_finite() && sweep != 0.0 && sweep.abs() < TAU) {
            return None;
        }
        // The parameter grows counter-clockwise. The page's Y points down, so the axis's turn
        // changes sign and a counter-clockwise arc has SVG's sweep flag 0, as in `arc_to`.
        let rotation = -arc.major.angle().to_degrees();
        Some(format!(
            "A{} {} {} {} {} {}",
            self.len(rx),
            self.len(rx * arc.ratio),
            num(rotation),
            u8::from(sweep.abs() > PI),
            u8::from(sweep < 0.0),
            self.xy(b)
        ))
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
    let page = Page { left: b.min.x, top: b.max.y, k: per_mm, places: PLACES };
    // The size of the page, which nothing is measured from, stays short.
    let (ws, hs) = (decimals(w, 4), decimals(h, 4));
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

/// One group of a view's drawing: its id, and its curves, each a run of pieces end to end.
#[derive(Clone, Debug)]
pub struct ViewSvgGroup {
    /// The group's `id`, which drawing programs show as the layer's name. A plain word: it is
    /// written as it is.
    pub id: &'static str,
    /// Drawn dashed.
    pub dashed: bool,
    /// The curves in millimetres, Y up; one that ends where it starts is closed.
    pub paths: Vec<Vec<Seg2>>,
}

/// A view's drawing as an SVG document in millimetres at 1:1 and its width and height, `margin`
/// and half the lines' `stroke` left free on every side: one `<path>` a curve, one `<g>` a group,
/// on no background. Coordinates have four decimals, a tenth of a micrometre.
///
/// Refused with nothing to draw, or for a number that is not finite.
pub fn write_view_svg(groups: &[ViewSvgGroup], stroke: f64, margin: f64) -> Result<(String, [f64; 2])> {
    let mut b = Bounds::new();
    // The curves themselves, not points along them: a cubic's top lies between those.
    for seg in groups.iter().flat_map(|g| &g.paths).flatten() {
        let round = seg.bounds();
        b.add(round.min);
        b.add(round.max);
    }
    if !b.any {
        return Err(IoError::Invalid("nothing to export: the view has no lines".into()));
    }
    let sheet = cad_geom::box2::Box2 { min: b.min, max: b.max }.inflated(margin + stroke / 2.0);
    let size = [sheet.size().x, sheet.size().y];
    if !(size.iter().all(|v| v.is_finite() && *v > 0.0) && stroke > 0.0 && margin >= 0.0) {
        return Err(IoError::Invalid("the view has a coordinate that is not a finite number".into()));
    }
    let page = Page { left: sheet.min.x, top: sheet.max.y, k: 1.0, places: 4 };
    let [w, h] = size.map(|v| page.len(v));
    let mut out = String::new();
    let _ = writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(out, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">");
    for group in groups {
        // Dashes of twelve widths and gaps of six, which stay apart under the round ends.
        let dashes =
            if group.dashed { format!(" stroke-dasharray=\"{} {}\"", page.len(12.0 * stroke), page.len(6.0 * stroke)) } else { String::new() };
        let _ = writeln!(
            out,
            "<g id=\"{}\" fill=\"none\" stroke=\"#000000\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{dashes}>",
            group.id,
            page.len(stroke)
        );
        for path in &group.paths {
            let ends = path.first().map(Seg2::start).zip(path.last().map(Seg2::end));
            let close = if path.len() > 1 && ends.is_some_and(|(a, b)| a == b) { "Z" } else { "" };
            let _ = writeln!(out, "<path d=\"{}{close}\"/>", page.segs_d(path));
        }
        let _ = writeln!(out, "</g>");
    }
    let _ = writeln!(out, "</svg>");
    Ok((out, size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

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

    /// The page holds the whole curve: this cubic's y is 51 t - 49.5 t^2, at most 51^2 / 198.
    #[test]
    fn a_views_page_reaches_to_the_top_of_a_cubic() {
        let curve = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(1.0 / 3.0, 17.0), p2: Vec2::new(2.0 / 3.0, 17.5), p3: Vec2::new(1.0, 1.5) };
        let group = ViewSvgGroup { id: "edges", dashed: false, paths: vec![vec![curve]] };
        let (_, [width, height]) = write_view_svg(&[group], 0.01, 0.0).unwrap();
        assert!((width - 1.01).abs() < 1e-9 && (height - (2601.0 / 198.0 + 0.01)).abs() < 1e-9, "{width} {height}");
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
    fn a_parabola_is_a_quadratic_and_a_hyperbola_stays_lines() {
        let (a, apex, b) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(20.0, 0.0));
        let svg = write_svg(&[SvgShape::Curve(vec![Seg2::Conic { a, apex, b, w: 1.0 }])], "mm", 1.0).unwrap();
        let d = path_d(&svg);
        assert_eq!(commands(d, 'Q').len(), 1, "{d}");
        assert!(!d.contains('L'), "{d}");
        // SVG has no hyperbolas.
        let svg = write_svg(&[SvgShape::Curve(vec![Seg2::Conic { a, apex, b, w: 2.0 }])], "mm", 1.0).unwrap();
        assert!(commands(path_d(&svg), 'L').len() > 2, "{svg}");
    }

    /// A turned ellipse away from the origin, as its four quarter conics, is four elliptical arcs
    /// that read back on the same ellipse.
    #[test]
    fn a_turned_ellipse_is_four_elliptical_arcs_that_read_back_on_it() {
        let (center, turn) = (Vec2::new(50.0, 30.0), 30f64.to_radians());
        let u = Vec2::new(turn.det_cos(), turn.det_sin()) * 20.0;
        let v = Vec2::new(-turn.det_sin(), turn.det_cos()) * 10.0;
        let axes = [u, v, -u, -v];
        let quarters: Vec<Seg2> = (0..4)
            .map(|i| Seg2::Conic {
                a: center + axes[i],
                apex: center + axes[i] + axes[(i + 1) % 4],
                b: center + axes[(i + 1) % 4],
                w: std::f64::consts::FRAC_1_SQRT_2,
            })
            .collect();
        let quarters_start = quarters[0].start();
        let svg = write_svg(&[SvgShape::Curve(quarters)], "mm", 1.0).unwrap();
        let d = path_d(&svg);
        assert!(!d.contains('L') && d.ends_with('Z'), "{d}");
        let arcs = commands(d, 'A');
        assert_eq!(arcs.len(), 4, "{d}");
        for arc in &arcs {
            // Semi-axes 20 and 10, the first axis at -30 degrees on the page (its Y points down)
            // or the opposite way, a quarter turn (not SVG's large arc), counter-clockwise (0).
            assert!((arc[0] - 20.0).abs() < 1e-4 && (arc[1] - 10.0).abs() < 1e-4, "{arc:?}");
            assert!((arc[2] + 30.0).rem_euclid(180.0).min(180.0 - (arc[2] + 30.0).rem_euclid(180.0)) < 1e-3, "{arc:?}");
            assert_eq!((arc[3], arc[4]), (0.0, 0.0), "{arc:?}");
        }
        // Read back, the arcs are cubics (the reader cuts an arc into pieces of at most a quarter
        // turn, so a quarter rounded a hair past one is two). The reader's frame is the sketch's
        // moved by the page's corner, so moving the first point back onto the first quarter's
        // start puts every piece back. Each piece's ends and middle then lie on the ellipse: a
        // quarter of an ellipse as one cubic is off it by at most 2.7e-4 of the longer semi-axis
        // (5.4e-3 here), and the file keeps four decimals.
        let read = crate::read_svg(&svg).unwrap();
        let cubics: Vec<[Vec2; 4]> = read
            .iter()
            // The closing `Z` meets the start exactly: nothing or a line of no length.
            .filter(|g| !matches!(g, crate::Geom2::Line(a, b) if a.dist(*b) < 1e-9))
            .map(|g| match g {
                crate::Geom2::Spline { pts, control: true, degree: 3 } | crate::Geom2::Nurbs { pts, degree: 3, .. } => {
                    pts[..].try_into().unwrap_or_else(|_| panic!("not one cubic: {pts:?}"))
                }
                other => panic!("not a cubic: {other:?}"),
            })
            .collect();
        assert!((4..=8).contains(&cubics.len()), "{read:?}");
        let shift = cubics[0][0] - quarters_start;
        let off = |p: Vec2| {
            let q = p - shift - center;
            let (x, y) = ((q.x * u.x + q.y * u.y) / 400.0, (q.x * v.x + q.y * v.y) / 100.0);
            ((x * x + y * y).sqrt() - 1.0).abs() * 20.0
        };
        for (i, [p0, p1, p2, p3]) in cubics.iter().copied().enumerate() {
            let mid = (p0 + p1 * 3.0 + p2 * 3.0 + p3) * 0.125;
            for (what, p) in [("start", p0), ("middle", mid), ("end", p3)] {
                assert!(off(p) < 6e-3, "piece {i} {what}: {} mm off the ellipse", off(p));
            }
        }
    }

    /// A circle cut in a plate is written as two half turns: read back, both keep its centre, also
    /// in inches, where neither the radius nor the ends are round numbers.
    #[test]
    fn a_holes_half_turns_read_back_about_its_centre() {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let corners = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)];
        let outer = Loop2 { segs: (0..4).map(|i| line(corners[i], corners[(i + 1) % 4])).collect() };
        for r in [5.0, 3.217, 0.8] {
            let hole = Loop2 { segs: vec![Seg2::Arc { center: Vec2::new(10.0, 10.0), radius: r, start: 0.0, sweep: -TAU }] };
            for unit in ["mm", "cm", "in"] {
                let (name, k) = svg_unit(unit).unwrap();
                let svg = write_svg(&[SvgShape::Region { outer: &outer, holes: vec![&hole] }], name, k).unwrap();
                let read = crate::read_svg(&svg).unwrap();
                let corner = read
                    .iter()
                    .filter_map(|g| match g {
                        crate::Geom2::Line(a, _) => Some(*a),
                        _ => None,
                    })
                    .fold(Vec2::new(f64::MAX, f64::MAX), |m, p| Vec2::new(m.x.min(p.x), m.y.min(p.y)));
                let centres: Vec<Vec2> = read
                    .iter()
                    .filter_map(|g| match g {
                        crate::Geom2::Arc { c, .. } => Some(*c - corner),
                        _ => None,
                    })
                    .collect();
                assert!(!centres.is_empty(), "{svg}");
                for c in centres {
                    assert!(c.dist(Vec2::new(10.0, 10.0)) < 1e-3, "{unit}, radius {r}: centre {c:?}");
                }
            }
        }
    }
}
