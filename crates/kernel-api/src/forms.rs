//! The record's analytic curves and surfaces as their exact NURBS forms: each call reads the
//! record's curve or surface into `cad-geom`'s [`forms`](cad_geom::forms), which does the maths,
//! and returns the form as a record curve or surface. Nothing is computed here.

use crate::record::brep::{Curve, Frame, Surface};
use cad_geom::forms::{self, Axes, RationalCurve, RationalSurface, Round, Torus};

pub use cad_geom::forms::{angle, param};

fn axes(f: &Frame) -> Axes {
    [f.origin, f.x_axis, f.y_axis]
}

fn frame([origin, x_axis, y_axis]: Axes) -> Frame {
    Frame { origin, x_axis, y_axis }
}

/// A cylinder, cone, sphere or torus as a round surface on its frame.
fn round(s: &Surface) -> Option<(Round, &Frame)> {
    Some(match s {
        Surface::Cylinder { frame, radius } => (Round::Cylinder { radius: *radius }, frame),
        Surface::Cone { frame, radius_at_origin, half_angle } => {
            (Round::Cone { radius_at_origin: *radius_at_origin, half_angle: *half_angle }, frame)
        }
        Surface::Sphere { frame, radius } => (Round::Sphere { radius: *radius }, frame),
        Surface::Torus { frame, major_radius, minor_radius, tube_start } => {
            (Round::Torus { major_radius: *major_radius, minor_radius: *minor_radius, tube_start: *tube_start }, frame)
        }
        _ => return None,
    })
}

/// `s` (a cylinder, cone, sphere or torus) on another frame.
fn reframed(s: &Surface, f: Frame) -> Option<Surface> {
    Some(match s {
        Surface::Cylinder { radius, .. } => Surface::Cylinder { frame: f, radius: *radius },
        Surface::Cone { radius_at_origin, half_angle, .. } => {
            Surface::Cone { frame: f, radius_at_origin: *radius_at_origin, half_angle: *half_angle }
        }
        Surface::Sphere { radius, .. } => Surface::Sphere { frame: f, radius: *radius },
        Surface::Torus { major_radius, minor_radius, tube_start, .. } => {
            Surface::Torus { frame: f, major_radius: *major_radius, minor_radius: *minor_radius, tube_start: *tube_start }
        }
        _ => return None,
    })
}

fn rational_curve(c: RationalCurve) -> Curve {
    Curve::RationalSpline { knots: c.knots, homogeneous: c.homogeneous }
}

fn rational_surface(s: RationalSurface) -> Surface {
    Surface::RationalSpline { u_knots: s.u_knots, v_knots: s.v_knots, homogeneous: s.homogeneous }
}

/// The NURBS form of a line, circle or ellipse edge and its interval in the form's parameter
/// ([`forms::line`], [`forms::conic`]); `None` for another kind, or an arc of more than one turn.
pub fn curve(c: &Curve, interval: [f64; 2]) -> Option<(Curve, [f64; 2])> {
    match c {
        Curve::Line { start, end } => {
            let (knots, points) = forms::line(*start, *end, interval);
            Some((Curve::Spline { knots, points }, interval))
        }
        Curve::Circle { frame, radius } => forms::conic(&axes(frame), [*radius; 2], interval).map(|(c, t)| (rational_curve(c), t)),
        Curve::Ellipse { frame, radii } => forms::conic(&axes(frame), *radii, interval).map(|(c, t)| (rational_curve(c), t)),
        _ => None,
    }
}

/// The NURBS form of a cylinder, cone, sphere or torus face over `domain` (in the label's
/// parameters: angles, and the height along the axis of a cylinder or cone) and the domain in the
/// form's parameters; `None` for another kind, or a domain of more than one turn.
pub fn surface(s: &Surface, domain: [[f64; 2]; 2]) -> Option<(Surface, [[f64; 2]; 2])> {
    surface_within(s, domain, 0.0)
}

/// How many quarters a cylinder, cone, sphere or torus face over `[u, v]` spans about the axis
/// on its frame's quarter grid ([`forms::turn_quarters`]). `None` for another surface.
pub fn turn_quarters(s: &Surface, domain: [[f64; 2]; 2], tolerance: f64) -> Option<usize> {
    forms::turn_quarters(&round(s)?.0, domain, tolerance)
}

/// A cylinder, cone, sphere or torus with its frame turned by `angle` about its own axis
/// ([`forms::turned`]). `None` for another surface.
pub fn turned(s: &Surface, angle: f64) -> Option<Surface> {
    let (_, f) = round(s)?;
    reframed(s, frame(forms::turned(&axes(f), angle)?))
}

/// `s` with its frame turned about its own axis to share `reference`'s quarter grid
/// ([`forms::aligned_to_frame`]). `None` for another surface or axis.
pub fn aligned_to_frame(s: &Surface, reference: &Frame, tol: f64) -> Option<Surface> {
    let (_, f) = round(s)?;
    reframed(s, frame(forms::aligned_to_frame(&axes(f), &axes(reference), tol)?))
}

/// How many quarters a torus face over `[u, v]` spans along its tube ([`forms::tube_quarters`]).
/// `None` for another surface.
pub fn tube_quarters(s: &Surface, domain: [[f64; 2]; 2], tolerance: f64) -> Option<usize> {
    let Surface::Torus { .. } = s else { return None };
    forms::tube_quarters(&round(s)?.0, domain, tolerance)
}

/// A torus with its tube start moved on by `angle` ([`forms::tube_start_turned`]). `None` for
/// another surface.
pub fn tube_turned(s: &Surface, angle: f64) -> Option<Surface> {
    let Surface::Torus { frame, major_radius, minor_radius, tube_start } = s else { return None };
    Some(Surface::Torus {
        frame: frame.clone(),
        major_radius: *major_radius,
        minor_radius: *minor_radius,
        tube_start: forms::tube_start_turned(*tube_start, angle),
    })
}

/// [`surface`] for a face whose boundary lies within `tolerance` (mm) of its surface
/// ([`forms::round_form`]; a placed revolution: [`forms::revolution_form`]).
pub fn surface_within(s: &Surface, domain: [[f64; 2]; 2], tolerance: f64) -> Option<(Surface, [[f64; 2]; 2])> {
    surface_on(s, domain, tolerance, false)
}

/// The NURBS form of a cylinder, cone, sphere or torus face over `domain` on arcs of the face's
/// own wherever its range is short of a turn ([`forms::round_form`] with `own`). Repair Part
/// rebuilds a refused face on it and has SMLib make its pcurves.
pub fn surface_on_own_arcs(s: &Surface, domain: [[f64; 2]; 2], tolerance: f64) -> Option<(Surface, [[f64; 2]; 2])> {
    let (kind, f) = round(s)?;
    forms::round_form(&kind, &axes(f), domain, tolerance, true).map(|(s, d)| (rational_surface(s), d))
}

fn surface_on(s: &Surface, domain: [[f64; 2]; 2], tolerance: f64, own: bool) -> Option<(Surface, [[f64; 2]; 2])> {
    if let Surface::PlacedRevolution { profile, origin, axis, matrix, forward } = s {
        let along = if *forward { domain[0] } else { domain[1] };
        let p = profile_nurbs(profile, Some(along))?;
        let fp = match profile.as_ref() {
            Curve::Circle { .. } | Curve::Ellipse { .. } => curve(profile, along)?.1,
            _ => along,
        };
        return forms::revolution_form(&p, fp, *origin, *axis, matrix, *forward, domain).map(|(s, d)| (rational_surface(s), d));
    }
    let (kind, f) = round(s)?;
    forms::round_form(&kind, &axes(f), domain, tolerance, own).map(|(s, d)| (rational_surface(s), d))
}

/// A circle edge labelled on another frame about the same axis ([`forms::circle_on_frame`]).
/// `None` when the circle is not about `frame`'s axis.
pub fn on_frame(c: &Curve, interval: [f64; 2], frame_to: &Frame, tol: f64) -> Option<(Curve, [f64; 2])> {
    let Curve::Circle { frame: own, radius } = c else { return None };
    let (f, iv) = forms::circle_on_frame(&axes(own), interval, &axes(frame_to), tol)?;
    Some((Curve::Circle { frame: frame(f), radius: *radius }, iv))
}

/// A torus of the record as `cad-geom`'s.
fn torus(s: &Surface) -> Option<Torus> {
    let Surface::Torus { frame, major_radius, minor_radius, tube_start } = s else { return None };
    Some(Torus { frame: axes(frame), major_radius: *major_radius, minor_radius: *minor_radius, tube_start: *tube_start })
}

/// A circle edge round a torus's tube, labelled from the tube start ([`forms::circle_on_tube`]).
/// `None` for another circle or surface.
pub fn on_tube(c: &Curve, interval: [f64; 2], torus_surface: &Surface, tol: f64) -> Option<(Curve, [f64; 2])> {
    let Curve::Circle { frame: own, radius } = c else { return None };
    let t = torus(torus_surface)?;
    let (f, iv) = forms::circle_on_tube(&axes(own), *radius, interval, &t, tol)?;
    Some((Curve::Circle { frame: frame(f), radius: *radius }, iv))
}

/// Whether a circle round a torus's tube that is about `frame`'s axis has one quarter grid on
/// both ([`forms::circle_tube_on_grid`]). `None` when it is not such a circle.
pub fn tube_on_grid(c: &Curve, interval: [f64; 2], frame_to: &Frame, torus_surface: &Surface, tol: f64) -> Option<bool> {
    let Curve::Circle { frame: own, radius } = c else { return None };
    let t = torus(torus_surface)?;
    forms::circle_tube_on_grid(&axes(own), *radius, interval, &axes(frame_to), &t, tol)
}

/// The frame of a cylinder, cone, sphere or torus, or of a placed revolution
/// ([`forms::revolution_frame`]); `None` for another surface.
pub fn frame_of(s: &Surface) -> Option<Frame> {
    match s {
        Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } | Surface::Sphere { frame, .. } | Surface::Torus { frame, .. } => {
            Some(frame.clone())
        }
        Surface::PlacedRevolution { profile, origin, axis, matrix, .. } => {
            let p = profile_nurbs(profile, None)?;
            Some(frame(forms::revolution_frame(&p.homogeneous, *origin, *axis, matrix)?))
        }
        _ => None,
    }
}

/// A revolution's profile as a NURBS: a B-spline or NURBS as it is (a B-spline's points at
/// weight 1), a line or conic as its form over `range` (`None` without a range).
fn profile_nurbs(profile: &Curve, range: Option<[f64; 2]>) -> Option<RationalCurve> {
    let formed;
    let c = match profile {
        Curve::Spline { .. } | Curve::RationalSpline { .. } => profile,
        other => {
            formed = curve(other, range?)?.0;
            &formed
        }
    };
    match c {
        Curve::Spline { knots, points } => {
            Some(RationalCurve { knots: knots.clone(), homogeneous: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect() })
        }
        Curve::RationalSpline { knots, homogeneous } => Some(RationalCurve { knots: knots.clone(), homogeneous: homogeneous.clone() }),
        _ => None,
    }
}

/// An edge's label and NURBS form: a circle about the axis of one of `frames` (the cylinder,
/// cone, sphere and torus faces it bounds) is labelled on that frame ([`on_frame`]), so its form
/// lies on that face's quarter grid; a circle or ellipse then has its form ([`curve`]). The label
/// with its interval, and the form with its own; `None` for an arc of more than one turn.
pub fn edge<'a>(
    c: &Curve,
    interval: [f64; 2],
    frames: impl IntoIterator<Item = &'a Frame>,
    tol: f64,
) -> Option<(Curve, [f64; 2], Option<(Curve, [f64; 2])>)> {
    edge_on(c, interval, frames, &[], tol)
}

/// [`edge`], with the torus faces the edge bounds: a circle round one of their tubes that is
/// about none of `frames`' axes is labelled from that torus's tube start ([`on_tube`]), so its
/// form lies on the face's quarter grid along the tube.
pub fn edge_on<'a>(
    c: &Curve,
    interval: [f64; 2],
    frames: impl IntoIterator<Item = &'a Frame>,
    tori: &[Surface],
    tol: f64,
) -> Option<(Curve, [f64; 2], Option<(Curve, [f64; 2])>)> {
    let (label, iv) = frames
        .into_iter()
        .find_map(|f| on_frame(c, interval, f, tol))
        .or_else(|| tori.iter().find_map(|t| on_tube(c, interval, t, tol)))
        .unwrap_or_else(|| (c.clone(), interval));
    let form = match label {
        Curve::Circle { .. } | Curve::Ellipse { .. } => Some(curve(&label, iv)?),
        _ => None,
    };
    Some((label, iv, form))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// An arc from inside a quarter to past the fourth quarter line on from it needs five quarters
    /// of its frame's grid; its form is cut to the arc, as solidcore's is (one implementation,
    /// `cad_geom::forms::conic`): its knots run from the arc's start to its end and no further
    /// (at most one turn, four form parameters), and its end control points are the arc's ends,
    /// `origin + r·(cos t, sin t)` on the frame.
    #[test]
    fn a_five_quarter_arcs_form_ends_where_the_arc_does() {
        let frame = Frame { origin: [1.0, 2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
        let (r, [t0, t1]) = (7.0, [1.0, 6.5]);
        let (form, on) = curve(&Curve::Circle { frame, radius: r }, [t0, t1]).unwrap();
        let Curve::RationalSpline { knots, homogeneous } = form else { panic!("a circle's form is rational: {form:?}") };
        assert_eq!(on, [param(t0), param(t1)]);
        assert_eq!((knots[0], knots[knots.len() - 1]), (on[0], on[1]));
        assert!(on[1] - on[0] <= 4.0, "more than one turn: {on:?}");
        let point = |h: &[f64; 4]| [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
        for (h, t) in [(&homogeneous[0], t0), (&homogeneous[homogeneous.len() - 1], t1)] {
            let (p, want) = (point(h), [1.0 + r * t.det_cos(), 2.0 + r * t.det_sin(), 3.0]);
            assert!((0..3).all(|i| (p[i] - want[i]).abs() <= 1e-13 * r), "{p:?} vs {want:?}");
        }
    }
}
