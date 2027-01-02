//! The router's blends whose kernel solidcore's adapter used to choose part-way through the
//! operation (docs/design/kernel-layer.md §1): for each, the router asks a registered kernel that
//! holds the body first, after solidcore's checks of the inputs (`solidcraft_kernel_solidcore::checks`),
//! and has the adapter adopt what it made; else it runs the kernel [`which`] names.
//!
//! G2 rounds: [`fillet_g2`], [`fillet_g2_corners`], [`fillet_g2_with_g2_corners_removing`]. Other
//! sections: [`fillet_two_distances`], [`fillet_chord`]. Varying radii: [`fillet_variable`],
//! [`fillet_variable_points`], [`fillet_variable_spline`], [`fillet_variable_spline_chain`],
//! [`fillet_variable_spline_chains`], [`fillet_tapered`]. A radius per edge: [`fillet_radii`].
//! Corners cut off: [`chamfer_vertices`].

use std::sync::Arc;

use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::{BackendError, HeldBody, HeldKernel, OpKind};

use crate::{Body, RadiusSpline, Result, Taper, Which, which};
use solidcraft_kernel_solidcore as adapter;
use solidcraft_kernel_solidcore::{adopt, blend_choices, checks};

/// The cosine of 1°: two faces of an edge that fold back on each other by less than that count as a
/// knife edge. Solidcore draws its own line far closer; between the two it is asked.
const FOLDED_BACK: f64 = 0.999_847_695_156_391_2;

/// Whether two faces with the outward unit normals `m` and `n` fold back on each other ([`FOLDED_BACK`]).
/// Normals that aren't numbers count as if they did.
fn fold_back(m: Vec3, n: Vec3) -> bool {
    !cad_geom::facing::normals_agree(m, n, -FOLDED_BACK)
}

/// Why a kernel other than solidcore is not asked to chamfer `body` at `picks`: the design was saved
/// before chamfers of a knife edge (two faces that run out into each other) were measured along its
/// faces ([`crate::chamfers_as_before_scope`]), and one of the edges is a knife edge. Another kernel
/// would build the newer shape there without a word; at every other edge the two rules are one.
/// An edge that can't be read counts as a knife edge.
///
/// Only the middle of an edge is looked at, also where the angle between its faces changes along it:
/// solidcore tells a knife edge by the middle too, and builds every other edge by the one rule.
pub(crate) fn only_by_the_older_rule(body: &Body, picks: &[Vec3]) -> Option<BackendError> {
    if !adapter::chamfers_are_as_before() {
        return None;
    }
    let edges = match adapter::blend_edges(body, picks) {
        Ok(edges) => edges,
        Err(crate::KernelError::Invalid(why)) => return Some(BackendError::Invalid(why)),
        Err(crate::KernelError::Stopped(why)) => return Some(BackendError::Cancelled(why)),
        Err(e) => return Some(BackendError::Failed(e.to_string())),
    };
    let folds_back = |edge: usize| {
        let middle = crate::edge_middle(body, edge).ok().flatten();
        let faces = body.topology().edge_faces(edge);
        let (Some(at), &[f, g]) = (middle, faces.as_slice()) else { return true };
        let normal = |face| body.face_normal_at(face, at).ok().flatten();
        let Some((m, n)) = normal(f).zip(normal(g)) else { return true };
        fold_back(m, n)
    };
    edges.into_iter().any(folds_back).then(|| {
        BackendError::Failed(
            "this chamfer is from an older version. Where two faces run out into each other, only solidcore builds it as it was, \
             and one of its edges is such a place or can't be read. To build it the new way, delete the chamfer and make it again"
                .into(),
        )
    })
}

/// `made`, which a kernel other than solidcore made of `body` by `op`: refused as too large where it
/// is a blend that opened a closed cavity of `body` and the caller wants them closed
/// ([`crate::with_voids_kept`]), as solidcore refuses it. The caller then tries a smaller or a
/// tapered one.
pub(crate) fn cavities_kept(op: OpKind, body: &Body, made: Body) -> Result<Body> {
    if !matches!(op, OpKind::Fillet | OpKind::Chamfer) || !adapter::voids_kept() {
        return Ok(made);
    }
    let cavities = |b: &Body| b.topology().void_faces().len();
    if cavities(&made) < cavities(body) {
        return Err(crate::KernelError::TooLarge("the blend would break through a wall into the hollow behind it".into()));
    }
    Ok(made)
}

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
    let made = crate::held_kernel::ask(op.name(), |k| ask(k, held.held()))?;
    Some(made.and_then(|(made, extra)| cavities_kept(op, body, adopt::made_from(made, body)?).map(|b| (b, extra))))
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
    if let Some(made) = held_body(body, op, || checks::fillet_g2(edges, radius), |k, h| k.fillet_g2(h, edges, radius, &blend_choices())) {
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
    fillet_g2_corners_removing(body, edges, radius, setbacks).map(|(b, _)| b)
}

/// [`fillet_g2_corners`], with the picks whose edges a larger, overflowing round removed whole.
///
/// # Errors
/// As [`fillet_g2_corners`].
pub fn fillet_g2_corners_removing(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<(Body, Vec<Vec3>)> {
    g2_corners(body, edges, radius, setbacks, false)
}

/// [`fillet_g2`] (curvature-continuous sections) whose corners where three or more rounded edges
/// meet are G2, set back as [`fillet_g2_corners`] sets them back: solidcore's setback corner, or
/// where it builds none the patch [`fillet_g2_corners`] fits. Also the picks whose edges a larger,
/// overflowing round removed whole ([`adapter::fillet_g2_with_g2_corners_removing`]).
///
/// # Errors
/// As [`fillet_g2_corners`].
pub fn fillet_g2_with_g2_corners_removing(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<(Body, Vec<Vec3>)> {
    g2_corners(body, edges, radius, setbacks, true)
}

/// [`fillet_g2_corners_removing`] (circular sections) or
/// [`fillet_g2_with_g2_corners_removing`] (`curvature`).
fn g2_corners(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)], curvature: bool) -> Result<(Body, Vec<Vec3>)> {
    let op = OpKind::Fillet;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.fillet_g2_corners(h, edges, radius, setbacks, curvature, &blend_choices());
    if let Some(made) = held_checked(body, op, || checks::fillet_g2_corners(radius), ask) {
        return made;
    }
    match (which(op), curvature) {
        (Which::Solidcore, false) => crate::held_kernel::reran(op.name(), || adapter::fillet_g2_corners_removing(body, edges, radius, setbacks)),
        (Which::Solidcore, true) => {
            crate::held_kernel::reran(op.name(), || adapter::fillet_g2_with_g2_corners_removing(body, edges, radius, setbacks))
        }
    }
}

/// A tangent conic fillet of the edges nearest `edges` with a setback on each adjacent face.
///
/// # Errors
/// The kernel's refusal (distances or picks out of range, an edge it cannot round).
pub fn fillet_two_distances(body: &Body, edges: &[Vec3], distances: [f64; 2], flip: bool) -> Result<Body> {
    let op = OpKind::Fillet;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.fillet_two_distances(h, edges, distances, flip, &blend_choices());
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
    fillet_chord_removing(body, edges, chord).map(|(b, _)| b)
}

/// [`fillet_chord`], with the picks whose edges a larger, overflowing round removed whole.
///
/// # Errors
/// As [`fillet_chord`].
pub fn fillet_chord_removing(body: &Body, edges: &[Vec3], chord: f64) -> Result<(Body, Vec<Vec3>)> {
    let op = OpKind::Fillet;
    if let Some(made) = held_checked(body, op, || checks::fillet_chord(edges, chord), |k, h| k.fillet_chord(h, edges, chord, &blend_choices())) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_chord_removing(body, edges, chord)),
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
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.fillet_variable(h, edge_at, start, spline, &blend_choices());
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
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.fillet_variable_chain(h, edges, start, spline, &blend_choices());
    if let Some(made) = held_body(body, op, || checks::fillet_variable_chain(edges, start, spline), ask) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_variable_spline_chain(body, edges, start, spline)),
    }
}

/// Fillet several chains of edges in one blend, each of `chains` with the radius `spline` along the
/// whole of it from its end nearest `start`: chains that meet at a corner have their rounds joined
/// there, which one blend after another cannot always do.
///
/// # Errors
/// As [`fillet_variable_spline_chain`], for any of the chains, and an edge in two of them.
pub fn fillet_variable_spline_chains(body: &Body, chains: &[Vec<Vec3>], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let op = OpKind::Fillet;
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.fillet_variable_chains(h, chains, start, spline, &blend_choices());
    if let Some(made) = held_body(body, op, || checks::fillet_variable_chains(chains, start, spline), ask) {
        return made;
    }
    match which(op) {
        Which::Solidcore => crate::held_kernel::reran(op.name(), || adapter::fillet_variable_spline_chains(body, chains, start, spline)),
    }
}

/// Round the seam at `edges` (a chain of edges between the same two faces) of a body sewn from two
/// with the rolling ball whose contact with one of the faces follows the hold line `hold`, a
/// polyline on or near that face from one end of the seam to the other: the face sewn from body
/// `first` of the two (where the stitch's history does not say which, the face nearest `at`). The
/// radius varies along the seam so that the round meets that face along the line
/// ([`adapter::fillet_hold_line`]). Always solidcore's: a registered kernel is not asked, as its
/// interface has no round along a line.
///
/// # Errors
/// A hold line no round follows (it touches the other face, turns back along the seam, stops
/// short of an end or bends too often), refused with why; those of
/// [`fillet_variable_spline_chain`].
pub fn fillet_hold_line(body: &Body, edges: &[Vec3], hold: &[Vec3], first: usize, at: Vec3) -> Result<Body> {
    match which(OpKind::Fillet) {
        Which::Solidcore => adapter::fillet_hold_line(body, edges, hold, first, at),
    }
}

/// [`crate::fillet`] of `radius`, each edge whose round is too large for its faces tapered to
/// fit instead, with the taper each edge took (`None`: the constant round).
///
/// # Errors
/// The kernel's refusal (a round too large that no taper fits).
pub fn fillet_tapered(body: &Body, edges: &[Vec3], radius: f64) -> Result<(Body, Vec<Option<Taper>>)> {
    let op = OpKind::Fillet;
    if let Some(made) = held_checked(body, op, || Ok(()), |k, h| k.fillet_tapered(h, edges, radius, &blend_choices())) {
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
    if let Some(made) = held_body(body, op, || checks::fillet_radii(edges), |k, h| k.fillet_radii(h, edges, &blend_choices())) {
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

    /// Every round and chamfer of a registered kernel comes with what holds on this thread: with
    /// nothing held the way blends were built before there were choices, and in a feature's scopes
    /// each choice as made.
    #[test]
    fn a_registered_kernel_is_handed_the_choices_of_its_blends() {
        use solidcraft_kernel_api::{BackendId, BlendChoices, ChamferCorner, ChamferSide, FilletOverflow, FilletTurn, FirstFace, Primitive};
        use solidcraft_kernel_probe::ProbeKernel;
        use std::sync::Mutex;

        type Made<T = Arc<dyn HeldBody>> = Option<std::result::Result<T, BackendError>>;
        type Gone = (Arc<dyn HeldBody>, Vec<Vec3>);
        /// Writes down the choices each blend is handed, and takes none.
        #[derive(Debug, Default)]
        struct Listens(Mutex<Vec<(&'static str, BlendChoices)>>);
        impl Listens {
            fn hears<T>(&self, what: &'static str, choices: &BlendChoices) -> Option<T> {
                self.0.lock().unwrap().push((what, *choices));
                None
            }
        }
        type B<'a> = &'a dyn HeldBody;
        type C<'a> = &'a BlendChoices;
        impl HeldKernel for Listens {
            fn backend(&self) -> BackendId {
                ProbeKernel.backend()
            }
            fn primitive(&self, p: &Primitive) -> Made {
                ProbeKernel.primitive(p)
            }
            fn fillet(&self, _: B<'_>, _: &[Vec3], _: f64, _: FilletTurn, c: C<'_>) -> Made {
                self.hears("fillet", c)
            }
            fn fillet_removing(&self, _: B<'_>, _: &[Vec3], _: f64, _: FilletTurn, c: C<'_>) -> Made<Gone> {
                self.hears("fillet_removing", c)
            }
            fn fillet_each(&self, _: B<'_>, _: &[Vec3], _: &[f64], _: FilletTurn, c: C<'_>) -> Made {
                self.hears("fillet_each", c)
            }
            fn fillet_setback(&self, _: B<'_>, _: &[Vec3], _: f64, _: &[(Vec3, f64)], c: C<'_>) -> Made {
                self.hears("fillet_setback", c)
            }
            fn fillet_variable(&self, _: B<'_>, _: Vec3, _: Vec3, _: &RadiusSpline, c: C<'_>) -> Made {
                self.hears("fillet_variable", c)
            }
            fn fillet_variable_chain(&self, _: B<'_>, _: &[Vec3], _: Vec3, _: &RadiusSpline, c: C<'_>) -> Made {
                self.hears("fillet_variable_chain", c)
            }
            fn fillet_variable_chains(&self, _: B<'_>, _: &[Vec<Vec3>], _: Vec3, _: &RadiusSpline, c: C<'_>) -> Made {
                self.hears("fillet_variable_chains", c)
            }
            fn fillet_tapered(&self, _: B<'_>, _: &[Vec3], _: f64, c: C<'_>) -> Made<(Arc<dyn HeldBody>, Vec<Option<Taper>>)> {
                self.hears("fillet_tapered", c)
            }
            fn fillet_chord(&self, _: B<'_>, _: &[Vec3], _: f64, c: C<'_>) -> Made<Gone> {
                self.hears("fillet_chord", c)
            }
            fn fillet_g2(&self, _: B<'_>, _: &[Vec3], _: f64, c: C<'_>) -> Made {
                self.hears("fillet_g2", c)
            }
            fn fillet_g2_corners(&self, _: B<'_>, _: &[Vec3], _: f64, _: &[(Vec3, f64)], _: bool, c: C<'_>) -> Made<Gone> {
                self.hears("fillet_g2_corners", c)
            }
            fn fillet_two_distances(&self, _: B<'_>, _: &[Vec3], _: [f64; 2], _: bool, c: C<'_>) -> Made {
                self.hears("fillet_two_distances", c)
            }
            fn fillet_radii(&self, _: B<'_>, _: &[(Vec3, f64)], c: C<'_>) -> Made {
                self.hears("fillet_radii", c)
            }
            fn chamfer(&self, _: B<'_>, _: &[Vec3], _: f64, c: C<'_>) -> Made {
                self.hears("chamfer", c)
            }
            fn chamfer_carrying_face(&self, _: B<'_>, _: &[Vec3], _: f64, c: C<'_>) -> Made {
                self.hears("chamfer_carrying_face", c)
            }
            fn chamfer_sides(&self, _: B<'_>, _: &[Vec3], _: f64, _: ChamferSide, _: bool, c: C<'_>) -> Made {
                self.hears("chamfer_sides", c)
            }
            fn chamfer_sides_carrying_face(&self, _: B<'_>, _: &[Vec3], _: f64, _: ChamferSide, _: FirstFace, c: C<'_>) -> Made {
                self.hears("chamfer_sides_carrying_face", c)
            }
        }

        // What solidcore then makes of each is not looked at here.
        let blends = |body: &Body| {
            let (at, start) = (Vec3::new(20.0, 10.0, 20.0), Vec3::new(20.0, 0.0, 20.0));
            let (edges, corner) = ([at, Vec3::new(10.0, 0.0, 20.0), Vec3::new(20.0, 0.0, 10.0)], [(start, 3.0)]);
            let law = RadiusSpline { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], radii: vec![1.0, 2.0] };
            let side = ChamferSide::Distance(2.0);
            let _ = crate::fillet(body, &[at], 1.0);
            let _ = crate::fillet_removing(body, &[at], 1.0, FilletTurn::Mitre);
            let _ = crate::fillet_each(body, &[at], &[1.0], FilletTurn::Mitre);
            let _ = crate::fillet_setback(body, &edges, 1.0, &corner);
            let _ = fillet_variable_spline(body, at, start, &law);
            let _ = fillet_variable_spline_chain(body, &[at], start, &law);
            let _ = fillet_variable_spline_chains(body, &[vec![at]], start, &law);
            let _ = fillet_tapered(body, &[at], 1.0);
            let _ = fillet_chord_removing(body, &[at], 1.0);
            let _ = fillet_g2(body, &[at], 1.0);
            let _ = fillet_g2_corners_removing(body, &edges, 1.0, &corner);
            let _ = fillet_two_distances(body, &[at], [1.0, 2.0], false);
            let _ = fillet_radii(body, &[(at, 1.0)]);
            let _ = crate::chamfer(body, &[at], 1.0);
            let _ = crate::chamfer_carrying_face(body, &[at], 1.0);
            let _ = crate::chamfer_sides(body, &[at], 1.0, side, false);
            let _ = crate::chamfer_sides_carrying_face(body, &[at], 1.0, side, false);
        };
        let kernel = Arc::new(Listens::default());
        let chosen = BlendChoices { overflow: FilletOverflow::KeepEdges, chamfer_corner: ChamferCorner::Facet };
        let heard = |blends: &dyn Fn()| {
            blends();
            std::mem::take(&mut *kernel.0.lock().unwrap())
        };
        crate::held_kernel::with(kernel.clone(), || {
            let body = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
            let plain = heard(&|| blends(&body));
            let asked = heard(&|| {
                let _overflow = crate::fillet_overflow_scope(chosen.overflow);
                let _corner = crate::chamfer_corner_scope(chosen.chamfer_corner);
                blends(&body);
            });
            for (heard, want) in [(plain, BlendChoices::default()), (asked, chosen)] {
                let mut methods: Vec<&str> = heard.iter().map(|(what, _)| *what).collect();
                methods.sort_unstable();
                methods.dedup();
                assert_eq!(methods.len(), 17, "{methods:?}");
                assert!(heard.iter().all(|(_, choices)| *choices == want), "{heard:?}");
            }
        });
    }

    /// A cube of 40 with a closed cavity 5 under its faces, on a kernel that is never told to keep
    /// cavities closed (solidcore, asked on a thread of its own). A round of 18 opens the cavity: as
    /// asked where nothing is said, and refused as too large where the caller wants it closed. The
    /// search for the size that fits then ends short of the cavity's corner, 5√2 from the edge,
    /// which a round of 5√2/(√2 - 1) = 17.07 touches, with the cavity still closed.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_round_that_opens_a_cavity_is_refused_by_the_body_it_made() {
        use solidcraft_kernel_api::{BackendId, BlendChoices, BoolOp, FilletTurn};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        type Made<T> = Option<std::result::Result<T, BackendError>>;
        #[derive(Debug)]
        struct Opens;
        impl HeldKernel for Opens {
            fn backend(&self) -> BackendId {
                BackendId(NAME)
            }
            fn fillet_removing(
                &self,
                body: &dyn HeldBody,
                edges: &[Vec3],
                radius: f64,
                turn: FilletTurn,
                choices: &BlendChoices,
            ) -> Made<(Arc<dyn HeldBody>, Vec<Vec3>)> {
                std::thread::scope(|s| s.spawn(|| LoopbackKernel.fillet_removing(body, edges, radius, turn, choices)).join().unwrap())
            }
        }
        let block = |a: f64, b: f64| crate::box_solid(Vec3::new(a, a, a), Vec3::new(b, b, b)).unwrap();
        let hollow = hold(crate::boolean(&block(0.0, 40.0), &block(5.0, 35.0), BoolOp::Cut).unwrap().unwrap());
        let cavities = |b: &Body| b.topology().void_faces().len();
        assert_eq!(cavities(&hollow), 1);
        let edge = [Vec3::new(40.0, 20.0, 40.0)];
        crate::held_kernel::WorkKernel::only(Arc::new(Opens)).run(|| {
            let round = |r: f64| crate::fillet_removing(&hollow, &edge, r, FilletTurn::Mitre).map(|(b, _)| b);
            assert_eq!(cavities(&round(18.0).unwrap()), 0);
            crate::with_voids_kept(|| {
                let refused = round(18.0).unwrap_err();
                assert!(matches!(&refused, crate::KernelError::TooLarge(why) if why.contains("into the hollow")), "{refused:?}");
                assert_eq!(cavities(&round(5.0).unwrap()), 1);
                let (radii, made, _) = crate::fillet_max_each_removing(&hollow, &edge, 18.0, FilletTurn::Mitre, None).unwrap().unwrap();
                assert!(radii.iter().all(|r| (16.0..17.0711).contains(r)), "{radii:?}");
                assert_eq!(cavities(&made), 1);
            });
        });
    }

    /// A chamfer of a design saved before the rule for knife edges, on another kernel: built like any
    /// other at a right angle and at the far end of the curved wall, and refused with the reason at
    /// the knife edge, where that wall (radius 21) runs out into the flat back, whether by one
    /// distance or two. Saved since, it is built there too. With an ordinary edge beside it, it is
    /// refused as well. A pick near no edge is refused as one.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_chamfer_by_the_older_rule_is_refused_at_a_knife_edge_alone() {
        use solidcraft_kernel_api::{BoolOp, ChamferSide};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, hold};
        let tip = 62.0 + 1.0 / 6.0;
        let plate = crate::box_solid(Vec3::new(0.0, -21.0, 0.0), Vec3::new(tip, 0.0, 10.0)).unwrap();
        let disc = crate::cylinder(Vec3::new(tip, -21.0, -1.0), Vec3::Z, 21.0, 12.0).unwrap();
        let part = hold(crate::boolean(&plate, &disc, BoolOp::Cut).unwrap().unwrap());
        let (knife, square, wall) = (Vec3::new(tip, 0.0, 5.0), Vec3::new(0.0, 0.0, 5.0), Vec3::new(tip - 21.0, -21.0, 5.0));
        let refused = |made: Result<Body>| made.err().map(|e| e.to_string()).unwrap_or_default();
        crate::held_kernel::WorkKernel::only(Arc::new(LoopbackKernel)).run(|| {
            for older in [true, false] {
                let _measure = crate::chamfers_as_before_scope(older);
                for edge in [square, wall] {
                    for made in [crate::chamfer(&part, &[edge], 2.0), crate::chamfer_carrying_face(&part, &[edge], 2.0)] {
                        assert!(made.unwrap().held_body().is_some(), "{edge:?}");
                    }
                }
                let side = ChamferSide::Distance(2.0);
                for made in [
                    crate::chamfer(&part, &[knife], 2.0),
                    crate::chamfer(&part, &[square, knife], 2.0),
                    crate::chamfer_carrying_face(&part, &[knife], 2.0),
                    crate::chamfer_sides(&part, &[knife], 2.0, side, false),
                    crate::chamfer_sides_carrying_face(&part, &[knife], 2.0, side, false),
                ] {
                    let why = refused(made);
                    assert_eq!(why.contains("from an older version"), older, "{why}");
                }
                assert!(crate::chamfer(&part, &[knife], 2.0).is_ok() != older);
                let nowhere = refused(crate::chamfer(&part, &[Vec3::new(30.0, 40.0, 5.0)], 2.0));
                assert!(nowhere.contains("no edge near the pick"), "{nowhere}");
            }
        });
    }

    /// Faces 0.9° from opposite fold back on each other, and 1.1° from it, square or smooth they don't. A
    /// normal that isn't a number counts as folded back, on either side.
    #[test]
    fn faces_fold_back_within_a_degree_of_opposite_or_where_a_normal_is_no_number() {
        let up = Vec3::Z;
        let off_opposite = |degrees: f64| {
            let (sin, cos) = cad_geom::det::sin_cos(degrees.to_radians());
            Vec3::new(sin, 0.0, -cos)
        };
        for (degrees, folded) in [(0.0, true), (0.9, true), (1.1, false), (90.0, false), (180.0, false)] {
            assert_eq!(super::fold_back(up, off_opposite(degrees)), folded, "{degrees}");
            assert_eq!(super::fold_back(off_opposite(degrees), up), folded, "{degrees}");
        }
        let none = Vec3::new(0.0, 0.0, f64::NAN);
        assert!(super::fold_back(none, up) && super::fold_back(up, none));
    }

    /// An older chamfer on an edge whose faces stand square at its middle and run out into each other at
    /// its ends: a rod cut to sit on another as thick. Solidcore builds it the same by either rule, so
    /// another kernel is asked. The rod's top and bottom, where its walls come to a point, are cut off at
    /// 0.65° from it: the faces are 0.92° from opposite there, a knife edge by [`FOLDED_BACK`].
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn an_older_chamfer_goes_to_another_kernel_where_only_the_edges_ends_fold_back() {
        use solidcraft_kernel_api::BoolOp;
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, hold};
        let rod = |from: Vec3, axis: Vec3| crate::cylinder(from, axis, 10.0, 40.0).unwrap();
        let coped = crate::boolean(&rod(Vec3::ZERO, Vec3::Y), &rod(Vec3::new(-20.0, 0.0, 0.0), Vec3::X), BoolOp::Cut).unwrap().unwrap();
        let half = 10.0 * cad_geom::det::cos(0.65_f64.to_radians());
        let slab = crate::box_solid(Vec3::new(-20.0, -20.0, -half), Vec3::new(20.0, 50.0, half)).unwrap();
        let part = crate::boolean(&coped, &slab, BoolOp::Intersect).unwrap().unwrap();
        let held = hold(part.clone());
        let middle = Vec3::new(10.0, 10.0, 0.0);
        // At an end the two cylinders' normals, one of them turned into the other rod, are nearly opposite.
        let across = (100.0 - half * half).sqrt();
        assert!(half * half > 100.0 * FOLDED_BACK && across > 0.1, "{half} {across}");
        let volume = |part: &Body, older: bool| {
            let _measure = crate::chamfers_as_before_scope(older);
            let made = crate::chamfer(part, &[middle], 0.05).unwrap();
            (made.held_body().is_some(), crate::measure_mass(&made).unwrap().volume)
        };
        let built = crate::held_kernel::WorkKernel::only(Arc::new(LoopbackKernel)).run(|| [true, false].map(|older| volume(&held, older)));
        assert!(built.iter().all(|(held, _)| *held), "the other kernel builds both");
        let own = crate::held_kernel::WorkKernel::solidcore().run(|| [true, false].map(|older| volume(&part, older)));
        for (_, each) in built.iter().chain(&own) {
            assert_eq!(each.to_bits(), own[0].1.to_bits(), "one chamfer by either rule, on either kernel");
        }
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
        let chains = [edge.to_vec()];
        let want_chains = fillet_variable_spline_chains(&solid, &chains, start, &law).unwrap();
        let want_tapered = fillet_tapered(&solid, &edge, 2.0).unwrap();
        let want_chord = fillet_chord(&solid, &edge, 3.0).unwrap();
        let (variable, chain, chains, tapered, chord) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (
                fillet_variable_spline(&held, edge[0], start, &law).unwrap(),
                fillet_variable_spline_chain(&held, &edge, start, &law).unwrap(),
                fillet_variable_spline_chains(&held, &chains, start, &law).unwrap(),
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
            ("fillet_variable_chains", &chains, &want_chains),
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
