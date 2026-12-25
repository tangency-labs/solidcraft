//! tangency-labs/solidcore#2343 (smlib#85 part C, built in solidcore; the fork's work in
//! progress at tangency-labs/smlib 37c9e1d is the reference, not the target): three unequal
//! rounds at a vertex where a face is a cylinder, cone or sphere, convex or concave, end on a
//! Setback (WR-697), its fill certified no more concave than what each patch is G1 to (the owner's
//! ruling (a) on #85, `II >= k G`).
//!
//! The cases are the fork's capi `setback` cases `curved_d_prism_corner`,
//! `curved_knife_edge_corner`, `curved_d_pocket_corner` and `curved_sphere_corner`
//! (`capi/tests/ops_kernel.cpp` at 37c9e1d), built from the same curves and solids. Each is
//! graded against the faces' closed forms, not against a net: the result sound
//! (`check_brep` level 2) with the face count of a Setback (the part's faces, its rounds and
//! 2 n patches); the 2 n patches one Bezier span each; every seam G1 to 1e-9 rad (against a
//! curved face's exact normal); 2 n patch edges (the spring curves' halves) on the faces to
//! 1e-12 of the part's size; every patch's least principal curvature at least k (0 beside
//! convex faces and rounds, -1/21 beside the knife part's concave wall) less 1e-9; and every
//! patch on the material's side of every face, by the face's closed-form distance, to 1e-12
//! of the part's size; and every patch's control net never turning back (`check_brep`'s test
//! #5, part of the certificate since #2243). Before this change each corner was the old N-sided corner's patch
//! (`NByNConvex`), not a Setback, and built: without its own flag it still is, so a design
//! made before rebuilds the same.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::blend::blend_corner::BlendCornerEvent;
use solidcore::blend::blend_refusal::{
    BlendRefusal, SetbackTooLongWhy, SetbackTooShortWhy, SetbackUncertifiedWhy,
};
use solidcore::blend::blend_setback::SpringCurve;
use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
use solidcore::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use solidcore::curve::curve::Curve;
use solidcore::curve::ellipse::Ellipse;
use solidcore::error::SolidError;
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::extent1d::Extent1d;
use solidcore::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore::kernel::UpstreamFixes;
use solidcore::math::det;
use solidcore::math::{Point2, Point3, Vec3, BIG_DOUBLE};
use solidcore::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use solidcore::nurbs::knots::Side;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::primitive::api_primitives::{create_box, create_cylinder, create_sphere};
use solidcore::query::api_queries::{brep_bounding_box, get_edges, get_faces};
use solidcore::surface::procedural_blend::convert::{corner_rebuild, corner_to_record};
use solidcore::surface::procedural_blend::corner::CornerKind;
use solidcore::surface::procedural_blend::record::{CornerRecord, QuadricKindRecord};
use solidcore::surface::procedural_blend::BlendRef;
use solidcore::surface::surface::assert_valid::grid_has_non_monotonic_points;
use solidcore::surface::surface::p2::SurfaceKind;
use solidcore::surface::surface::p4::NoObject;
use solidcore::surface::surface::Surface;
use solidcore::sweep::api_brep::create_linear_sweep;
use solidcore::topology::brep::p1 as brep1;
use solidcore::topology::brep::p5::{stitch_and_orient, StitchAndOrientOptions};
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::face::p4 as face4;
use solidcore::topology::{edge, EdgeId, FaceId, VertexId};
use solidcore::{Brep, Kernel};
use std::f64::consts::PI;

/// Every fix.
fn all_fixes() -> Kernel {
    let mut k = Kernel::default();
    let mut f = UpstreamFixes::default();
    for &name in UpstreamFixes::NAMES {
        *f.flag_mut(name).unwrap() = true;
    }
    k.fixes = f;
    k
}

fn pick(k: &Kernel, b: &Brep, at: [f64; 3]) -> EdgeId {
    let p = Point3::new(at[0], at[1], at[2]);
    let mut best: Option<(EdgeId, f64)> = None;
    for e in get_edges(b).unwrap() {
        let Some(c) = edge::curve(b, e).unwrap() else {
            continue;
        };
        let ivl = edge::interval(b, e).unwrap();
        let d = c
            .drop_point(
                k,
                &ivl,
                p,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )
            .unwrap();
        if d.success && d.distance < 0.1 && best.is_none_or(|(_, bd)| d.distance < bd) {
            best = Some((e, d.distance));
        }
    }
    best.unwrap().0
}

/// The edges of `b` every station of which (9 inside, both ends) satisfies `on`.
fn edges_on(k: &Kernel, b: &Brep, on: impl Fn(Point3) -> bool) -> Vec<EdgeId> {
    let mut out = Vec::new();
    for e in get_edges(b).unwrap() {
        let Some(c) = edge::curve(b, e).unwrap() else {
            continue;
        };
        let ivl = edge::interval(b, e).unwrap();
        if (0..=10).all(|i| {
            on(c.evaluate_point(k, ivl.evaluate(f64::from(i) / 10.0))
                .unwrap())
        }) {
            out.push(e);
        }
    }
    out
}

fn line(a: Point3, b: Point3) -> Curve {
    Curve::from(create_line_segment(a, b).unwrap())
}

fn arc(k: &Kernel, c: Point3, r: f64, a0: f64, a1: f64) -> Curve {
    let axis = Vec3::Z;
    let reference = Vec3::X;
    let y = axis.cross(reference);
    let x0 = reference * det::cos(a0) + y * det::sin(a0);
    let y0 = axis.cross(x0);
    let frame = Axis2Placement::new(c, x0, y0);
    let interval = Extent1d::from_min_max(0.0, (a1 - a0) * 180.0 / PI);
    Curve::from(Ellipse::create_canonical_circle(k, &frame, r, Some(&interval), None).unwrap())
}

/// The disc of radius `rr` about (`cx`, `cy`) less x > cx + a, from z0 up `height`.
fn d_prism(k: &mut Kernel, cx: f64, cy: f64, rr: f64, a: f64, z0: f64, height: f64) -> Brep {
    let al = det::acos(a / rr);
    let h = (rr * rr - a * a).sqrt();
    let l = line(
        Point3::new(cx + a, cy - h, z0),
        Point3::new(cx + a, cy + h, z0),
    );
    let c = arc(k, Point3::new(cx, cy, z0), rr, al, 2.0 * PI - al);
    create_linear_sweep(k, &[Some(&l), Some(&c)], Vec3::Z, height, true).unwrap()
}

/// SolidCraft issue 851's part (the fork's `knife_edge_arc_part`): a 41 1/6 x 21 plate and
/// the corner a circle of radius 21 about (62 1/6, -21) leaves, 10 high.
fn knife_edge_arc_part(k: &mut Kernel) -> Brep {
    let tip = 62.0 + 1.0 / 6.0;
    let wall = 21.0;
    let x0 = tip - wall;
    let disc = create_cylinder(k, Point3::new(tip, -wall, 0.0), wall, 10.0).unwrap();
    let plate = create_box(k, Point3::new(0.0, -wall, 0.0), x0, wall, 10.0).unwrap();
    let corner = create_box(k, Point3::new(x0, -wall, 0.0), wall, wall, 10.0).unwrap();
    let corner = boolean_difference(k, corner, disc).unwrap();
    boolean_union(k, plate, corner).unwrap()
}

/// What blending the corner did: the event the corner at `v` took, and the session's status
/// and noted reason.
struct Rounded {
    event: Option<BlendCornerEvent>,
    ok: bool,
    reason: String,
    /// The setback the corner names as building, where it refused one too short.
    fit: f64,
    /// The corner's setbacks (empty where it found none).
    setbacks: Vec<f64>,
    /// The room on each of the corner's edges.
    room: Vec<f64>,
    /// The refusal as data, where the session returned one ([`SolidError::BlendRefused`]).
    refusal: Option<BlendRefusal>,
    /// The spring curves the corner checked against its faces' other edges.
    springs: Vec<SpringCurve>,
    /// The corner's tolerance (`approx_tol_3d`), `0.0` where the corner was not found.
    tol: f64,
}

/// The vertex of `b` at `v`.
fn vertex_at(b: &Brep, v: Point3) -> VertexId {
    for e in get_edges(b).unwrap() {
        for x in [
            edge::start_vertex(b, e).unwrap(),
            edge::end_vertex(b, e).unwrap(),
        ]
        .into_iter()
        .flatten()
        {
            if b.vertex(x).unwrap().point.distance(v) < 1e-9 {
                return x;
            }
        }
    }
    panic!("no vertex at {v:?}");
}

/// Rounds `edges` at `radii` together; `v` the corner vertex to report.
fn round_each(k: &mut Kernel, b: &mut Brep, edges: &[EdgeId], radii: &[f64], v: Point3) -> Rounded {
    round_asked(k, b, edges, radii, v, None)
}

/// [`round_each`], the corner at `v` asked to be set back `asked` along each of its edges.
fn round_asked(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
    v: Point3,
    asked: Option<f64>,
) -> Rounded {
    round_set_back(k, b, edges, radii, v, asked, false)
}

/// [`round_asked`], the setback asked through the fill's door (`set_set_back_fill`), or with
/// `marked` through the made corner's (`add_set_back_vertex`, then `set_corner_setback` on
/// the corner once made), as SolidCraft and `solidcore-ops` ask one.
fn round_set_back(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
    v: Point3,
    asked: Option<f64>,
    marked: bool,
) -> Rounded {
    let xs = vec![FilletSurfaceGeneratorType::Circular; edges.len()];
    let vid = vertex_at(b, v);
    let rounded = {
        let mut s = FilletSession::new(k, b).unwrap();
        s.prepare_per_edge_constant_radius(k, edges, radii, &xs, 1, 1.0)
            .unwrap();
        if let Some(sb) = asked {
            if marked {
                s.add_set_back_vertex(vid);
            } else {
                s.set_set_back_fill(vid, sb, 0.0, false);
            }
        }
        s.create_corners(k, None).unwrap();
        let mut event = None;
        let mut this = None;
        for c in s.fillet_corners().unwrap() {
            let fc = s.corner(c).unwrap();
            let at = fc.vertex.map(|vv| s.target().vertex(vv).unwrap().point);
            if at.is_some_and(|p| p.distance(v) < 1e-9) {
                this = Some(c);
                event = Some(
                    fc.blend
                        .as_ref()
                        .map_or(BlendCornerEvent::None, |bc| bc.event),
                );
                eprintln!(
                    "corner at {v:?}: {:?}, {} edges",
                    fc.corner_type(),
                    fc.all_eus.as_ref().map_or(0, Vec::len)
                );
            }
        }
        if let (true, Some(sb), Some(c)) = (marked, asked, this) {
            s.set_corner_setback(c, sb).unwrap();
        }
        let result = s.do_filleting(k, None);
        let (mut setbacks, mut room, mut springs) = (Vec::new(), Vec::new(), Vec::new());
        let mut tol = 0.0;
        for c in s.fillet_corners().unwrap() {
            let fc = s.corner(c).unwrap();
            if this == Some(c) {
                tol = fc.approx_tol_3d;
            }
            // a corner's setback set on it is classified when the corners are filleted
            if this == Some(c) && marked {
                event = Some(
                    fc.blend
                        .as_ref()
                        .map_or(BlendCornerEvent::None, |bc| bc.event),
                );
            }
            if let Some(sb) = fc.setback.as_ref() {
                eprintln!("setbacks {:?}", sb.setbacks);
                if this == Some(c) {
                    setbacks.clone_from(&sb.setbacks);
                    room.clone_from(&sb.room);
                    springs.clone_from(&sb.springs);
                }
            }
        }
        let info = s.error_info();
        let refusal = match &result {
            Err(SolidError::BlendRefused { refusal, .. }) => Some(*refusal),
            _ => None,
        };
        Rounded {
            event,
            ok: result.is_ok(),
            reason: format!("{} {} ({result:?})", info.code, info.comment),
            fit: s.fit_setback(),
            setbacks,
            room,
            refusal,
            springs,
            tol,
        }
    };
    if rounded.ok {
        stitch_and_orient(k, b, &StitchAndOrientOptions::default()).unwrap();
    }
    rounded
}

/// A face at the corner by its closed form, signed so that `g < 0` in the material: a plane
/// (`axis` its unit normal out of the material), a cylinder, sphere or cone (`side` +1: the
/// material inside).
#[derive(Clone, Copy)]
enum Kind {
    Plane,
    Cylinder,
    Sphere,
    /// About `axis` through `at`, of radius `radius + slope h` at `h` along the axis.
    Cone,
}

#[derive(Clone, Copy)]
struct CurvedFace {
    kind: Kind,
    at: Point3,
    axis: Vec3,
    radius: f64,
    slope: f64,
    side: f64,
}

impl CurvedFace {
    fn plane(at: [f64; 3], normal: [f64; 3]) -> Self {
        Self {
            kind: Kind::Plane,
            at: Point3::new(at[0], at[1], at[2]),
            axis: Vec3::new(normal[0], normal[1], normal[2]),
            radius: 0.0,
            slope: 0.0,
            side: 1.0,
        }
    }
    /// A cylinder, sphere or cone (`kind`) of `side`.
    fn quadric(kind: Kind, at: [f64; 3], radius: f64, slope: f64, side: f64) -> Self {
        Self {
            kind,
            at: Point3::new(at[0], at[1], at[2]),
            axis: Vec3::Z,
            radius,
            slope,
            side,
        }
    }
    fn g(&self, x: Point3) -> f64 {
        let d = x - self.at;
        match self.kind {
            Kind::Plane => d.dot(self.axis),
            Kind::Cylinder => {
                self.side * ((d - self.axis * d.dot(self.axis)).length() - self.radius)
            }
            Kind::Sphere => self.side * (d.length() - self.radius),
            Kind::Cone => {
                let h = d.dot(self.axis);
                let rho = (d - self.axis * h).length();
                self.side * (rho - (self.radius + self.slope * h))
                    / (1.0 + self.slope * self.slope).sqrt()
            }
        }
    }
    /// The face's normal direction at `x` (its distance's gradient, either way round).
    fn grad(&self, x: Point3) -> Vec3 {
        let d = x - self.at;
        match self.kind {
            Kind::Plane => self.axis,
            Kind::Cylinder => d - self.axis * d.dot(self.axis),
            Kind::Sphere => d,
            Kind::Cone => {
                let h = d.dot(self.axis);
                (d - self.axis * h).unitize().unwrap() - self.axis * self.slope
            }
        }
    }
}

/// A case's corner and what its fill is graded against.
struct Case {
    name: &'static str,
    v: Point3,
    /// The patches' vertices lie within this of `v`.
    reach: f64,
    convex: bool,
    /// A point on the side the fill bounds (the material at a convex corner, the void at a
    /// concave one).
    inside: Point3,
    faces: Vec<CurvedFace>,
    /// A point on each round away from the corner.
    on_rounds: Vec<Point3>,
    /// The least normal curvature the patches may have.
    k: f64,
    faces_want: usize,
}

fn angle(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).length(), a.dot(b))
}

/// The parameters of `s` nearest `x`, and how far `x` is from it there.
fn nearest(k: &Kernel, s: &Surface, x: Point3) -> (Point2, f64) {
    let dom = s.natural_uv_domain_with_nurb(k).unwrap();
    let sols = s
        .global_point_solve_point_test_off::<NoObject>(
            k,
            None,
            &dom,
            SolverOperation::Minimize,
            x,
            1e-12,
            None,
            SolutionRequested::Single,
        )
        .unwrap();
    let sol = sols.get(0).unwrap();
    let uv = Point2::new(sol.start.param(0).unwrap(), sol.start.param(1).unwrap());
    (uv, s.evaluate_point(k, uv).unwrap().distance(x))
}

/// The principal curvatures of `s` at `uv` about its normal away from `inside` (positive
/// where it bends away from that normal, as a convex body's boundary does).
fn principal_curvatures(k: &Kernel, s: &Surface, uv: Point2, inside: Point3) -> Option<(f64, f64)> {
    let flags = EvaluateFlags {
        non_zero_tangents: false,
        ..EvaluateFlags::default()
    };
    let d = s.evaluate(k, uv, 2, 2, flags).ok()?;
    let (p, pu, pv, puu, puv, pvv) = (d[0][0], d[1][0], d[0][1], d[2][0], d[1][1], d[0][2]);
    let mut n = pu.cross(pv).unitize().ok()?;
    if n.dot(p - inside) < 0.0 {
        n = -n;
    }
    let (e, f, g) = (pu.dot(pu), pu.dot(pv), pv.dot(pv));
    let (l, m, nn) = (-puu.dot(n), -puv.dot(n), -pvv.dot(n));
    let a = e * g - f * f;
    let b = -(e * nn - 2.0 * f * m + g * l);
    let c = l * nn - m * m;
    let disc = (b * b - 4.0 * a * c).max(0.0);
    Some((
        (-b - disc.sqrt()) / (2.0 * a),
        (-b + disc.sqrt()) / (2.0 * a),
    ))
}

/// The spring curves the corner checked (#2343 (d): their rails' directions in closed form,
/// from the ball's centre and the faces' normal fields) are the fill's own spring edges: each
/// half, at 21 even parameters, within 1e-11 of an edge of `b`, and its tangent at its rail
/// end along that edge's to 1e-9 rad. A wrong factor in a face kind's normal turn, or the
/// wrong side at a concave corner, moves both.
fn springs_are_the_fills(k: &Kernel, b: &Brep, r: &Rounded, name: &str, n: usize) {
    assert_eq!(r.springs.len(), n, "{name}: spring curves checked");
    let curves: Vec<(Curve, Extent1d)> = get_edges(b)
        .unwrap()
        .into_iter()
        .filter_map(|e| {
            let c = edge::curve(b, e).unwrap()?.clone();
            Some((c, edge::interval(b, e).unwrap()))
        })
        .collect();
    let at = |h: &[[f64; 4]], t: f64| {
        let mut w = h.to_vec();
        for kk in 0..w.len() - 1 {
            for j in 0..w.len() - 1 - kk {
                let (a, c) = (w[j], w[j + 1]);
                w[j] = [
                    a[0] + t * (c[0] - a[0]),
                    a[1] + t * (c[1] - a[1]),
                    a[2] + t * (c[2] - a[2]),
                    a[3] + t * (c[3] - a[3]),
                ];
            }
        }
        Point3::new(w[0][0] / w[0][3], w[0][1] / w[0][3], w[0][2] / w[0][3])
    };
    let (mut worst, mut worst_turn) = (0.0f64, 0.0f64);
    for spring in &r.springs {
        for half in [&spring.from_p.curve, &spring.from_q.curve] {
            // the fill's edge it lies on: the one nearest its middle (at its ends it meets
            // the rails and end sections too)
            let nearest = |x: Point3| {
                let mut best: Option<(f64, &Curve, f64)> = None;
                for (c, ivl) in &curves {
                    let d = c
                        .drop_point(k, ivl, x, None, BIG_DOUBLE, None, SolverOperation::Minimize)
                        .unwrap();
                    if d.success && best.is_none_or(|(bd, _, _)| d.distance < bd) {
                        best = Some((d.distance, c, d.parameter));
                    }
                }
                best.unwrap()
            };
            let (_, edge_curve, _) = nearest(at(half, 0.5));
            for i in 0..=20 {
                worst = worst.max(nearest(at(half, f64::from(i) / 20.0)).0);
            }
            let ivl = edge_curve.natural_interval();
            let end = edge_curve
                .drop_point(
                    k,
                    &ivl,
                    at(half, 0.0),
                    None,
                    BIG_DOUBLE,
                    None,
                    SolverOperation::Minimize,
                )
                .unwrap();
            let theirs = edge_curve
                .evaluate(k, end.parameter, 1, true, false)
                .unwrap()[1];
            let (p0, p1) = (half[0], half[1]);
            let ours = Vec3::new(
                p1[0] / p1[3] - p0[0] / p0[3],
                p1[1] / p1[3] - p0[1] / p0[3],
                p1[2] / p1[3] - p0[2] / p0[3],
            );
            let a = angle(ours, theirs);
            worst_turn = worst_turn.max(a.min(PI - a));
        }
    }
    eprintln!("{name}: checked spring curves off the fill's by {worst:.3e}, turned by {worst_turn:.3e} rad");
    assert!(
        worst <= 1e-11,
        "{name}: checked spring curves off the fill's by {worst}"
    );
    assert!(
        worst_turn <= 1e-9,
        "{name}: rail directions turned by {worst_turn}"
    );
}

/// Grades the Setback at `case.v` in `b` (module docs).
fn graded(k: &mut Kernel, b: &mut Brep, case: &Case, n: usize) {
    let name = case.name;
    let lines = check_brep(k, b, CheckLevel::Level2).unwrap().lines();
    assert!(lines.is_empty(), "{name}: {lines:?}");
    let all = get_faces(b).unwrap();
    assert_eq!(all.len(), case.faces_want, "{name}: faces");
    let bbox = brep_bounding_box(k, b, false).unwrap();
    let size = bbox.max().distance(bbox.min());
    let on_tol = 1e-12 * size;
    let surface_of = |f: FaceId| b.face(f).unwrap().surface.clone().unwrap();
    // the rounds' faces: through each round's point
    let round_faces: Vec<FaceId> = case
        .on_rounds
        .iter()
        .map(|&p| {
            *all.iter()
                .find(|&&f| nearest(k, &surface_of(f), p).1 <= 1e-9)
                .unwrap_or_else(|| panic!("{name}: no round through {p:?}"))
        })
        .collect();
    let mut patches = Vec::new();
    for &f in &all {
        let vs = face4::vertices(b, f, None, false, None).unwrap();
        let near = !vs.is_empty()
            && vs
                .iter()
                .all(|&vv| b.vertex(vv).unwrap().point.distance(case.v) <= case.reach);
        let s = surface_of(f);
        let mid = s
            .evaluate_point(k, b.face(f).unwrap().uv_domain.mid())
            .unwrap();
        let on_face = case.faces.iter().any(|cf| cf.g(mid).abs() <= 1e-9);
        let on_round = round_faces
            .iter()
            .any(|&rf| rf == f || nearest(k, &surface_of(rf), mid).1 <= 1e-9);
        if near && !on_face && !on_round {
            patches.push(f);
        }
    }
    assert_eq!(patches.len(), 2 * n, "{name}: patches");
    let (mut worst_seam, mut worst_on, mut worst_k, mut worst_out) =
        (0.0f64, 0.0f64, f64::INFINITY, f64::NEG_INFINITY);
    let mut on_edges = 0;
    for &p in &patches {
        let s = surface_of(p);
        let single = match s.kind() {
            SurfaceKind::BSpline(net) => {
                let c = net.canonical().unwrap();
                c.u_knots.len() == 2 && c.v_knots.len() == 2
            }
            _ => false,
        };
        assert!(single, "{name}: a patch not one Bezier span");
        // its net never turns back (check_brep's test #5, the owner's ruling on #2243)
        if let SurfaceKind::BSpline(bs) = s.kind() {
            let net = bs.control_point_net().unwrap();
            assert!(
                !grid_has_non_monotonic_points(&net.points, net.v_count, false, false).unwrap(),
                "{name}: a patch's control net turns back"
            );
        }
        for e in face4::edges(b, p, None, false, None).unwrap() {
            let curve = edge::curve(b, e).unwrap().unwrap().clone();
            let ivl = edge::interval(b, e).unwrap();
            let mid = curve.evaluate_point(k, ivl.evaluate(0.5)).unwrap();
            let on = case.faces.iter().find(|cf| cf.g(mid).abs() <= 1e-6);
            let prim = solidcore::topology::edgeuse::p1::primary_edgeuse(b, e)
                .unwrap()
                .unwrap();
            let rad = solidcore::topology::edgeuse::p1::radial(b, prim)
                .unwrap()
                .unwrap();
            assert_ne!(prim, rad, "{name}: a patch edge with one face");
            let other = [prim, rad]
                .into_iter()
                .map(|eu| {
                    solidcore::topology::edgeuse::p1::face(b, eu)
                        .unwrap()
                        .unwrap()
                })
                .find(|&f| f != p)
                .unwrap();
            let os = surface_of(other);
            let mut off: f64 = 0.0;
            for q in 0..=32 {
                let x = curve
                    .evaluate_point(k, ivl.evaluate(f64::from(q) / 32.0))
                    .unwrap();
                if let Some(cf) = on {
                    off = off.max(cf.g(x).abs());
                }
                if q == 0 || q == 32 {
                    continue;
                }
                let (uv, _) = nearest(k, &s, x);
                let np = s.evaluate_normal(k, uv, Side::Left, Side::Left).unwrap();
                // against the face's exact normal (a curved face's trim curve in its own
                // parameters is not exact, smlib#103)
                let nf = if let Some(cf) = on {
                    cf.grad(x).unitize().unwrap()
                } else {
                    let (ouv, _) = nearest(k, &os, x);
                    os.evaluate_normal(k, ouv, Side::Left, Side::Left).unwrap()
                };
                let a = angle(np, nf);
                worst_seam = worst_seam.max(a.min(PI - a));
            }
            if on.is_some() {
                on_edges += 1;
                worst_on = worst_on.max(off);
            }
        }
        let dom = b.face(p).unwrap().uv_domain;
        for i in 0..=16 {
            for j in 0..=16 {
                let uv = Point2::new(
                    dom.u_interval().evaluate(f64::from(i) / 16.0),
                    dom.v_interval().evaluate(f64::from(j) / 16.0),
                );
                let x = s.evaluate_point(k, uv).unwrap();
                for cf in &case.faces {
                    worst_out = worst_out.max(if case.convex { cf.g(x) } else { -cf.g(x) });
                }
                if i == 0 || i == 16 || j == 0 || j == 16 {
                    continue;
                }
                let (k1, _) = principal_curvatures(k, &s, uv, case.inside)
                    .unwrap_or_else(|| panic!("{name}: a patch not regular"));
                worst_k = worst_k.min(k1);
            }
        }
    }
    eprintln!(
        "{name}: seams within {worst_seam:.3e} rad; {on_edges} patch edges on the faces, off by \
         {worst_on:.3e}; least principal curvature {worst_k:.6e} (k {:.6e}); past the faces by \
         {worst_out:.3e}",
        case.k
    );
    assert!(worst_seam <= 1e-9, "{name}: seams {worst_seam}");
    assert_eq!(on_edges, 2 * n, "{name}: patch edges on the faces");
    assert!(worst_on <= on_tol, "{name}: off the faces by {worst_on}");
    assert!(
        worst_k >= case.k - 1e-9,
        "{name}: curvature {worst_k} below {}",
        case.k
    );
    assert!(worst_out <= on_tol, "{name}: past the faces by {worst_out}");
}

/// The D prism (R 10, flat a 4, H 10) and its top corner V = (4, sqrt 84, 10), where the
/// top, the flat and the convex cylinder meet; the chord, the upright and the arc to round
/// at 2, 2.5 and 3 there.
fn d_prism_case() -> (Kernel, Brep, Vec<EdgeId>, Case) {
    let mut k = all_fixes();
    let (rr, a, hh) = (10.0f64, 4.0f64, 10.0f64);
    let h = (rr * rr - a * a).sqrt();
    let b = d_prism(&mut k, 0.0, 0.0, rr, a, 0.0, hh);
    let edges = [[a, 0.0, hh], [a, h, 5.0], [-rr, 0.0, hh]]
        .iter()
        .map(|&p| pick(&k, &b, p))
        .collect();
    let s2 = 2.0f64.sqrt();
    let mid = |c: Point3, e: Point3, r: f64| c + (e - c).unitize().unwrap() * r;
    let case = Case {
        name: "d prism",
        v: Point3::new(a, h, hh),
        reach: 9.8,
        convex: true,
        inside: Point3::new(0.0, 0.0, 5.0),
        faces: vec![
            CurvedFace::plane([0.0, 0.0, hh], [0.0, 0.0, 1.0]),
            CurvedFace::plane([a, 0.0, 0.0], [1.0, 0.0, 0.0]),
            CurvedFace {
                kind: Kind::Cylinder,
                at: Point3::new(0.0, 0.0, 0.0),
                axis: Vec3::Z,
                radius: rr,
                slope: 0.0,
                side: 1.0,
            },
        ],
        on_rounds: vec![
            Point3::new(2.0 + s2, 0.0, 8.0 + s2),
            mid(
                Point3::new(1.5, 54.0f64.sqrt(), 5.0),
                Point3::new(a, h, 5.0),
                2.5,
            ),
            Point3::new(-7.0, 0.0, 7.0) + Vec3::new(-3.0, 0.0, 3.0) * (3.0 / 18.0f64.sqrt()),
        ],
        k: 0.0,
        faces_want: 13,
    };
    (k, b, edges, case)
}

#[test]
fn d_prism_unequal_corner_is_a_setback_beside_the_cylinder() {
    let (mut k, mut b, edges, case) = d_prism_case();
    let r = round_each(&mut k, &mut b, &edges, &[2.0, 2.5, 3.0], case.v);
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "{}", r.reason);
    graded(&mut k, &mut b, &case, 3);
    springs_are_the_fills(&k, &b, &r, case.name, 3);
}

#[test]
fn unequal_rounds_fit_the_spring_above_a_cylindrical_trim() {
    let (mut k, mut body, _, case) = d_prism_case();
    // At setback 6 the upright round's cylindrical rail ends at z = 4,
    // and the top round's ends at z = 7. Their azimuths are acos(1.5 / 7.5)
    // and acos(4 / 10) + 6 / 10. The tangent at the upright fixes the
    // parameter-plane control azimuth there. The old axial quartic crosses
    // the notch around x = 1.04, where its midpoint is below z = 6.22.
    let roof = 6.22;
    let notch = create_box(&mut k, Point3::new(0.96, 9.5, -1.0), 0.16, 1.0, roof + 1.0).unwrap();
    body = boolean_difference(&mut k, body, notch).unwrap();
    let edges = [
        pick(&k, &body, [4.0, 0.0, 10.0]),
        pick(&k, &body, [case.v.x, case.v.y, 5.0]),
        pick(&k, &body, [-10.0, 0.0, 10.0]),
    ];
    let rounded = round_asked(
        &mut k,
        &mut body,
        &edges,
        &[2.0, 2.5, 3.0],
        case.v,
        Some(6.0),
    );
    assert_eq!(rounded.event, Some(BlendCornerEvent::Setback));
    assert!(rounded.ok, "{}", rounded.reason);
    assert_eq!(rounded.setbacks.len(), 3);
    assert!(rounded.setbacks.iter().all(|&s| (s - 6.0).abs() < 1e-10));
    let issues = check_brep(&mut k, &mut body, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(issues.is_empty(), "{issues:?}");
    // Both sides of the connected boundary have a shell, for the material
    // region and the outside region. The notch opens to the outside.
    assert_eq!(brep1::shells(&mut k, &body, None).unwrap().len(), 2);
    assert_eq!(get_edges(&body).unwrap().len(), 42);
    assert_eq!(brep1::vertices(&body, None).unwrap().len(), 27);
    let faces = get_faces(&body).unwrap();
    assert_eq!(faces.len(), case.faces_want + 4);
    let patches: Vec<_> = faces
        .into_iter()
        .filter(|&f| {
            body.face(f)
                .unwrap()
                .surface
                .as_ref()
                .and_then(Surface::procedural_blend)
                .and_then(|d| d.corner())
                .is_some_and(|c| c.kind() == CornerKind::Setback)
        })
        .collect();
    assert_eq!(patches.len(), 6);
    // Nine edges around the hole, six between an outer and inner patch and
    // three spokes. Euler's disk relation gives 18 - 6 + 1 vertices.
    let patch_edges: std::collections::HashSet<_> = patches
        .iter()
        .flat_map(|&f| face4::edges(&body, f, None, false, None).unwrap())
        .collect();
    let patch_vertices: std::collections::HashSet<_> = patches
        .iter()
        .flat_map(|&f| face4::vertices(&body, f, None, false, None).unwrap())
        .collect();
    assert_eq!(patch_edges.len(), 18);
    assert_eq!(patch_vertices.len(), 13);
    let surface = body.face(patches[0]).unwrap().surface.as_ref().unwrap();
    let record = corner_to_record(&k, surface).unwrap();
    let encoded = serde_json::to_string(&record).unwrap();
    let rebuilt = corner_rebuild(&k, &serde_json::from_str(&encoded).unwrap()).unwrap();
    assert_eq!(corner_to_record(&k, &rebuilt).unwrap(), record);
    assert_eq!(
        rebuilt.procedural_blend().unwrap().recertify(&k).unwrap(),
        0.0
    );
    let point = |h: [f64; 4]| Point3::new(h[0], h[1], h[2]) / h[3];
    let upright_angle = det::acos(1.5 / 7.5);
    let top_angle = det::acos(4.0 / 10.0) + 6.0 / 10.0;
    let end = |angle, z| Point3::new(10.0 * det::cos(angle), 10.0 * det::sin(angle), z);
    let expected_upright = end(upright_angle, 4.0);
    let expected_top = end(top_angle, 7.0);
    let (upright, top) = rounded
        .springs
        .iter()
        .find_map(|spring| {
            let a = &spring.from_p.curve;
            let b = &spring.from_q.curve;
            [(a, b), (b, a)].into_iter().find(|(u, t)| {
                point(u[0]).distance(expected_upright) < 1e-10
                    && point(t[0]).distance(expected_top) < 1e-10
            })
        })
        .expect("cylindrical spring joins the upright and top rails");
    let middle = point(upright[4]);
    assert!((middle.x * middle.x + middle.y * middle.y - 100.0).abs() < 1e-10);
    assert!((0.96..1.12).contains(&middle.x) && middle.z > roof);
    let leave = |half: &[[f64; 4]]| (point(half[1]) - point(half[0])).unitize().unwrap();
    assert!(leave(upright).distance(Vec3::Z) < 1e-10);
    let toward_corner = Vec3::new(det::sin(top_angle), -det::cos(top_angle), 0.0);
    assert!(leave(top).distance(toward_corner) < 1e-10);

    // Locate the actual patch boundary by both endpoints, then grade its rail
    // tangent on that same edge.
    for (rail, direction) in [(expected_upright, Vec3::Z), (expected_top, toward_corner)] {
        let mut matched = Vec::new();
        for &id in &patch_edges {
            let curve = edge::curve(&body, id).unwrap().unwrap();
            let ivl = edge::interval(&body, id).unwrap();
            for (end, other, sign) in [(ivl.min(), ivl.max(), 1.0), (ivl.max(), ivl.min(), -1.0)] {
                if curve.evaluate_point(&k, end).unwrap().distance(rail) < 1e-10
                    && curve.evaluate_point(&k, other).unwrap().distance(middle) < 1e-10
                {
                    matched.push(curve.evaluate(&k, end, 1, true, false).unwrap()[1] * sign);
                }
            }
        }
        assert_eq!(matched.len(), 1, "one installed spring from {rail:?}");
        assert!(matched[0].unitize().unwrap().distance(direction) < 1e-10);
    }
}

#[test]
fn unequal_rounds_are_refused_at_the_cylindrical_spring_trim_limit() {
    let (mut k, mut body, _, case) = d_prism_case();
    // At setback 4 the upright round's cylindrical rail ends at z = 6.
    // Growth moves that end down while the top round's rail stays at z = 7.
    // The notch roof at z = 7.5 limits the spring fit before the fill certifies.
    let notch = create_box(&mut k, Point3::new(1.5, 9.5, -1.0), 0.16, 1.0, 8.5).unwrap();
    body = boolean_difference(&mut k, body, notch).unwrap();
    let edges = [
        pick(&k, &body, [4.0, 0.0, 10.0]),
        pick(&k, &body, [case.v.x, case.v.y, 5.0]),
        pick(&k, &body, [-10.0, 0.0, 10.0]),
    ];
    let v = vertex_at(&body, case.v);
    let rounded = round_asked(
        &mut k,
        &mut body,
        &edges,
        &[2.0, 2.5, 3.0],
        case.v,
        Some(4.0),
    );

    assert_eq!(rounded.event, Some(BlendCornerEvent::Setback));
    assert!(!rounded.ok);
    assert_eq!(rounded.fit, 0.0);
    assert_eq!(
        rounded.refusal,
        Some(BlendRefusal::SetbackUncertified {
            vertex: v,
            why: SetbackUncertifiedWhy::SpringLeaves,
        }),
        "{}",
        rounded.reason
    );
    assert!(
        rounded
            .reason
            .contains("within the spring curve's trim limit"),
        "{}",
        rounded.reason
    );
}

/// The D prism's corner asked a setback of 3.05, which grows to 3.05 x 1.06 = 3.233 before its
/// fill is certified (`the_named_setback_builds`), with a bore of radius 0.15 through the top at
/// 3.25 along the chord from V, midway across the chord round's strip (2 < x < 4). The corner's
/// piece of the top ends across that strip on y = V.y - s: short of the bore at 3.05, across it
/// from 3.1, before any fill is certified. The spring curve starts at x = 2 and turns away from
/// the bore. Refused at V because the piece holds the bore's edge.
#[test]
fn unequal_rounds_are_refused_where_the_growing_piece_meets_a_bore() {
    let (mut k, mut body, _, case) = d_prism_case();
    let cyl = create_cylinder(
        &mut k,
        Point3::new(3.0, case.v.y - 3.25, -1.0),
        0.15,
        case.v.z + 2.0,
    )
    .unwrap();
    body = boolean_difference(&mut k, body, cyl).unwrap();
    let edges = [
        pick(&k, &body, [4.0, 0.0, 10.0]),
        pick(&k, &body, [case.v.x, case.v.y, 5.0]),
        pick(&k, &body, [-10.0, 0.0, 10.0]),
    ];
    let v = vertex_at(&body, case.v);
    let r = round_asked(
        &mut k,
        &mut body,
        &edges,
        &[2.0, 2.5, 3.0],
        case.v,
        Some(3.05),
    );
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(!r.ok, "built over the bore");
    assert_eq!(r.fit, 0.0, "{}", r.reason);
    assert_eq!(
        r.refusal,
        Some(BlendRefusal::SetbackUncertified {
            vertex: v,
            why: SetbackUncertifiedWhy::PieceHoldsEdge,
        }),
        "{}",
        r.reason
    );
}

#[test]
fn unequal_rounds_build_with_a_refined_incident_edge() {
    use solidcore::blend::blend_corner::on_face::{bezier_spans, PAIRS};
    use solidcore::curve::curve::CurveKind;

    let (mut k, mut body, edges, case) = d_prism_case();
    let upright = edges[1];
    let interval = edge::interval(&body, upright).unwrap();
    let curve = body.edge_mut(upright).unwrap().curve.as_mut().unwrap();
    let starts_below_corner = curve.evaluate_point(&k, interval.min()).unwrap().z < case.v.z / 2.0;
    let CurveKind::Line(line) = curve.kind_mut() else {
        panic!("the D prism's upright edge is a line");
    };
    line.make_nurb().unwrap();
    // Refine the bottom of the upright without moving the line. The whole
    // edge exceeds the spring clearance budget, while the piece removed by
    // the Setback at the top ends before the refined part.
    let subdivisions = u32::try_from(PAIRS).unwrap() + 1;
    let mut knots: Vec<_> = (1..=subdivisions)
        .map(|i| {
            let from_bottom = 0.1 + 0.1 * f64::from(i) / f64::from(subdivisions + 1);
            interval.evaluate(if starts_below_corner {
                from_bottom
            } else {
                1.0 - from_bottom
            })
        })
        .collect();
    knots.sort_by(f64::total_cmp);
    line.base_mut().insert_knots(&knots).unwrap();
    assert!(bezier_spans(&k, curve).unwrap().unwrap().len() > PAIRS);

    let rounded = round_each(&mut k, &mut body, &edges, &[2.0, 2.5, 3.0], case.v);
    assert_eq!(rounded.event, Some(BlendCornerEvent::Setback));
    assert!(rounded.ok, "{}", rounded.reason);
    assert_eq!(brep1::shells(&mut k, &body, None).unwrap().len(), 2);
    assert_eq!(get_faces(&body).unwrap().len(), case.faces_want);
    assert_eq!(get_edges(&body).unwrap().len(), 30);
    assert_eq!(brep1::vertices(&body, None).unwrap().len(), 19);
    let issues = check_brep(&mut k, &mut body, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn unequal_rounds_keep_a_certified_cylindrical_setback() {
    use solidcore::blend::blend_setback::{spring_curve, Face, FaceKind};

    let (mut k, mut body, edges, case) = d_prism_case();
    let asked = 4.0;
    let radii = [2.5, 2.5, 2.75];
    let rounded = round_asked(&mut k, &mut body, &edges, &radii, case.v, Some(asked));
    assert_eq!(rounded.event, Some(BlendCornerEvent::Setback));
    assert!(rounded.ok, "{}", rounded.reason);
    assert_eq!(rounded.setbacks, vec![asked; 3]);

    let cylinder = Face {
        kind: FaceKind::Cylinder,
        axis: Vec3::Z,
        radius: 10.0,
        ..Face::default()
    };
    let upright = det::acos((4.0 - radii[1]) / (10.0 - radii[1]));
    let top = det::acos(4.0 / 10.0) + asked / 10.0;
    let on_cylinder = |angle, z| Point3::new(10.0 * det::cos(angle), 10.0 * det::sin(angle), z);
    let original = spring_curve(
        &cylinder,
        on_cylinder(upright, 10.0 - asked),
        Vec3::Z,
        on_cylinder(top, 10.0 - radii[2]),
        Vec3::new(-det::sin(top), det::cos(top), 0.0),
    )
    .unwrap();
    let spring = rounded
        .springs
        .iter()
        .find(|spring| spring.from_p.curve.len() == 5)
        .expect("the cylindrical face has a quartic spring");
    let point = |[x, y, z, w]: [f64; 4]| Point3::new(x, y, z) / w;
    let drift = point(spring.from_p.curve[4]).distance(point(original.from_p.curve[4]));
    assert!(
        drift < 1e-10,
        "the cylindrical spring midpoint moved by {drift}"
    );

    assert_eq!(brep1::shells(&mut k, &body, None).unwrap().len(), 2);
    assert_eq!(get_faces(&body).unwrap().len(), case.faces_want);
    assert_eq!(get_edges(&body).unwrap().len(), 30);
    assert_eq!(brep1::vertices(&body, None).unwrap().len(), 19);
    let issues = check_brep(&mut k, &mut body, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(issues.is_empty(), "{issues:?}");
    springs_are_the_fills(&k, &body, &rounded, case.name, 3);
}

#[test]
fn a_symmetric_cylindrical_spring_keeps_its_reflection_plane() {
    use solidcore::blend::blend_setback::{spring_curve, Face, FaceKind};

    let cylinder = Face {
        kind: FaceKind::Cylinder,
        axis: Vec3::Z,
        radius: 10.0,
        ..Face::default()
    };
    let spring = spring_curve(
        &cylinder,
        Point3::new(8.0, -6.0, 2.0),
        Vec3::new(0.6, 0.8, 1.0).unitize().unwrap(),
        Point3::new(8.0, 6.0, 2.0),
        Vec3::new(-0.6, 0.8, -1.0).unitize().unwrap(),
    )
    .unwrap();
    let homogeneous = spring.from_p.curve[4];
    let base = Point3::new(homogeneous[0], homogeneous[1], homogeneous[2]) / homogeneous[3];
    // t = [-1/3, 0, 1/3] and h = [2, 8, 2]; matching hW and (hW)' at
    // the two ends gives Z = [20/9, 16/3, 16/3, 16/3, 20/9].
    assert!(base.distance(Point3::new(10.0, 0.0, 89.0 / 18.0)) < 1e-12);
    for (p, q) in spring.from_p.curve.iter().zip(spring.from_q.curve) {
        assert!((p[0] - q[0]).abs() < 1e-12);
        assert!((p[1] + q[1]).abs() < 1e-12);
        assert!((p[2] - q[2]).abs() < 1e-12);
        assert!((p[3] - q[3]).abs() < 1e-12);
    }
}

/// A Setback's fill patches keep the fill's
/// definition (#2488). Beside a curved face its faces are the quadrics they are: each patch is
/// its definition, with its bound, re-certified from it; its record keeps the cylinder as a
/// cylinder and rebuilds the same patch; and moved, the definition's cylinder moves with it.
#[test]
fn beside_a_curved_face_the_fill_is_its_definition() {
    let (mut k, mut b, edges, case) = d_prism_case();
    let r = round_each(&mut k, &mut b, &edges, &[2.0, 2.5, 3.0], case.v);
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "{}", r.reason);
    let patches: Vec<Surface> = get_faces(&b)
        .unwrap()
        .into_iter()
        .filter_map(|f| b.face(f).unwrap().surface.clone())
        .filter(|s| {
            s.procedural_blend()
                .and_then(|d| d.corner())
                .is_some_and(|c| c.kind() == CornerKind::Setback)
        })
        .collect();
    assert_eq!(patches.len(), 6, "patches keeping a Setback definition");
    for s in &patches {
        let d = s.procedural_blend().unwrap();
        assert!(d.bound() > 0.0 && d.bound() < 1e-3, "{}", d.bound());
        assert_eq!(d.recertify(&k).unwrap(), 0.0);
        // its record: the D prism's cylinder (R 10 about the z axis, the material inside)
        let rec = corner_to_record(&k, s).unwrap();
        let CornerRecord::Setback(sr) = &rec else {
            panic!("not a setback's record");
        };
        let cylinders: Vec<_> = sr.faces.iter().filter_map(|f| f.quadric).collect();
        assert_eq!(cylinders.len(), 1);
        let q = cylinders[0];
        assert_eq!(q.kind, QuadricKindRecord::Cylinder);
        assert!((q.radius - 10.0).abs() <= 1e-9 && q.slope == 0.0 && q.side == 1.0);
        assert!((q.axis[2].abs() - 1.0).abs() <= 1e-12);
        let json = serde_json::to_string(&rec).unwrap();
        let back = corner_rebuild(&k, &serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(corner_to_record(&k, &back).unwrap(), rec);
        assert_eq!(back.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
        // moved: the cylinder's axis turns with the patch
        let mut moved = s.copy(&k).unwrap();
        let mut place = Axis2Placement::default();
        place.rotate_about_axis(0.3, Vec3::new(1.0, 2.0, 3.0).unitize().unwrap());
        place.translate(Vec3::new(1e2, -2e2, 5e1));
        moved.transform(&k, &place, None).unwrap();
        let dm = moved.procedural_blend().unwrap();
        let proved = dm.recertify(&k).unwrap();
        assert!(
            proved <= dm.bound(),
            "moved: {proved:e} against {:e}",
            dm.bound()
        );
    }
}

/// The D prism's corner holds its setbacks within each edge's room measured along the edge,
/// as the setbacks are: the top chord 2 sqrt 84 and the upright 10 (straight), and the top
/// arc its arc length `R (2 pi - 2 acos(a / R))`, 39.63, not its chord 18.33.
#[test]
fn d_prism_corner_room_is_measured_along_its_edges() {
    let (mut k, mut b, edges, case) = d_prism_case();
    let r = round_each(&mut k, &mut b, &edges, &[2.0, 2.5, 3.0], case.v);
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "{}", r.reason);
    let (rr, a) = (10.0f64, 4.0f64);
    let mut want = [
        2.0 * (rr * rr - a * a).sqrt(),
        10.0,
        rr * (2.0 * PI - 2.0 * det::acos(a / rr)),
    ];
    want.sort_by(f64::total_cmp);
    let mut room = r.room.clone();
    room.sort_by(f64::total_cmp);
    assert_eq!(room.len(), 3, "{room:?}");
    for (&got, &w) in room.iter().zip(&want) {
        assert!((got - w).abs() <= 1e-6, "{room:?} against {want:?}");
    }
}

/// The D prism built far from the origin (its axis at (o, o), its foot at z = o): its corner
/// is the same Setback, its setbacks the origin's (3, 4.5 and 3.75). Where the rails cross on
/// its faces (`curved_least`) is solved to the rounding of the corner's coordinates, not of
/// its radii alone: before, from about 4e3 out, it was refused as "where the rails ... cross
/// on its curved faces cannot be found". At 1e3 and 2e3 it builds. Farther out the fillet
/// fails later, as it does without the curved Setback
/// (finding `blend.fillet_executive--d-prism-rounds-fail-far-from-the-origin`).
#[test]
fn d_prism_corner_far_from_the_origin_is_a_setback() {
    for o in [1.0e3, 2.0e3, 4.0e3, -4.0e3, 1.0e4] {
        let mut k = all_fixes();
        let (rr, a, hh) = (10.0f64, 4.0f64, 10.0f64);
        let h = (rr * rr - a * a).sqrt();
        let mut b = d_prism(&mut k, o, o, rr, a, o, hh);
        let at = |x: f64, y: f64, z: f64| [o + x, o + y, o + z];
        let edges: Vec<EdgeId> = [at(a, 0.0, hh), at(a, h, 5.0), at(-rr, 0.0, hh)]
            .iter()
            .map(|&p| pick(&k, &b, p))
            .collect();
        let v = Point3::new(o + a, o + h, o + hh);
        let r = round_each(&mut k, &mut b, &edges, &[2.0, 2.5, 3.0], v);
        assert_eq!(
            r.event,
            Some(BlendCornerEvent::Setback),
            "at {o}: {}",
            r.reason
        );
        assert!(
            !r.reason.contains("cannot be found"),
            "at {o}: {}",
            r.reason
        );
        assert_eq!(r.setbacks.len(), 3, "at {o}: {}", r.reason);
        for (&s, want) in r.setbacks.iter().zip([3.0, 4.5, 3.75]) {
            assert!((s - want).abs() <= 1e-9 * want, "at {o}: {:?}", r.setbacks);
        }
        if o.abs() <= 2.0e3 {
            assert!(r.ok, "at {o}: {}", r.reason);
        }
    }
}

/// A 40 x 40 x 20 block with a D-shaped pocket 10 deep (R 8 about (20, 20), flat x = 24,
/// floor z = 10), its floor corner V = (24, 20 + sqrt 48, 10), where the floor, the flat and
/// the concave cylinder meet: the floor's chord, the upright and the floor's arc rounded 2,
/// 2.5 and 3: a concave Setback beside a curved face, the fill convex about the void.
#[test]
fn d_pocket_unequal_corner_is_a_concave_setback_beside_the_cylinder() {
    let mut k = all_fixes();
    let (rr, h) = (8.0f64, 48.0f64.sqrt());
    let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 40.0, 20.0).unwrap();
    let cut = d_prism(&mut k, 20.0, 20.0, rr, 4.0, 10.0, 11.0);
    let mut b = boolean_difference(&mut k, block, cut).unwrap();
    let edges: Vec<EdgeId> = [
        [24.0, 20.0, 10.0],
        [24.0, 20.0 + h, 15.0],
        [12.0, 20.0, 10.0],
    ]
    .iter()
    .map(|&p| pick(&k, &b, p))
    .collect();
    let mid = |c: Point3, e: Point3, r: f64| c + (e - c).unitize().unwrap() * r;
    let case = Case {
        name: "d pocket",
        v: Point3::new(24.0, 20.0 + h, 10.0),
        reach: 9.8,
        convex: false,
        inside: Point3::new(20.0, 20.0, 15.0),
        faces: vec![
            CurvedFace::plane([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]),
            CurvedFace::plane([24.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            CurvedFace {
                kind: Kind::Cylinder,
                at: Point3::new(20.0, 20.0, 0.0),
                axis: Vec3::Z,
                radius: rr,
                slope: 0.0,
                side: -1.0,
            },
        ],
        on_rounds: vec![
            mid(
                Point3::new(22.0, 20.0, 12.0),
                Point3::new(24.0, 20.0, 10.0),
                2.0,
            ),
            mid(
                Point3::new(21.5, 20.0 + 28.0f64.sqrt(), 15.0),
                Point3::new(24.0, 20.0 + h, 15.0),
                2.5,
            ),
            mid(
                Point3::new(15.0, 20.0, 13.0),
                Point3::new(12.0, 20.0, 10.0),
                3.0,
            ),
        ],
        k: 0.0,
        faces_want: 18,
    };
    let r = round_each(&mut k, &mut b, &edges, &[2.0, 2.5, 3.0], case.v);
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "{}", r.reason);
    graded(&mut k, &mut b, &case, 3);
    springs_are_the_fills(&k, &b, &r, case.name, 3);
}

/// The 851 part's corner (41 1/6, -21, 10): the top, the front and the concave arc wall (the
/// material at rho 21 or more about (62 1/6, -21)); the top front edge, the arc's top edge and the upright at the
/// arc rounded 2, 2.5 and 3: a convex Setback beside a concave face, no more concave than the
/// wall and the arc's round (k = -1/21).
#[test]
fn knife_edge_corner_is_a_setback_no_more_concave_than_its_wall() {
    let mut k = all_fixes();
    let tip = 62.0 + 1.0 / 6.0;
    let x0 = tip - 21.0;
    let mut b = knife_edge_arc_part(&mut k);
    let edges: Vec<EdgeId> = [
        [20.0, -21.0, 10.0],
        [47.3174, -6.1508, 10.0],
        [x0, -21.0, 5.0],
    ]
    .iter()
    .map(|&p| pick(&k, &b, p))
    .collect();
    let mid = |c: Point3, e: Point3, r: f64| c + (e - c).unitize().unwrap() * r;
    let q = 0.75 * PI;
    let cu = (24.0f64 * 24.0 - 9.0).sqrt();
    let case = Case {
        name: "knife edge",
        v: Point3::new(x0, -21.0, 10.0),
        reach: 9.8,
        convex: true,
        inside: Point3::new(x0 - 10.0, -11.0, 5.0),
        faces: vec![
            CurvedFace::plane([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]),
            CurvedFace::plane([0.0, -21.0, 0.0], [0.0, -1.0, 0.0]),
            CurvedFace {
                kind: Kind::Cylinder,
                at: Point3::new(tip, -21.0, 0.0),
                axis: Vec3::Z,
                radius: 21.0,
                slope: 0.0,
                side: -1.0,
            },
        ],
        on_rounds: vec![
            mid(
                Point3::new(20.0, -19.0, 8.0),
                Point3::new(20.0, -21.0, 10.0),
                2.0,
            ),
            mid(
                Point3::new(tip + 23.5 * det::cos(q), -21.0 + 23.5 * det::sin(q), 7.5),
                Point3::new(tip + 21.0 * det::cos(q), -21.0 + 21.0 * det::sin(q), 10.0),
                2.5,
            ),
            mid(
                Point3::new(tip - cu, -18.0, 5.0),
                Point3::new(x0, -21.0, 5.0),
                3.0,
            ),
        ],
        k: -1.0 / 21.0,
        faces_want: 15,
    };
    let r = round_each(&mut k, &mut b, &edges, &[2.0, 2.5, 3.0], case.v);
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "{}", r.reason);
    graded(&mut k, &mut b, &case, 3);
}

/// The ball of radius 10 about the origin less x > 4, y > 4 and z < 0, its corner V = (4, 4,
/// sqrt 68), where the planes x = 4, y = 4 and the convex sphere meet: the upright, the circle
/// x = 4 and the circle y = 4 on the sphere rounded 1.5, 2 and 2.5 (each circle with every
/// piece the sphere's seam splits it into).
#[test]
fn sphere_corner_is_a_setback_beside_the_sphere() {
    let mut k = all_fixes();
    let ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0).unwrap();
    let cut_x = create_box(&mut k, Point3::new(4.0, -20.0, -20.0), 30.0, 40.0, 40.0).unwrap();
    let cut_y = create_box(&mut k, Point3::new(-20.0, 4.0, -20.0), 40.0, 30.0, 40.0).unwrap();
    let cut_z = create_box(&mut k, Point3::new(-20.0, -20.0, -30.0), 40.0, 40.0, 30.0).unwrap();
    let part = boolean_difference(&mut k, ball, cut_x).unwrap();
    let part = boolean_difference(&mut k, part, cut_y).unwrap();
    let mut b = boolean_difference(&mut k, part, cut_z).unwrap();
    let on_sphere = |p: Point3| (p.length() - 10.0).abs() <= 1e-7;
    let mut edges = vec![pick(&k, &b, [4.0, 4.0, 4.0])];
    let mut radii = vec![1.5];
    for (e, r) in edges_on(&k, &b, |p| (p.x - 4.0).abs() <= 1e-7 && on_sphere(p))
        .into_iter()
        .map(|e| (e, 2.0))
        .chain(
            edges_on(&k, &b, |p| (p.y - 4.0).abs() <= 1e-7 && on_sphere(p))
                .into_iter()
                .map(|e| (e, 2.5)),
        )
    {
        edges.push(e);
        radii.push(r);
    }
    let s68 = 68.0f64.sqrt();
    let s84 = 84.0f64.sqrt();
    let mid = |c: Point3, e: Point3, r: f64| c + (e - c).unitize().unwrap() * r;
    let case = Case {
        name: "sphere",
        v: Point3::new(4.0, 4.0, s68),
        reach: 7.9,
        convex: true,
        inside: Point3::new(0.0, 0.0, 3.0),
        faces: vec![
            CurvedFace::plane([4.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            CurvedFace::plane([0.0, 4.0, 0.0], [0.0, 1.0, 0.0]),
            CurvedFace {
                kind: Kind::Sphere,
                at: Point3::new(0.0, 0.0, 0.0),
                axis: Vec3::Z,
                radius: 10.0,
                slope: 0.0,
                side: 1.0,
            },
        ],
        on_rounds: vec![
            mid(Point3::new(2.5, 2.5, 4.0), Point3::new(4.0, 4.0, 4.0), 1.5),
            mid(
                Point3::new(
                    2.0,
                    0.5 * (60.0f64 / 84.0).sqrt(),
                    (83.75f64 * 60.0 / 84.0).sqrt(),
                ),
                Point3::new(4.0, 0.5, 83.75f64.sqrt()),
                2.0,
            ),
            mid(
                Point3::new(0.0, 1.5, 54.0f64.sqrt()),
                Point3::new(0.0, 4.0, s84),
                2.5,
            ),
        ],
        k: 0.0,
        faces_want: 14,
    };
    let r = round_each(&mut k, &mut b, &edges, &radii, case.v);
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "{}", r.reason);
    graded(&mut k, &mut b, &case, 3);
    springs_are_the_fills(&k, &b, &r, case.name, 3);
}

/// The point of a round of radius `r` whose ball's centre is `c`, along the bisector of its
/// contact normals `n1` and `n2` out of the material.
fn middle(c: [f64; 3], n1: [f64; 3], n2: [f64; 3], r: f64) -> Point3 {
    let d = (Vec3::new(n1[0], n1[1], n1[2]) + Vec3::new(n2[0], n2[1], n2[2]))
        .unitize()
        .unwrap();
    Point3::new(c[0], c[1], c[2]) + d * r
}

/// The fork's `curved_cone_corner`: a cone's frustum (radius 10 at z = 0 narrowing at 30
/// degrees to z = 6) less x < 0, its top corner V = (0, `rho_t`, 6), `rho_t` = 10 - 6 tan 30, where
/// the top, the plane x = 0 and the convex cone meet: the top's diameter, the generator and the
/// top's arc rounded 1.25, 1.5 and 2 (k = 0). Faces: the part's 5, 4 rounds, 6 patches (15).
fn cone_frustum_case() -> (Kernel, Brep, Vec<EdgeId>, Vec<f64>, Case) {
    let mut k = all_fixes();
    let tb = det::tan(PI / 6.0);
    let (cb, sb) = (det::cos(PI / 6.0), det::sin(PI / 6.0));
    let rt = 10.0 - 6.0 * tb;
    let rm = 10.0 - 3.0 * tb;
    let cone = solidcore::primitive::api_primitives::create_cone(
        &mut k,
        Point3::new(0.0, 0.0, 0.0),
        10.0,
        rt,
        6.0,
    )
    .unwrap();
    let cut = create_box(&mut k, Point3::new(-20.0, -20.0, -1.0), 20.0, 40.0, 10.0).unwrap();
    let b = boolean_difference(&mut k, cone, cut).unwrap();
    let mut edges = vec![pick(&k, &b, [0.0, 0.0, 6.0]), pick(&k, &b, [0.0, rm, 3.0])];
    let mut radii = vec![1.25, 1.5];
    for e in edges_on(&k, &b, |p| {
        (p.z - 6.0).abs() <= 1e-7 && (det::hypot(p.x, p.y) - rt).abs() <= 1e-7
    }) {
        edges.push(e);
        radii.push(2.0);
    }
    let rg = rm - 1.5 / cb;
    let yg = (rg * rg - 2.25).sqrt();
    let ra = 10.0 - 4.0 * tb - 2.0 / cb;
    let case = Case {
        name: "cone frustum",
        v: Point3::new(0.0, rt, 6.0),
        reach: 6.5,
        convex: true,
        inside: Point3::new(3.0, 0.0, 3.0),
        faces: vec![
            CurvedFace::plane([0.0, 0.0, 6.0], [0.0, 0.0, 1.0]),
            CurvedFace::plane([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            CurvedFace::quadric(Kind::Cone, [0.0, 0.0, 0.0], 10.0, -tb, 1.0),
        ],
        on_rounds: vec![
            middle([1.25, 3.0, 4.75], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.25),
            middle(
                [1.5, yg, 3.0],
                [-1.0, 0.0, 0.0],
                [cb * 1.5 / rg, cb * yg / rg, sb],
                1.5,
            ),
            middle(
                [ra * 0.5, ra * 0.75f64.sqrt(), 4.0],
                [0.0, 0.0, 1.0],
                [cb * 0.5, cb * 0.75f64.sqrt(), sb],
                2.0,
            ),
        ],
        k: 0.0,
        faces_want: 15,
    };
    (k, b, edges, radii, case)
}

#[test]
fn cone_frustum_corner_is_a_setback_beside_the_cone() {
    let (mut k, mut b, edges, radii, case) = cone_frustum_case();
    let r = round_each(&mut k, &mut b, &edges, &radii, case.v);
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "{}", r.reason);
    graded(&mut k, &mut b, &case, 3);
    springs_are_the_fills(&k, &b, &r, case.name, 3);
}

/// The fork's `curved_countersink_corner` (below): the part, its three edges at the corner,
/// their radii and the case.
fn countersink_case(k: &mut Kernel) -> (Brep, Vec<EdgeId>, Vec<f64>, Case) {
    let c45 = 0.5f64.sqrt();
    let sink = solidcore::primitive::api_primitives::create_cone(
        k,
        Point3::new(4.0, 0.0, 14.0),
        2.0,
        9.0,
        7.0,
    )
    .unwrap();
    let block = create_box(k, Point3::new(-20.0, -20.0, 0.0), 24.0, 40.0, 20.0).unwrap();
    let b = boolean_difference(k, block, sink).unwrap();
    let mut edges = vec![
        pick(k, &b, [4.0, 14.0, 20.0]),
        pick(k, &b, [4.0, 5.0, 17.0]),
    ];
    let mut radii = vec![1.25, 1.0];
    for e in edges_on(k, &b, |p| {
        (p.z - 20.0).abs() <= 1e-7 && (det::hypot(p.x - 4.0, p.y) - 8.0).abs() <= 1e-7
    }) {
        edges.push(e);
        radii.push(1.5);
    }
    let zr = 18.5;
    let rr = (zr - 14.0) + 2.0 + 1.5 / c45;
    let a3 = 0.75 * PI;
    let rg = 5.0 + 1.0 / c45;
    let yg = (rg * rg - 1.0).sqrt();
    let case = Case {
        name: "countersink",
        v: Point3::new(4.0, 8.0, 20.0),
        reach: 6.0,
        convex: true,
        inside: Point3::new(-5.0, 10.0, 10.0),
        faces: vec![
            CurvedFace::plane([0.0, 0.0, 20.0], [0.0, 0.0, 1.0]),
            CurvedFace::plane([4.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            CurvedFace::quadric(Kind::Cone, [4.0, 0.0, 14.0], 2.0, 1.0, -1.0),
        ],
        on_rounds: vec![
            middle(
                [4.0 - 1.25, 16.0, 20.0 - 1.25],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                1.25,
            ),
            middle(
                [4.0 + rr * det::cos(a3), rr * det::sin(a3), zr],
                [0.0, 0.0, 1.0],
                [-c45 * det::cos(a3), -c45 * det::sin(a3), c45],
                1.5,
            ),
            middle(
                [3.0, yg, 17.0],
                [1.0, 0.0, 0.0],
                [c45 / rg, -c45 * yg / rg, c45],
                1.0,
            ),
        ],
        k: -c45 / 5.5,
        faces_want: 17,
    };
    (b, edges, radii, case)
}

/// The fork's `curved_countersink_corner`: the block x in [-20, 4], y in [-20, 20], z in [0, 20]
/// less a cone's frustum about (4, 0) widening at 45 degrees from radius 2 at z = 14, its
/// corner V = (4, 8, 20) where the top, the side and the concave cone meet: the top-side edge,
/// the rim and the generator rounded 1.25, 1.5 and 1: a convex corner beside a concave cone, no
/// more concave than the cone (k = -cos 45 / 5.5). Faces: 8, 3 rounds, 6 patches (17). Its
/// rule's setbacks grow to 1.416 x (2.655, 2.124, 3.186); the fork's open item (b), a net
/// that doubled back there, is gone with the net's fairness and certificate (#2243).
#[test]
#[ignore = "slow: its setbacks grow to 1.416 x the rule's (twelve curved fills), about 8 minutes \
            in release; countersink_asked_corner_is_certified_with_its_nets builds the corner \
            without the growth"]
fn countersink_corner_is_a_setback_no_more_concave_than_its_cone() {
    let mut k = all_fixes();
    let (mut b, edges, radii, case) = countersink_case(&mut k);
    let r = round_each(&mut k, &mut b, &edges, &radii, case.v);
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "{}", r.reason);
    graded(&mut k, &mut b, &case, 3);
}

/// The countersink's corner asked to be set back 3.2 along each edge (past its grown rule's
/// setbacks, 2.655, 2.124 and 3.186): certified there as it is, with every patch's net
/// never turning back (net test #5) and contained.
#[test]
fn countersink_asked_corner_is_certified_with_its_nets() {
    let mut k = all_fixes();
    let (mut b, edges, radii, case) = countersink_case(&mut k);
    let r = round_asked(&mut k, &mut b, &edges, &radii, case.v, Some(3.2));
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "{}", r.reason);
    graded(&mut k, &mut b, &case, 3);
}

/// The D prism's corner asked to be set back 3.05 along each edge: at or past every least
/// setback (3 the most), but its fill is not certified there. The setbacks grow with the
/// real rounds (twice first, then the planar search's bisection on the grid of thousandths),
/// and the corner is refused naming the setback that builds, 3.05 x 1.06 = 3.233 (each trial
/// certified by more than its rounding bound, #2243). Slow (the growth's twelve fills, each
/// from degree 3 up to 9 where none certifies).
#[test]
#[ignore = "slow: about 8 minutes in release, more than 20 in the test profile (twelve curved fills); \
            the_named_setback_builds builds the setback it names"]
fn d_prism_asked_too_short_names_the_setback_that_builds() {
    let (mut k, mut b, edges, case) = d_prism_case();
    let r = round_asked(&mut k, &mut b, &edges, &[2.0, 2.5, 3.0], case.v, Some(3.05));
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(!r.ok);
    assert!(
        r.reason.contains("a setback of 3.05 is too short") && r.reason.contains("3.233 builds it"),
        "{}",
        r.reason
    );
    assert!((r.fit - 3.05 * 1.06).abs() <= 1e-12, "{}", r.fit);
}

/// The setback the growth names for 3.05 (3.05 x 1.06, above), asked for, builds
/// (`fit_setback`'s contract, as the planar `asked_setback_too_short_names_what_builds`
/// checks): certified at it as it is, its nets never turning back.
#[test]
fn the_named_setback_builds() {
    let (mut k, mut b, edges, case) = d_prism_case();
    let named = 3.05 * 1.06;
    let r = round_asked(
        &mut k,
        &mut b,
        &edges,
        &[2.0, 2.5, 3.0],
        case.v,
        Some(named),
    );
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "asked {named}: {}", r.reason);
    graded(&mut k, &mut b, &case, 3);
}

/// The D prism's corner with three equal rounds, r 2.5, set back 4 on the made corner
/// (`add_set_back_vertex`, then `set_corner_setback`, the door SolidCraft and
/// `solidcore-ops` use): a set-back vertex is no Ball, so the corner is made the N x N corner
/// and classified when the corners are filleted. Beside the cylinder it is the Setback, as one
/// asked through the fill's door is, set back 4 along each edge and graded as above. Before,
/// such a corner stayed the N x N corner with its uncertified `N_FillNSidedHole` patch.
#[test]
fn a_setback_set_on_the_corner_beside_a_curved_face_is_the_setback() {
    let (mut k, mut b, edges, mut case) = d_prism_case();
    let s2 = 2.0f64.sqrt();
    let r = 2.5;
    case.on_rounds[0] = Point3::new(4.0 - r + r / s2, 0.0, 10.0 - r + r / s2);
    case.on_rounds[2] = Point3::new(-(10.0 - r) - r / s2, 0.0, 10.0 - r + r / s2);
    let rounded = round_set_back(&mut k, &mut b, &edges, &[r; 3], case.v, Some(4.0), true);
    assert_eq!(
        rounded.event,
        Some(BlendCornerEvent::Setback),
        "{}",
        rounded.reason
    );
    assert!(rounded.ok, "{}", rounded.reason);
    assert_eq!(rounded.setbacks, vec![4.0; 3]);
    graded(&mut k, &mut b, &case, 3);
    springs_are_the_fills(&k, &b, &rounded, case.name, 3);
}

/// #16408: the D prism's corner of unequal rounds (2, 2.5, 3), the Setback by the rule before
/// any setback is set, set back on the made corner (`add_set_back_vertex`, then
/// `set_corner_setback`) by the setback the growth names (3.05 x 1.06, `the_named_setback_builds`).
/// Before, the Setback read only the fills asked (`set_set_back_fill`) and built the rule's
/// setbacks, [3, 4.5, 3.75], dropping the one set; now it builds the one set on every edge,
/// graded as above.
#[test]
fn a_setback_set_on_an_unequal_corner_beside_a_curved_face_builds_as_asked() {
    let (mut k, mut b, edges, case) = d_prism_case();
    let named = 3.05 * 1.06;
    let r = round_set_back(
        &mut k,
        &mut b,
        &edges,
        &[2.0, 2.5, 3.0],
        case.v,
        Some(named),
        true,
    );
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "asked {named}: {}", r.reason);
    assert_eq!(r.setbacks, vec![named; 3]);
    graded(&mut k, &mut b, &case, 3);
    springs_are_the_fills(&k, &b, &r, case.name, 3);
}

/// #16408: the same corner set back 4 on the made corner over an ease of 1. Beside a curved
/// face the Setback's fill is G1 only, so it cannot take the ease: the corner is refused
/// (`CornerUnsupported`, naming why) rather than built with the rule's setbacks and no ease,
/// which is not what was asked.
#[test]
fn an_eased_setback_set_on_an_unequal_corner_beside_a_curved_face_is_refused() {
    let (mut k, mut b, edges, case) = d_prism_case();
    let xs = vec![FilletSurfaceGeneratorType::Circular; edges.len()];
    let vid = vertex_at(&b, case.v);
    let mut s = FilletSession::new(&mut k, &mut b).unwrap();
    s.prepare_per_edge_constant_radius(&mut k, &edges, &[2.0, 2.5, 3.0], &xs, 1, 1.0)
        .unwrap();
    s.add_set_back_vertex(vid);
    s.create_corners(&k, None).unwrap();
    let mut set = 0;
    for c in s.fillet_corners().unwrap() {
        if s.corner(c).unwrap().vertex == Some(vid) {
            assert!(s
                .corner(c)
                .unwrap()
                .blend
                .is_some_and(solidcore::blend::blend_corner::BlendCorner::is_setback));
            s.set_corner_setback(c, 4.0).unwrap();
            s.set_corner_ease(c, 1.0).unwrap();
            set += 1;
        }
    }
    assert_eq!(set, 1);
    assert!(s.do_filleting(&mut k, None).is_err());
    let info = s.error_info();
    assert_eq!(info.code, 9, "{}", info.comment);
    assert_eq!(
        info.comment,
        "Fillet Error: a setback with an ease is asked for at a setback corner beside a curved face, whose fill is G1 only, so it would not be built as asked"
    );
}

/// The D prism with flat a 8 (R 10, H 20), bored about its axis with radius `bore` where
/// given (the bore R 6.9 leaves the top a strip 1.1 wide beside the chord), and its top corner
/// V = (8, 6, 20), where the top, the flat and the convex cylinder meet: the chord, the upright
/// and the arc to round at 1, 1.5 and 2 there. At the chord's far vertex, (8, -6, 20), the
/// chord's and the arc's rounds turn at the unrounded upright (a Mitre); the upright's round
/// ends on the bottom. `faces`: the faces the rounded part has.
fn d_prism_eight_case(bore: Option<f64>, faces: usize) -> (Kernel, Brep, Vec<EdgeId>, Case) {
    let name = if bore.is_some() {
        "bored d prism, flat 8"
    } else {
        "d prism, flat 8"
    };
    d_prism_eight_bored(bore.map(|r| ([0.0, 0.0], r)), faces, name)
}

/// [`d_prism_eight_case`], bored where `bore` is given, about the upright through its centre
/// `(x, y)` with its radius, right through the prism; `name` the case's.
fn d_prism_eight_bored(
    bore: Option<([f64; 2], f64)>,
    faces: usize,
    name: &'static str,
) -> (Kernel, Brep, Vec<EdgeId>, Case) {
    let mut k = all_fixes();
    let (rr, a, hh) = (10.0f64, 8.0f64, 20.0f64);
    let h = (rr * rr - a * a).sqrt();
    let mut b = d_prism(&mut k, 0.0, 0.0, rr, a, 0.0, hh);
    if let Some(([x, y], r)) = bore {
        let cyl = create_cylinder(&mut k, Point3::new(x, y, -1.0), r, hh + 2.0).unwrap();
        b = boolean_difference(&mut k, b, cyl).unwrap();
    }
    let edges = [[a, 0.0, hh], [a, h, 5.0], [-rr, 0.0, hh]]
        .iter()
        .map(|&p| pick(&k, &b, p))
        .collect();
    let s2 = 0.5f64.sqrt();
    let mid = |c: Point3, e: Point3, r: f64| c + (e - c).unitize().unwrap() * r;
    let case = Case {
        name,
        v: Point3::new(a, h, hh),
        reach: 11.0,
        convex: true,
        inside: Point3::new(0.0, 0.0, 10.0),
        faces: vec![
            CurvedFace::plane([0.0, 0.0, hh], [0.0, 0.0, 1.0]),
            CurvedFace::plane([a, 0.0, 0.0], [1.0, 0.0, 0.0]),
            CurvedFace {
                kind: Kind::Cylinder,
                at: Point3::new(0.0, 0.0, 0.0),
                axis: Vec3::Z,
                radius: rr,
                slope: 0.0,
                side: 1.0,
            },
        ],
        // on the rounds past the setbacks asked below: the chord's at y = -4.5, the upright's
        // at z = 5, the arc's opposite the flat
        on_rounds: vec![
            Point3::new(7.0 + s2, -4.5, 19.0 + s2),
            mid(
                Point3::new(6.5, 30.0f64.sqrt(), 5.0),
                Point3::new(a, h, 5.0),
                1.5,
            ),
            Point3::new(-8.0 - 2.0f64.sqrt(), 0.0, 18.0 + 2.0f64.sqrt()),
        ],
        k: 0.0,
        faces_want: faces,
    };
    (k, b, edges, case)
}

/// #2835: a setback asked so long that its end section on the arc's round lies farther from
/// the vertex than that round's far end. The round is extended past the Mitre at the chord's
/// far vertex by a quarter of the turn its circle leaves open, and so comes back round toward
/// V. The corner's side of each end section is where the round's edge runs on to the vertex
/// there, not which end of its rails lies nearer the vertex: main took the latter, built
/// asked 6.88 and refused 6.9 to 10.5 (bored R 6.9 or not; by hand the side flips at 6.893)
/// as "a round's end section lies outside its rails' interval", naming no size. The issue's
/// bored prism at 6, as before, and
/// at 7.5, and the plain one at 9 build, graded as the corners above; each is short of where
/// the far Mitre cuts the chord's round (below).
#[test]
fn d_prism_asked_long_setback_builds_on_its_rails() {
    for (bore, asked, faces) in [(Some(6.9), 6.0, 14), (Some(6.9), 7.5, 14), (None, 9.0, 13)] {
        let (mut k, mut b, edges, case) = d_prism_eight_case(bore, faces);
        let r = round_asked(
            &mut k,
            &mut b,
            &edges,
            &[1.0, 1.5, 2.0],
            case.v,
            Some(asked),
        );
        assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
        assert!(r.ok, "{}, asked {asked}: {}", case.name, r.reason);
        graded(&mut k, &mut b, &case, 3);
        kept_definitions(&k, &b, &case, 3);
    }
}

/// The rounds through `case.on_rounds` keep their exact rounds' definitions, and the fill's
/// 2n patches the Setback's, each re-certified from it: the corner's side at each end section
/// decides where the rounds are trimmed and which jets the fill takes.
fn kept_definitions(k: &Kernel, b: &Brep, case: &Case, n: usize) {
    let name = case.name;
    let surfaces: Vec<Surface> = get_faces(b)
        .unwrap()
        .into_iter()
        .filter_map(|f| b.face(f).unwrap().surface.clone())
        .collect();
    for &p in &case.on_rounds {
        let s = surfaces
            .iter()
            .find(|s| nearest(k, s, p).1 <= 1e-9)
            .unwrap_or_else(|| panic!("{name}: no round through {p:?}"));
        assert!(
            matches!(s.procedural_blend(), Some(BlendRef::Exact { .. })),
            "{name}: the round through {p:?} keeps no exact round's definition"
        );
    }
    let patches: Vec<&Surface> = surfaces
        .iter()
        .filter(|s| {
            s.procedural_blend()
                .and_then(|d| d.corner())
                .is_some_and(|c| c.kind() == CornerKind::Setback)
        })
        .collect();
    assert_eq!(
        patches.len(),
        2 * n,
        "{name}: patches keeping a Setback definition"
    );
    for s in patches {
        assert_eq!(
            s.procedural_blend().unwrap().recertify(k).unwrap(),
            0.0,
            "{name}"
        );
    }
}

/// #2835: a setback asked past where a far corner cuts a round is refused, naming the largest
/// that fits on the rounds' rails. The Mitre at the chord's far vertex cuts the chord's round
/// where its rail on the top meets the arc's round's rail there, (7, -sqrt 15, 20): 6 + sqrt 15
/// (9.873) along the chord from V, short of the chord's 12. With the side above, the plain
/// prism builds asked 9.85, and 9.9 to 11.9 failed later, trimming the rails, naming nothing.
/// Asked 10.5 on the bored prism and on the plain one: `SetbackTooLong` at V naming that
/// reach less the fit margin (the bound is open: a setback at it would leave the chord's round
/// no length past its end section), a thousand of the chord's tolerances. Asked that size,
/// the plain prism builds, graded as the corners above. The bored one is refused there by the
/// bore ("a round kept round a feature does not close on the body"; the bore's own bound is
/// #2343's (d)), not by the rails.
#[test]
fn d_prism_asked_past_the_rails_names_the_setback_that_fits() {
    for (bore, faces) in [(Some(6.9), 14), (None, 13)] {
        let (mut k, mut b, edges, case) = d_prism_eight_case(bore, faces);
        let v = vertex_at(&b, case.v);
        let want = 6.0 + 15.0f64.sqrt() - 1000.0 * edge::tolerance(&b, edges[0]).unwrap();
        let r = round_asked(&mut k, &mut b, &edges, &[1.0, 1.5, 2.0], case.v, Some(10.5));
        assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
        assert!(!r.ok, "{}: built", case.name);
        let named = match r.refusal {
            Some(BlendRefusal::SetbackTooLong {
                vertex,
                largest,
                why,
            }) => {
                assert_eq!(vertex, v, "{}", case.name);
                assert_eq!(why, SetbackTooLongWhy::PastRails, "{}", case.name);
                assert!(
                    (largest - want).abs() <= 1e-9,
                    "{}: {largest} against {want}",
                    case.name
                );
                largest
            }
            other => panic!("{}: {other:?}, {}", case.name, r.reason),
        };
        if bore.is_none() {
            let (mut k, mut b, edges, case) = d_prism_eight_case(bore, faces);
            let r = round_asked(
                &mut k,
                &mut b,
                &edges,
                &[1.0, 1.5, 2.0],
                case.v,
                Some(named),
            );
            assert!(r.ok, "{}, asked {named}: {}", case.name, r.reason);
            graded(&mut k, &mut b, &case, 3);
            kept_definitions(&k, &b, &case, 3);
        }
    }
}

/// #13649: a setback asked past the chord's room (12, its length; the far vertex sets nothing
/// back) is refused naming the same size as one asked short of the room but past the far
/// Mitre's cut (above): 6 + sqrt 15 (9.873) less the fit margin, a thousand of the chord's
/// tolerances, the lesser of the two bounds. Main named the room (12 less the margin) from
/// the overlap check before the trace, a size the rails then refuse. Asked 12 and 15 on the
/// bored prism and on the plain one. The size named is the one the test above names and
/// builds on the plain prism (the bored one is refused there by the bore, not the rails).
#[test]
fn d_prism_asked_past_the_room_names_the_far_cut() {
    for (bore, faces) in [(Some(6.9), 14), (None, 13)] {
        for asked in [12.0, 15.0] {
            let (mut k, mut b, edges, case) = d_prism_eight_case(bore, faces);
            let v = vertex_at(&b, case.v);
            let want = 6.0 + 15.0f64.sqrt() - 1000.0 * edge::tolerance(&b, edges[0]).unwrap();
            let r = round_asked(
                &mut k,
                &mut b,
                &edges,
                &[1.0, 1.5, 2.0],
                case.v,
                Some(asked),
            );
            assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
            assert!(!r.ok, "{}, asked {asked}: built", case.name);
            match r.refusal {
                Some(BlendRefusal::SetbackTooLong {
                    vertex,
                    largest,
                    why,
                }) => {
                    assert_eq!(vertex, v, "{}, asked {asked}", case.name);
                    assert_eq!(
                        why,
                        SetbackTooLongWhy::PastRails,
                        "{}, asked {asked}",
                        case.name
                    );
                    assert!(
                        (largest - want).abs() <= 1e-9,
                        "{}, asked {asked}: {largest} against {want}",
                        case.name
                    );
                }
                other => panic!("{}, asked {asked}: {other:?}, {}", case.name, r.reason),
            }
        }
    }
}

/// The least distance from the prism's axis of the top face's spring curve at the corner of
/// [`d_prism_eight_case`] when every setback is `s`, by its closed form: the top is a plane,
/// so the spring curve is the parabola (P, X, Q) itself, P on the chord's rail x = 7, `s`
/// along the chord from V, Q on the arc's rail rho = 8, `s` along the arc from V, and X where
/// the rails' tangents there cross. The least over 20000 even steps of the parabola's
/// parameter (each a few millionths long).
fn top_spring_least_rho(s: f64) -> f64 {
    let p = (7.0, 6.0 - s);
    let psi = det::atan2(6.0f64, 8.0) + s / 10.0;
    let q = (8.0 * det::cos(psi), 8.0 * det::sin(psi));
    let along = (7.0 - q.0) / det::sin(psi);
    let x = (7.0, q.1 - along * det::cos(psi));
    (0..=20000)
        .map(|i| {
            let t = f64::from(i) / 20000.0;
            let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
            det::hypot(a * p.0 + b * x.0 + c * q.0, a * p.1 + b * x.1 + c * q.1)
        })
        .fold(f64::INFINITY, f64::min)
}

/// #2343 (d), "a thin flat strip beside a cylinder": the bored D prism (bore R 6.9) asked 8.5
/// at V. By the closed form above its top face's spring curve dips into the bore from asked
/// 7.8068; main built asked 7.8 (the spring curve 6e-4 clear of the bore) and refused 8 to
/// 9.5 late, "a round kept round a feature does not close on the body", naming nothing. The
/// corner checks what it takes out of the top: refused as `SetbackTooLong` at V, naming a
/// setback whose spring curve stays on the face and that lies within 1e-3 of that limit: the
/// root, not the last point of a grid of thousandths below it (0.918 x 8.5 = 7.803, 3.8e-3
/// short). The spring curve clears the bore there by the check's gap, the tolerances, which
/// costs about 6e-4 of setback. It is the largest to the corner's tolerance: asked a
/// tolerance more, the corner is refused. Asked it, the corner builds, graded as the corners
/// above.
#[test]
fn bored_d_prism_spring_curve_leaving_the_top_names_the_setback_that_keeps_it() {
    let (bore, asked) = (6.9, 8.5);
    // the limit by the closed form: where the spring curve's least rho reaches the bore
    let (mut clear, mut into) = (7.0, 8.0);
    for _ in 0..50 {
        let mid = 0.5 * (clear + into);
        if top_spring_least_rho(mid) > bore {
            clear = mid;
        } else {
            into = mid;
        }
    }
    let limit = clear;
    assert!((limit - 7.8068).abs() < 1e-4, "{limit}");
    let (mut k, mut b, edges, case) = d_prism_eight_case(Some(bore), 14);
    let v = vertex_at(&b, case.v);
    let r = round_asked(
        &mut k,
        &mut b,
        &edges,
        &[1.0, 1.5, 2.0],
        case.v,
        Some(asked),
    );
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(!r.ok, "asked {asked}: built");
    let named = match r.refusal {
        Some(BlendRefusal::SetbackTooLong {
            vertex,
            largest,
            why,
        }) => {
            assert_eq!(vertex, v);
            assert_eq!(why, SetbackTooLongWhy::SpringLeaves);
            largest
        }
        other => panic!("{other:?}, {}", r.reason),
    };
    // its spring curve clear of the bore, and within 1e-3 of the limit
    assert!(
        top_spring_least_rho(named) > bore,
        "{named}: {}",
        top_spring_least_rho(named)
    );
    assert!(
        named < limit && named > limit - 1e-3,
        "{named} against the limit {limit}"
    );
    // the largest to the corner's tolerance: a tolerance more takes the spring curve off
    let more = named + r.tol;
    assert!(r.tol > 0.0, "{}", r.tol);
    let (mut k, mut b, edges, _) = d_prism_eight_case(Some(bore), 14);
    let r = round_asked(&mut k, &mut b, &edges, &[1.0, 1.5, 2.0], case.v, Some(more));
    assert!(!r.ok, "asked {more}: built");
    assert!(
        matches!(r.refusal, Some(BlendRefusal::SetbackTooLong { .. })),
        "asked {more}: {:?}, {}",
        r.refusal,
        r.reason
    );
    let (mut k, mut b, edges, case) = d_prism_eight_case(Some(bore), 14);
    let r = round_asked(
        &mut k,
        &mut b,
        &edges,
        &[1.0, 1.5, 2.0],
        case.v,
        Some(named),
    );
    assert!(r.ok, "asked {named}: {}", r.reason);
    graded(&mut k, &mut b, &case, 3);
    kept_definitions(&k, &b, &case, 3);
}

/// The corner's piece of the top face of [`d_prism_eight_case`] when every setback is `s`, by
/// its closed form, as a closed polygon through V (the top is a plane, so its spring curve is
/// the parabola of [`top_spring_least_rho`]): V, along the chord to `s` from V, the chord
/// round's end section to its rail end P on x = 7, the spring curve to Q on rho = 8 (2000 even
/// steps of its parameter), the arc round's end section out to rho = 10, and the arc back to V
/// (200 steps).
fn top_piece(s: f64) -> Vec<(f64, f64)> {
    let psi_v = det::atan2(6.0f64, 8.0);
    let p = (7.0, 6.0 - s);
    let psi = psi_v + s / 10.0;
    let q = (8.0 * det::cos(psi), 8.0 * det::sin(psi));
    let along = (7.0 - q.0) / det::sin(psi);
    let x = (7.0, q.1 - along * det::cos(psi));
    let mut out = vec![(8.0, 6.0), (8.0, 6.0 - s)];
    for i in 0..=2000 {
        let t = f64::from(i) / 2000.0;
        let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
        out.push((a * p.0 + b * x.0 + c * q.0, a * p.1 + b * x.1 + c * q.1));
    }
    for i in 0..=200 {
        let a = psi + (psi_v - psi) * f64::from(i) / 200.0;
        out.push((10.0 * det::cos(a), 10.0 * det::sin(a)));
    }
    out
}

/// Whether the point `c` lies inside the polygon `piece` (odd crossings of a ray along +x),
/// and its least distance from the polygon's sides.
fn placed(piece: &[(f64, f64)], c: (f64, f64)) -> (bool, f64) {
    let mut inside = false;
    let mut least = f64::INFINITY;
    for i in 0..piece.len() {
        let (a, b) = (piece[i], piece[(i + 1) % piece.len()]);
        if (a.1 > c.1) != (b.1 > c.1) && c.0 < a.0 + (c.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            inside = !inside;
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((c.0 - a.0) * dx + (c.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        least = least.min(det::hypot(a.0 + t * dx - c.0, a.1 + t * dy - c.1));
    }
    (inside, least)
}

/// Whether the circle about `c` of radius `r` lies outside the polygon `piece` and clear of
/// it.
fn circle_outside(piece: &[(f64, f64)], c: (f64, f64), r: f64) -> bool {
    let (inside, least) = placed(piece, c);
    !inside && least > r
}

/// #2343 (d), condition 2: a small bore (R 0.15) through the D prism's top at (6.7, 3), asked
/// 7.5 at V. The bore lies wholly inside the corner's piece of the top, 0.08 clear of its
/// spring curve, so condition 1 passes; main built the corner, its fill over the bore's top
/// loop (`check_brep` clean, but the bore's top circle gone and its wall meeting a fill patch
/// at 1.57 rad). The corner checks what it takes out of the top: refused as `SetbackTooLong`
/// at V, why `PieceHoldsEdge`, naming a setback whose piece of the top, by its closed form,
/// leaves the bore outside and clear, within 1e-3 of the largest such (found by bisection on
/// the closed form). Asked it, the corner builds, graded as the corners above, the bore's top
/// circle kept. The twin with the bore just outside the piece asked 7.5, at (6.3, 2.7), 0.08
/// clear of the spring curve on the other side, builds.
#[test]
fn a_bore_inside_the_corners_piece_of_the_top_is_refused_naming_the_setback_that_leaves_it_out() {
    let (inside, outside, radius, asked) = ((6.7, 3.0), (6.3, 2.7), 0.15, 7.5);
    let (held_at_asked, least) = placed(&top_piece(asked), inside);
    assert!(held_at_asked && least > radius + 0.05, "{least}");
    assert!(circle_outside(&top_piece(asked), outside, radius));
    // the limit by the closed form: the largest setback whose piece leaves the bore out
    let (mut clear, mut held) = (4.0, asked);
    assert!(circle_outside(&top_piece(clear), inside, radius));
    for _ in 0..50 {
        let mid = 0.5 * (clear + held);
        if circle_outside(&top_piece(mid), inside, radius) {
            clear = mid;
        } else {
            held = mid;
        }
    }
    let limit = clear;
    let name = "d prism, small bore inside the corner's piece";
    let (mut k, mut b, edges, case) =
        d_prism_eight_bored(Some(([inside.0, inside.1], radius)), 14, name);
    let v = vertex_at(&b, case.v);
    let r = round_asked(
        &mut k,
        &mut b,
        &edges,
        &[1.0, 1.5, 2.0],
        case.v,
        Some(asked),
    );
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(!r.ok, "asked {asked}: built over the bore");
    let named = match r.refusal {
        Some(BlendRefusal::SetbackTooLong {
            vertex,
            largest,
            why,
        }) => {
            assert_eq!(vertex, v);
            assert_eq!(why, SetbackTooLongWhy::PieceHoldsEdge, "{}", r.reason);
            largest
        }
        other => panic!("{other:?}, {}", r.reason),
    };
    eprintln!("named {named}, limit {limit}");
    assert!(
        circle_outside(&top_piece(named), inside, radius),
        "{named}: the bore not outside its piece"
    );
    assert!(
        named < limit && named > limit - 1e-3,
        "{named} against the limit {limit}"
    );
    let (mut k, mut b, edges, case) =
        d_prism_eight_bored(Some(([inside.0, inside.1], radius)), 14, name);
    let r = round_asked(
        &mut k,
        &mut b,
        &edges,
        &[1.0, 1.5, 2.0],
        case.v,
        Some(named),
    );
    assert!(r.ok, "asked {named}: {}", r.reason);
    graded(&mut k, &mut b, &case, 3);
    kept_definitions(&k, &b, &case, 3);
    let top_circle = |k: &Kernel, b: &Brep, c: (f64, f64)| {
        edges_on(k, b, |p| {
            (p.z - 20.0).abs() < 1e-9 && (det::hypot(p.x - c.0, p.y - c.1) - radius).abs() < 1e-9
        })
        .len()
    };
    assert_eq!(top_circle(&k, &b, inside), 1, "the bore's top circle");

    let name = "d prism, small bore outside the corner's piece";
    let (mut k, mut b, edges, case) =
        d_prism_eight_bored(Some(([outside.0, outside.1], radius)), 14, name);
    let r = round_asked(
        &mut k,
        &mut b,
        &edges,
        &[1.0, 1.5, 2.0],
        case.v,
        Some(asked),
    );
    assert!(r.ok, "asked {asked}: {}", r.reason);
    graded(&mut k, &mut b, &case, 3);
    kept_definitions(&k, &b, &case, 3);
    assert_eq!(top_circle(&k, &b, outside), 1, "the bore's top circle");
}

/// The bore of the test above moved to (7.6, 5.4), 0.4 from the chord and 0.68 from the arc,
/// so within both rounds' strips on the top: the corner's piece of the top holds it at every
/// setback past where the rails cross, by the piece's closed form at the least such setback
/// and at the 7.5 asked (between them its end sections only move away from V, and from the
/// bore). No setback leaves it out: refused at V, naming none.
#[test]
fn a_bore_every_corner_piece_holds_is_refused_as_data() {
    let (bore, radius, asked) = ((7.6, 5.4), 0.15, 7.5);
    // the rails x = 7 and rho = 8 cross at (7, sqrt(15)): on the chord, 6 - sqrt(15) from V;
    // the upright's rail on the flat crosses it at 1.5 and the arc's rail 2 down the upright
    for s in [6.0 - 15.0f64.sqrt(), asked] {
        let (inside, least) = placed(&top_piece(s), bore);
        assert!(inside && least > radius, "{s}: {least}");
    }
    let name = "d prism, small bore beside the corner";
    let (mut k, mut b, edges, case) =
        d_prism_eight_bored(Some(([bore.0, bore.1], radius)), 14, name);
    let v = vertex_at(&b, case.v);
    let r = round_asked(
        &mut k,
        &mut b,
        &edges,
        &[1.0, 1.5, 2.0],
        case.v,
        Some(asked),
    );
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(!r.ok, "built over the bore");
    assert_eq!(r.fit, 0.0, "{}", r.reason);
    assert_eq!(
        r.refusal,
        Some(BlendRefusal::SetbackUncertified {
            vertex: v,
            why: SetbackUncertifiedWhy::PieceHoldsEdge,
        }),
        "{}",
        r.reason
    );
}

/// An arc of radius `r` about `c` in the plane of the unit vectors `xref` and `yref`, from
/// angle `a0` to `a1` (radians, from `xref` toward `yref`).
fn arc_in(k: &Kernel, c: Point3, xref: Vec3, yref: Vec3, r: f64, a0: f64, a1: f64) -> Curve {
    let axis = xref.cross(yref);
    let x0 = xref * det::cos(a0) + yref * det::sin(a0);
    let y0 = axis.cross(x0);
    let frame = Axis2Placement::new(c, x0, y0);
    let interval = Extent1d::from_min_max(0.0, (a1 - a0) * 180.0 / PI);
    Curve::from(Ellipse::create_canonical_circle(k, &frame, r, Some(&interval), None).unwrap())
}

/// A hip roof with one curved slope (`curved`; else that slope is the plane z = 6 - 3 y / 4,
/// the planar twin): the intersection of two prisms. One runs along x, its
/// section in the plane x = -10 bounded by z = 0, the plane z = 6 + 3 y / 4 (y < 0) and the
/// circle of radius 5 about (y, z) = (-3, 2) (y > 0); the other runs along y, its section the
/// triangle (-6, 0), (0, 6), (6, 0) in (x, z). Its apex V = (0, 0, 6) is a convex vertex of
/// four edges and four faces: the planes z = 6 + 3 y / 4, z = 6 + x and z = 6 - x and the
/// convex cylinder of radius 5 about the line y = -3, z = 2, along x.
fn hip_roof(k: &mut Kernel, curved: bool) -> Brep {
    let x0 = -10.0;
    let p = |y: f64, z: f64| Point3::new(x0, y, z);
    let yb = -3.0 + 21.0f64.sqrt();
    let slope = line(p(-8.0, 0.0), p(0.0, 6.0));
    let vault = arc_in(
        k,
        p(-3.0, 2.0),
        Vec3::Y,
        Vec3::Z,
        5.0,
        det::atan2(-2.0f64, 21.0f64.sqrt()),
        det::atan2(4.0f64, 3.0),
    );
    let along_x = if curved {
        let floor = line(p(yb, 0.0), p(-8.0, 0.0));
        create_linear_sweep(
            k,
            &[Some(&slope), Some(&vault), Some(&floor)],
            Vec3::X,
            20.0,
            true,
        )
        .unwrap()
    } else {
        let flat = line(p(0.0, 6.0), p(8.0, 0.0));
        let floor = line(p(8.0, 0.0), p(-8.0, 0.0));
        create_linear_sweep(
            k,
            &[Some(&slope), Some(&flat), Some(&floor)],
            Vec3::X,
            20.0,
            true,
        )
        .unwrap()
    };
    let q = |x: f64, z: f64| Point3::new(x, -10.0, z);
    let left = line(q(-6.0, 0.0), q(0.0, 6.0));
    let right = line(q(0.0, 6.0), q(6.0, 0.0));
    let base = line(q(6.0, 0.0), q(-6.0, 0.0));
    let along_y = create_linear_sweep(
        k,
        &[Some(&left), Some(&right), Some(&base)],
        Vec3::Y,
        20.0,
        true,
    )
    .unwrap();
    boolean_intersection(k, along_x, along_y).unwrap()
}

/// The hip roof's apex and its four edges, to round at `radii` in turn round the apex: the
/// edges between the slope z = 6 + 3 y / 4 and z = 6 + x, z = 6 + x and the cylinder (its
/// planar twin's slope), that and z = 6 - x, and z = 6 - x and the first slope. The case
/// grades the curved roof (its faces' closed forms and a point on each round, the round's
/// ball at z = 2, the cylinder's axis height, r inside both its faces). Faces: the part's 5,
/// 4 rounds, 8 patches (17).
fn hip_roof_case(radii: [f64; 4], curved: bool) -> (Kernel, Brep, Vec<EdgeId>, Case) {
    let mut k = all_fixes();
    let b = hip_roof(&mut k, curved);
    let yc = if curved { -3.0 + 24.0f64.sqrt() } else { 4.0 };
    let edges = [
        [-3.0, -4.0, 3.0],
        [-3.0, yc, 3.0],
        [3.0, yc, 3.0],
        [3.0, -4.0, 3.0],
    ]
    .iter()
    .map(|&p| pick(&k, &b, p))
    .collect();
    let s2 = 2.0f64.sqrt();
    let slope = [0.0, -0.6, 0.8];
    let (bl, br) = ([-1.0 / s2, 0.0, 1.0 / s2], [1.0 / s2, 0.0, 1.0 / s2]);
    let [r0, r1, r2, r3] = radii;
    let case = Case {
        name: "hip roof",
        v: Point3::new(0.0, 0.0, 6.0),
        reach: 7.0,
        convex: true,
        inside: Point3::new(0.0, -2.0, 3.0),
        faces: vec![
            CurvedFace::plane([0.0, 0.0, 6.0], slope),
            CurvedFace::plane([0.0, 0.0, 6.0], bl),
            CurvedFace {
                kind: Kind::Cylinder,
                at: Point3::new(0.0, -3.0, 2.0),
                axis: Vec3::X,
                radius: 5.0,
                slope: 0.0,
                side: 1.0,
            },
            CurvedFace::plane([0.0, 0.0, 6.0], br),
        ],
        on_rounds: vec![
            middle([r0 * s2 - 4.0, (5.0 * r0 - 16.0) / 3.0, 2.0], slope, bl, r0),
            middle([r1 * s2 - 4.0, 2.0 - r1, 2.0], bl, [0.0, 1.0, 0.0], r1),
            middle([4.0 - r2 * s2, 2.0 - r2, 2.0], [0.0, 1.0, 0.0], br, r2),
            middle([4.0 - r3 * s2, (5.0 * r3 - 16.0) / 3.0, 2.0], br, slope, r3),
        ],
        k: 0.0,
        faces_want: 17,
    };
    (k, b, edges, case)
}

/// #13832: four rounds at a vertex of four faces, one a cylinder (`classify_setback` sets no
/// limit on the rounds beside a curved face). The hip roof's apex, its four edges rounded 1
/// each and 1, 1, 1, 1.25: a Setback, sound (`check_brep` level 2), its 8 patches one Bezier
/// span each, G1 to 1e-9 rad at every seam against the faces' exact normals, convex, on the
/// material's side of every face, its spring curves the fill's edges: graded as the
/// three-round corners above. Its planar twin builds with 1, 1.25, 1.5 and 1.75 too.
#[test]
fn hip_roof_apex_of_four_rounds_is_a_setback_beside_the_cylinder() {
    for radii in [[1.0; 4], [1.0, 1.0, 1.0, 1.25]] {
        let (mut k, mut b, edges, case) = hip_roof_case(radii, true);
        let r = round_each(&mut k, &mut b, &edges, &radii, case.v);
        assert_eq!(
            r.event,
            Some(BlendCornerEvent::Setback),
            "{radii:?}: {}",
            r.reason
        );
        assert!(r.ok, "{radii:?}: {}", r.reason);
        graded(&mut k, &mut b, &case, 4);
        springs_are_the_fills(&k, &b, &r, case.name, 4);
        kept_definitions(&k, &b, &case, 4);
    }
    let radii = [1.0, 1.25, 1.5, 1.75];
    let (mut k, mut b, edges, case) = hip_roof_case(radii, false);
    let r = round_each(&mut k, &mut b, &edges, &radii, case.v);
    assert_eq!(
        r.event,
        Some(BlendCornerEvent::Setback),
        "planar: {}",
        r.reason
    );
    assert!(r.ok, "planar: {}", r.reason);
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "planar: {lines:?}");
}

/// #13832: the hip roof's apex rounded 1, 1.25, 1.5 and 1.75. No fill up to degree 9 is
/// certified at the rule's setbacks or at twice them (each degree from 6 up solves its
/// programme, and the net fails the convexity certificate), so the corner is refused. A
/// refusal is a typed [`SolidError::BlendRefused`] at the apex (as the corner asked too short
/// is, below), and it names no setback (#16398).
#[test]
fn hip_roof_apex_of_unequal_rounds_is_refused_as_data() {
    hip_roof_apex_is_refused(None);
}

/// The corner of [`hip_roof_apex_of_unequal_rounds_is_refused_as_data`] with a setback of 3
/// asked, past the rule's largest (2.625) and, twice it, short of its edges' ends: refused the
/// same way.
#[test]
fn hip_roof_apex_of_unequal_rounds_asked_a_setback_is_refused_as_data() {
    hip_roof_apex_is_refused(Some(3.0));
}

fn hip_roof_apex_is_refused(asked: Option<f64>) {
    let radii = [1.0, 1.25, 1.5, 1.75];
    let (mut k, mut b, edges, case) = hip_roof_case(radii, true);
    let v = vertex_at(&b, case.v);
    let r = round_asked(&mut k, &mut b, &edges, &radii, case.v, asked);
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(!r.ok, "built");
    assert_eq!(r.fit, 0.0, "{}", r.reason);
    assert_eq!(
        r.refusal,
        Some(BlendRefusal::SetbackUncertified {
            vertex: v,
            why: SetbackUncertifiedWhy::ConcaveFill,
        }),
        "{}",
        r.reason
    );
}

/// The setback asked at the cone frustum's corner in the tests below: 0.01 past its least
/// setback on the top's arc (where the rails cross, 1.70548).
const CONE_ASKED: f64 = 1.715_475_624_592_318_2;

/// #13832, the cone grown against the cone placed. Asked [`CONE_ASKED`], the cone frustum's
/// fill is not certified, and the setbacks grow: twice first (certified), then the bisection
/// on the grid of thousandths, which ends at 1.102. The corner is refused as data, naming
/// 1.102 x the one asked; `cone_frustum_named_and_twice_asked_setbacks_build` builds it.
#[test]
#[ignore = "slow: about 7 minutes in the goldens profile (the growth's eleven curved fills, up to \
            degree 9); cone_frustum_named_and_twice_asked_setbacks_build builds what it names"]
fn cone_frustum_asked_too_short_names_the_grown_setback() {
    let (mut k, mut b, edges, radii, case) = cone_frustum_case();
    let v = vertex_at(&b, case.v);
    let r = round_asked(&mut k, &mut b, &edges, &radii, case.v, Some(CONE_ASKED));
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(!r.ok, "asked {CONE_ASKED}: built");
    let named = match r.refusal {
        Some(BlendRefusal::SetbackTooShort { vertex, least, why }) => {
            assert_eq!(vertex, v);
            assert_eq!(why, SetbackTooShortWhy::ConcaveFill);
            least
        }
        other => panic!("{other:?}, {}", r.reason),
    };
    assert!((named - 1.102 * CONE_ASKED).abs() <= 1e-12, "{named}");
    assert!((r.fit - named).abs() <= 1e-12, "{}", r.fit);
}

/// #13832, the cone placed where it grows: asked the setback the growth names
/// (1.102 x [`CONE_ASKED`], above), the cone frustum's corner builds, graded as the corners
/// above; and asked twice [`CONE_ASKED`] (the growth's first trial), it builds the same way.
/// (That the growth's fills there are these placed ones, to 1e-9, was measured with the
/// growth instrumented, in #13832 step 5's PR: no public hook reaches a trial's fill.)
#[test]
fn cone_frustum_named_and_twice_asked_setbacks_build() {
    let named = 1.102 * CONE_ASKED;
    // points on the rounds past twice the ask (3.431 along each edge from V): the top's
    // diameter's at y = 1.5, the generator's ball at z = 1.5, the top's arc's at 30 degrees
    let tb = det::tan(PI / 6.0);
    let (cb, sb) = (det::cos(PI / 6.0), det::sin(PI / 6.0));
    let rg = 10.0 - 1.5 * tb - 1.5 / cb;
    let yg = (rg * rg - 2.25).sqrt();
    let ra = 10.0 - 4.0 * tb - 2.0 / cb;
    let (c30, s30) = (0.75f64.sqrt(), 0.5);
    let far = vec![
        middle([1.25, 1.5, 4.75], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.25),
        middle(
            [1.5, yg, 1.5],
            [-1.0, 0.0, 0.0],
            [cb * 1.5 / rg, cb * yg / rg, sb],
            1.5,
        ),
        middle(
            [ra * c30, ra * s30, 4.0],
            [0.0, 0.0, 1.0],
            [cb * c30, cb * s30, sb],
            2.0,
        ),
    ];
    for placed in [named, 2.0 * CONE_ASKED] {
        let (mut k, mut b, edges, radii, mut case) = cone_frustum_case();
        case.on_rounds.clone_from(&far);
        let r = round_asked(&mut k, &mut b, &edges, &radii, case.v, Some(placed));
        assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
        assert!(r.ok, "asked {placed}: {}", r.reason);
        graded(&mut k, &mut b, &case, 3);
        springs_are_the_fills(&k, &b, &r, case.name, 3);
    }
}

/// A symmetric double-D prism: the cylinder of radius `rr` about `(ox, oy)` cut by the
/// parallel flats `y = oy - d`, `y = oy + d` and the square back `x = ox + x_back`, extruded
/// from `z = oz` to `oz + height`. Its outer arc runs over `[-asin(d / rr), +asin(d / rr)]`
/// from `V` (`y = oy - d`) to `W` (`y = oy + d`), meeting both flats at an obtuse solid angle
/// `pi/2 + asin(d / rr)` so that an upright round there stays under a quarter turn (one
/// Bezier span).
fn double_d_prism(
    k: &mut Kernel,
    origin: [f64; 3],
    rr: f64,
    d: f64,
    x_back: f64,
    height: f64,
) -> Brep {
    let [ox, oy, oz] = origin;
    let alpha = det::asin(d / rr);
    let x_end = (rr * rr - d * d).sqrt();
    let p0 = Point3::new(ox + x_back, oy - d, oz);
    let p1 = Point3::new(ox + x_end, oy - d, oz);
    let p2 = Point3::new(ox + x_end, oy + d, oz);
    let p3 = Point3::new(ox + x_back, oy + d, oz);
    let flat_neg = line(p0, p1);
    let outer_arc = arc(k, Point3::new(ox, oy, oz), rr, -alpha, alpha);
    let flat_pos = line(p2, p3);
    let back = line(p3, p0);
    create_linear_sweep(
        k,
        &[
            Some(&flat_neg),
            Some(&outer_arc),
            Some(&flat_pos),
            Some(&back),
        ],
        Vec3::Z,
        height,
        true,
    )
    .unwrap()
}

/// #13646: a far Mitre cutting a round along an arc edge (`gather_ends` in
/// `blend/blend_corner/setback.rs`), where the dropped foot lies strictly inside the arc's
/// interval and the reach is an arc length.
///
/// On a single-flat D prism the straight chord and the arc share both endpoints, and
/// `R (phi + psi) > R sin phi + (R - r_a) sin psi` for every `phi, psi in (0, pi)`, so the
/// straight chord always binds first. Cutting a symmetric double-D prism with parallel flats
/// `y = +-d` and a square back `x = x_back` decouples the near and far flats so that only the
/// outer arc connects the Setback corner to the far Mitre, and the arc is the shortest edge at
/// the corner.
///
/// Closed form: at the Setback corner (`y = -d` for `from_start` true, `y = +d` for false),
/// the near flat, the upright and the outer arc are rounded `1.0`, `1.5` and `2.0`; at the
/// arc's far end, the far flat is rounded `r_far` while the far upright stays unrounded (a far
/// Mitre). On the top plane `z = oz + H`, the arc's rail `rho = R - r_arc` meets the far
/// flat's rail `y = +-(d - r_far)` at angle `phi_x = asin((d - r_far) / (R - r_arc))`,
/// strictly inside `(-alpha, +alpha)` with `alpha = asin(d / R)` whenever
/// `(d - r_far) / (R - r_arc) < d / R`. The radial foot on the circle `rho = R` lies at
/// `phi_x`, an arc length `L_cut = R * (alpha + phi_x)` from the Setback corner:
/// - `R = 30, d = 10, r_far = 3`: `30 * (asin(1/3) + asin(1/4)) = 17.775515` (chord `17.5166`),
/// - `R = 30, d = 10, r_far = 2`: `30 * (asin(1/3) + asin(2/7)) = 18.887658` (chord `18.5773`),
/// - `R = 30, d = 22, r_far = 15`: `30 * (asin(11/15) + asin(1/4)) = 32.276767` (chord
///   `30.7424`, and on the `94.33 deg` arc from `W` back to `X` the interval `[32.69 deg,
///   94.33 deg]` crosses the circle's `90 deg` interior knot).
///
/// The arc's other far rail vertex (on the cylinder) drops at the arc's far end, and the near
/// flat and upright end squarely on `x = x_back` and `z = oz` (both longer than the arc), so
/// the arc's top-rail Mitre crossing is the unique binding cut. Asking past `L_cut` (and
/// within every edge's room) refuses as `SetbackTooLong { why: PastRails }` naming
/// `L_cut - 1000 * tol_arc` (certified lower bound: `largest <= want`, within `1e-9`); asking
/// `L_cut` or `largest + 2 * tol` refuses the same way; asking `largest` builds cleanly and
/// passes `graded`, `kept_definitions` (all four rounds exact, six setback patches
/// re-certified), `springs_are_the_fills` and exact topology counts (`16 F, 39 E, 25 V, 2 S`
/// unequal far Mitre; `16 F, 38 E, 24 V, 2 S` equal).
#[test]
fn arc_edge_far_mitre_cut_names_arc_length_reach_and_builds() {
    struct Variant {
        label: &'static str,
        origin: [f64; 3],
        rr: f64,
        d: f64,
        x_back: f64,
        hh: f64,
        at_end: bool,
        r_far: f64,
        asked: f64,
        marked: bool,
        edges_want: usize,
        verts_want: usize,
        crosses_90_knot: bool,
    }
    let variants = [
        Variant {
            label: "start end, unequal far mitre",
            origin: [0.0, 0.0, 0.0],
            rr: 30.0,
            d: 10.0,
            x_back: 4.0,
            hh: 25.0,
            at_end: false,
            r_far: 3.0,
            asked: 19.5,
            marked: false,
            edges_want: 39,
            verts_want: 25,
            crosses_90_knot: false,
        },
        Variant {
            label: "end end, unequal far mitre",
            origin: [0.0, 0.0, 0.0],
            rr: 30.0,
            d: 10.0,
            x_back: 4.0,
            hh: 25.0,
            at_end: true,
            r_far: 3.0,
            asked: 19.5,
            marked: false,
            edges_want: 39,
            verts_want: 25,
            crosses_90_knot: false,
        },
        Variant {
            label: "start end, equal far mitre",
            origin: [0.0, 0.0, 0.0],
            rr: 30.0,
            d: 10.0,
            x_back: 4.0,
            hh: 25.0,
            at_end: false,
            r_far: 2.0,
            asked: 19.8,
            marked: false,
            edges_want: 38,
            verts_want: 24,
            crosses_90_knot: false,
        },
        Variant {
            label: "marked corner door",
            origin: [0.0, 0.0, 0.0],
            rr: 30.0,
            d: 10.0,
            x_back: 4.0,
            hh: 25.0,
            at_end: false,
            r_far: 3.0,
            asked: 19.5,
            marked: true,
            edges_want: 39,
            verts_want: 25,
            crosses_90_knot: false,
        },
        Variant {
            label: "multi-knot arc across 90 deg knot, end end",
            origin: [0.0, 0.0, 0.0],
            rr: 30.0,
            d: 22.0,
            x_back: -35.0,
            hh: 60.0,
            at_end: true,
            r_far: 15.0,
            asked: 36.0,
            marked: false,
            edges_want: 39,
            verts_want: 25,
            crosses_90_knot: true,
        },
        Variant {
            label: "far from origin +1000",
            origin: [1000.0, 1000.0, 1000.0],
            rr: 30.0,
            d: 10.0,
            x_back: 4.0,
            hh: 25.0,
            at_end: false,
            r_far: 3.0,
            asked: 19.5,
            marked: false,
            edges_want: 39,
            verts_want: 25,
            crosses_90_knot: false,
        },
    ];
    let (r_flat, r_up, r_arc) = (1.0f64, 1.5f64, 2.0f64);
    for v_cfg in &variants {
        let [ox, oy, oz] = v_cfg.origin;
        let (rr, d, x_back, hh, r_far) = (v_cfg.rr, v_cfg.d, v_cfg.x_back, v_cfg.hh, v_cfg.r_far);
        let alpha = det::asin(d / rr);
        let x_end = (rr * rr - d * d).sqrt();
        let y_up_c = d - r_up;
        let x_up_c = ((rr - r_up) * (rr - r_up) - y_up_c * y_up_c).sqrt();
        let phi_cut = det::asin((d - r_far) / (rr - r_arc));
        let l_cut = rr * (alpha + phi_cut);
        let s = if v_cfg.at_end { 1.0f64 } else { -1.0f64 };
        let build_case = || {
            let mut k = all_fixes();
            let b = double_d_prism(&mut k, v_cfg.origin, rr, d, x_back, hh);
            let x_pick = 0.5 * (x_back + x_end);
            let p_flat_near = [ox + x_pick, oy + s * d, oz + hh];
            let p_flat_far = [ox + x_pick, oy - s * d, oz + hh];
            let p_up_near = [ox + x_end, oy + s * d, oz + 0.5 * hh];
            let p_arc = [ox + rr, oy, oz + hh];
            let edges: Vec<EdgeId> = [p_flat_near, p_up_near, p_arc, p_flat_far]
                .iter()
                .map(|&p| pick(&k, &b, p))
                .collect();
            let phi_mid = -s * (phi_cut - 1.5e-4);
            let on_rounds = vec![
                middle(
                    [ox + x_back + 2.0, oy + s * (d - r_flat), oz + hh - r_flat],
                    [0.0, s, 0.0],
                    [0.0, 0.0, 1.0],
                    r_flat,
                ),
                middle(
                    [ox + x_up_c, oy + s * y_up_c, oz + 3.0],
                    [0.0, s, 0.0],
                    [x_up_c / (rr - r_up), s * y_up_c / (rr - r_up), 0.0],
                    r_up,
                ),
                middle(
                    [
                        ox + (rr - r_arc) * det::cos(phi_mid),
                        oy + (rr - r_arc) * det::sin(phi_mid),
                        oz + hh - r_arc,
                    ],
                    [0.0, 0.0, 1.0],
                    [det::cos(phi_mid), det::sin(phi_mid), 0.0],
                    r_arc,
                ),
                middle(
                    [ox + x_back + 6.0, oy - s * (d - r_far), oz + hh - r_far],
                    [0.0, -s, 0.0],
                    [0.0, 0.0, 1.0],
                    r_far,
                ),
            ];
            let case = Case {
                name: v_cfg.label,
                v: Point3::new(ox + x_end, oy + s * d, oz + hh),
                reach: l_cut + 2.0,
                convex: true,
                inside: Point3::new(ox + x_pick, oy, oz + 0.5 * hh),
                faces: vec![
                    CurvedFace::plane([ox, oy, oz + hh], [0.0, 0.0, 1.0]),
                    CurvedFace::plane([ox, oy + s * d, oz], [0.0, s, 0.0]),
                    CurvedFace {
                        kind: Kind::Cylinder,
                        at: Point3::new(ox, oy, oz),
                        axis: Vec3::Z,
                        radius: rr,
                        slope: 0.0,
                        side: 1.0,
                    },
                ],
                on_rounds,
                k: 0.0,
                faces_want: 16,
            };
            (k, b, edges, case)
        };

        let (mut k, mut b, edges, case) = build_case();
        let v = vertex_at(&b, case.v);
        assert_eq!(
            edge::start_vertex(&b, edges[2]).unwrap() == Some(v),
            !v_cfg.at_end,
            "{}: arc orientation",
            v_cfg.label
        );
        if v_cfg.crosses_90_knot {
            let ivl = edge::interval(&b, edges[2]).unwrap();
            let curve = edge::evaluation_curve(&b, edges[2]).unwrap().unwrap();
            let knots = match curve.kind() {
                solidcore::curve::curve::CurveKind::Ellipse(el) => el.base().knots(None).unwrap().0,
                solidcore::curve::curve::CurveKind::BSpline(c) => c.knots(None).unwrap().0,
                other => panic!("{}: unexpected arc curve {other:?}", v_cfg.label),
            };
            let cut_param = ivl.min() + ivl.length() * (alpha - phi_cut) / (2.0 * alpha);
            let interior = knots
                .iter()
                .filter(|&&u| u > cut_param && u < ivl.max())
                .count();
            assert!(
                interior >= 1,
                "{}: [{cut_param}, {}] crosses no interior knot in {knots:?}",
                v_cfg.label,
                ivl.max()
            );
        }
        let arc_tol = edge::tolerance(&b, edges[2]).unwrap();
        let want = l_cut - 1000.0 * arc_tol;
        let r = round_set_back(
            &mut k,
            &mut b,
            &edges,
            &[r_flat, r_up, r_arc, r_far],
            case.v,
            Some(v_cfg.asked),
            v_cfg.marked,
        );
        assert_eq!(
            r.event,
            Some(BlendCornerEvent::Setback),
            "{}: {}",
            v_cfg.label,
            r.reason
        );
        assert!(!r.ok, "{}: asked {} built", v_cfg.label, v_cfg.asked);
        let named = match r.refusal {
            Some(BlendRefusal::SetbackTooLong {
                vertex,
                largest,
                why,
            }) => {
                assert_eq!(vertex, v, "{}", v_cfg.label);
                assert_eq!(why, SetbackTooLongWhy::PastRails, "{}", v_cfg.label);
                // certified lower bound: never above the closed form, and within 1e-9 below it
                assert!(
                    largest <= want && want - largest <= 1e-9,
                    "{}: largest {largest:.12} against closed form {want:.12} (diff {:+.3e})",
                    v_cfg.label,
                    largest - want
                );
                largest
            }
            other => panic!("{}: {other:?}, {}", v_cfg.label, r.reason),
        };
        assert!(r.tol > 0.0, "{}: corner tolerance", v_cfg.label);

        // Both the unmargined open bound (`l_cut`) and `named + 2 * tol` are refused the same way.
        for (tag, over) in [("l_cut", l_cut), ("named+2tol", named + 2.0 * r.tol)] {
            let (mut k2, mut b2, edges2, case2) = build_case();
            let v2 = vertex_at(&b2, case2.v);
            let r2 = round_set_back(
                &mut k2,
                &mut b2,
                &edges2,
                &[r_flat, r_up, r_arc, r_far],
                case2.v,
                Some(over),
                v_cfg.marked,
            );
            assert!(!r2.ok, "{} ({tag}): built", v_cfg.label);
            assert!(
                matches!(
                    r2.refusal,
                    Some(BlendRefusal::SetbackTooLong {
                        vertex,
                        largest,
                        why: SetbackTooLongWhy::PastRails,
                    }) if vertex == v2 && (largest - named).abs() <= 1e-12
                ),
                "{} ({tag}): {:?}, {}",
                v_cfg.label,
                r2.refusal,
                r2.reason
            );
        }

        // Asked the named size, the corner builds with exact topology, G1 seams, exact round
        // definitions and re-certified Setback patches.
        let (mut k3, mut b3, edges3, case3) = build_case();
        let r3 = round_set_back(
            &mut k3,
            &mut b3,
            &edges3,
            &[r_flat, r_up, r_arc, r_far],
            case3.v,
            Some(named),
            v_cfg.marked,
        );
        assert_eq!(
            r3.event,
            Some(BlendCornerEvent::Setback),
            "{}: {}",
            v_cfg.label,
            r3.reason
        );
        assert!(r3.ok, "{}, asked {named}: {}", v_cfg.label, r3.reason);
        assert_eq!(
            r3.setbacks,
            vec![named; 3],
            "{}: built setbacks",
            v_cfg.label
        );
        assert_eq!(
            get_faces(&b3).unwrap().len(),
            case3.faces_want,
            "{}: faces",
            v_cfg.label
        );
        assert_eq!(
            get_edges(&b3).unwrap().len(),
            v_cfg.edges_want,
            "{}: edges",
            v_cfg.label
        );
        assert_eq!(
            brep1::vertices(&b3, None).unwrap().len(),
            v_cfg.verts_want,
            "{}: vertices",
            v_cfg.label
        );
        assert_eq!(
            brep1::shells(&mut k3, &b3, None).unwrap().len(),
            2,
            "{}: shells",
            v_cfg.label
        );
        graded(&mut k3, &mut b3, &case3, 3);
        kept_definitions(&k3, &b3, &case3, 3);
        springs_are_the_fills(&k3, &b3, &r3, case3.name, 3);
    }
}

/// Box `[ox + x_min, ox + 40] x [oy, oy + 40] x [oz, oz + 20]` less the vertical cylinder of
/// radius 20 about `(ox + 40, oy + 40)`, leaving a concave cylindrical wall meeting the top
/// `z = oz + 20` and flat `y = oy + 40` at `V = (ox + 20, oy + 40, oz + 20)` with straight
/// top edge of length `20 - x_min` running back to `x = ox + x_min`.
fn box_minus_cylinder(k: &mut Kernel, origin: [f64; 3], x_min: f64) -> Brep {
    let [ox, oy, oz] = origin;
    let block = create_box(k, Point3::new(ox + x_min, oy, oz), 40.0 - x_min, 40.0, 20.0).unwrap();
    let cyl = create_cylinder(k, Point3::new(ox + 40.0, oy + 40.0, oz - 2.0), 20.0, 24.0).unwrap();
    boolean_difference(k, block, cyl).unwrap()
}

/// #13647: when setback-corner growth beside a curved face (`grow_curved`) is stopped by a
/// far corner's cut on a round's rail and no fill up to the rails' reach certifies, the
/// refusal is typed and names the certified reach and its reason (`fit_setback = 0`), for
/// both asked setbacks (via `set_set_back_fill` and the marked corner door, and far from the
/// origin) and automatic rule setbacks.
///
/// Closed form on `box_minus_cylinder`: the top flat edge runs from `V = (ox + 20, oy + 40,
/// oz + 20)` to `(ox + x_min, oy + 40, oz + 20)` (length `20 - x_min`). Rounding the square
/// back top edge `x = ox + x_min` at `r_far` puts its far rail at `x = ox + x_min + r_far`,
/// cutting the flat edge's round at `L_cut = 20 - x_min - r_far` from `V`, certified reach
/// `L_cut - 1000 * tol_flat`:
/// - asked `4.0` (`x_min = 14.0`, `radii = [2, 2, 2, 1]`): `L_cut = 5.0` (`4.0 < 4.99 < 6.0
///   = room < 8.0 = 2 * asked`);
/// - automatic (`x_min = 16.5`, `radii = [1, 1.5, 2, 0.5]`): `L_cut = 3.0` (`base ~ 2.227 <
///   2.99 < 3.25 = room - 0.25 * r < 4.455 = 2 * base`).
#[test]
fn curved_setback_growth_uncertified_within_rail_reach_is_refused_as_data() {
    struct Variant {
        label: &'static str,
        origin: [f64; 3],
        x_min: f64,
        radii: [f64; 4],
        asked: Option<f64>,
        marked: bool,
    }
    let variants = [
        Variant {
            label: "asked, straight far cut",
            origin: [0.0, 0.0, 0.0],
            x_min: 14.0,
            radii: [2.0, 2.0, 2.0, 1.0],
            asked: Some(4.0),
            marked: false,
        },
        Variant {
            label: "asked via marked corner door",
            origin: [0.0, 0.0, 0.0],
            x_min: 14.0,
            radii: [2.0, 2.0, 2.0, 1.0],
            asked: Some(4.0),
            marked: true,
        },
        Variant {
            label: "asked, far from origin +1000",
            origin: [1000.0, 1000.0, 1000.0],
            x_min: 14.0,
            radii: [2.0, 2.0, 2.0, 1.0],
            asked: Some(4.0),
            marked: false,
        },
        Variant {
            label: "automatic rule setbacks, straight far cut",
            origin: [0.0, 0.0, 0.0],
            x_min: 16.5,
            radii: [1.0, 1.5, 2.0, 0.5],
            asked: None,
            marked: false,
        },
    ];
    for cfg in &variants {
        let [ox, oy, oz] = cfg.origin;
        let mut k = all_fixes();
        let mut b = box_minus_cylinder(&mut k, cfg.origin, cfg.x_min);
        let v_pt = Point3::new(ox + 20.0, oy + 40.0, oz + 20.0);
        let p_flat = [ox + 0.5 * (cfg.x_min + 20.0), oy + 40.0, oz + 20.0];
        let p_up = [ox + 20.0, oy + 40.0, oz + 10.0];
        let p_arc = [
            ox + 40.0 - 20.0 * det::cos(PI / 4.0),
            oy + 40.0 - 20.0 * det::sin(PI / 4.0),
            oz + 20.0,
        ];
        let p_back = [ox + cfg.x_min, oy + 20.0, oz + 20.0];
        let edges: Vec<EdgeId> = [p_flat, p_up, p_arc, p_back]
            .iter()
            .map(|&p| pick(&k, &b, p))
            .collect();
        let v = vertex_at(&b, v_pt);
        let flat_tol = edge::tolerance(&b, edges[0]).unwrap();
        let want = (20.0 - cfg.x_min - cfg.radii[3]) - 1000.0 * flat_tol;
        let r = round_set_back(
            &mut k, &mut b, &edges, &cfg.radii, v_pt, cfg.asked, cfg.marked,
        );
        assert_eq!(
            r.event,
            Some(BlendCornerEvent::Setback),
            "{}: {}",
            cfg.label,
            r.reason
        );
        assert!(!r.ok, "{}: built", cfg.label);
        assert_eq!(r.fit, 0.0, "{}: fit_setback", cfg.label);
        match r.refusal {
            Some(BlendRefusal::SetbackUncertifiedWithinRails { vertex, reach }) => {
                assert_eq!(vertex, v, "{}", cfg.label);
                // the cut is certified to a bracket the edge's tolerance wide (`gather_ends`)
                assert!(
                    reach <= want && want - reach <= flat_tol,
                    "{}: reach {reach:.12} against closed form {want:.12} (diff {:+.3e})",
                    cfg.label,
                    reach - want
                );
            }
            other => panic!(
                "{}: expected SetbackUncertifiedWithinRails, got {other:?}: {}",
                cfg.label, r.reason
            ),
        }
        assert!(
            r.reason.contains("far corner cuts a round"),
            "{}: missing rail-cut reason: {}",
            cfg.label,
            r.reason
        );
        assert!(
            !r.reason.contains("up to twice"),
            "{}: wrong untyped twice message: {}",
            cfg.label,
            r.reason
        );
        if cfg.asked.is_none() {
            // Per-edge rail reach: only the cut edge is held at `want`; the uncut upright
            // and arc edges still grow to about twice their base setbacks (4.75 and 6.0).
            // The cut edge is the flat one, the shortest (3.5 against 20 and the arc's 31.4),
            // so the one with the least room.
            assert_eq!(r.setbacks.len(), 3, "{}: setbacks len", cfg.label);
            assert_eq!(r.room.len(), 3, "{}: room len", cfg.label);
            let cut = (0..3)
                .min_by(|&i, &j| r.room[i].total_cmp(&r.room[j]))
                .unwrap();
            assert!(
                r.setbacks[cut] <= want && want - r.setbacks[cut] <= flat_tol,
                "{}: cut edge setback {} vs reach {want}",
                cfg.label,
                r.setbacks[cut]
            );
            assert!(
                (0..3).filter(|&i| i != cut).all(|i| r.setbacks[i] > 4.5),
                "{}: uncut edges wrongly held by the cut edge's reach: {:?}",
                cfg.label,
                r.setbacks
            );
        }
    }
}

/// `R`, `d`, `x_back` and `H` of the prism, and the radii but the far round's, of the two tests
/// below: two, so that they run side by side (together they were the longest test of the workspace).
const ARC_RAIL_PRISM: (f64, f64, f64, f64) = (30.0, 2.5, 20.0, 15.0);
const ARC_RAIL_RADII: (f64, f64, f64) = (1.0, 1.5, 2.0);

/// Where the far round of radius `r_far` cuts the arc round's rail, along the arc from `V`.
fn arc_rail_cut(r_far: f64) -> f64 {
    let (rr, d, _, _) = ARC_RAIL_PRISM;
    let (_, _, r_arc) = ARC_RAIL_RADII;
    rr * (det::asin(d / rr) + det::asin((d - r_far) / (rr - r_arc)))
}

/// The prism with its far round's radius `r_far`, the four picked edges and what to check.
fn arc_rail_case(r_far: f64) -> (Kernel, Brep, Vec<EdgeId>, Case) {
    let (rr, d, x_back, hh) = ARC_RAIL_PRISM;
    let (r_flat, r_up, r_arc) = ARC_RAIL_RADII;
    let x_end = (rr * rr - d * d).sqrt();
    let x_pick = 0.5 * (x_back + x_end);
    let y_up_c = d - r_up;
    let x_up_c = ((rr - r_up) * (rr - r_up) - y_up_c * y_up_c).sqrt();
    let mut k = all_fixes();
    let b = double_d_prism(&mut k, [0.0, 0.0, 0.0], rr, d, x_back, hh);
    let edges: Vec<EdgeId> = [
        [x_pick, -d, hh],
        [x_end, -d, 0.5 * hh],
        [rr, 0.0, hh],
        [x_pick, d, hh],
    ]
    .iter()
    .map(|&p| pick(&k, &b, p))
    .collect();
    let phi_mid = -0.004f64;
    let on_rounds = vec![
        middle(
            [x_back + 2.0, -(d - r_flat), hh - r_flat],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            r_flat,
        ),
        middle(
            [x_up_c, -y_up_c, 3.0],
            [0.0, -1.0, 0.0],
            [x_up_c / (rr - r_up), -y_up_c / (rr - r_up), 0.0],
            r_up,
        ),
        middle(
            [
                (rr - r_arc) * det::cos(phi_mid),
                (rr - r_arc) * det::sin(phi_mid),
                hh - r_arc,
            ],
            [0.0, 0.0, 1.0],
            [det::cos(phi_mid), det::sin(phi_mid), 0.0],
            r_arc,
        ),
        middle(
            [x_back + 4.0, d - r_far, hh - r_far],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            r_far,
        ),
    ];
    let case = Case {
        name: "asked growth bounded by arc rail reach",
        v: Point3::new(x_end, -d, hh),
        reach: arc_rail_cut(r_far) + 2.0,
        convex: true,
        inside: Point3::new(x_pick, 0.0, 0.5 * hh),
        faces: vec![
            CurvedFace::plane([0.0, 0.0, hh], [0.0, 0.0, 1.0]),
            CurvedFace::plane([0.0, -d, 0.0], [0.0, -1.0, 0.0]),
            CurvedFace {
                kind: Kind::Cylinder,
                at: Point3::new(0.0, 0.0, 0.0),
                axis: Vec3::Z,
                radius: rr,
                slope: 0.0,
                side: 1.0,
            },
        ],
        on_rounds,
        k: 0.0,
        faces_want: 16,
    };
    (k, b, edges, case)
}

/// #13647: an asked setback on a curved Setback corner whose growth is bounded below twice
/// the asked setback by a far Mitre cutting the arc round's rail (`double_d_prism`, `R = 30`,
/// `d = 2.5`, `x_back = 20`, `H = 15`, radii `[1.0, 1.5, 2.0, 2.5]`, asked `2.2`).
///
/// Closed form: `alpha = asin(2.5 / 30)`, `phi_cut = asin((2.5 - 2.5) / 28) = 0`, so the
/// arc's far Mitre cut sits at `L_cut = 30 * alpha = 2.502903` from `V`, certified reach
/// `want = L_cut - 1000 * tol_arc ~ 2.492903` (`2.2 < 2.2176 < want < 4.4 = 2 * asked`).
/// Bounding growth at the rail reach finds the certifying setback (`<= want`) and returns
/// `SetbackTooShort { why: ConcaveFill }` naming a setback that builds cleanly with exact
/// topology, G1 seams, exact round definitions and re-certified Setback patches.
#[test]
fn curved_setback_asked_growth_bounded_by_arc_rail_reach_names_and_builds() {
    let (r_flat, r_up, r_arc) = ARC_RAIL_RADII;
    let r_far = 2.5f64;
    let l_cut = arc_rail_cut(r_far);

    let (mut k, mut b, edges, case) = arc_rail_case(r_far);
    let v = vertex_at(&b, case.v);
    let arc_tol = edge::tolerance(&b, edges[2]).unwrap();
    let want = l_cut - 1000.0 * arc_tol;
    let r = round_asked(
        &mut k,
        &mut b,
        &edges,
        &[r_flat, r_up, r_arc, r_far],
        case.v,
        Some(2.2),
    );
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(!r.ok, "asked 2.2 built");
    let named = match r.refusal {
        Some(BlendRefusal::SetbackTooShort { vertex, least, why }) => {
            assert_eq!(vertex, v);
            assert_eq!(why, SetbackTooShortWhy::ConcaveFill);
            assert!(
                least > 2.2 && least <= want,
                "named {least:.6} outside (2.2, {want:.6}]"
            );
            least
        }
        other => panic!("expected SetbackTooShort, got {other:?}: {}", r.reason),
    };
    assert!((r.fit - named).abs() <= 1e-12, "fit {}", r.fit);

    // the least on the grid of thousandths of 2.2: asking one step below is refused too short
    let (mut k1, mut b1, edges1, case1) = arc_rail_case(r_far);
    let below = named - 0.001 * 2.2;
    let r1 = round_asked(
        &mut k1,
        &mut b1,
        &edges1,
        &[r_flat, r_up, r_arc, r_far],
        case1.v,
        Some(below),
    );
    assert!(!r1.ok, "asked {below} built");
    assert!(
        matches!(r1.refusal, Some(BlendRefusal::SetbackTooShort { .. })),
        "asked {below}: {:?}: {}",
        r1.refusal,
        r1.reason
    );

    // Asking the named setback builds cleanly with exact topology and re-certified fill.
    let (mut k2, mut b2, edges2, case2) = arc_rail_case(r_far);
    let r2 = round_asked(
        &mut k2,
        &mut b2,
        &edges2,
        &[r_flat, r_up, r_arc, r_far],
        case2.v,
        Some(named),
    );
    assert_eq!(r2.event, Some(BlendCornerEvent::Setback), "{}", r2.reason);
    assert!(r2.ok, "asked named {named}: {}", r2.reason);
    assert_eq!(r2.setbacks, vec![named; 3]);
    assert_eq!(get_faces(&b2).unwrap().len(), 16, "faces");
    assert_eq!(get_edges(&b2).unwrap().len(), 39, "edges");
    assert_eq!(brep1::vertices(&b2, None).unwrap().len(), 25, "vertices");
    assert_eq!(
        brep1::shells(&mut k2, &b2, None).unwrap().len(),
        2,
        "shells"
    );
    graded(&mut k2, &mut b2, &case2, 3);
    kept_definitions(&k2, &b2, &case2, 3);
    springs_are_the_fills(&k2, &b2, &r2, case2.name, 3);
}

/// The same corner with the far round at `2.758`: the reach falls between grid steps, and the
/// setback named is the reach.
#[test]
fn curved_setback_asked_growth_held_at_the_arc_rail_reach_names_the_reach_and_builds() {
    let (r_flat, r_up, r_arc) = ARC_RAIL_RADII;

    // Held at the reach: with the far round at 2.758 the arc's certified reach,
    // `arc_rail_cut(2.758) - 1000 * tol_arc ~ 2.216470`, lies between the least setback that
    // certifies (about 2.215849, found by asking setbacks directly) and the next step of the
    // grid of thousandths of 2.18 above it (1.017 * 2.18 = 2.21706). The growth from 2.18 is
    // held at the reach, so it names the reach itself, not that grid step, and it builds.
    let r_held = 2.758f64;
    let radii_held = [r_flat, r_up, r_arc, r_held];
    let (mut k3, mut b3, edges3, case3) = arc_rail_case(r_held);
    let arc_tol = edge::tolerance(&b3, edges3[2]).unwrap();
    let want_held = arc_rail_cut(r_held) - 1000.0 * arc_tol;
    let r3 = round_asked(&mut k3, &mut b3, &edges3, &radii_held, case3.v, Some(2.18));
    assert!(!r3.ok, "asked 2.18 built");
    let held = match r3.refusal {
        Some(BlendRefusal::SetbackTooShort { least, why, .. }) => {
            assert_eq!(why, SetbackTooShortWhy::ConcaveFill);
            // the cut is certified to a bracket the edge's tolerance wide (`gather_ends`)
            assert!(
                least <= want_held && want_held - least <= arc_tol,
                "named {least:.9} against the reach {want_held:.9}"
            );
            least
        }
        other => panic!("expected SetbackTooShort, got {other:?}: {}", r3.reason),
    };
    let (mut k4, mut b4, edges4, case4) = arc_rail_case(r_held);
    let r4 = round_asked(&mut k4, &mut b4, &edges4, &radii_held, case4.v, Some(held));
    assert!(r4.ok, "asked the reach {held}: {}", r4.reason);
    assert_eq!(r4.setbacks, vec![held; 3]);
    assert_eq!(get_faces(&b4).unwrap().len(), 16, "faces at the reach");
    assert_eq!(get_edges(&b4).unwrap().len(), 39, "edges at the reach");
    assert_eq!(
        brep1::vertices(&b4, None).unwrap().len(),
        25,
        "vertices at the reach"
    );
    assert_eq!(brep1::shells(&mut k4, &b4, None).unwrap().len(), 2);
    graded(&mut k4, &mut b4, &case4, 3);
    kept_definitions(&k4, &b4, &case4, 3);
    springs_are_the_fills(&k4, &b4, &r4, case4.name, 3);
}

/// #13647: moving the far Mitre cut on `double_d_prism` (`R = 30`, `d = 2.5`, `r_far = 2.78`,
/// `asked = 2.18`) below the certifying threshold (`L_cut = 2.202903`, certified arc-length
/// reach `want ~ 2.192903 < 2.2154`) refuses with `SetbackUncertifiedWithinRails` naming the
/// certified arc-length reach.
#[test]
fn curved_setback_asked_growth_uncertified_within_arc_rail_reach_is_refused() {
    let (rr, d, x_back, hh) = (30.0f64, 2.5f64, 20.0f64, 15.0f64);
    let (r_flat, r_up, r_arc, r_far_tight) = (1.0f64, 1.5f64, 2.0f64, 2.78f64);
    let alpha = det::asin(d / rr);
    let x_end = (rr * rr - d * d).sqrt();
    let x_pick = 0.5 * (x_back + x_end);
    let phi_tight = det::asin((d - r_far_tight) / (rr - r_arc));
    let l_cut_tight = rr * (alpha + phi_tight);

    let mut k = all_fixes();
    let mut b = double_d_prism(&mut k, [0.0, 0.0, 0.0], rr, d, x_back, hh);
    let edges: Vec<EdgeId> = [
        [x_pick, -d, hh],
        [x_end, -d, 0.5 * hh],
        [rr, 0.0, hh],
        [x_pick, d, hh],
    ]
    .iter()
    .map(|&p| pick(&k, &b, p))
    .collect();
    let v_pt = Point3::new(x_end, -d, hh);
    let v = vertex_at(&b, v_pt);
    let arc_tol = edge::tolerance(&b, edges[2]).unwrap();
    let want_tight = l_cut_tight - 1000.0 * arc_tol;
    let r = round_asked(
        &mut k,
        &mut b,
        &edges,
        &[r_flat, r_up, r_arc, r_far_tight],
        v_pt,
        Some(2.18),
    );
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(!r.ok, "tight arc reach built");
    assert_eq!(r.fit, 0.0, "tight arc reach fit_setback");
    match r.refusal {
        Some(BlendRefusal::SetbackUncertifiedWithinRails { vertex, reach }) => {
            assert_eq!(vertex, v);
            // the cut is certified to a bracket the edge's tolerance wide (`gather_ends`)
            assert!(
                reach <= want_tight && want_tight - reach <= arc_tol,
                "arc reach {reach:.12} against closed form {want_tight:.12} (diff {:+.3e})",
                reach - want_tight
            );
        }
        other => panic!(
            "expected SetbackUncertifiedWithinRails on tight arc reach, got {other:?}: {}",
            r.reason
        ),
    }
}

/// #13647: an automatic curved Setback corner whose rule setbacks need growth and whose near
/// flat edge is cut by a far Mitre below twice its base setback (`double_d_prism`, `R = 30`,
/// `d = 10`, `x_back = 24`, `H = 10`, radii `[1.0, 1.5, 2.0, 1.0]` on `[flat, up, arc,
/// back]`).
///
/// Closed form: `x_end = sqrt(800) = 28.284271`, flat length `4.284271`, `room - 0.25 * r =
/// 4.034271`, far back round `r_back = 1.0` cuts the flat rail at `L_cut = 3.284271`,
/// certified reach `want = L_cut - 1000 * tol_flat ~ 3.274271`. Because `base ~ 2.0201 <
/// grown ~ 2.0949 < want < 4.0343 < 2 * base`, unbounded growth at `2x` runs past the rail
/// cut and refuses the corner; bounding growth by each edge's rail reach builds it cleanly.
#[test]
fn curved_setback_auto_growth_bounded_by_rail_reach_builds() {
    let (rr, d, x_back, hh) = (30.0f64, 10.0f64, 24.0f64, 10.0f64);
    let (r_flat, r_up, r_arc, r_back) = (1.0f64, 1.5f64, 2.0f64, 1.0f64);
    let x_end = (rr * rr - d * d).sqrt();
    let x_pick = 0.5 * (x_back + x_end);
    let y_up_c = d - r_up;
    let x_up_c = ((rr - r_up) * (rr - r_up) - y_up_c * y_up_c).sqrt();

    let mut k = all_fixes();
    let mut b = double_d_prism(&mut k, [0.0, 0.0, 0.0], rr, d, x_back, hh);
    let edges: Vec<EdgeId> = [
        [x_pick, -d, hh],
        [x_end, -d, 0.5 * hh],
        [rr, 0.0, hh],
        [x_back, 0.0, hh],
    ]
    .iter()
    .map(|&p| pick(&k, &b, p))
    .collect();
    let flat_tol = edge::tolerance(&b, edges[0]).unwrap();
    let want_flat = (x_end - x_back - r_back) - 1000.0 * flat_tol;
    let on_rounds = vec![
        middle(
            [x_back + r_back + 0.6, -(d - r_flat), hh - r_flat],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            r_flat,
        ),
        middle(
            [x_up_c, -y_up_c, 3.0],
            [0.0, -1.0, 0.0],
            [x_up_c / (rr - r_up), -y_up_c / (rr - r_up), 0.0],
            r_up,
        ),
        middle(
            [rr - r_arc, 0.0, hh - r_arc],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            r_arc,
        ),
        middle(
            [x_back + r_back, 0.0, hh - r_back],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            r_back,
        ),
    ];
    let case = Case {
        name: "auto growth bounded by rail reach",
        v: Point3::new(x_end, -d, hh),
        reach: 5.0,
        convex: true,
        inside: Point3::new(x_pick, 0.0, 0.5 * hh),
        faces: vec![
            CurvedFace::plane([0.0, 0.0, hh], [0.0, 0.0, 1.0]),
            CurvedFace::plane([0.0, -d, 0.0], [0.0, -1.0, 0.0]),
            CurvedFace {
                kind: Kind::Cylinder,
                at: Point3::new(0.0, 0.0, 0.0),
                axis: Vec3::Z,
                radius: rr,
                slope: 0.0,
                side: 1.0,
            },
        ],
        on_rounds,
        k: 0.0,
        faces_want: 16,
    };

    let r = round_each(
        &mut k,
        &mut b,
        &edges,
        &[r_flat, r_up, r_arc, r_back],
        case.v,
    );
    assert_eq!(r.event, Some(BlendCornerEvent::Setback), "{}", r.reason);
    assert!(r.ok, "auto growth bounded by rail reach: {}", r.reason);
    assert_eq!(r.setbacks.len(), 3);
    assert_eq!(r.room.len(), 3);
    // the flat edge is the shortest (4.28 against the upright's 10 and the arc's 20.5), so
    // the one with the least room
    let flat = (0..3)
        .min_by(|&i, &j| r.room[i].total_cmp(&r.room[j]))
        .unwrap();
    assert!(
        r.setbacks[flat] <= want_flat,
        "flat setback {} past rail reach {want_flat}",
        r.setbacks[flat]
    );
    assert_eq!(get_faces(&b).unwrap().len(), 16, "faces");
    assert_eq!(get_edges(&b).unwrap().len(), 38, "edges");
    assert_eq!(brep1::vertices(&b, None).unwrap().len(), 24, "vertices");
    assert_eq!(brep1::shells(&mut k, &b, None).unwrap().len(), 2, "shells");
    graded(&mut k, &mut b, &case, 3);
    kept_definitions(&k, &b, &case, 3);
    springs_are_the_fills(&k, &b, &r, case.name, 3);
}
