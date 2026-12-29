//! A sketch's curves as a STEP or IGES file takes them (#40200): one curve for each curve
//! the sketch draws, named by its id, in a set named after the sketch.
//!
//! The curves a sketch draws are its planar curves and its 3D curves but for the ones that only
//! help to draw them: construction lines and centrelines, the tangent handles and control polygons
//! of its splines, and the linked curves its cut pieces stand in for. Points are no curves.
//!
//! A curve goes as what it is: a line, a circle or an arc of one, an ellipse, a spline on its own
//! control points and knots. A spline through fit points is the cubic spline it is drawn as. Only
//! a linked 3D curve that is known by its points alone (one projected onto a face, say) has no
//! exact form: a spline through all of those points stands for it, and [`FittedCurve`] says how
//! far that strays from the straight pieces the sketch draws between them.

use scx_curve::Curve;
use solidcraft_kernel::{CurveSet, SetCurve};
use solidcraft_math::polyline::smooth_runs;
use solidcraft_sketch::{ExactCurve, LinkGeom, WireCurve, WireSpace};
use solidcraft_values::Vec3;

use crate::eval::SolvedSketch;
use crate::scx_values::{line_through, scx_pieces, xp};
use crate::{DocError, Document, Mat, Result};

/// A curve and the interval of its parameter it runs over.
type Piece = (Curve, [f64; 2]);

/// How far (mm) taking the joints out of a spline drawn in pieces may move it, and how far off a
/// spline through points needs no word: rounding.
const JOINT: f64 = 1e-9;

/// The turn (radians) past which two pieces of a curve known by its points meet at a corner, which
/// the spline through the points keeps.
const CORNER: f64 = std::f64::consts::FRAC_PI_6;

/// A sketch's curves for a file, and the ones that are not exact in it.
#[derive(Clone, Debug, Default)]
pub struct SketchCurveSet {
    /// The curves, in the coordinates of the sketch they were read from.
    pub set: CurveSet,
    /// The curves the file has no exact form for.
    pub fitted: Vec<FittedCurve>,
}

/// A curve known by its points alone, written as a spline through them.
#[derive(Clone, Debug, PartialEq)]
pub struct FittedCurve {
    /// Its id in the sketch.
    pub curve: String,
    /// The farthest (mm) the spline can be from the straight pieces between the points.
    pub off: f64,
}

/// The curves `ss` draws. Empty for a sketch that draws none.
///
/// # Errors
/// A curve with numbers that are not finite.
pub fn sketch_curve_set(ss: &SolvedSketch) -> Result<SketchCurveSet> {
    let mut out = SketchCurveSet { set: CurveSet { name: ss.name.clone(), curves: Vec::new() }, fitted: Vec::new() };
    let mut add = |name: &str, curves: Vec<Piece>| {
        out.set.curves.extend(curves.into_iter().map(|(curve, interval)| SetCurve { name: name.to_string(), curve, interval }));
    };
    for ((ci, curve), hidden) in ss.sketch.curves.iter().enumerate().zip(ss.sketch.cut_sources()) {
        if hidden || curve.construction || curve.centerline || curve.infinite || curve.spline_guide_owner().is_some() {
            continue;
        }
        add(&curve.id, planar(ss, ci)?);
    }
    for wire in ss.sketch.wires.iter().filter(|w| w.pts.len() > 1) {
        let exact = crate::project::wire_exact_curves(wire)?;
        // An older design's intersection curve has no scx form: it goes by its points.
        if let Some(exact) = scx_pieces(&exact).filter(|pieces| !pieces.is_empty()) {
            add(&wire.id, exact.into_iter().map(joined).collect());
        } else {
            let (curves, off) = through(&wire.pts)?;
            if off > JOINT {
                out.fitted.push(FittedCurve { curve: wire.id.clone(), off });
            }
            add(&wire.id, curves);
        }
    }
    Ok(out)
}

/// `ss`, a sketch as the model has it before occurrences place it, in the frame of its own
/// component: its 3D curves that stay where they are in the world are taken into it from the
/// component's first placement, where the sketch is drawn.
///
/// # Errors
/// A placement that has no inverse.
pub fn sketch_in_component(doc: &Document, ss: &SolvedSketch) -> Result<SolvedSketch> {
    let component = doc.feature(ss.feature).map_or(0, |f| f.component);
    Ok(crate::eval::path_in_frame(doc, ss, component)?.into_owned())
}

/// `ss`, a sketch as the model has it before occurrences place it, in the frame of the placement
/// of its component that has the world transform `placed`: its 3D curves that stay where they are
/// in the world are taken into it from there.
///
/// # Errors
/// A placement that has no inverse.
pub fn sketch_in_placement(ss: &SolvedSketch, placed: &Mat) -> Result<SolvedSketch> {
    let inverse = crate::mat_inverse(placed).ok_or_else(|| DocError::Invalid("the sketch's placement is not invertible".into()))?;
    Ok(crate::eval::path_with_frame(ss, &crate::IDENTITY, &inverse)?.into_owned())
}

/// `ss`, a sketch where the world state draws it, at another placement of its component `delta`
/// away ([`crate::SketchCopy`]). Its 3D curves that stay where they are in the world have no copy
/// there and are left out.
///
/// # Errors
/// A move that leaves the sketch's plane none.
pub fn sketch_at_copy(ss: &SolvedSketch, delta: &Mat) -> Result<SolvedSketch> {
    let mut copy = crate::eval::path_with_frame(ss, delta, &crate::IDENTITY)?.into_owned();
    copy.sketch.wires.retain(|w| w.space == WireSpace::Component);
    Ok(copy)
}

/// Planar curve `ci` in space, whole where one curve is all of it.
fn planar(ss: &SolvedSketch, ci: usize) -> Result<Vec<Piece>> {
    let whole = match ss.sketch.curve_link_geom(ci) {
        Some(LinkGeom::Circle(center, radius)) => {
            let turn = solidcraft_values::Seg2::Arc { center, radius, start: 0.0, sweep: std::f64::consts::TAU };
            solidcraft_kernel::sketch_record_curve(&ss.plane, &turn)
        }
        Some(LinkGeom::Ellipse { c, major, minor }) => solidcraft_kernel::sketch_record_ellipse(&ss.plane, c, major, minor),
        Some(LinkGeom::Spline { pts, control: true, degree, periodic: false, nurbs }) => match nurbs {
            Some(own) => {
                let weights = if own.weights.is_empty() { vec![1.0; pts.len()] } else { own.weights };
                solidcraft_kernel::sketch_record_spline(&ss.plane, usize::from(degree), &own.knots, &weights, &pts)
            }
            None => {
                let points: Vec<Vec3> = pts.iter().map(|p| solidcraft_math::sketch::plane_to_world(&ss.plane, *p)).collect();
                solidcraft_sketch::control_curve(&points, degree).and_then(|c| c.to_scx())
            }
        },
        Some(LinkGeom::Spline { .. }) => joined_beziers(ss, ci),
        _ => None,
    };
    match whole {
        Some(whole) => Ok(vec![whole]),
        None => exact_pieces(&crate::project::sketch_curves(ss, ci)),
    }
}

/// scx's curves of `pieces`, refused where one has none.
fn exact_pieces(pieces: &[WireCurve]) -> Result<Vec<Piece>> {
    scx_pieces(pieces).ok_or_else(|| DocError::Invalid("a sketch curve has no exact form".into()))
}

/// A planar spline drawn as Bézier pieces of one degree (one through fit points, a closed one) as
/// the one spline they make.
fn joined_beziers(ss: &SolvedSketch, ci: usize) -> Option<Piece> {
    let pieces: Vec<Vec<[f64; 2]>> = ss
        .sketch
        .exact_segs(ci)?
        .iter()
        .map(|seg| match seg {
            solidcraft_values::Seg2::Cubic { p0, p1, p2, p3 } => Some([p0, p1, p2, p3].map(|p| [p.x, p.y]).to_vec()),
            solidcraft_values::Seg2::Bezier { n, p } => Some(solidcraft_math::sketch::bezier_controls(*n, p).iter().map(|p| [p.x, p.y]).collect()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let flat = crate::kernel::curves::join_bezier_pieces(&pieces, JOINT).ok()?;
    let (knots, points) = (flat.knots(), flat.points());
    let degree = knots.len().checked_sub(points.len() + 1)?;
    let points: Vec<solidcraft_values::Vec2> = points.iter().map(|p| solidcraft_values::Vec2::new(p[0], p[1])).collect();
    solidcraft_kernel::sketch_record_spline(&ss.plane, degree, knots, &vec![1.0; points.len()], &points)
}

/// A 3D curve's piece without the joints it runs through smoothly.
fn joined((curve, interval): Piece) -> Piece {
    let plain = matches!(&curve, Curve::Nurbs(n) if n.weights().is_none());
    (if plain { crate::project3d::without_smooth_joints_scx(&curve, JOINT) } else { curve }, interval)
}

/// How far the cubic Bézier `points` strays from its chord at most: a bound, exact when both inner
/// points lie equally far off on one side of a chord they are beside. The distance to a segment is
/// convex and is 0 at both ends, so at `x` it is at most `3x(1 - x)² + 3x²(1 - x)`, itself at most
/// 3/4, of the inner points' larger distance, which is scx's [`scx_curve::cubic::cubic_chord_bound`].
///
/// The bound holds the rounding of that distance: up to 16 roundings of the largest coordinate and
/// a relative part of 8, both taken with room to spare.
fn cubic_off_chord(points: [Vec3; 4]) -> f64 {
    use solidcraft_math::interval::gamma;
    let largest = points.iter().flat_map(|p| [p.x, p.y, p.z]).fold(0.0, |m: f64, x| m.max(x.abs()));
    0.75 * (scx_curve::cubic::cubic_chord_bound(points.map(xp)) * (1.0 + gamma(8)) + gamma(16) * largest)
}

/// A curve known by its points alone as splines through all of them, one from corner to corner,
/// and how far they stray from the straight pieces between the points at most. Two points in a
/// stretch are the line between them.
fn through(points: &[Vec3]) -> Result<(Vec<Piece>, f64)> {
    let (mut curves, mut off) = (Vec::new(), 0.0_f64);
    for run in smooth_runs(points, CORNER) {
        if let Some(spline) = crate::project::through_points(&run)? {
            if let ExactCurve::Spline { points, .. } = &spline.curve {
                let spans = points.windows(4).step_by(3).filter_map(|w| <[[f64; 3]; 4]>::try_from(w).ok());
                off = spans.map(|w| cubic_off_chord(w.map(Vec3::from))).fold(off, f64::max);
            }
            curves.extend(exact_pieces(&[spline])?.into_iter().map(joined));
        } else if let [a, b] = run[..] {
            let line = line_through(a, b).ok_or_else(|| DocError::Invalid("a 3D sketch curve has two points that make no line".into()))?;
            curves.push((line, [0.0, 1.0]));
        }
    }
    Ok((curves, off))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::bspline::{HPoint, bezier_point};
    use solidcraft_math::Vec3Geom as _;
    use solidcraft_math::det::DetMath as _;
    use solidcraft_sketch::{LinkKind, LinkSource, Sketch, find_profiles, solve};

    fn solved(mut sketch: Sketch) -> SolvedSketch {
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        let plane = solidcraft_values::Plane::XY;
        SolvedSketch {
            feature: 1,
            name: "Rim".into(),
            plane,
            sketch,
            report,
            profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
            guessed_side_names: false,
        }
    }

    /// A linked curve known by its points alone is a spline through every one of them, broken at
    /// its corner, and what is said of it bounds how far the spline is from the straight pieces.
    /// Two points are a line, which is exact, and a point is no curve.
    #[test]
    fn a_curve_known_by_its_points_is_a_spline_through_them() {
        let v = Vec3::new;
        // An arch of radius 10 in steps of 10°, then straight down from its end.
        let step = std::f64::consts::PI / 18.0;
        let on_arch = |t: f64| v(10.0 * t.det_cos(), 0.0, 10.0 * t.det_sin());
        let mut arch: Vec<Vec3> = (0..=18).map(|i| on_arch(step * f64::from(i))).collect();
        arch.push(v(0.0, 0.0, -10.0));
        let mut sketch = Sketch::new();
        let wires = [arch.clone(), vec![v(0.0, 0.0, 0.0), v(3.0, 4.0, 0.0)], vec![v(1.0, 1.0, 1.0)]];
        sketch.add_link_with_wires(LinkKind::Include, LinkSource::Origin, &[], &wires).unwrap();
        let ids: Vec<String> = sketch.wires.iter().map(|w| w.id.clone()).collect();
        let SketchCurveSet { set, fitted } = sketch_curve_set(&solved(sketch)).unwrap();
        assert_eq!(set.name, "Rim");
        let [spline, down, line] = &set.curves[..] else { panic!("{set:?}") };
        assert_eq!([&spline.name, &down.name, &line.name], [&ids[0], &ids[0], &ids[1]]);
        for (straight, start, end) in [(line, v(0.0, 0.0, 0.0), v(3.0, 4.0, 0.0)), (down, arch[18], v(0.0, 0.0, -10.0))] {
            assert!(matches!(straight.curve, Curve::Line(_)), "{straight:?}");
            let ends = straight.interval.map(|t| solidcraft_kernel::curves::curve_point(&straight.curve, t).unwrap());
            assert!(ends[0].dist(start) < 1e-12 && ends[1].dist(end) < 1e-12, "{ends:?}");
        }
        let Curve::Nurbs(nurbs) = &spline.curve else { panic!("{spline:?}") };
        assert_eq!(nurbs.knots().len(), nurbs.points().len() + 4);
        let at = |t: f64| solidcraft_kernel::curves::curve_point(&spline.curve, t).unwrap();
        let [t0, t1] = spline.interval;
        let samples: Vec<Vec3> = (0..=2000).map(|i| at(t0 + (t1 - t0) * f64::from(i) / 2000.0)).collect();
        for p in &arch[..19] {
            assert!(samples.iter().any(|q| q.dist(*p) < 0.02), "{p:?}");
        }
        let [FittedCurve { curve, off }] = &fitted[..] else { panic!("{fitted:?}") };
        assert_eq!(curve, &ids[0]);
        // The arc rises 10 (1 - cos 5°) = 0.038 mm over a chord of 10°.
        let gap = |q: &Vec3| arch[..19].windows(2).map(|c| q.dist_to_segment(c[0], c[1])).fold(f64::INFINITY, f64::min);
        let farthest = samples.iter().map(gap).fold(0.0, f64::max);
        assert!(farthest > 0.03 && farthest <= *off && *off < 0.1, "{farthest} {off}");
    }

    /// A symmetric arch with its inner points 4 off its chord rises to 3 at its middle, which is
    /// the bound but for its rounding, 16 units of 2^-53 of the 10 its coordinates reach; no cubic
    /// goes past the bound, an S and one that overshoots its end among them. Nor does one far from
    /// the origin whose inner points round onto the chord: at a quarter it is 6.27e-12 off, worked
    /// out in fractions.
    #[test]
    fn a_cubic_stays_within_its_bound_off_its_chord() {
        let v = Vec3::new;
        let arch = [v(0.0, 0.0, 0.0), v(3.0, 0.0, 4.0), v(7.0, 0.0, 4.0), v(10.0, 0.0, 0.0)];
        assert!((3.0..3.0 + 1e-13).contains(&cubic_off_chord(arch)));
        let snake = [v(0.0, 0.0, 0.0), v(3.0, 5.0, 0.0), v(7.0, -5.0, 1.0), v(10.0, 0.0, 0.0)];
        let over = [v(0.0, 0.0, 0.0), v(3.0, 0.0, 1.0), v(16.0, 0.0, 2.0), v(10.0, 0.0, 0.0)];
        let farthest = |c: [Vec3; 4]| {
            let ctrl = c.map(|p| HPoint::weighted(p, 1.0));
            (0..=1000)
                .filter_map(|i| bezier_point(&ctrl, f64::from(i) / 1000.0).project())
                .fold(0.0, |m: f64, p| m.max(p.dist_to_segment(c[0], c[3])))
        };
        assert!((farthest(arch) - 3.0).abs() < 1e-12);
        for c in [snake, over] {
            assert!(farthest(c) > 0.0 && farthest(c) <= cubic_off_chord(c), "{c:?}");
        }
        let straight =
            [v(1_000_000.0, 1_000_000.0, 0.0), v(1_000_003.0, 1_000_000.9, 0.0), v(1_000_007.0, 1_000_002.1, 0.0), v(1_000_010.0, 1_000_003.0, 0.0)];
        assert!((6.27e-12..1e-8).contains(&cubic_off_chord(straight)));
    }
}
