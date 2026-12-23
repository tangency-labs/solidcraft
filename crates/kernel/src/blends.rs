//! The router's blends whose kernel solidcore's adapter used to choose part-way through the
//! operation (docs/design/kernel-layer.md §1): for each, the router asks a registered kernel that
//! holds the body first, after solidcore's checks of the inputs (`solidcraft_kernel_solidcore::checks`),
//! and has the adapter adopt what it made; else it runs the kernel [`which`] names.
//!
//! G2 rounds: [`fillet_g2`], [`fillet_g2_corners`], [`fillet_g2_with_g2_corners`]. Other
//! sections: [`fillet_two_distances`], [`fillet_chord`]. Varying radii: [`fillet_variable`],
//! [`fillet_variable_points`], [`fillet_variable_spline`], [`fillet_variable_spline_chain`],
//! [`fillet_tapered`]. A radius per edge: [`fillet_radii`]. Corners cut off:
//! [`chamfer_vertices`].

use std::sync::Arc;

use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::{BackendError, HeldBody, HeldKernel, OpKind};

use crate::{Body, RadiusSpline, Result, Taper, Which, which};
use solidcraft_kernel_solidcore as adapter;
use solidcraft_kernel_solidcore::{adopt, checks};

/// `op` on `body` made by the registered kernel the route asks first for it, when that kernel
/// holds the body and `check` takes the inputs, adopted (`adopt::made_from`) with what the
/// operation also gives back (`T`). `None` when no kernel is asked, it does not hold the body
/// (counted), or it does not take the operation: solidcore runs it then, checking the inputs
/// itself.
#[allow(clippy::type_complexity)]
fn held_checked<T>(
    body: &Body,
    op: OpKind,
    check: impl FnOnce() -> Result<()>,
    ask: impl FnOnce(&dyn HeldKernel, &dyn HeldBody) -> Option<std::result::Result<(Arc<dyn HeldBody>, T), BackendError>>,
) -> Option<Result<(Body, T)>> {
    crate::result_versions::mark(op);
    let held = match crate::held_kernel::holds(body, op.name())? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    if let Err(e) = check() {
        return Some(Err(e));
    }
    Some(crate::held_kernel::ask(op.name(), |k| ask(k, held.held()))?.and_then(|(made, extra)| adopt::made_from(made, body).map(|b| (b, extra))))
}

/// [`held_checked`] for an operation that gives back the body alone.
fn held_body(
    body: &Body,
    op: OpKind,
    check: impl FnOnce() -> Result<()>,
    ask: impl FnOnce(&dyn HeldKernel, &dyn HeldBody) -> Option<std::result::Result<Arc<dyn HeldBody>, BackendError>>,
) -> Option<Result<Body>> {
    held_checked(body, op, check, |k, h| ask(k, h).map(|r| r.map(|made| (made, ())))).map(|r| r.map(|(b, ())| b))
}

/// Curvature-continuous (G2) fillets of the edges nearest `edges`: each section a G2 blend curve
/// between the round's contact lines, not a circle ([`adapter::fillet_g2`]).
///
/// # Errors
/// The kernel's refusal (a size or picks out of range, a configuration it cannot blend so).
pub fn fillet_g2(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    let op = OpKind::Fillet;
    if let Some(made) = held_body(body, op, || checks::fillet_g2(edges, radius), |k, h| k.fillet_g2(h, edges, radius)) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_g2(body, edges, radius)),
    }
}

/// [`crate::fillet`] whose corners where three or more rounded edges meet are G2 patches, set
/// back as `setbacks` says ([`adapter::fillet_g2_corners`]).
///
/// # Errors
/// The kernel's refusal (a radius not finite and positive, a corner it cannot patch).
pub fn fillet_g2_corners(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    g2_corners(body, edges, radius, setbacks, false)
}

/// [`fillet_g2`] (curvature-continuous sections) whose corners where three or more rounded edges
/// meet are G2 patches, as [`fillet_g2_corners`] builds them ([`adapter::fillet_g2_with_g2_corners`]).
///
/// # Errors
/// As [`fillet_g2_corners`].
pub fn fillet_g2_with_g2_corners(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    g2_corners(body, edges, radius, setbacks, true)
}

/// [`fillet_g2_corners`] (circular sections) or [`fillet_g2_with_g2_corners`] (`curvature`).
fn g2_corners(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)], curvature: bool) -> Result<Body> {
    let op = OpKind::Fillet;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.fillet_g2_corners(h, edges, radius, setbacks, curvature);
    if let Some(made) = held_body(body, op, || checks::fillet_g2_corners(radius), ask) {
        return made;
    }
    match (which(op), curvature) {
        (Which::Solidcore, false) => crate::held_kernel::reran(op.name(), || adapter::fillet_g2_corners(body, edges, radius, setbacks)),
        (Which::Solidcore, true) => crate::held_kernel::reran(op.name(), || adapter::fillet_g2_with_g2_corners(body, edges, radius, setbacks)),
    }
}

/// A tangent conic fillet of the edges nearest `edges` with a setback on each adjacent face.
///
/// # Errors
/// The kernel's refusal (distances or picks out of range, an edge it cannot round).
pub fn fillet_two_distances(body: &Body, edges: &[Vec3], distances: [f64; 2], flip: bool) -> Result<Body> {
    let op = OpKind::Fillet;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.fillet_two_distances(h, edges, distances, flip);
    if let Some(made) = held_body(body, op, || checks::fillet_two_distances(edges, distances), ask) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_two_distances(body, edges, distances, flip)),
    }
}

/// Chord-length fillet: each edge rounded so that the blend is `chord` wide across, from contact
/// to contact at every station, its radius following the face angle along the edge.
///
/// # Errors
/// The kernel's refusal (a chord or picks out of range, a round too large).
pub fn fillet_chord(body: &Body, edges: &[Vec3], chord: f64) -> Result<Body> {
    let op = OpKind::Fillet;
    if let Some(made) = held_body(body, op, || checks::fillet_chord(edges, chord), |k, h| k.fillet_chord(h, edges, chord)) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_chord(body, edges, chord)),
    }
}

/// Fillet one straight edge with radius `r0` at its end nearest `start` and `r1` at the other.
///
/// # Errors
/// As [`fillet_variable_spline`].
pub fn fillet_variable(body: &Body, edge_at: Vec3, start: Vec3, r0: f64, r1: f64) -> Result<Body> {
    fillet_variable_points(body, edge_at, start, &[(0.0, r0), (1.0, r1)], false)
}

/// Fillet one edge with a radius through (position, radius) `points` (0 at the end nearest
/// `start`, 1 at the other), straight between them or `smooth`.
///
/// # Errors
/// Points no radius law goes through, else as [`fillet_variable_spline`].
pub fn fillet_variable_points(body: &Body, edge_at: Vec3, start: Vec3, points: &[(f64, f64)], smooth: bool) -> Result<Body> {
    fillet_variable_spline(body, edge_at, start, &RadiusSpline::of_points(points, smooth)?)
}

/// Fillet one edge with the radius `spline` along it, its positions from the end nearest
/// `start`. One end's radius may be zero.
///
/// # Errors
/// The kernel's refusal (a law that is not clamped or dips to zero, a round too large).
pub fn fillet_variable_spline(body: &Body, edge_at: Vec3, start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let op = OpKind::Fillet;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.fillet_variable(h, edge_at, start, spline);
    if let Some(made) = held_body(body, op, || checks::fillet_variable(edge_at, start, spline), ask) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_variable_spline(body, edge_at, start, spline)),
    }
}

/// Fillet a chain of edges joined end to end with one radius `spline` along the whole chain from
/// its end nearest `start`.
///
/// # Errors
/// As [`fillet_variable_spline`], and a chain that is closed or does not join end to end.
pub fn fillet_variable_spline_chain(body: &Body, edges: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let op = OpKind::Fillet;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.fillet_variable_chain(h, edges, start, spline);
    if let Some(made) = held_body(body, op, || checks::fillet_variable_chain(edges, start, spline), ask) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_variable_spline_chain(body, edges, start, spline)),
    }
}

/// [`crate::fillet`] of `radius`, each edge whose round is too large for its faces tapered to
/// fit instead, with the taper each edge took (`None`: the constant round).
///
/// # Errors
/// The kernel's refusal (a round too large that no taper fits).
pub fn fillet_tapered(body: &Body, edges: &[Vec3], radius: f64) -> Result<(Body, Vec<Option<Taper>>)> {
    let op = OpKind::Fillet;
    if let Some(made) = held_checked(body, op, || Ok(()), |k, h| k.fillet_tapered(h, edges, radius)) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_tapered(body, edges, radius)),
    }
}

/// Fillet each edge nearest a point with its own radius.
///
/// # Errors
/// The kernel's refusal (radii or picks out of range, an edge it cannot round).
pub fn fillet_radii(body: &Body, edges: &[(Vec3, f64)]) -> Result<Body> {
    let op = OpKind::Fillet;
    if let Some(made) = held_body(body, op, || checks::fillet_radii(edges), |k, h| k.fillet_radii(h, edges)) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_radii(body, edges)),
    }
}

/// `body` with the corner at each vertex of `vertices` cut off by the plane through the points
/// `distances` along its three straight edges ([`adapter::chamfer_vertices`]).
///
/// # Errors
/// The kernel's refusal (no vertex picked, a corner that is not three straight edges, distances
/// that do not fit).
pub fn chamfer_vertices(body: &Body, vertices: &[Vec3], distances: [f64; 3]) -> Result<Body> {
    let op = OpKind::Chamfer;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.chamfer_vertices(h, vertices, distances);
    if let Some(made) = held_body(body, op, || checks::chamfer_vertices(vertices), ask) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::chamfer_vertices(body, vertices, distances)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a refused round says about itself: the error with every cause it still carries,
    /// each face's surface and area, and the faces on each side of each picked edge.
    fn refusal_report(part: &Body, picks: &[Vec3], e: &crate::KernelError) -> String {
        let causes: Vec<String> = std::iter::successors(std::error::Error::source(e), |c| c.source()).map(|c| format!("{c:?}")).collect();
        let mut out = format!("round refused: {e:?}\ncauses: {causes:?}");
        for face in 0..part.face_count() {
            let (kind, held, area) = (crate::face_surface_kind(part, face), crate::face_debug(part, face), part.face_area(face));
            out.push_str(&format!("\nface {face}: {kind:?}, area {area:?}, {held:?}"));
        }
        let edges = part.edge_faces_and_points();
        // the square of the distance from `p` to the segment from `a` to `b`
        let off = |p: Vec3, a: Vec3, b: Vec3| {
            let (u, v) = (b - a, p - a);
            let t = ((u.x * v.x + u.y * v.y + u.z * v.z) / (u.x * u.x + u.y * u.y + u.z * u.z)).clamp(0.0, 1.0);
            let d = v - u * t;
            d.x * d.x + d.y * d.y + d.z * d.z
        };
        for &pick in picks {
            let nearest = edges
                .iter()
                .enumerate()
                .map(|(i, (faces, points))| (points.windows(2).map(|s| off(pick, s[0], s[1])).fold(f64::INFINITY, f64::min), i, faces))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            out.push_str(&format!("\npick {pick}: (distance squared, edge, faces) {nearest:?}"));
        }
        out
    }

    /// #37305: a hub of radius 60 through a bar whose crown is the radius 90 cylinder about the
    /// X axis at z = -60, milled flat at z = 27. The bar extruded from its section (lines and two
    /// crown arcs) is the same solid as a box cut to that cylinder, so the rounds where the hub
    /// rises through it give the same volume. The flat meets the crown where each arc stops, and
    /// the rounds on the two run on past that edge: the arc continues as its circle.
    #[test]
    #[allow(clippy::disallowed_methods)] // the picks and the profile are plain test arithmetic
    fn rounds_build_where_an_extruded_crown_arc_meets_a_flat() {
        use solidcraft_kernel_api::modelling::BoolOp;
        use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Seg2, Vec2};
        let (hub_radius, w, crown, axis, flat, half) = (60.0_f64, 30.0_f64, 90.0_f64, -60.0_f64, 27.0_f64, 100.0_f64);
        let height = |y: f64| axis + (crown * crown - y * y).sqrt();
        // half the flat's width: where the crown's circle crosses z = 27
        let f = (crown * crown - (flat - axis) * (flat - axis)).sqrt();
        let a0 = cad_geom::det::atan2(height(w) - axis, w);
        let a1 = cad_geom::det::atan2(flat - axis, f);
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let arc = |start: f64| Seg2::Arc { center: Vec2::new(0.0, axis), radius: crown, start, sweep: a1 - a0 };
        let segs = vec![
            line((-w, 0.0), (w, 0.0)),
            line((w, 0.0), (w, height(w))),
            arc(a0),
            line((f, flat), (-f, flat)),
            arc(std::f64::consts::PI - a1),
            line((-w, height(w)), (-w, 0.0)),
        ];
        let plane = Plane { origin: Vec3::new(-half, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let section = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let extruded = crate::extrude(&plane, &[section], 0.0, 2.0 * half).unwrap().remove(0);
        let block = crate::box_solid(Vec3::new(-half, -w, 0.0), Vec3::new(half, w, flat)).unwrap();
        let round = crate::cylinder(Vec3::new(-half - 10.0, 0.0, axis), Vec3::X, crown, 2.0 * half + 20.0).unwrap();
        let milled = crate::boolean(&block, &round, BoolOp::Intersect).unwrap().unwrap();
        // a point on each edge where the hub meets a wall, the crown or the flat
        let mut edges = Vec::new();
        let across = |y: f64| (hub_radius * hub_radius - y * y).sqrt();
        let mid = 0.5 * (w + f);
        for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
            edges.push(Vec3::new(sx * across(w), sy * w, 0.5 * height(w)));
            edges.push(Vec3::new(sx * across(mid), sy * mid, height(mid)));
            edges.push(Vec3::new(sx * across(0.5 * f), sy * 0.5 * f, flat));
        }
        let hub = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::Z, hub_radius, 50.0).unwrap();
        let rounded = |bar: &Body| {
            let part = crate::boolean(&hub, bar, BoolOp::Union).unwrap().unwrap();
            let filleted = match crate::fillet(&part, &edges, 3.0) {
                Ok(body) => body,
                Err(e) => panic!("{}", refusal_report(&part, &edges, &e)),
            };
            (crate::measure::measure(&part).unwrap().volume, crate::measure::measure(&filleted).unwrap().volume)
        };
        let (sharp, got) = rounded(&extruded);
        let (_, want) = rounded(&milled);
        assert!(got > sharp, "the rounds are concave and add material: {got} after {sharp}");
        assert!((got - want).abs() < 1e-6 * want, "extruded {got}, box and cylinder {want}");
    }

    /// An operation routed to a kernel on a body that kernel does not hold (solidcore made it)
    /// runs on solidcore counted, never silently; a run that takes no fallback refuses it, and
    /// what the kernel does not take, naming the kernel.
    #[test]
    fn an_operation_on_a_body_the_routed_kernel_does_not_hold_is_counted_or_refused() {
        use solidcraft_kernel_api::asked::{Fallback, with_fallback};
        use solidcraft_kernel_probe::ProbeKernel;
        let probe = || std::sync::Arc::new(ProbeKernel);
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 0.0), 4.0).unwrap();
        let before = crate::held_kernel::fallbacks();
        let n = |all: &[(String, u64)], what: &str| all.iter().find(|(w, _)| w == what).map_or(0, |(_, n)| *n);
        let what = "fillet: probe does not hold its operand (solidcore's)";
        let filleted = crate::held_kernel::with(probe(), || fillet_g2(&ball, &[Vec3::new(0.0, 0.0, 4.0)], 1.0));
        assert_eq!(n(&crate::held_kernel::fallbacks(), what), n(&before, what) + 1, "counted once: {:?}", crate::held_kernel::fallbacks());
        assert!(!matches!(filleted, Err(crate::KernelError::Refused { .. })), "solidcore answers by default: {filleted:?}");
        let refused = with_fallback(Fallback::Refuse, || crate::held_kernel::with(probe(), || fillet_g2(&ball, &[Vec3::new(0.0, 0.0, 4.0)], 1.0)));
        assert_eq!(
            refused.unwrap_err(),
            crate::KernelError::Refused { op: "fillet".into(), kernel: "probe".into(), why: "does not hold its operand (it is solidcore's)".into() }
        );
    }

    /// With the loopback registered as the kernel the router asks first, these blends (a varying
    /// radius, G2, two distances, a radius per edge, a corner cut off) of a body it holds are made
    /// by it (solidcore's on its own form), held by it, and carry the history solidcore gives the
    /// same operation, renumbered through its topology; no record of the operand is made.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_makes_the_blends() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let edge = [Vec3::new(5.0, 0.0, 0.0)];
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = hold(solid.clone());
        // Three rounds meeting at a corner, set back from it.
        let corner_edges = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 15.0)];
        let corner = [(Vec3::new(0.0, 0.0, 0.0), 3.0)];
        // A radius that varies along the edge, alone and as a chain; a tapered and a chord round.
        let law = RadiusSpline { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], radii: vec![1.0, 2.5] };
        let start = Vec3::new(0.0, 0.0, 0.0);
        let want_variable = fillet_variable_spline(&solid, edge[0], start, &law).unwrap();
        let want_chain = fillet_variable_spline_chain(&solid, &edge, start, &law).unwrap();
        let want_tapered = fillet_tapered(&solid, &edge, 2.0).unwrap();
        let want_chord = fillet_chord(&solid, &edge, 3.0).unwrap();
        let (variable, chain, tapered, chord) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (
                fillet_variable_spline(&held, edge[0], start, &law).unwrap(),
                fillet_variable_spline_chain(&held, &edge, start, &law).unwrap(),
                fillet_tapered(&held, &edge, 2.0).unwrap(),
                fillet_chord(&held, &edge, 3.0).unwrap(),
            )
        });
        assert_eq!(tapered.1, want_tapered.1, "fillet_tapered: the tapers solidcore gives");
        // G2 rounds (alone, and meeting at a corner as G2 patches set back), two distances, a
        // radius per edge, a corner cut off. (Curvature sections meeting at that corner as a G2
        // patch, the same kernel call with `curvature`, solidcore refuses on this box's corner.)
        let want_g2 = fillet_g2(&solid, &edge, 2.0).unwrap();
        let want_g2_corners = fillet_g2_corners(&solid, &corner_edges, 2.0, &corner).unwrap();
        let want_two = fillet_two_distances(&solid, &edge, [1.0, 2.0], false).unwrap();
        let radii = [(corner_edges[0], 1.0), (corner_edges[1], 1.5)];
        let want_radii = fillet_radii(&solid, &radii).unwrap();
        let want_vertex = chamfer_vertices(&solid, &[corner[0].0], [1.0, 2.0, 3.0]).unwrap();
        let (g2, g2_corners, two, per_edge, vertex) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (
                fillet_g2(&held, &edge, 2.0).unwrap(),
                fillet_g2_corners(&held, &corner_edges, 2.0, &corner).unwrap(),
                fillet_two_distances(&held, &edge, [1.0, 2.0], false).unwrap(),
                fillet_radii(&held, &radii).unwrap(),
                chamfer_vertices(&held, &[corner[0].0], [1.0, 2.0, 3.0]).unwrap(),
            )
        });
        for (what, got, want) in [
            ("fillet_variable", &variable, &want_variable),
            ("fillet_variable_chain", &chain, &want_chain),
            ("fillet_tapered", &tapered.0, &want_tapered.0),
            ("fillet_chord", &chord, &want_chord),
            ("fillet_g2", &g2, &want_g2),
            ("fillet_g2_corners", &g2_corners, &want_g2_corners),
            ("fillet_two_distances", &two, &want_two),
            ("fillet_radii", &per_edge, &want_radii),
            ("chamfer_vertices", &vertex, &want_vertex),
        ] {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }
}
