//! The section properties of a planar profile region ([`Region2`]): its area, its centroid and its
//! second moments of area, integrated along the region's own curves (Green's theorem) and never
//! along a polyline or a mesh of them.
//!
//! Everything is summed about the middle of the region's bounding box, not about the origin of the
//! plane: about the origin the second moments of a small section far away are the distance squared
//! times its area, and taking that away again leaves only rounding. About its own middle a section
//! that is its own mirror image also has terms that cancel, so its product of inertia is 0.

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::prelude::*;
use crate::profile::{ArcMap, integrate};

/// A region's area, centroid and second moments of area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionMoments {
    /// The area inside the outer loop less the holes'.
    pub area: f64,
    /// The centre of area, in the region's coordinates.
    pub centroid: Vec2,
    /// ∫ y² dA about the centroid: bending about the axis through it along x.
    pub ixx: f64,
    /// ∫ x² dA about the centroid: bending about the axis through it along y.
    pub iyy: f64,
    /// ∫ x·y dA about the centroid, with that sign: positive where the material lies towards
    /// (+x, +y) and (−x, −y).
    pub ixy: f64,
}

/// The weight above which a conic is halved before it is integrated: a high weight crowds the
/// curve into a sliver at the middle of its parameter range, where even steps miss it. Halving
/// takes a weight w to √((1 + w) / 2), so the highest a segment may have is under this in five.
const EVEN_WEIGHT: f64 = 2.0;
/// Most pieces one segment is cut into.
const MAX_PIECES: usize = 64;

/// `seg` in pieces that the even steps of [`integrate`] follow: at most half a turn of an arc, and
/// conics of a weight up to [`EVEN_WEIGHT`].
fn pieces(seg: Seg2) -> Vec<Seg2> {
    let uneven = |s: &Seg2| match *s {
        Seg2::Arc { sweep, .. } => sweep.abs() > std::f64::consts::PI,
        Seg2::Conic { w, .. } => w > EVEN_WEIGHT,
        Seg2::Line { .. } | Seg2::Cubic { .. } | Seg2::Bezier { .. } => false,
    };
    let mut out = vec![seg];
    while out.len() < MAX_PIECES && out.iter().any(uneven) {
        out = out
            .iter()
            .map(Seg2::split_half)
            .flat_map(|(a, b)| [a, b])
            .collect();
    }
    out
}

/// The boundary integrals of a loop about `o`: area, ∫x dA, ∫y dA, ∫y² dA, ∫x² dA and ∫xy dA, all
/// of them as for a counter-clockwise loop, whichever way it runs.
fn loop_integrals(l: &Loop2, o: Vec2) -> [f64; 6] {
    const TERMS: [fn(Vec2, Vec2) -> f64; 6] = [
        |p, d| 0.5 * p.cross(d),
        |p, d| 0.5 * p.x * p.x * d.y,
        |p, d| -0.5 * p.y * p.y * d.x,
        |p, d| -p.y * p.y * p.y * d.x / 3.0,
        |p, d| p.x * p.x * p.x * d.y / 3.0,
        |p, d| 0.5 * p.x * p.x * p.y * d.y,
    ];
    let mut sums = [0.0; 6];
    for seg in &l.segs {
        for piece in pieces(seg.mapped(|p| p - o, ArcMap::turn(0.0, false))) {
            for (sum, term) in sums.iter_mut().zip(TERMS) {
                *sum += integrate(&piece, |s, t| term(s.point_at(t), s.derivative(t)));
            }
        }
    }
    let [area, ..] = sums;
    if area < 0.0 { sums.map(|v| -v) } else { sums }
}

/// The section properties of `region`, its holes taken away, whichever way its loops run. `None`
/// for a region with no area, or one whose figures are not finite numbers.
#[must_use]
pub fn section_moments(region: &Region2) -> Option<SectionMoments> {
    let o = region.bounds().center();
    let mut sums = loop_integrals(&region.outer, o);
    for hole in &region.holes {
        for (sum, v) in sums.iter_mut().zip(loop_integrals(hole, o)) {
            *sum -= v;
        }
    }
    let [area, sx, sy, yy, xx, xy] = sums;
    let c = Vec2::new(sx / area, sy / area);
    let found = SectionMoments {
        area,
        centroid: o + c,
        ixx: yy - area * c.y * c.y,
        iyy: xx - area * c.x * c.x,
        ixy: xy - area * c.x * c.y,
    };
    let finite = [found.area, found.ixx, found.iyy, found.ixy]
        .iter()
        .all(|v| v.is_finite());
    (found.area > 0.0 && finite && found.centroid.is_finite()).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// `got` is `want` = [area, centroid x, centroid y, Ixx, Iyy, Ixy] within `share` of the size
    /// each figure has for a section `size` across.
    fn check(what: &str, region: &Region2, want: [f64; 6], size: f64, share: f64) {
        let m = section_moments(region).unwrap_or_else(|| panic!("{what}: no moments"));
        let got = [m.area, m.centroid.x, m.centroid.y, m.ixx, m.iyy, m.ixy];
        let (length, area, fourth) = (size, size * size, size * size * size * size);
        let scale = [area, length, length, fourth, fourth, fourth];
        for (k, ((g, w), s)) in got.iter().zip(want).zip(scale).enumerate() {
            assert!(
                (g - w).abs() <= share * s,
                "{what}, figure {k}: {g}, not {w}"
            );
        }
    }

    fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
        Loop2::polygon(&[
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ])
    }

    fn solid(outer: Loop2) -> Region2 {
        Region2 {
            outer,
            holes: Vec::new(),
        }
    }

    /// #37735: 20 x 10 with a hole of 4 in the middle. b h³ / 12 and h b³ / 12 less π d⁴ / 64 = 4π.
    #[test]
    fn a_rectangle_with_a_hole() {
        let want = [
            200.0 - 4.0 * PI,
            0.0,
            0.0,
            5000.0 / 3.0 - 4.0 * PI,
            20000.0 / 3.0 - 4.0 * PI,
            0.0,
        ];
        assert!((want[3] - 1654.100296).abs() < 1e-6 && (want[4] - 6654.100296).abs() < 1e-6);
        let (outer, hole) = (
            rectangle(-10.0, -5.0, 10.0, 5.0),
            Loop2::circle(Vec2::ZERO, 2.0),
        );
        // Whichever way the loops run.
        for (outer, hole) in [
            (outer.clone(), hole.reversed()),
            (outer.reversed(), hole.clone()),
            (outer, hole),
        ] {
            check(
                "plate",
                &Region2 {
                    outer,
                    holes: vec![hole],
                },
                want,
                20.0,
                1e-13,
            );
        }
    }

    /// A channel, 50 wide and 100 high with a web of 6 and flanges of 8, open to the right: its own
    /// mirror image in the x axis, so its Ixy is 0, not the rounding of terms a million times 1 mm⁴.
    /// Its area is 2 · 50 · 8 + 84 · 6 = 1304.
    #[test]
    fn a_symmetric_section_has_no_product_of_inertia() {
        let corners = [
            (-25.0, -50.0),
            (25.0, -50.0),
            (25.0, -42.0),
            (-19.0, -42.0),
            (-19.0, 42.0),
            (25.0, 42.0),
            (25.0, 50.0),
            (-25.0, 50.0),
        ];
        let outline = Loop2::polygon(&corners.map(|(x, y)| Vec2::new(x, y)));
        let m = section_moments(&solid(outline)).expect("a channel");
        assert!(m.ixy.abs() < 1e-9 && m.centroid.y.abs() < 1e-13, "{m:?}");
        assert!((m.area - 1304.0).abs() < 1e-9, "{m:?}");
    }

    /// An L, 30 x 10 with 10 x 20 standing on its left end. Its parts have areas 300 and 200 and
    /// centroids (15, 5) and (5, 20), so the whole's is (11, 11). By the parallel axis theorem
    /// Ixx = 2500 + 300 · 6² + 20000/3 + 200 · 9² = 2500 + 10800 + 20000/3 + 16200 = 108500/3,
    /// Iyy = 22500 + 300 · 4² + 5000/3 + 200 · 6² = 22500 + 4800 + 5000/3 + 7200 = 108500/3 (the
    /// same: the L is its own mirror image in y = x) and
    /// Ixy = 300 · 4 · (−6) + 200 · (−6) · 9 = −18000.
    #[test]
    fn an_angle_has_a_product_of_inertia() {
        let corners = [
            (0.0, 0.0),
            (30.0, 0.0),
            (30.0, 10.0),
            (10.0, 10.0),
            (10.0, 30.0),
            (0.0, 30.0),
        ];
        let l = solid(Loop2::polygon(&corners.map(|(x, y)| Vec2::new(x, y))));
        check(
            "L",
            &l,
            [500.0, 11.0, 11.0, 108500.0 / 3.0, 108500.0 / 3.0, -18000.0],
            30.0,
            1e-13,
        );
    }

    /// A half disc of radius 6 on the x axis: πr²/2, centroid 4r/3π up, Iyy = πr⁴/8 and
    /// Ixx = πr⁴/8 − area · (4r/3π)².
    #[test]
    fn a_half_disc() {
        let r = 6.0_f64;
        let (a, y) = (PI * r * r / 2.0, 4.0 * r / (3.0 * PI));
        let base = PI * r * r * r * r / 8.0;
        let (left, right) = (Vec2::new(-r, 0.0), Vec2::new(r, 0.0));
        let half = Loop2 {
            segs: vec![
                Seg2::Line { a: left, b: right },
                Seg2::Arc {
                    center: Vec2::ZERO,
                    radius: r,
                    start: 0.0,
                    sweep: PI,
                },
            ],
        };
        check(
            "half disc",
            &solid(half),
            [a, 0.0, y, base - a * y * y, base, 0.0],
            12.0,
            1e-13,
        );
    }

    /// An ellipse of half axes 7 and 3 turned 30°, as conics: πab, and πab³/4 and πa³b/4 about its
    /// own axes, turned by Mohr's circle.
    #[test]
    fn a_turned_ellipse() {
        let (a, b) = (7.0_f64, 3.0_f64);
        let (sin, cos) = (0.5_f64, 0.75_f64.sqrt());
        let at = |x: f64, y: f64| Vec2::new(40.0 + cos * x - sin * y, -9.0 + sin * x + cos * y);
        let quarter = |p: (f64, f64), apex: (f64, f64), q: (f64, f64)| Seg2::Conic {
            a: at(p.0, p.1),
            apex: at(apex.0, apex.1),
            b: at(q.0, q.1),
            w: 0.5_f64.sqrt(),
        };
        let l = Loop2 {
            segs: vec![
                quarter((a, 0.0), (a, b), (0.0, b)),
                quarter((0.0, b), (-a, b), (-a, 0.0)),
                quarter((-a, 0.0), (-a, -b), (0.0, -b)),
                quarter((0.0, -b), (a, -b), (a, 0.0)),
            ],
        };
        let (u, v) = (PI * a * b * b * b / 4.0, PI * a * a * a * b / 4.0);
        let want = [
            PI * a * b,
            40.0,
            -9.0,
            u * cos * cos + v * sin * sin,
            u * sin * sin + v * cos * cos,
            (v - u) * sin * cos,
        ];
        check("ellipse", &solid(l), want, 14.0, 1e-12);
    }

    /// The parabola y = 4h x(L − x) / L² over its base, as the cubic Bézier it is: area 2Lh/3,
    /// centroid 2h/5 up, Ixx = 16Lh³/105 − area · (2h/5)² = 8Lh³/175 and Iyy = L³h/30.
    #[test]
    fn a_free_form_side() {
        let (len, h) = (9.0_f64, 5.0_f64);
        let p = Vec2::new;
        let l = Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(0.0, 0.0),
                    b: p(len, 0.0),
                },
                Seg2::Cubic {
                    p0: p(len, 0.0),
                    p1: p(2.0 * len / 3.0, 4.0 * h / 3.0),
                    p2: p(len / 3.0, 4.0 * h / 3.0),
                    p3: p(0.0, 0.0),
                },
            ],
        };
        let want = [
            2.0 * len * h / 3.0,
            len / 2.0,
            2.0 * h / 5.0,
            8.0 * len * h * h * h / 175.0,
            len * len * len * h / 30.0,
            0.0,
        ];
        check("parabola", &solid(l), want, 9.0, 1e-13);
    }

    /// The hyperbola x² − y² = 1 cut off at x = X, a conic of weight X with its apex at 1/X: at
    /// X = 100 nearly all of it lies in the middle hundredth of the parameter range. With
    /// Y = √(X² − 1), its area is XY − asinh Y and its ∫y² dA = 2XY³/3 − (Y(2Y² + 1)X − asinh Y)/4.
    #[test]
    fn a_conic_of_high_weight() {
        let x = 100.0_f64;
        let y = (x * x - 1.0).sqrt();
        let l = Loop2 {
            segs: vec![
                Seg2::Conic {
                    a: Vec2::new(x, y),
                    apex: Vec2::new(1.0 / x, 0.0),
                    b: Vec2::new(x, -y),
                    w: x,
                },
                Seg2::Line {
                    a: Vec2::new(x, -y),
                    b: Vec2::new(x, y),
                },
            ],
        };
        let m = section_moments(&solid(l)).unwrap();
        let area = x * y - crate::det::asinh(y);
        let ixx =
            2.0 * x * y * y * y / 3.0 - (y * (2.0 * y * y + 1.0) * x - crate::det::asinh(y)) / 4.0;
        assert!(
            (m.area / area - 1.0).abs() < 1e-11,
            "area {} not {area}",
            m.area
        );
        assert!((m.ixx / ixx - 1.0).abs() < 1e-11, "Ixx {} not {ixx}", m.ixx);
        assert!(m.ixy.abs() < 1e-11 * ixx, "Ixy {}", m.ixy);
    }

    /// The figures stay where the section is a kilometre and ten from the origin: only the
    /// coordinates' own rounding is left (2⁻³⁰ mm at 10 km), not the distance squared's.
    #[test]
    fn far_from_the_origin() {
        for (far, share) in [(1e6, 1e-9), (1e7, 1e-8)] {
            let o = Vec2::new(far, -0.7 * far);
            let plate = Region2 {
                outer: rectangle(o.x - 10.0, o.y - 5.0, o.x + 10.0, o.y + 5.0),
                holes: vec![Loop2::circle(o, 2.0).reversed()],
            };
            let want = [
                200.0 - 4.0 * PI,
                o.x,
                o.y,
                5000.0 / 3.0 - 4.0 * PI,
                20000.0 / 3.0 - 4.0 * PI,
                0.0,
            ];
            check("far plate", &plate, want, 20.0, share);
        }
    }

    #[test]
    fn a_region_with_no_area_has_no_moments() {
        assert_eq!(section_moments(&Region2::default()), None);
        let flat = Loop2::polygon(&[Vec2::ZERO, Vec2::new(5.0, 0.0), Vec2::new(9.0, 0.0)]);
        assert_eq!(section_moments(&solid(flat)), None);
        let nan = Loop2::polygon(&[Vec2::ZERO, Vec2::new(f64::NAN, 0.0), Vec2::new(9.0, 3.0)]);
        assert_eq!(section_moments(&solid(nan)), None);
        let huge = rectangle(-1e200, -1e200, 1e200, 1e200);
        assert_eq!(section_moments(&solid(huge)), None);
        let turns = Loop2 {
            segs: vec![Seg2::Arc {
                center: Vec2::ZERO,
                radius: 1.0,
                start: 0.0,
                sweep: 1e300,
            }],
        };
        assert!(section_moments(&solid(turns)).is_none_or(|m| m.area.is_finite()));
    }
}
