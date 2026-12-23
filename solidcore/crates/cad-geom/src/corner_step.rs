//! Where a sheet's taller flange may run on past the top of a shorter one at a corner the two
//! close: how far apart the two stand beside the line their surfaces meet on, and the line in the
//! taller one's chart that keeps it clear of the shorter one's top. SolidCraft's corner closing
//! (#19758) calls it and keeps the choices: which flange is the taller, the gap, what its end
//! does past that line.
//!
//! A flange is its chart's plane (a [`Rigid3`] takes the chart into space) with its material from
//! there to the thickness along the plane's normal. Every function takes plain values and returns
//! a value or `None` on degenerate input; none panics.

use crate::prelude::*;
use crate::rigid::Rigid3;
use cad_values::{Loop2, Seg2, Vec2, Vec3};

/// Directions whose sine or cosine to each other is under this are along or square to each other.
const ALONG: f64 = 1e-9;

/// How far apart two flanges stand, seen along the line their surfaces meet on: each is the
/// strip from `from` on along its unit way `into` (square to the line, in its surface), as thick
/// as `thickness` along its unit `normal`, both measured from one point of the line. 0 where
/// they touch or overlap, and for a thickness that is not above 0. `flanges` are `[into, normal]`
/// of each, `from` where each starts.
#[must_use]
pub fn strips_apart(flanges: [[Vec3; 2]; 2], thickness: f64, from: [f64; 2]) -> f64 {
    let [[into, normal], [other_into, other_normal]] = flanges;
    if thickness.is_nan() || thickness <= 0.0 {
        return 0.0;
    }
    // Far enough along a strip that its far end plays no part.
    let reach = 1e4 * (thickness.abs() + from[0].abs() + from[1].abs() + 1.0);
    // In the first strip's frame: x along its way, y along its normal.
    let flat = |v: Vec3| Vec2::new(v.dot(into), v.dot(normal));
    let corners = |way: Vec2, up: Vec2, start: f64| {
        [
            way * start,
            way * (start + reach),
            way * (start + reach) + up * thickness,
            way * start + up * thickness,
        ]
    };
    let (first, second) = (
        corners(Vec2::X, Vec2::Y, from[0]),
        corners(flat(other_into), flat(other_normal), from[1]),
    );
    let sides = |[a, b, c, d]: [Vec2; 4]| [(a, b), (b, c), (c, d), (d, a)];
    let within = |quad: [Vec2; 4], p: Vec2| {
        let turns = sides(quad).map(|(a, b)| (b - a).cross(p - a));
        turns.iter().all(|t| *t >= 0.0) || turns.iter().all(|t| *t <= 0.0)
    };
    let crosses = |(a, b): (Vec2, Vec2), (c, d): (Vec2, Vec2)| {
        let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
        side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
    };
    if first.iter().any(|p| within(second, *p))
        || second.iter().any(|p| within(first, *p))
        || sides(first)
            .iter()
            .any(|s| sides(second).iter().any(|o| crosses(*s, *o)))
    {
        return 0.0;
    }
    let off = |p: Vec2, (a, b): (Vec2, Vec2)| {
        let along = b - a;
        let at = if along.dot(along) > 0.0 {
            ((p - a).dot(along) / along.dot(along)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        p.dist(a + along * at)
    };
    let nearest = |points: [Vec2; 4], quad: [Vec2; 4]| {
        points
            .iter()
            .flat_map(|p| sides(quad).map(|s| off(*p, s)))
            .fold(f64::INFINITY, f64::min)
    };
    nearest(first, second).min(nearest(second, first))
}

/// The line in a taller flange's chart past which it is clear of a shorter flange's top: where
/// that line crosses the line the two meet on, as a distance along it past the shorter one's top
/// there, and the line's direction.
///
/// `shorter` and `taller` take each chart into space. `top` is the way the shorter flange's top
/// edge runs in its chart and `line` the unit way of the meeting line in each chart (the shorter
/// one's, then the taller one's). The taller flange, `thickness` thick, keeps `gap` from the
/// plane of the shorter one's top through its whole thickness; where that top lies square to the
/// meeting line the two are `apart` beside it too (see [`strips_apart`]), and only the rest of
/// the gap is kept along the line.
///
/// `None` where the top runs along the meeting line, a direction is zero or not finite, or the
/// thickness or the gap is not finite.
#[must_use]
pub fn top_step(
    shorter: &Rigid3,
    taller: &Rigid3,
    top: Vec2,
    line: [Vec2; 2],
    thickness: f64,
    gap: f64,
    apart: f64,
) -> Option<(f64, Vec2)> {
    if !(thickness.is_finite() && gap.is_finite()) {
        return None;
    }
    let top = top.normalized()?;
    let rise = shorter.vector(line[0].extend(0.0));
    // Square to the top in the shorter flange's surface, the way the meeting line rises.
    let up = shorter
        .vector(top.extend(0.0))
        .cross(shorter.z)
        .normalized()?;
    let up = if up.dot(rise) < 0.0 { -up } else { up };
    let square = top.dot(line[0]).abs() <= ALONG;
    // Flanges the gap apart beside the line, to rounding, need no more of it along the line.
    let clearance = if !square {
        gap
    } else if apart >= gap * (1.0 - ALONG) {
        0.0
    } else {
        (gap * gap - apart * apart).sqrt()
    };
    // The top's plane in the taller flange's chart, and how it leans through the thickness.
    let across = Vec2::new(up.dot(taller.x), up.dot(taller.y));
    let lean = (thickness * up.dot(taller.z)).min(0.0);
    let along = across.dot(line[1]);
    if along.is_nan() || along <= ALONG {
        return None;
    }
    let (run, way) = ((clearance - lean) / along, across.perp().normalized()?);
    run.is_finite().then_some((run, way))
}

/// A flange's side at a corner two flanges close, in its chart: `place` takes the chart into
/// space, the side runs from `from` at the corner to `end` along the line the two meet on, and
/// the flange's bend lies along the unit `along` from `origin`, `length` long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    /// Takes the flange's chart into space.
    pub place: Rigid3,
    /// The side's end at the corner.
    pub from: Vec2,
    /// Its other end, along the line the two flanges meet on.
    pub end: Vec2,
    /// A point of the flange's bend line.
    pub origin: Vec2,
    /// The unit way the bend runs from `origin`.
    pub along: Vec2,
    /// The bend's length.
    pub length: f64,
}

impl Side {
    /// The unit way the side runs, and the unit way into the flange square to it.
    fn ways(&self) -> Option<[Vec2; 2]> {
        let line = (self.end - self.from).normalized()?;
        let along = if (self.from - self.origin).dot(self.along) < self.length / 2.0 {
            self.along
        } else {
            -self.along
        };
        Some([line, (along - line * along.dot(line)).normalized()?])
    }

    /// Lengths under this are none, beside the side's own.
    fn tol(&self) -> f64 {
        self.from.dist(self.end).max(1.0) * 1e-9
    }
}

/// The way a flange's top runs from where its side ends: of `outline`'s straight edges at the
/// side's `end`, the one that is not along the side. `None` when there is none, or more than one.
/// (A flange cut back for a lap has a step there instead: see [`lap_step_at`].)
#[must_use]
pub fn top_from(outline: &Loop2, side: &Side) -> Option<Vec2> {
    (edge_from_end(outline, side)? - side.end).normalized()
}

/// The far end of `outline`'s one straight edge at the side's `end` that is not along the side.
fn edge_from_end(outline: &Loop2, side: &Side) -> Option<Vec2> {
    let [line, _] = side.ways()?;
    let mut tops = edges_from(outline, side.end, side.tol()).filter(|far| {
        (*far - side.end)
            .normalized()
            .is_some_and(|way| way.cross(line).abs() > ALONG)
    });
    match (tops.next(), tops.next()) {
        (Some(far), None) => Some(far),
        _ => None,
    }
}

/// The far ends of `outline`'s straight edges that end within `tol` of `p`.
fn edges_from(outline: &Loop2, p: Vec2, tol: f64) -> impl Iterator<Item = Vec2> + '_ {
    outline.segs.iter().filter_map(move |seg| match *seg {
        Seg2::Line { a, b } if a.dist(p) <= tol => Some(b),
        Seg2::Line { a, b } if b.dist(p) <= tol => Some(a),
        _ => None,
    })
}

/// Whether the edge of `outline` at the side's `end` is the step of a lap's `cut` and not the
/// flange's top: it runs square to the side, the way the cut does and no deeper, and the outline
/// rises on up the side's way from its far end (the flange set back, or its step out past the
/// other flange's top).
#[must_use]
pub fn lap_step_at(outline: &Loop2, side: &Side, cut: f64) -> bool {
    let (Some([line, into]), Some(far)) = (side.ways(), edge_from_end(outline, side)) else {
        return false;
    };
    let tol = side.tol();
    let (deep, on) = foot(side.end, into, far);
    on.dist(far) <= tol
        && deep * cut > 0.0
        && deep.abs() <= cut.abs() + tol
        && edges_from(outline, far, tol)
            .any(|next| (next - far).dot(line) > tol && next.dist(side.end) > tol)
}

/// Whether `outline` shows a side stepped to its own edge and not the makeshift it was given: an
/// edge runs to `far`, the far end of the straight edge `own` (from the corner end), along that
/// edge, and none runs to it from `peak`'s side along the line through the two.
#[must_use]
pub fn steps_to_own_edge(outline: &Loop2, [near, far]: [Vec2; 2], peak: Vec2) -> bool {
    let tol = near.dist(far).max(peak.dist(far)).max(1.0) * 1e-9;
    let (Some(own), Some(makeshift)) = ((near - far).normalized(), (peak - far).normalized())
    else {
        return false;
    };
    // Edges at `far` that run from it along the unit `way`.
    let runs = |way: Vec2| {
        outline.segs.iter().any(|seg| {
            let Seg2::Line { a, b } = *seg else {
                return false;
            };
            let other = if a.dist(far) <= tol {
                b
            } else if b.dist(far) <= tol {
                a
            } else {
                return false;
            };
            (other - far).dot(way) > tol && (other - far).cross(way).abs() <= tol
        })
    };
    runs(own) && (own.cross(makeshift).abs() <= ALONG || !runs(makeshift))
}

/// Whether the edge from `now[0]` to `now[1]` still runs the way the edge `was` did, more than
/// `tol` long along it.
#[must_use]
pub fn same_way(was: [Vec2; 2], now: [Vec2; 2], tol: f64) -> bool {
    let (Some(way), [a, b]) = ((was[1] - was[0]).normalized(), now) else {
        return false;
    };
    (b - a).dot(way) > tol
}

/// Whether `outline` has a corner outside the side's line past the side's end: the flange runs
/// on there past the line the two meet on.
#[must_use]
pub fn runs_outside(outline: &Loop2, side: &Side) -> bool {
    let Some([line, into]) = side.ways() else {
        return false;
    };
    let tol = side.tol();
    outline.segs.iter().any(|seg| {
        let p = seg.start() - side.end;
        p.dot(line) > tol && p.dot(into) < -tol
    })
}

/// [`top_step`] for a taller flange's side beside a shorter one's, each a [`Side`]: `top` is the
/// way the shorter one's top runs in its chart (see [`top_from`]), `cut` how far the shorter one
/// is cut back from the line the two meet on, and `outside` whether the taller one runs on
/// outside that line past the shorter one's top (see [`runs_outside`]): there it passes the
/// shorter one's end however far out that is.
#[must_use]
pub fn side_step(
    shorter: &Side,
    taller: &Side,
    top: Vec2,
    thickness: f64,
    gap: f64,
    cut: f64,
    outside: bool,
) -> Option<(f64, Vec2)> {
    let ([near_line, near_into], [line, into]) = (shorter.ways()?, taller.ways()?);
    let reach = if outside {
        -1e3 * (thickness + gap + 1.0)
    } else {
        0.0
    };
    let flanges = [
        [taller.place.vector(into.extend(0.0)), taller.place.z],
        [shorter.place.vector(near_into.extend(0.0)), shorter.place.z],
    ];
    let apart = strips_apart(flanges, thickness, [reach, cut]);
    top_step(
        &shorter.place,
        &taller.place,
        top,
        [near_line, line],
        thickness,
        gap,
        apart,
    )
}

/// The foot of `p` on the line from `from` along the unit `along`: how far along it lies, and the
/// point.
#[must_use]
pub fn foot(from: Vec2, along: Vec2, p: Vec2) -> (f64, Vec2) {
    let s = (p - from).dot(along);
    (s, from + along * s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two flanges standing square to each other on a square corner, 2 thick, seen along the line
    /// they meet on: one runs back along -x from it with its material toward +y, the other up +y
    /// with its material toward -x.
    #[test]
    fn strips_square_to_each_other_stand_apart_by_the_nearer_ones_start() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        // The first runs back along -x from the line, material up to y = 2; the second starts
        // at y = 2.5 and lies between x = -2 and 0: 0.5 above the first.
        let apart = strips_apart([[-x, y], [y, -x]], 2.0, [0.0, 2.5]);
        assert!((apart - 0.5).abs() < 1e-12, "{apart}");
        // Started at y = 1 it lies in the first one's material.
        assert_eq!(strips_apart([[-x, y], [y, -x]], 2.0, [0.0, 1.0]), 0.0);
        // The first cut back 3 from the line as well: its near corner (-3, 2) is 1 along x and
        // 0.5 along y from the second's (-2, 2.5).
        let apart = strips_apart([[-x, y], [y, -x]], 2.0, [3.0, 2.5]);
        assert!((apart - (1.0_f64 + 0.25).sqrt()).abs() < 1e-12, "{apart}");
    }

    /// Strips that cross without a corner of either inside the other touch.
    #[test]
    fn crossing_strips_are_not_apart() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(strips_apart([[x, y], [y, -x]], 1.0, [-5.0, -5.0]), 0.0);
    }

    /// The shorter flange stands in the plane x = 0 with its top edge along y at z = 20; the
    /// taller in the plane y = 0, its chart's x along space's x and its y up z, 2 thick toward -y.
    #[test]
    fn a_top_square_to_the_line_is_cleared_by_the_rest_of_the_gap() {
        let shorter = Rigid3 {
            x: Vec3::new(0.0, 1.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
            z: Vec3::new(1.0, 0.0, 0.0),
            shift: Vec3::new(0.0, 0.0, 0.0),
        };
        let taller = Rigid3 {
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
            z: Vec3::new(0.0, -1.0, 0.0),
            shift: Vec3::new(0.0, 0.0, 0.0),
        };
        let (run, way) = top_step(
            &shorter,
            &taller,
            Vec2::X,
            [Vec2::Y, Vec2::Y],
            2.0,
            0.5,
            0.3,
        )
        .unwrap();
        assert!(
            (run - 0.4).abs() < 1e-12 && way.y.abs() < 1e-12 && (way.x.abs() - 1.0).abs() < 1e-12,
            "{run} {way:?}"
        );
        // A top that falls away from the line at 30 degrees in the shorter flange's surface keeps
        // the whole gap, from the taller one's face nearer it: 0.5 / cos 30 along the line.
        let lean = 30.0_f64.to_radians();
        let (run, way) = top_step(
            &shorter,
            &taller,
            Vec2::new(crate::det::cos(lean), -crate::det::sin(lean)),
            [Vec2::Y, Vec2::Y],
            2.0,
            0.5,
            0.3,
        )
        .unwrap();
        // The top's plane has the normal (0, sin 30, cos 30): the taller flange's material, toward
        // -y from its chart, lies 2 sin 30 lower at its far face.
        assert!(
            (run - (0.5 + 2.0 * crate::det::sin(lean)) / crate::det::cos(lean)).abs() < 1e-12,
            "{run}"
        );
        assert!(
            way.y.abs() < 1e-12,
            "the top's plane crosses the chart square to the line: {way:?}"
        );
        assert!(
            top_step(
                &shorter,
                &taller,
                Vec2::Y,
                [Vec2::Y, Vec2::Y],
                2.0,
                0.5,
                0.0
            )
            .is_none(),
            "a top along the line"
        );
        // Flanges already the gap apart beside the line need no run at all.
        let (run, _) = top_step(
            &shorter,
            &taller,
            Vec2::X,
            [Vec2::Y, Vec2::Y],
            2.0,
            0.5,
            0.5 - 1e-13,
        )
        .unwrap();
        assert_eq!(run, 0.0);
    }

    /// The same two flanges as sides: each 20 up its chart's y from the corner, on a bend 50 long
    /// along its chart's x. The shorter one, cut back 0.3 from the line, stands that far off the
    /// taller one's chart face, so 0.4 along the line makes the gap of 0.5.
    #[test]
    fn sides_at_a_corner_give_the_step_their_flanges_do() {
        let shorter = Rigid3 {
            x: Vec3::new(0.0, 1.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
            z: Vec3::new(1.0, 0.0, 0.0),
            shift: Vec3::new(0.0, 0.0, 0.0),
        };
        let taller = Rigid3 {
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
            z: Vec3::new(0.0, -1.0, 0.0),
            shift: Vec3::new(0.0, 0.0, 0.0),
        };
        let side = |place: Rigid3| Side {
            place,
            from: Vec2::ZERO,
            end: Vec2::new(0.0, 20.0),
            origin: Vec2::ZERO,
            along: Vec2::X,
            length: 50.0,
        };
        let (near, far) = (side(shorter), side(taller));
        let outline = |points: &[Vec2]| Loop2::polygon(points);
        let flange = outline(&[
            Vec2::ZERO,
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 20.0),
            Vec2::new(0.0, 20.0),
        ]);
        let top = top_from(&flange, &near).unwrap();
        assert!(
            (top.x - 1.0).abs() < 1e-12 && top.y.abs() < 1e-12,
            "{top:?}"
        );
        let (run, way) = side_step(&near, &far, top, 2.0, 0.5, 0.3, false).unwrap();
        assert!(
            (run - 0.4).abs() < 1e-12 && way.y.abs() < 1e-12,
            "{run} {way:?}"
        );
        // A flange that runs on outside the line past the side's end, and one that does not.
        let wide = outline(&[
            Vec2::ZERO,
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 40.0),
            Vec2::new(-3.0, 40.0),
            Vec2::new(-3.0, 25.0),
            Vec2::new(0.0, 20.0),
        ]);
        assert!(runs_outside(&wide, &far) && !runs_outside(&flange, &far));
        // A side that ends on no corner of the outline has no top there.
        assert!(
            top_from(
                &wide,
                &Side {
                    end: Vec2::new(0.0, 10.0),
                    ..near
                }
            )
            .is_none()
        );
        assert_eq!(
            foot(Vec2::new(1.0, 1.0), Vec2::X, Vec2::new(4.0, 5.0)),
            (3.0, Vec2::new(4.0, 1.0))
        );
        // A taller flange cut back 1 for a lap from the side's end: the outline rises on from the
        // step, which is no top. A notch deeper than the cut is the flange's own, and so is a top
        // that long.
        let lapped = outline(&[
            Vec2::ZERO,
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 40.0),
            Vec2::new(1.0, 40.0),
            Vec2::new(1.0, 20.0),
            Vec2::new(0.0, 20.0),
        ]);
        let notched = outline(&[
            Vec2::ZERO,
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 40.0),
            Vec2::new(0.0, 40.0),
            Vec2::new(0.0, 30.0),
            Vec2::new(5.0, 25.0),
            Vec2::new(5.0, 20.0),
            Vec2::new(0.0, 20.0),
        ]);
        assert!(lap_step_at(&lapped, &near, 1.0) && lap_step_at(&lapped, &near, 2.0));
        assert!(!lap_step_at(&lapped, &near, 0.5) && !lap_step_at(&lapped, &near, -1.0));
        assert!(!lap_step_at(&notched, &near, 1.0) && !lap_step_at(&flange, &near, 60.0));
        // A flange whose far side leans the way its near side does still ends at its top.
        let leaning = Side {
            end: Vec2::new(-34.0, 20.0),
            ..near
        };
        let trapezoid = outline(&[
            Vec2::ZERO,
            Vec2::new(50.0, 0.0),
            Vec2::new(84.0, 20.0),
            Vec2::new(-34.0, 20.0),
        ]);
        let top = top_from(&trapezoid, &leaning).unwrap();
        assert!(
            (top.x - 1.0).abs() < 1e-12 && top.y.abs() < 1e-12,
            "{top:?}"
        );
        assert!(!lap_step_at(&trapezoid, &leaning, 200.0));
    }

    /// A thickness or gap that is no length gives no distance and no step, without a panic.
    #[test]
    fn values_that_are_no_lengths_give_no_step() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        for thickness in [0.0, -1.0, f64::NAN] {
            assert_eq!(strips_apart([[-x, y], [y, -x]], thickness, [0.0, 2.5]), 0.0);
        }
        let place = Rigid3 {
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
            z: Vec3::new(0.0, -1.0, 0.0),
            shift: Vec3::new(0.0, 0.0, 0.0),
        };
        let shorter = Rigid3 {
            x: Vec3::new(0.0, 1.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
            z: Vec3::new(1.0, 0.0, 0.0),
            shift: Vec3::new(0.0, 0.0, 0.0),
        };
        for (thickness, gap) in [(2.0, f64::INFINITY), (2.0, f64::NAN), (f64::NAN, 0.5)] {
            let step = top_step(
                &shorter,
                &place,
                Vec2::new(1.0, -0.5),
                [Vec2::Y, Vec2::Y],
                thickness,
                gap,
                0.0,
            );
            assert!(step.is_none(), "{thickness} {gap}: {step:?}");
        }
    }

    /// A side given a makeshift end (up its line to `peak`, then square out to its own far end)
    /// counts as stepped to its own edge only once an edge runs to that end along the own edge
    /// and the makeshift one is gone.
    #[test]
    fn a_side_is_stepped_to_its_own_edge_only_without_its_makeshift_end() {
        let outline = |points: &[Vec2]| Loop2::polygon(points);
        // The own edge x = 0 from y = 0 to 30; the line x = 2 inside it, its peak at (2, 30).
        let own = [Vec2::ZERO, Vec2::new(0.0, 30.0)];
        let peak = Vec2::new(2.0, 30.0);
        let makeshift = outline(&[
            Vec2::new(2.0, 0.0),
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 40.0),
            Vec2::new(0.0, 40.0),
            Vec2::new(0.0, 30.0),
            peak,
        ]);
        let stepped = outline(&[
            Vec2::new(2.0, 0.0),
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 40.0),
            Vec2::new(0.0, 40.0),
            Vec2::new(0.0, 30.0),
            Vec2::new(0.0, 12.0),
            Vec2::new(2.0, 12.0),
        ]);
        // Set back whole: the makeshift end is still there, shorter.
        let set_back = outline(&[
            Vec2::new(2.0, 0.0),
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 40.0),
            Vec2::new(0.0, 40.0),
            Vec2::new(0.0, 30.0),
            Vec2::new(3.0, 30.0),
            Vec2::new(3.0, 10.0),
            Vec2::new(2.0, 10.0),
        ]);
        assert!(steps_to_own_edge(&stepped, own, peak));
        assert!(!steps_to_own_edge(&makeshift, own, peak));
        assert!(!steps_to_own_edge(&set_back, own, peak));
        assert!(same_way(
            [Vec2::ZERO, Vec2::X],
            [Vec2::X, Vec2::new(3.0, 1.0)],
            1e-9
        ));
        assert!(!same_way(
            [Vec2::ZERO, Vec2::X],
            [Vec2::X, Vec2::new(1.0, 1.0)],
            1e-9
        ));
        assert!(!same_way(
            [Vec2::ZERO, Vec2::ZERO],
            [Vec2::ZERO, Vec2::X],
            1e-9
        ));
    }
}
