//! Target triangle size: one side length per face, so triangles come out about equilateral
//! (well-shaped triangles shade evenly) and as small as the surface needs.
//!
//! A flat face (a plane, or a spline lying in one) has no size: any triangulation of its
//! boundary is exact, so it gets no interior cells and its straight edges no extra nodes.
//! A curved face's size is the smallest of the body's longest side, the length over which the surface
//! normal turns the caller's facet angle (when one is given, see [`Turn`]), and the chord that
//! sags the tolerance; an edge takes the smaller size of its two faces, so a curved face and
//! its flat neighbour meet at the same spacing.

use solidcore::Vec3;
use crate::vec::VecExt as _;
use solidcore::eval::CurveEval;
use solidcore::eval::plan::EvalSurface;
use solidcore_convert as kernel;
use solidcore_record::brep;

use super::uv::Domain;
use solidcore::math::det;

/// Longest side, as a fraction of the body's extent.
const MAX_LEN_FRACTION: f64 = 1.0 / 5.0;
/// Longest side relative to the side the curvature asks for: along a straight direction (a
/// cylinder's axis) cells may be this many times longer than across it. 2: cells stay close to
/// square (patches mesh as grids) without doubling the rows along every straight surface.
const ASPECT: f64 = 2.0;
/// Shortest side the aspect limit may ask for, as a fraction of the longest side. A bend whose
/// radius is tiny next to the body (a hem) would otherwise tie the whole length of its
/// straight edges to that radius; along a straight direction the normal does not turn, so
/// long triangles there shade exactly, and the turn and sag limits still divide the bend
/// across.
const MIN_LEN_FRACTION: f64 = 1.0 / 4.0;
/// Curvature samples per parameter direction.
const SAMPLES: usize = 9;

/// Most segments a face's boundary may get from the facet angle: past it, the face's curved
/// edges are sampled again at twice the angle (a plate with a thousand small holes is not worth
/// a hundred times the work to draw each hole round).
pub const MAX_ANGLE_BOUNDARY: usize = 4096;
/// How often the angle is doubled for a crowded face before only the chord tolerance is left.
pub(crate) const MAX_RELAX: u8 = 4;

/// The most one facet may turn (radians): an edge segment's tangent or a cell's surface normal.
/// The angle divides only where a facet would sag more than `floor` (mm), so a radius far below
/// the tolerance keeps its chord facets.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turn {
    pub angle: f64,
    pub floor: f64,
}

impl Turn {
    /// Whether a facet that turns `angle` and sags `sag` from the surface must be divided.
    pub(crate) fn exceeds(&self, angle: f64, sag: f64) -> bool {
        sag > self.floor && angle > self.angle
    }

    /// The angle doubled `level` times, for a crowded face (see [`MAX_ANGLE_BOUNDARY`]); from
    /// level [`MAX_RELAX`], or past half a turn, no angle at all (the tolerance alone).
    pub(crate) fn relaxed(&self, level: u8) -> Option<Turn> {
        let angle = self.angle * f64::from(1u32 << u32::from(level.min(MAX_RELAX)));
        (level == 0 || (level < MAX_RELAX && angle < std::f64::consts::PI)).then_some(Turn { angle, ..*self })
    }
}

/// The turns a chord or a facet in the box of a finer plan is held to: the finer rules' own, and the one that
/// holds outside, which may ask for more where one of the two has the smaller angle and the other lets
/// a facet sag less.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turns {
    pub own: Turn,
    pub outside: Option<Turn>,
}

impl Turns {
    /// Whether either must have a facet that turns `angle` and sags `sag` divided.
    pub(crate) fn exceeds(&self, angle: f64, sag: f64) -> bool {
        self.own.exceeds(angle, sag) || self.outside.is_some_and(|t| t.exceeds(angle, sag))
    }
}

/// The chord tolerance, the longest side and the facet angle of one body.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rules {
    pub tol: f64,
    pub max_len: f64,
    pub turn: Option<Turn>,
    /// The box these rules hold in, when they are the finer ones of a plan made for a view close
    /// up on a part of the body ([`crate::plan_finer_in`]), and the rules outside it.
    pub focus: Option<Focus>,
}

/// A box, and the chord tolerance and facet angle that hold outside it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Focus {
    pub within: cad_geom::Aabb3,
    pub tol: f64,
    pub turn: Option<Turn>,
}

impl Focus {
    /// Whether the ball of radius `r` about `p` reaches into the box.
    fn meets(&self, p: Vec3, r: f64) -> bool {
        let gap = |x: f64, lo: f64, hi: f64| (lo - x).max(x - hi).max(0.0);
        let (lo, hi) = (self.within.min, self.within.max);
        let (x, y, z) = (gap(p.x, lo.x, hi.x), gap(p.y, lo.y, hi.y), gap(p.z, lo.z, hi.z));
        x * x + y * y + z * z <= r * r
    }
}

impl Rules {
    /// The rules for what the ball of radius `r` about `p` holds, a segment or a triangle. What
    /// only touches the box is held to the finer rules, so nothing coarse reaches into it. The curve
    /// or the surface over it may leave the ball, but not by more than the outside tolerance where
    /// the outside rules take it ([`super::edges::BETWEEN`] for what they do not measure): so the
    /// ball is taken that much larger, and one that runs into the box is held to the finer rules.
    pub(crate) fn at(&self, p: Vec3, r: f64) -> Rules {
        match self.focus {
            Some(f) if !f.meets(p, r + super::edges::BETWEEN * f.tol) => self.outside(),
            _ => *self,
        }
    }

    /// The rules for the segment or the side from `a` to `b`.
    pub(crate) fn along(&self, a: Vec3, b: Vec3) -> Rules {
        if self.focus.is_none() {
            return *self;
        }
        self.at((a + b) * 0.5, 0.5 * a.dist(b))
    }

    /// The rules for the triangle `t`.
    pub(crate) fn over(&self, t: [Vec3; 3]) -> Rules {
        if self.focus.is_none() {
            return *self;
        }
        let [a, b, c] = t;
        let m = (a + b + c) * (1.0 / 3.0);
        self.at(m, m.dist(a).max(m.dist(b)).max(m.dist(c)))
    }

    /// The facet angles these rules hold a chord to: their own, and the one outside the box as well
    /// where they are the finer ones.
    pub(crate) fn turns(&self) -> Option<Turns> {
        self.turn.map(|own| Turns { own, outside: self.focus.and_then(|f| f.turn) })
    }

    /// The rules outside the box: those of the body's own plan.
    pub(crate) fn outside(&self) -> Rules {
        self.focus.map_or(*self, |f| Rules { tol: f.tol, max_len: self.max_len.max(f.tol), turn: f.turn, focus: None })
    }

    /// Rules for a body of extent `extent` (see [`extent`]).
    pub(crate) fn new(tol: f64, extent: f64, turn: Option<Turn>) -> Rules {
        let max_len = if extent.is_finite() && extent > 0.0 { extent * MAX_LEN_FRACTION } else { f64::INFINITY };
        Rules { tol, max_len: max_len.max(tol), turn, focus: None }
    }

    /// The side length for a curvature `k` (1/mm): the chord sags at most the tolerance across
    /// it, and the normal turns at most the facet angle where that turn sags above its floor.
    fn for_curvature(&self, k: f64) -> f64 {
        if !(k.is_finite() && k > 0.0) {
            return self.max_len;
        }
        let r = 1.0 / k;
        let mut across = (8.0 * r * self.tol).sqrt();
        if let Some(t) = self.turn
            && r * (1.0 - det::cos(0.5 * t.angle)) > t.floor
        {
            across = across.min(r * t.angle);
        }
        let aspect = ASPECT * across;
        self.max_len.min(aspect.max(self.max_len * MIN_LEN_FRACTION)).max(self.tol)
    }
}

/// A chord tolerance: one number for the whole body, or [`Rules`], whose tolerance may depend on the
/// place.
pub(crate) trait ChordAt: Copy {
    /// The finest anywhere.
    fn finest(self) -> f64;
    /// Whether it depends on the place.
    fn varies(self) -> bool;
    /// The one for what the ball of radius `r` about `p` holds.
    fn near(self, p: Vec3, r: f64) -> f64;
    /// The one for the triangle `t`.
    fn over(self, t: [Vec3; 3]) -> f64;
    /// The facet angle the finished triangle `t` is held to, `None` where the lines and points it is
    /// made of hold it already: all but what reaches into the box of a plan with a finer angle there,
    /// whose lines may be those of the rest of the face.
    fn turn_over(self, t: [Vec3; 3]) -> Option<Turns>;
    /// Whether the triangle `t` is held to a finer tolerance than the lines it is made from may be:
    /// it reaches into the box of a plan finer there. Those lines were then not checked for a bend
    /// that crosses its own chord, which the middle of a side does not show.
    fn finer_than_lines(self, t: [Vec3; 3]) -> bool;
}

impl ChordAt for f64 {
    fn finest(self) -> f64 {
        self
    }
    fn varies(self) -> bool {
        false
    }
    fn near(self, _: Vec3, _: f64) -> f64 {
        self
    }
    fn over(self, _: [Vec3; 3]) -> f64 {
        self
    }
    fn turn_over(self, _: [Vec3; 3]) -> Option<Turns> {
        None
    }
    fn finer_than_lines(self, _: [Vec3; 3]) -> bool {
        false
    }
}

impl ChordAt for &Rules {
    fn finest(self) -> f64 {
        self.tol
    }
    fn varies(self) -> bool {
        self.focus.is_some()
    }
    fn near(self, p: Vec3, r: f64) -> f64 {
        self.at(p, r).tol
    }
    fn over(self, t: [Vec3; 3]) -> f64 {
        Rules::over(self, t).tol
    }
    fn finer_than_lines(self, t: [Vec3; 3]) -> bool {
        Rules::over(self, t).focus.is_some_and(|outside| self.tol < outside.tol)
    }
    fn turn_over(self, t: [Vec3; 3]) -> Option<Turns> {
        let own = Rules::over(self, t);
        let (focus, turns) = (own.focus?, own.turns()?);
        let turn = turns.own;
        // The same angle divides more facets where it lets them sag less. (Asked for the same angle
        // and sag everywhere, the plan is the one without a box, to the bit.)
        focus
            .turn
            .is_none_or(|outside| turn.angle < outside.angle || turn.floor < outside.floor)
            .then_some(turns)
    }
}

/// A caller's size function on the mesh path ([`crate::mesh()`]): the longest side it asks for at a
/// point (mm). A value that is not finite and positive asks for nothing there.
pub(crate) type SizeAt<'a> = &'a (dyn Fn(Vec3) -> f64 + Sync);

/// The longest side asked at `p`: `h`, or the size function's value there where that is less.
pub(crate) fn local(h: f64, at: Option<SizeAt<'_>>, p: Vec3) -> f64 {
    match at.map(|f| f(p)) {
        Some(s) if s.is_finite() && s > 0.0 => h.min(s),
        _ => h,
    }
}

/// The body's extent: twice the largest distance of a point from the points' centroid, over its
/// vertices and each edge's points at a quarter, a half and three quarters of its interval. Unlike
/// a bounding box diagonal it does not change when the body is turned, so a placed copy meshes
/// like the original. The edges count: a sphere or a torus is closed along seams, so its vertices
/// alone can be two poles or two points a tube apart (a half torus 1000 mm across with a 1 mm
/// tube came out 1 mm across, and its 3142 mm edges were split to a fifth of a millimetre, near
/// [`super::edges::MAX_EDGE_NODES`]). An edge whose curve does not evaluate adds its vertices only.
pub(crate) fn extent(b: &brep::Brep) -> f64 {
    let mut points: Vec<Vec3> = b.vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect();
    for e in &b.edges {
        let Ok(value) = kernel::curve(e.parameters()) else { continue };
        let Ok(curve) = CurveEval::new(&value) else { continue };
        let [t0, t1] = e.interval;
        points.extend((1..4).filter_map(|i| curve.point(t0 + (t1 - t0) * f64::from(i) / 4.0)));
    }
    points.retain(|p| p.is_finite());
    if points.is_empty() {
        return 0.0;
    }
    let c = points.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / points.len() as f64);
    2.0 * points.iter().map(|p| p.dist(c)).fold(0.0, f64::max)
}

/// A face's target side length and the surface's mean speed along u and v (mm per parameter
/// unit), from samples over the surface's parameter box (the whole box of a trimmed surface,
/// so the size is never larger than the face needs).
pub(crate) fn face_size(s: &EvalSurface, dom: &Domain, rules: &Rules) -> (f64, [f64; 2]) {
    if let EvalSurface::Plane { du, dv, .. } = s {
        return (f64::INFINITY, [du.len(), dv.len()]);
    }
    let (Some(ru), Some(rv)) = (dom.range[0], dom.range[1]) else { return (rules.max_len, [1.0, 1.0]) };
    let flat = planar(s);
    // A flat spline (sheet-metal walls, chamfers): no curvature to look for, only the speeds.
    let samples = if flat { 3 } else { SAMPLES };
    let normal = |u: f64, v: f64| -> Option<(Vec3, Vec3, [f64; 2])> {
        let (p, su, sv) = s.derivs(u, v).map(crate::vec::k3)?;
        Some((p, su.cross(sv).normalized()?, [su.len(), sv.len()]))
    };
    let step = [(ru.1 - ru.0) * 1e-3, (rv.1 - rv.0) * 1e-3];
    let mut k_max: f64 = 0.0;
    let (mut speed, mut count) = ([0.0; 2], 0usize);
    for i in 0..samples {
        for j in 0..samples {
            // Cell centres, clear of the box edges (poles, seams).
            let u = ru.0 + (ru.1 - ru.0) * (i as f64 + 0.5) / samples as f64;
            let v = rv.0 + (rv.1 - rv.0) * (j as f64 + 0.5) / samples as f64;
            let Some((p, n, sp)) = normal(u, v) else { continue };
            speed = [speed[0] + sp[0], speed[1] + sp[1]];
            count += 1;
            if samples < SAMPLES {
                continue;
            }
            // How fast the normal turns per mm, along u and along v (twist included).
            for (du, dv) in [(step[0], 0.0), (0.0, step[1])] {
                let Some((q, m, _)) = normal(u + du, v + dv) else { continue };
                let ds = p.dist(q);
                if ds > 0.0 {
                    k_max = k_max.max((m - n).len() / ds);
                }
            }
        }
    }
    let speed = if count > 0 { [speed[0] / count as f64, speed[1] / count as f64] } else { [1.0, 1.0] };
    // A flat face is exact for any triangulation of its boundary: no length cap.
    let size = if flat { f64::INFINITY } else { rules.for_curvature(k_max) };
    (size, speed.map(|x| if x.is_finite() && x > 0.0 { x } else { 1.0 }))
}

/// A spline surface whose control points lie in one plane, with positive weights: the
/// surface lies in that plane (it is inside the control points' convex hull).
fn planar(s: &EvalSurface) -> bool {
    let EvalSurface::Nurbs { ctrl, .. } = s else { return false };
    if ctrl.iter().any(|h| !(h[3] > 0.0)) {
        return false;
    }
    let pts: Vec<Vec3> = ctrl.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect();
    let Some(&a) = pts.first() else { return false };
    let size = pts.iter().map(|p| p.dist(a)).fold(0.0, f64::max);
    // The two points that span the widest triangle with the first give the plane.
    let Some(&b) = pts.iter().max_by(|p, q| p.dist(a).total_cmp(&q.dist(a))) else { return false };
    let Some(n) = pts.iter().map(|p| (b - a).cross(*p - a)).max_by(|x, y| x.len().total_cmp(&y.len())).and_then(Vec3::normalized) else {
        return false;
    };
    size > 0.0 && pts.iter().all(|p| (*p - a).dot(n).abs() <= 1e-9 * size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::eval::plan::EvalCurve;

    const THIRTY: Option<Turn> = Some(Turn { angle: std::f64::consts::PI / 6.0, floor: 0.0 });

    /// Near the view a facet is divided by the finer rules' turn: for a smaller angle, and for the
    /// same angle where it may sag less (#37864 review). The same rules everywhere ask for nothing
    /// more there, and neither do those that hold outside the box.
    #[test]
    fn the_turn_near_the_view_counts_its_sag_as_well_as_its_angle() {
        let at = |x: f64| [Vec3::new(x, 0.0, 0.0), Vec3::new(x + 0.1, 0.0, 0.0), Vec3::new(x, 0.1, 0.0)];
        let within = cad_geom::Aabb3 { min: Vec3::new(-1.0, -1.0, -1.0).into(), max: Vec3::new(1.0, 1.0, 1.0).into() };
        for (near, outside, divides) in [((0.2, 0.01), (0.4, 0.01), true), ((0.4, 0.01), (0.4, 0.1), true), ((0.4, 0.1), (0.4, 0.1), false)] {
            let turn = |(angle, floor)| Some(Turn { angle, floor });
            let rules = Rules { tol: 0.01, max_len: 10.0, turn: turn(near), focus: Some(Focus { within, tol: 0.1, turn: turn(outside) }) };
            let got = (&rules).turn_over(at(0.0)).map(|t| (t.own.angle, t.own.floor));
            assert_eq!(got, divides.then_some(near), "{near:?} in {outside:?}");
            assert!((&rules).turn_over(at(50.0)).is_none(), "outside the box");
        }
    }

    /// With the smaller angle on one side of the box and the smaller sag on the other, a facet in the
    /// box is divided where either rule says so (#42225 review): the finer rules alone would let one
    /// stand that is divided without a box. Facets of 45 and 15 degrees that sag 0.05 mm.
    #[test]
    fn crossed_turns_both_hold_near_the_view() {
        let t = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.1, 0.0, 0.0), Vec3::new(0.0, 0.1, 0.0)];
        let within = cad_geom::Aabb3 { min: Vec3::new(-1.0, -1.0, -1.0).into(), max: Vec3::new(1.0, 1.0, 1.0).into() };
        let (forty_five, fifteen) = (45f64.to_radians(), 15f64.to_radians());
        let (wide, narrow) = (30f64.to_radians(), 10f64.to_radians());
        for (near, outside, divided) in [
            // Fine: 30 degrees from 0.01 mm. Outside: 10 degrees from 0.1 mm.
            ((wide, 0.01), (narrow, 0.1), [true, false]),
            // Fine: 10 degrees from 0.1 mm. Outside: 30 degrees from 0.01 mm.
            ((narrow, 0.1), (wide, 0.01), [true, false]),
            // Fine: 30 degrees from 0.01 mm. Outside: 10 degrees from 0.04 mm.
            ((wide, 0.01), (narrow, 0.04), [true, true]),
        ] {
            let turn = |(angle, floor)| Some(Turn { angle, floor });
            let rules = Rules { tol: 0.01, max_len: 10.0, turn: turn(near), focus: Some(Focus { within, tol: 0.1, turn: turn(outside) }) };
            let turns = (&rules).turn_over(t).expect("held to a turn");
            assert_eq!([forty_five, fifteen].map(|a| turns.exceeds(a, 0.05)), divided, "{near:?} in {outside:?}");
        }
    }

    #[test]
    fn a_cylinder_is_sized_by_its_radius() {
        let s = EvalSurface::Revolved {
            profile: EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[3.0, 0.0, 0.0, 1.0], [3.0, 0.0, 40.0, 1.0]] },
            origin: (Vec3::ZERO).into(),
            axis: (Vec3::Z).into(),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            swap: false,
        };
        // A 20 mm body: sides from 1 mm (the floor, a quarter of the longest) to 4 mm.
        let rules = Rules::new(0.01, 20.0, THIRTY);
        let (h, speed) = face_size(&s, &super::super::uv::domain(&s), &rules);
        // r = 3: 30° of turn is 1.57 mm; the 0.01 mm sag chord is √(8·3·0.01) = 0.49 mm, times the
        // aspect, unless that is under the floor.
        assert!((h - (ASPECT * (8.0 * 3.0 * 0.01f64).sqrt()).max(20.0 * MAX_LEN_FRACTION * MIN_LEN_FRACTION)).abs() < 0.01, "{h}");
        assert!((speed[0] - 40.0).abs() < 1e-6 && (speed[1] - 3.0).abs() < 1e-6, "{speed:?}");
        // Coarser: the turn limit governs.
        let (h, _) = face_size(&s, &super::super::uv::domain(&s), &Rules::new(0.5, 100.0, THIRTY));
        assert!((h - (ASPECT * 3.0 * std::f64::consts::PI / 6.0).max(100.0 * MAX_LEN_FRACTION * MIN_LEN_FRACTION)).abs() < 0.01, "{h}");
        // Without a facet angle the sag alone: √(8·3·0.5) = 3.46 mm, four times along.
        let (h, _) = face_size(&s, &super::super::uv::domain(&s), &Rules::new(0.5, 100.0, None));
        assert!((h - ASPECT * (8.0 * 3.0 * 0.5f64).sqrt()).abs() < 0.01, "{h}");
        // A turn that sags below its floor does not divide.
        let floored = Some(Turn { angle: std::f64::consts::PI / 6.0, floor: 1.0 });
        let (h, _) = face_size(&s, &super::super::uv::domain(&s), &Rules::new(0.5, 100.0, floored));
        assert!((h - ASPECT * (8.0 * 3.0 * 0.5f64).sqrt()).abs() < 0.01, "{h}");
    }

    #[test]
    fn a_flat_spline_is_planar_and_a_bent_one_is_not() {
        let patch = |z: f64| {
            EvalSurface::nurbs(
                [1, 1],
                [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
                [2, 2],
                vec![[0.0, 0.0, 0.0, 1.0], [4.0, 0.0, 0.0, 1.0], [0.0, 3.0, 0.0, 1.0], [4.0, 3.0, z, 1.0]],
            )
        };
        assert!(planar(&patch(0.0)));
        assert!(!planar(&patch(0.5)));
        let rules = Rules::new(0.01, 100.0, THIRTY);
        let (h, speed) = face_size(&patch(0.0), &super::super::uv::domain(&patch(0.0)), &rules);
        assert_eq!(h, f64::INFINITY);
        assert!((speed[0] - 4.0).abs() < 1e-9 && (speed[1] - 3.0).abs() < 1e-9, "{speed:?}");
        // The twisted patch (a hyperbolic paraboloid) has curvature: a smaller side.
        assert!(face_size(&patch(0.5), &super::super::uv::domain(&patch(0.5)), &rules).0 < rules.max_len);
    }

    #[test]
    fn a_tiny_radius_does_not_shrink_the_side_below_the_floor() {
        let s = EvalSurface::Revolved {
            profile: EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[0.05, 0.0, 0.0, 1.0], [0.05, 0.0, 80.0, 1.0]] },
            origin: (Vec3::ZERO).into(),
            axis: (Vec3::Z).into(),
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            swap: false,
        };
        let rules = Rules::new(0.1, 100.0, THIRTY);
        let (h, _) = face_size(&s, &super::super::uv::domain(&s), &rules);
        assert!((h - rules.max_len * MIN_LEN_FRACTION).abs() < 1e-9, "{h}");
    }

    #[test]
    fn a_plane_has_no_size_cap() {
        let s = EvalSurface::Plane { origin: Vec3::ZERO.into(), du: Vec3::X.into(), dv: Vec3::Y.into() };
        let rules = Rules::new(0.01, 100.0, THIRTY);
        assert_eq!(face_size(&s, &super::super::uv::domain(&s), &rules).0, f64::INFINITY);
    }
}
