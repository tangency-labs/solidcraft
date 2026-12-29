//! A sketch's curves as a STEP or IGES file takes them (#40200): one record curve for each curve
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

use cad_geom::bezier::cubic_off_chord;
use cad_geom::polyline::smooth_runs;
use cad_values::Vec3;
use solidcraft_kernel::api::record::brep::Curve as RecordCurve;
use solidcraft_kernel::api::record::curve_set::{CurveSet, SetCurve};
use solidcraft_sketch::{LinkGeom, WireCurve, WireSpace};

use crate::eval::SolvedSketch;
use crate::{DocError, Document, Mat, Result};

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
    let mut add = |name: &str, curves: Vec<WireCurve>| {
        out.set.curves.extend(curves.into_iter().map(|c| SetCurve { name: name.to_string(), curve: c.curve, interval: c.interval }));
    };
    for ((ci, curve), hidden) in ss.sketch.curves.iter().enumerate().zip(ss.sketch.cut_sources()) {
        if hidden || curve.construction || curve.centerline || curve.infinite || curve.spline_guide_owner().is_some() {
            continue;
        }
        add(&curve.id, planar(ss, ci));
    }
    for wire in ss.sketch.wires.iter().filter(|w| w.pts.len() > 1 && w.handle_of.is_none()) {
        let exact = crate::project::wire_exact_curves(wire)?;
        if exact.is_empty() || exact.iter().any(|c| matches!(c.curve, RecordCurve::SurfaceIntersection { .. })) {
            let (curves, off) = through(&wire.pts)?;
            if off > JOINT {
                out.fitted.push(FittedCurve { curve: wire.id.clone(), off });
            }
            add(&wire.id, curves);
        } else {
            add(&wire.id, exact.into_iter().map(joined).collect());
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

/// Planar curve `ci` in space, whole where one record curve is all of it.
fn planar(ss: &SolvedSketch, ci: usize) -> Vec<WireCurve> {
    let whole = match ss.sketch.curve_link_geom(ci) {
        Some(LinkGeom::Circle(center, radius)) => {
            let turn = cad_values::Seg2::Arc { center, radius, start: 0.0, sweep: std::f64::consts::TAU };
            solidcraft_kernel::sketch_record_curve(&ss.plane, &turn)
        }
        Some(LinkGeom::Ellipse { c, major, minor }) => solidcraft_kernel::sketch_record_ellipse(&ss.plane, c, major, minor),
        Some(LinkGeom::Spline { pts, control: true, degree, periodic: false, nurbs }) => match nurbs {
            Some(own) => {
                let weights = if own.weights.is_empty() { vec![1.0; pts.len()] } else { own.weights };
                solidcraft_kernel::sketch_record_spline(&ss.plane, usize::from(degree), &own.knots, &weights, &pts)
            }
            None => {
                let points: Vec<Vec3> = pts.iter().map(|p| cad_geom::sketch::plane_to_world(&ss.plane, *p)).collect();
                solidcraft_sketch::control_curve(&points, degree).map(|c| (c.curve, c.interval))
            }
        },
        Some(LinkGeom::Spline { .. }) => joined_beziers(ss, ci),
        _ => None,
    };
    match whole {
        Some((curve, interval)) => vec![WireCurve { curve, interval }],
        None => crate::project::sketch_curves(ss, ci),
    }
}

/// A planar spline drawn as Bézier pieces of one degree (one through fit points, a closed one) as
/// the one spline they make.
fn joined_beziers(ss: &SolvedSketch, ci: usize) -> Option<(RecordCurve, [f64; 2])> {
    let pieces: Vec<Vec<[f64; 2]>> = ss
        .sketch
        .exact_segs(ci)?
        .iter()
        .map(|seg| match seg {
            cad_values::Seg2::Cubic { p0, p1, p2, p3 } => Some([p0, p1, p2, p3].map(|p| [p.x, p.y]).to_vec()),
            cad_values::Seg2::Bezier { n, p } => Some(cad_geom::sketch::bezier_controls(*n, p).iter().map(|p| [p.x, p.y]).collect()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let flat = crate::kernel::curves::join_bezier_pieces(&pieces, JOINT).ok()?;
    let RecordCurve::Spline { knots, points } = flat else { return None };
    let degree = knots.len().checked_sub(points.len() + 1)?;
    let points: Vec<cad_values::Vec2> = points.iter().map(|p| cad_values::Vec2::new(p[0], p[1])).collect();
    solidcraft_kernel::sketch_record_spline(&ss.plane, degree, &knots, &vec![1.0; points.len()], &points)
}

/// A 3D curve's piece without the joints it runs through smoothly.
fn joined(c: WireCurve) -> WireCurve {
    match c.curve {
        RecordCurve::Spline { .. } => WireCurve { curve: crate::project3d::without_smooth_joints(&c.curve, JOINT), interval: c.interval },
        _ => c,
    }
}

/// A curve known by its points alone as splines through all of them, one from corner to corner,
/// and how far they stray from the straight pieces between the points at most. Two points in a
/// stretch are the line between them.
fn through(points: &[Vec3]) -> Result<(Vec<WireCurve>, f64)> {
    let (mut curves, mut off) = (Vec::new(), 0.0_f64);
    for run in smooth_runs(points, CORNER) {
        if let Some(spline) = crate::project::through_points(&run)? {
            if let RecordCurve::Spline { points, .. } = &spline.curve {
                let spans = points.windows(4).step_by(3).filter_map(|w| <[[f64; 3]; 4]>::try_from(w).ok());
                off = spans.map(|w| cubic_off_chord(w.map(Vec3::from))).fold(off, f64::max);
            }
            curves.push(joined(spline));
        } else if let [a, b] = run[..] {
            curves.push(WireCurve { curve: RecordCurve::Line { start: a.into(), end: b.into() }, interval: [0.0, 1.0] });
        }
    }
    Ok((curves, off))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath as _;
    use cad_geom::vec_geom::Vec3Geom as _;
    use solidcraft_sketch::{LinkKind, LinkSource, Sketch, find_profiles, solve};

    fn solved(mut sketch: Sketch) -> SolvedSketch {
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        let plane = cad_values::Plane::XY;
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
        assert_eq!(line.curve, RecordCurve::Line { start: [0.0; 3], end: [3.0, 4.0, 0.0] });
        assert_eq!(down.curve, RecordCurve::Line { start: arch[18].into(), end: [0.0, 0.0, -10.0] });
        let RecordCurve::Spline { knots, points } = &spline.curve else { panic!("{spline:?}") };
        assert_eq!(knots.len(), points.len() + 4);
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
}
