//! Edge fillets and chamfers. scx blends exactly the picked edges in one call
//! ([`crate::scx::ops::blend`]): the blend faces, the corners where blends meet and the end faces
//! rebuilt round them. A blend whose contact lines would leave the faces it rolls on is scx's
//! refusal, reported as [`KernelError::TooLarge`]. A tangent chain is the caller's to select
//! ([`tangent_chain`]).
//!
//! The helpers here read a body's scx faces: planar faces' outward normals, the direction into a
//! face across an edge, an edge's tangent at its ends.

use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use std::collections::BTreeSet;
use std::sync::Arc;

mod along;
mod keep_edge;
pub use along::{EdgeBeside, EdgeSought, blend_edges_along, edge_beside};
pub use keep_edge::fillet_keep_edge;

use scx_brep::{EdgeId, EdgeShape, FaceId, FaceSide, VertexId};
use scx_nurbs::Approach;
use solidcraft_values::Vec3;

use crate::body::Body;
use crate::{KernelError, Result};

/// The most edges one fillet or chamfer blends in one step (main's #35335): the app's own limit on
/// picks, which scx does not need.
pub const MAX_BLEND_EDGES: usize = 4096;

pub(crate) fn unsupported(msg: &str) -> KernelError {
    KernelError::Failed(format!("not supported yet: {msg}"))
}

/// A blend too large for the faces around it.
pub(crate) fn too_large(msg: &str) -> KernelError {
    KernelError::TooLarge(msg.into())
}

/// The note naming the largest `size` that fits where that is a limit of the shape itself, as a weld
/// bead's leg on a face too narrow for it: "the largest leg that fits is 3 mm". A blend's refusal said
/// it of radii and distances too until APP-101, so designs hold such words and they are still read.
pub fn largest_fit_note(size: &str, largest: f64) -> String {
    format!("the largest {size} that fits is {} mm", trimmed_mm(largest))
}

/// The note on a blend's refusal as too large that names a smaller `size` it builds at: "it
/// builds at a radius of 2.5 mm" (the pin's `built_fit_note`). Not "the largest": building is not
/// monotone in the size, and scx names a size that builds, never that no larger one does.
pub fn built_fit_note(size: &str, builds: f64) -> String {
    format!("it builds at a {size} of {} mm", trimmed_mm(builds))
}

/// What is added to a size found by building smaller ones ([`FitSearch`]).
const FOUND: &str = ", the largest size found";

/// [`built_fit_note`] for the size a search by building candidates found ([`fillet_max`]): "it builds at a
/// radius of 2.5 mm, the largest size found". The search met no larger one that builds, which does
/// not prove that there is none.
pub fn found_fit_note(size: &str, largest: f64) -> String {
    format!("{}{FOUND}", built_fit_note(size, largest))
}

/// [`found_fit_note`] for the scale of a two-sided chamfer's distances: "it builds at 0.6 times the
/// distances given, the largest size found".
pub fn scale_fit_note(scale: f64) -> String {
    format!("it builds at {} times the distances given{FOUND}", trimmed_mm(scale))
}

/// Whether a refusal names a smaller size to use: one it builds at ([`built_fit_note`],
/// [`found_fit_note`], [`scale_fit_note`]) or the largest that fits ([`largest_fit_note`]).
pub fn names_largest_fit(why: &str) -> bool {
    why.contains("that fits is ") || why.contains("it builds at ")
}

/// Whether a failure's words are a blend's refusal as too large for its faces
/// ([`crate::KernelError::TooLarge`]): the kernel's limit there, not a failure of it.
pub fn blend_too_large(why: &str) -> bool {
    [
        "larger than the faces beside its edges allow",
        // a variable round's room
        "the room for the blend runs out",
        "close to a point at both ends",
    ]
    .iter()
    .any(|words| why.contains(words))
        || names_largest_fit(why)
}

/// Where `why` names a smaller size to use, in any of the forms [`names_largest_fit`] lists.
fn fit_clause(why: &str) -> Option<std::ops::Range<usize>> {
    let start = why.find("it builds at ").or_else(|| why.find("the largest "))?;
    let rest = why.get(start..)?;
    let unit = [" mm", " times the distances given"].iter().filter_map(|unit| Some(rest.find(unit)? + unit.len())).min()?;
    let mut end = start + unit;
    for more in [" on the larger side", FOUND] {
        if why.get(end..).is_some_and(|rest| rest.starts_with(more)) {
            end += more.len();
        }
    }
    Some(start..end)
}

/// `why` with the smaller size it names ([`names_largest_fit`]) replaced by `largest`, the size a
/// search built: the kernel may name a smaller one (34.99 where 35 builds). `why` itself where it
/// names none.
pub fn with_fit_note(why: &str, size: &str, largest: f64) -> String {
    let Some(clause) = fit_clause(why) else { return why.to_owned() };
    let (head, tail) = (why.get(..clause.start).unwrap_or_default(), why.get(clause.end..).unwrap_or_default());
    format!("{head}{}{tail}", found_fit_note(size, largest))
}

/// `why` without the smaller size it names ([`names_largest_fit`]): the clause and the "; " or ": "
/// before it. `why` itself where it names none.
pub fn without_fit_note(why: &str) -> String {
    let Some(clause) = fit_clause(why) else { return why.to_owned() };
    let head = why.get(..clause.start).unwrap_or_default();
    let head = head.strip_suffix("; ").or_else(|| head.strip_suffix(": ")).unwrap_or(head);
    format!("{head}{}", why.get(clause.end..).unwrap_or_default())
}

pub(crate) use solidcraft_kernel_api::modelling::trimmed_mm;

/// An scx point or vector as SolidCraft's.
pub(crate) fn of_scx(p: scx_num::vector3d::Vec3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// An scx point as SolidCraft's.
pub(crate) fn of_point(p: scx_num::vector3d::Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// SolidCraft's point as scx's.
pub(crate) fn to_point(p: Vec3) -> scx_num::vector3d::Point3 {
    scx_num::vector3d::Point3::new(p.x, p.y, p.z)
}

/// SolidCraft's vector as scx's.
pub(crate) fn to_scx(p: Vec3) -> scx_num::vector3d::Vec3 {
    scx_num::vector3d::Vec3::new(p.x, p.y, p.z)
}

/// An edge's use by a face's loop: the edge (its index) and whether the loop runs along it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Use {
    pub(crate) edge: u32,
    pub(crate) forward: bool,
}

/// A body's faces as the blends' checks read them: the scx body (shared with it, not a copy),
/// its ids in index order, and each face's side in its shell.
pub(crate) struct Faces {
    body: Arc<scx_brep::Brep>,
    ids: crate::scx::Ids,
    /// Whether each face's outward normal is its surface's natural normal (`None`: no material
    /// on just one side of it).
    forward: Vec<Option<bool>>,
}

impl Faces {
    pub(crate) fn of(body: &Body) -> Result<Faces> {
        let held = body.scx_held()?;
        let brep = held.shared().clone();
        let ids = held.ids().clone();
        let forward = ids
            .faces
            .iter()
            .map(|&f| {
                let face = brep.face(f)?;
                let (front, back) = (face.shell(FaceSide::Front).region().is_solid(), face.shell(FaceSide::Back).region().is_solid());
                // Material behind the natural normal: the normal points out.
                (front != back).then_some(back)
            })
            .collect();
        Ok(Faces { body: brep, ids, forward })
    }

    /// The scx body.
    pub(crate) fn brep(&self) -> &scx_brep::Brep {
        &self.body
    }

    pub(crate) fn face_count(&self) -> usize {
        self.ids.faces.len()
    }

    pub(crate) fn edge_count(&self) -> usize {
        self.ids.edges.len()
    }

    pub(crate) fn vertex_count(&self) -> usize {
        self.ids.vertices.len()
    }

    pub(crate) fn face_id(&self, f: usize) -> Option<FaceId> {
        self.ids.faces.get(f).copied()
    }

    pub(crate) fn edge_id(&self, e: usize) -> Option<EdgeId> {
        self.ids.edges.get(e).copied()
    }

    pub(crate) fn vertex_id(&self, v: u32) -> Option<VertexId> {
        self.ids.vertices.get(v as usize).copied()
    }

    #[cfg(test)]
    pub(crate) fn edge_index(&self, e: EdgeId) -> Option<usize> {
        self.ids.edge_index(e)
    }

    pub(crate) fn vertex_index(&self, v: VertexId) -> Option<u32> {
        self.ids.vertex_index(v).and_then(|i| u32::try_from(i).ok())
    }

    pub(crate) fn point(&self, v: u32) -> Option<Vec3> {
        self.body.vertex(self.vertex_id(v)?).map(|x| of_point(x.point())).filter(|p| p.is_finite())
    }

    /// The edge's start and end vertices.
    pub(crate) fn edge_vertices(&self, e: usize) -> Option<[u32; 2]> {
        let [a, b] = self.body.edge(self.edge_id(e)?)?.ends();
        Some([self.vertex_index(a)?, self.vertex_index(b)?])
    }

    /// Whether a face uses the edge (it is not a wire).
    pub(crate) fn edge_used(&self, e: usize) -> bool {
        self.edge_id(e).and_then(|id| self.body.edge(id)).is_some_and(|x| x.fins().len() > 0)
    }

    /// The edges some face uses that end at vertex `v`.
    pub(crate) fn edges_at(&self, v: u32) -> Vec<usize> {
        (0..self.edge_count()).filter(|e| self.edge_used(*e) && self.edge_vertices(*e).is_some_and(|ends| ends.contains(&v))).collect()
    }

    /// The points of the edge's start and end vertices.
    pub(crate) fn ends(&self, e: usize) -> Option<(Vec3, Vec3)> {
        let [a, b] = self.edge_vertices(e)?;
        Some((self.point(a)?, self.point(b)?))
    }

    /// The edge's curve and the interval of it the edge runs over.
    pub(crate) fn curve(&self, e: usize) -> Option<(&scx_curve::Curve, [f64; 2])> {
        match self.body.edge(self.edge_id(e)?)?.shape() {
            EdgeShape::Curve { curve, interval } => Some((curve, [interval.min(), interval.max()])),
            EdgeShape::Collapsed => None,
        }
    }

    /// Whether the edge's curve is a straight line.
    pub(crate) fn straight(&self, e: usize) -> bool {
        self.curve(e).is_some_and(|(c, _)| matches!(c, scx_curve::Curve::Line(_)))
    }

    /// The unit natural normal of a planar face's surface.
    fn natural_plane_normal(&self, f: usize) -> Option<Vec3> {
        match self.body.face(self.face_id(f)?)?.surface() {
            scx_surface::Surface::Plane(p) => Some(of_scx(p.frame().z().as_vec())).filter(|n| n.is_finite()),
            _ => None,
        }
    }

    /// The side of the face in its shell: 1 where its outward normal is its surface's natural one.
    pub(crate) fn side(&self, f: usize) -> Option<f64> {
        self.forward.get(f).copied().flatten().map(|fw| if fw { 1.0 } else { -1.0 })
    }

    /// The outward unit normal of a planar face, if planar.
    pub(crate) fn plane_normal(&self, f: usize) -> Option<Vec3> {
        Some(self.natural_plane_normal(f)? * self.side(f)?)
    }

    /// The outward unit normal of face `f` at `p` (a point within `accept` of its surface).
    pub(crate) fn normal_at(&self, f: usize, p: Vec3, accept: f64) -> Option<Vec3> {
        let face = self.face_id(f)?;
        let brep = &*self.body;
        crate::scx::with_cx(|cx| {
            let mut budget = cx.budget();
            let on = scx_bodyq::face_uv(brep, face, to_point(p), &mut budget, cx.stop).ok()?;
            if !(on.gap.mm() <= accept) {
                return None;
            }
            scx_bodyq::outward_normal(brep, face, on.uv).ok().flatten().map(of_scx).and_then(|n| n.normalized())
        })
    }

    /// Every edge use in the face's loops.
    pub(crate) fn uses(&self, f: usize) -> impl Iterator<Item = Use> {
        let found: Vec<Use> = self
            .face_id(f)
            .and_then(|id| self.body.face(id))
            .map(|face| {
                face.uses()
                    .filter_map(|u| {
                        let edge = u32::try_from(self.ids.edge_index(u.record().edge)?).ok()?;
                        Some(Use { edge, forward: u.sense() == scx_num::frame::Sense::Forward })
                    })
                    .collect()
            })
            .unwrap_or_default();
        found.into_iter()
    }

    /// The faces that use the edge, each once.
    pub(crate) fn faces_of(&self, e: usize) -> BTreeSet<u32> {
        self.edge_id(e)
            .and_then(|id| self.body.edge(id))
            .map(|x| x.fins().filter_map(|fin| self.ids.face_index(fin.face)).filter_map(|f| u32::try_from(f).ok()).collect())
            .unwrap_or_default()
    }

    /// The unit direction into planar face `f` across the straight edge of `u`, square to the
    /// edge: the face lies to the left of its loop seen from its surface's natural normal.
    pub(crate) fn direction_into_face(&self, f: usize, u: &Use) -> Option<Vec3> {
        let (a, b) = self.ends(u.edge as usize)?;
        let dir = if u.forward { b - a } else { a - b };
        self.natural_plane_normal(f)?.cross(dir.normalized()?).normalized()
    }

    /// The edge's unit tangent along its interval (start to end vertex) at its start or end.
    pub(crate) fn tangent(&self, e: usize, at_end: bool) -> Option<Vec3> {
        let (curve, [lo, hi]) = self.curve(e)?;
        curve_tangent(curve, if at_end { hi } else { lo })
    }
}

/// The unit direction edge `e` leaves its end vertex `v` in, from its exact curve
/// (`scx_bodyq::leaving`). None for a closed edge (both ends at one vertex) or one that does not
/// end at `v`.
pub(crate) fn leaving(brep: &scx_brep::Brep, e: EdgeId, v: VertexId) -> Option<Vec3> {
    let edge = brep.edge(e)?;
    let [a, b] = edge.ends();
    if a == b || (a != v && b != v) {
        return None;
    }
    match scx_bodyq::leaving(brep, e, v).ok()? {
        scx_bodyq::Leaving::Direction(d) => of_scx(d).normalized().filter(|d| d.is_finite()),
        _ => None,
    }
}

/// The unit tangent of a curve at `t`, along increasing `t`.
pub(crate) fn curve_tangent(c: &scx_curve::Curve, t: f64) -> Option<Vec3> {
    curve_derivative(c, t)?.normalized().filter(|d| d.is_finite())
}

/// The first derivative of a curve at `t`.
pub(crate) fn curve_derivative(c: &scx_curve::Curve, t: f64) -> Option<Vec3> {
    if !t.is_finite() {
        return None;
    }
    let d = of_scx(c.jet::<1>(t, Approach::Above).d[0]);
    d.is_finite().then_some(d)
}

/// Curvature-continuous (G2) fillets: each section is scx's G2 blend curve between the contact
/// lines the round of `radius` has (zero curvature at the contacts on planar faces), not a
/// circle. A configuration scx cannot blend so is refused, never given a circular round. The
/// G2 round of a single concave edge whose contact line runs off the flat face it rolls on is
/// built by carrying that face on ([`or_carried_on`]); a boolean of that build fails on the G2
/// face at some radii, and the refusal stays there.
pub fn fillet_g2(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    fillet_g2_removing(body, edges, radius).map(|(b, _)| b)
}

/// [`fillet_g2`], with the picks whose edges a larger, overflowing round removed whole.
pub(crate) fn fillet_g2_removing(body: &Body, edges: &[Vec3], radius: f64) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet_g2");
    body.require_brep("G2 fillet")?;
    if !crate::checks::blend_size_ok(radius) {
        return Err(crate::checks::blend_size_refusal(radius, "G2 fillet size", "G2 fillet size must be positive and finite"));
    }
    if edges.is_empty() || edges.len() > MAX_BLEND_EDGES || edges.iter().any(|p| ![p.x, p.y, p.z].into_iter().all(f64::is_finite)) {
        return Err(KernelError::Invalid(format!("G2 fillet needs 1 to {MAX_BLEND_EDGES} finite edge points")));
    }
    let mut gone = Vec::new();
    let plain = crate::scx::ops::blend::fillet_g2_removing(body, edges, radius)
        .and_then(|(b, dropped)| Ok((joined(body, closed(body, b)?)?, dropped)))
        .map(|(b, dropped)| {
            gone = dropped;
            b
        });
    let b = or_carried_on(plain, body, edges, radius, |carried| crate::scx::ops::blend::fillet_g2(carried, edges, radius))?;
    Ok((b, gone))
}

/// `plain` (a blend of `edges` as scx builds it), and where scx refuses the blend of a
/// single edge as too large or fails it as an operation, the concave blend whose contact line
/// runs off the flat face it rolls on, built by carrying that face on
/// ([`concave_overflow_round`]) as [`fillet_removing`] builds such a round, or for a closed loop
/// of edges round a boss's foot, by carrying the foot's face on ([`concave_loop_round`]); where
/// that does not apply, scx's error, and where a step of it fails, that step's failure (scx's
/// refusal would name a largest size that fits, which a larger one may still beat). `reach` and
/// `blend` as for [`concave_overflow_round`].
pub(crate) fn or_carried_on(plain: Result<Body>, body: &Body, edges: &[Vec3], reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Body> {
    match (plain, edges) {
        (Err(e), [pick]) if matches!(e.peeled(), KernelError::TooLarge(_)) || e.failed_or_refused() => {
            concave_overflow_round(body, *pick, reach, blend)?.ok_or(e)
        }
        (Err(e), [_, _, ..]) if loop_may_carry(&e) => concave_loop_round(body, edges, reach, blend)?.ok_or(e),
        (plain, _) => plain,
    }
}

/// A sheet's rounds, refused where they leave it with more openings than `input` had: rounding a
/// seam makes none. Where a seam turns by a few thousandths of a degree the two rounds lie almost
/// on each other, and their mitre may be found for one of them only (#36217): the other runs on
/// past it, its edges a loop of their own inside the sheet that no check of a sheet minds.
fn joined(input: &Body, b: Body) -> Result<Body> {
    if !b.is_surface() || open_loops(&b)? <= open_loops(input)? {
        return Ok(b);
    }
    Err(KernelError::Failed(
        "the rounds come apart where the seam turns very slightly: make the seam straight there, or its turn larger, or use a round of constant radius".into(),
    ))
}

/// How many separate runs the open edges of `body` make, read from its topology.
fn open_loops(body: &Body) -> Result<usize> {
    let brep = body.scx()?;
    // Each run as the vertices its edges end at; a closed edge has one.
    let mut runs: Vec<BTreeSet<VertexId>> = Vec::new();
    for e in brep.edges().filter(|e| e.uses().count() == 1) {
        let mut run: BTreeSet<VertexId> = [e.start().id(), e.end().id()].into_iter().collect();
        runs.retain(|other| {
            let meets = !run.is_disjoint(other);
            if meets {
                run.extend(other);
            }
            !meets
        });
        runs.push(run);
    }
    Ok(runs.len())
}

/// A fillet's result, refused when a face's boundary crosses itself (#871): rounds that
/// overlap where a wall is thinner than both leave such faces, which the topology checks
/// don't see but which show as holes in the model. A fillet either closes the solid or is
/// refused. Faces of `input` that crossed already and that the fillet carried over unchanged
/// (a sliver an earlier boolean left far from the rounds, #1488) are not the fillet's doing.
/// A result whose enclosed volume is not positive is refused as too large ([`inside_out`]).
fn closed(input: &Body, b: Body) -> Result<Body> {
    if inside_out(input, &b) {
        return Err(too_large("the rounds are too large for the body: they would turn it inside out"));
    }
    let after = b.crossed_faces()?;
    if after.is_empty() {
        return Ok(b);
    }
    let before = input.crossed_faces()?;
    let tol = (input.size().max(b.size()) * 1e-6).max(1e-9);
    match after.iter().filter(|p| !before.iter().any(|q| q.dist(**p) <= tol)).count() {
        0 => Ok(b),
        _ => Err(KernelError::Failed(
            "fillet: the rounds would leave openings in the surface (they overlap where a wall or a face is narrower than both)".into(),
        )),
    }
}

/// Whether the blend of a solid `input` gave `b` with no positive enclosed volume: two rounds
/// that each overflow both their faces and meet past them can come back turned inside out, with
/// no error and no crossed face (#33882). The volume is [`crate::measure_mass`]'s, which the body
/// keeps, so a later measure reuses it. A sheet's blend, and a body whose volume cannot be
/// measured, are left to the other checks.
fn inside_out(input: &Body, b: &Body) -> bool {
    !input.is_mesh() && !input.is_surface() && crate::measure_mass(b).is_ok_and(|m| m.volume <= 0.0)
}

pub use solidcraft_kernel_api::FilletTurn;

/// Constant-radius fillet of the edges nearest to the given points. A radius too large for the
/// faces around the edges is refused with [`KernelError::TooLarge`] ([`fillet_max`] finds the
/// largest that works).
pub fn fillet(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    fillet_turning(body, edges, radius, FilletTurn::Mitre)
}

/// [`fillet`], its rounds turning at side edges as `turn` says.
pub(crate) fn fillet_turning(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet");
    body.require_brep("fillet")?;
    crate::scx::ops::blend::fillet(body, edges, radius, turn).and_then(|b| closed(body, b))
}

/// [`fillet`], its rounds turning at side edges as `turn` says, with the picks whose edges are
/// gone: where some of the rounds overflow their faces, those are built first, and a picked edge
/// one of them removes whole is not rounded (the others round what is left of their edges).
/// Where scx refuses the round of a single edge as too large or fails it as an operation, the
/// concave round whose contact line runs off the flat face it rolls on is built by carrying that
/// face on ([`concave_overflow_round`]), and the round of a closed loop of edges round a boss's
/// foot by carrying the foot's face on ([`concave_loop_round`]). Where scx refuses several
/// edges together, the picks whose round carries a face on are rounded one at a time, after the
/// others ([`lone_blends_in_turn`]). Where none of that applies, scx's error.
pub fn fillet_removing(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet");
    body.require_brep("fillet")?;
    match fillet_carrying(body, edges, radius, turn) {
        Err(e) if stopped() => Err(stopped_error(e)),
        Err(e) if edges.len() > 1 && (matches!(e.peeled(), KernelError::TooLarge(_)) || e.failed_or_refused()) => {
            if crate::watch::cancelled() {
                return Err(crate::watch::cancelled_error("fillet"));
            }
            or_refused(e, || lone_blends_in_turn(body, edges, radius, |out, at, _| fillet_carrying(out, at, radius, turn)))
        }
        out => out,
    }
}

/// [`fillet_removing`] in one go: scx's rounds of `edges`, or where it refuses them, the round
/// of a single edge or of a closed loop carried on past its flat face.
fn fillet_carrying(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    match crate::scx::ops::blend::fillet_removing(body, edges, radius, turn) {
        Ok((b, gone)) => Ok((closed(body, b)?, gone)),
        Err(e) if stopped() => Err(stopped_error(e)),
        // Just past the largest round that fits, the kernel may fail it as an operation rather
        // than size it as too large, as with the chamfer ([`chamfer_carrying_face`]).
        Err(e) if matches!(e.peeled(), KernelError::TooLarge(_)) || e.failed_or_refused() => match edges {
            [pick] => {
                if crate::watch::cancelled() {
                    return Err(crate::watch::cancelled_error("fillet"));
                }
                let blend = |carried: &Body| crate::scx::ops::blend::fillet(carried, &[*pick], radius, turn);
                or_refused(e, || concave_rolling_round(body, *pick, radius, blend)).map(|b| (b, Vec::new()))
            }
            _ if loop_may_carry(&e) => {
                if crate::watch::cancelled() {
                    return Err(crate::watch::cancelled_error("fillet"));
                }
                let blend = |carried: &Body| crate::scx::ops::blend::fillet(carried, edges, radius, turn);
                or_refused(e, || concave_loop_round(body, edges, radius, blend)).map(|b| (b, Vec::new()))
            }
            _ => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// Two equal rounds on the edges of a step that use up its riser and meet along one edge
/// (main's 8db7672611). The pair places a round elsewhere than the rounds
/// made one at a time do, so it is for a caller that wants exactly this radius and that
/// [`fillet_removing`] has refused, with `refused`: one that would take a smaller radius searches
/// for it instead.
///
/// scx has no such pair yet (its row for solidcore's `BlendOptions::paired_riser`), so the
/// refusal stands.
///
/// # Errors
/// `refused`; or that the work was stopped.
pub fn paired_riser_rounds(refused: KernelError, _body: &Body, _edges: &[Vec3], _radius: f64, _turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    if stopped() || crate::watch::cancelled() {
        return Err(crate::watch::cancelled_error("fillet"));
    }
    Err(refused)
}

/// Whether the stop token over this thread's work was stopped.
fn stopped() -> bool {
    crate::stop::current().is_some_and(|s| s.is_stopped())
}

/// Whether the caller's watch or stop token asked this thread's work to stop.
pub(crate) fn cancelled() -> bool {
    crate::watch::cancelled() || stopped()
}

/// `e`, a failure under a stopped token, as a cancellation: `e` itself where it says so, else
/// the fillet's cancelled error (never a refusal of the geometry, which would carry its code).
fn stopped_error(e: KernelError) -> KernelError {
    if e.to_string().contains("cancelled") { e } else { crate::watch::cancelled_error("fillet") }
}

/// [`stopped_error`] of a step of several blends in turn ([`lone_blends_in_turn`]).
fn stopped_blend(e: KernelError) -> KernelError {
    if e.to_string().contains("cancelled") { e } else { crate::watch::cancelled_error("blend") }
}

/// The edges `picks` select, as [`crate::scx::ops::blend::picked_edges`], and the point halfway
/// along each, on its curve: the point a blend picks it by.
fn picked_middles(body: &Body, picks: &[Vec3]) -> Result<(Vec<usize>, Vec<Vec3>)> {
    let rec = Faces::of(body)?;
    let (edges, _) = crate::scx::ops::blend::picked_edges(body, picks)?;
    let middles: Vec<Vec3> =
        edges.iter().map(|&e| edge_middle(&rec, e).ok_or_else(|| KernelError::Failed("a point on a picked edge".into()))).collect::<Result<_>>()?;
    Ok((edges, middles))
}

/// Whether the edge a pick at `at` selects on `body` runs through `at`, within a millionth of
/// the body's size: an edge picked by its middle on an earlier body is still there, where it was.
fn edge_still_at(body: &Body, at: Vec3) -> bool {
    let Ok((picked, _)) = crate::scx::ops::blend::picked_edges(body, &[at]) else { return false };
    let tol = (body.size() * 1e-6).max(1e-6);
    picked.first().and_then(|&e| crate::edge_distance(body, e, at).ok().flatten()).is_some_and(|d| d <= tol)
}

/// Several picks scx refuses to blend together (rounds or chamfers), where some of them blend a
/// straight concave edge whose blend can carry a flat face of it on (`scx_blend::carried_faces`,
/// `reach` its radius or larger distance) and that stands alone among the picks (no other pick
/// takes it or an edge meeting it at a vertex): the other picks blended together first, then each
/// of those on its own, picked by its middle, on the body the step before made, so that each can
/// be carried on past its face where scx refuses it. `step` builds one of these: the picks at the
/// points given, and the places in `edges` of the picks they stand for, in one go
/// ([`fillet_carrying`], [`chamfer_in_one_go`]). A round of one such edge whose face has an
/// opening under it (a hole coming up through the floor of a window, by its corner), and a
/// chamfer wider than the strip of floor beside it, are built only that way. Blends that stand
/// alone meet no other blend at a corner, so in turn they are the blends scx would make
/// together. The result has the history of the steps composed over `body`, and the picks a step
/// said were removed whole. `Ok(None)` where no pick is such an edge, where a step fails, or
/// where a step's edge is no longer whole where it was (an earlier blend reached it): the
/// caller keeps scx's refusal. A cancellation from the watch or stop token is returned as an
/// error instead.
fn lone_blends_in_turn(
    body: &Body,
    edges: &[Vec3],
    reach: f64,
    step: impl Fn(&Body, &[Vec3], &[usize]) -> Result<(Body, Vec<Vec3>)>,
) -> Result<Option<(Body, Vec<Vec3>)>> {
    if cancelled() {
        return Err(crate::watch::cancelled_error("blend"));
    }
    let (picked, middles) = match picked_middles(body, edges) {
        Ok(picked) => picked,
        Err(e) if stopped() => return Err(stopped_blend(e)),
        Err(_) if crate::watch::cancelled() => return Err(crate::watch::cancelled_error("blend")),
        Err(_) => return Ok(None),
    };
    let rec = Faces::of(body)?;
    let apart = |e: usize, f: usize| match (rec.edge_vertices(e), rec.edge_vertices(f)) {
        (Some(a), Some(b)) => e != f && !a.iter().any(|v| b.contains(v)),
        _ => false,
    };
    let mut lone = Vec::new();
    for (i, &e) in picked.iter().enumerate() {
        if !picked.iter().enumerate().all(|(j, &f)| j == i || apart(e, f)) {
            continue;
        }
        if cancelled() {
            return Err(crate::watch::cancelled_error("blend"));
        }
        let Some(id) = rec.edge_id(e) else { continue };
        let found = crate::scx::with_cx(|cx| {
            let mut budget = cx.budget();
            scx_blend::carried_faces(rec.brep(), id, reach, &mut budget, cx.stop)
        });
        if carries_a_face(found)? {
            lone.push(i);
        }
    }
    if lone.is_empty() {
        return Ok(None);
    }
    // each step: its picks, and the pick each stands for
    let mut steps: Vec<(Vec<Vec3>, Vec<usize>)> = Vec::new();
    let rest: Vec<usize> = (0..edges.len()).filter(|i| !lone.contains(i)).collect();
    if !rest.is_empty() {
        steps.push((rest.iter().filter_map(|&i| edges.get(i).copied()).collect(), rest));
    }
    for &i in &lone {
        let Some(&mid) = middles.get(i) else { return Ok(None) };
        steps.push((vec![mid], vec![i]));
    }
    let mut out = body.clone();
    let mut history: Option<crate::history::History> = None;
    let mut gone = Vec::new();
    for (k, (at, stands_for)) in steps.iter().enumerate() {
        if cancelled() {
            return Err(crate::watch::cancelled_error("blend"));
        }
        // a lone edge is picked by its middle, which an earlier blend must have left on it
        if let [mid] = at.as_slice()
            && k > 0
            && !edge_still_at(&out, *mid)
        {
            return Ok(None);
        }
        let (next, step_gone) = match step(&out, at, stands_for) {
            Ok(built) => built,
            Err(e) if stopped() => return Err(stopped_blend(e)),
            Err(_) if crate::watch::cancelled() => return Err(crate::watch::cancelled_error("blend")),
            Err(_) => return Ok(None),
        };
        if cancelled() {
            return Err(crate::watch::cancelled_error("blend"));
        }
        for (p, &i) in at.iter().zip(stands_for) {
            if step_gone.contains(p)
                && let Some(&pick) = edges.get(i)
            {
                gone.push(pick);
            }
        }
        history = match (k, next.history(), history) {
            (0, Some(h), _) => Some(h.clone()),
            (_, Some(outer), Some(inner)) => outer.clone().substituted(0, &inner).ok(),
            _ => None,
        };
        out = next;
    }
    Ok(Some((out.with_checked_history(history, &crate::record::counts(&[body])), gone)))
}

/// Whether a pick's blend carries a face on, from `scx_blend::carried_faces`'s answer for it
/// ([`lone_blends_in_turn`]). A cancellation or a spent budget stops the work
/// ([`KernelError::Stopped`]), so the caller does not get scx's refusal instead; any other
/// failure leaves the pick with the rest.
fn carries_a_face(found: std::result::Result<Vec<scx_blend::CarriedFace>, scx_blend::CarryError>) -> Result<bool> {
    use scx_num::error::ErrorKind;
    match found {
        Ok(found) => Ok(!found.is_empty()),
        Err(e) => match e.kind() {
            ErrorKind::Cancelled => Err(crate::watch::cancelled_error("blend")),
            ErrorKind::Exhausted => Err(KernelError::Stopped(format!("blending lone picks in turn: {e}"))),
            _ if cancelled() => Err(crate::watch::cancelled_error("blend")),
            _ => Ok(false),
        },
    }
}

/// What `instead` builds after a blend failed with `e`, or, where it builds nothing, `e` with
/// the code it had before (`instead`'s own calls that fail replace the kernel's record of the
/// last failure, so `e` would lose its code). A failed construction keeps a named size
/// refusal: it explains what to change, whereas the fallback built no replacement body. That
/// refusal is final only from a run with the proofs, which can build the fallback.
pub(crate) fn or_refused<T>(e: KernelError, instead: impl FnOnce() -> Result<Option<T>>) -> Result<T> {
    let code = crate::failure::code_for(&e);
    match instead() {
        Ok(Some(built)) => Ok(built),
        _ if cancelled() => Err(crate::watch::cancelled_error("blend")),
        Err(failed) if matches!((failed.peeled(), e.peeled()), (KernelError::Failed(_), KernelError::TooLarge(_))) && e.largest_fit().is_some() => {
            // The size is not the last word where the fallback failed without the proofs: with
            // them it may build.
            if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
                crate::rigor::worded_by_rigor();
            }
            Err(crate::failure::remember(e, code))
        }
        Err(failed) => Err(failed),
        Ok(None) => Err(crate::failure::remember(e, code)),
    }
}

/// Whether a refusal of a round of several edges may be a loop round a boss's foot running off
/// its flat face ([`concave_loop_round`]): scx sized it as too large (a contact line leaves the
/// face it rolls on). Never a refusal of the input, and not a failure of the operation, whose
/// cause may lie elsewhere (a rollover at a notch beside the foot, which carrying the face on
/// would build over).
fn loop_may_carry(e: &KernelError) -> bool {
    matches!(e.peeled(), KernelError::TooLarge(_))
}

/// A concave round of a closed loop of edges round a boss standing on a flat face (its foot),
/// whose contact line runs off that face where the face turns away within the round's width (a
/// boss's foot near a block's rounded edge), which scx refuses: [`concave_overflow_round`] for
/// a whole loop. Main's recipe: the kernel says where it applies and measures the slab, the face
/// is carried on behind its plane as that slab, the loop rounded on that body, and of the
/// material the round adds, what stands over the plane's faces joined to the body. So the round
/// ends where the face ends, carried on square to it. `Ok(None)` where that does not apply or
/// the round fails on the carried-on body too; also while scx does not measure the loop's slab
/// ([`carried_on_loop`] stops unported, logged here): the caller keeps scx's refusal. Its steps
/// are checked as they are built whatever the evaluation checks.
fn concave_loop_round(body: &Body, picks: &[Vec3], reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    match crate::validation::validating(crate::Validation::EachStep, || carried_on_loop(body, picks, reach, blend)).0 {
        Err(e) if matches!(e.peeled(), KernelError::Unported { .. }) => {
            log::debug!("fillet: a closed loop round a boss's foot not carried on: {e}");
            Ok(None)
        }
        out => out,
    }
}

/// [`concave_loop_round`]'s steps: where it applies (two or more picks, each edge once), the
/// slab under the loop measured by scx, then main's recipe. scx PF4919: the loop's slab
/// (main's `carried_loop`: every edge with a use on flat faces of one plane, each vertex at two
/// of them) is not in gate 988, so where the picks could be such a loop this stops unported
/// (`Gap::CarriedFace`) and no body is built.
fn carried_on_loop(body: &Body, picks: &[Vec3], reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    if picks.len() < 2 {
        return Ok(None);
    }
    let Ok((mut picked, _)) = crate::scx::ops::blend::picked_edges(body, picks) else { return Ok(None) };
    // several picks along one edge are that edge once
    picked.sort_unstable();
    picked.dedup();
    if picked.len() < 2 {
        return Ok(None);
    }
    // The blend runs on the carried-on body once scx measures the slab (PF4919).
    let _ = &blend;
    Err(crate::scx::gaps::unported(
        crate::scx::gaps::Gap::CarriedFace,
        format!("PF4919: the slab carrying a boss's foot face on under a closed loop of {} edges rounded {reach}", picked.len()),
    )
    .into())
}

/// A concave blend (a round or a chamfer) on one straight edge whose contact line runs off the
/// flat face it rolls on (the face's outline turns away there, into a rounded corner or an
/// opening), which the blend refuses (#3252), or just past the largest blend that fits fails
/// as an operation: `blend` of the edge on the body with that face
/// carried on as a slab behind its plane, between the planes of the faces the edge ends on, and
/// of the material that blend
/// adds, what stands over the face's outline (its sheet thickened along its normal) and what
/// stands past the edge's line, on the other face's side of it (a box on that side of the line,
/// between the same two planes), joined to the body. So the blend ends where the face's outline ends,
/// on the surface of whatever the face turns into there, carried on square to the face, and is
/// whole where it stands over the other face (leaning back, or curving away behind the edge's
/// line). The sheet's prism and the box reach as far either way from the plane, and the box as
/// far from the edge's line, as the added material's own exact box is across, and a margin more:
/// that material touches the edge, so none of it stands further off. `reach`: how far the blend
/// reaches from the edge (a round's radius, a chamfer's larger distance), which sizes the slab.
///
/// The kernel says where that gives the blend it would build on an unbounded face, and
/// measures the slab (`scx_blend::carried_faces`: a straight concave edge, a flat
/// face of it, and at each end a flat face whose plane holds that face's normal, so each end of
/// the slab lies in the plane of the face the blend ends on there and adds no material the blend
/// could run into; such a face is square to the edge, or leans, as a sloped cut the edge ends on
/// does, and the slab's end leans with it). This only sequences the operations, each recording its
/// history. `Ok(None)` where it does not apply, or where the blend itself fails on the body
/// with the face carried on too (carrying the face on does not make room for it): the caller
/// keeps the kernel's refusal. Where the blend builds there but a later step fails for every face,
/// [`KernelError::Failed`] naming that step and why (the first face's, as the kernel lists
/// them), without a largest size that fits: the kernel's refusal names one for the face as it is, which a larger blend carried on may
/// still beat. Its steps are checked as they are built whatever the evaluation checks, also
/// under `Validation::Off`. It does not apply either where the face goes on smoothly into the next
/// one under the blend ([`runs_on_smoothly`]).
fn concave_overflow_round(body: &Body, pick: Vec3, reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    // Each step checked as it is built: one whose result the check refuses fails that step, so
    // the caller never gets a body the feature's check refuses later.
    crate::validation::validating(crate::Validation::EachStep, || carried_on_round(body, pick, reach, false, blend)).0
}

/// [`concave_overflow_round`] of a rolling ball of `radius`. With one face carried on, the ball may roll
/// off the edge's other face onto that one's far edge. That is a round while the carried face itself still
/// holds the ball's other contact; where the round takes all of both faces, the ball touches neither, and
/// its round, cut at the one's end, stands higher at the other (scx #2624): not built, so scx's refusal
/// stands, with the radius that fits ([`rolls_on_neither`]). A chamfer and a round by its chord keep their
/// section there, and are cut off at both ends alike.
fn concave_rolling_round(body: &Body, pick: Vec3, radius: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    crate::validation::validating(crate::Validation::EachStep, || carried_on_round(body, pick, radius, true, blend)).0
}

/// Whether the ball of a round of edge `e` of `body` touches neither of the edge's faces: `joined`, made with
/// the flat face `c` (of the `found`) carried on, keeps nothing of either. A ball that touches a face within
/// its outline leaves the part of it past the contact. Asked only of a round scx refused as too large: one that
/// uses both faces up exactly is right, and scx builds it itself.
///
/// Where the ball rolls on from the other face onto the next (a wall into the round of its top edge, or into a
/// face level with it), it rests there with the wall itself gone ([`rests_on_a_next_face`]).
///
/// Where the ball touches `c` exactly at its far end, `c` is used up and holds the ball all the same
/// ([`touches_carried_face`]).
///
/// `from`: `joined`'s history. A face that cannot be followed counts as left.
fn rolls_on_neither(
    body: &Body,
    e: usize,
    c: &scx_blend::CarriedFace,
    found: &[scx_blend::CarriedFace],
    rounded: &Traced,
    joined: &Body,
    from: Option<&crate::history::History>,
) -> Result<bool> {
    let brep = body.scx()?;
    let other = brep.edge(body.edge_id(e)?).and_then(|edge| edge.fins().map(|f| f.face).find(|&f| f != c.face));
    let Some(other) = other else { return Ok(false) };
    for leg in [c.face, other] {
        if leg_left(body, leg, found, joined, from)? {
            return Ok(false);
        }
    }
    Ok(!touches_carried_face(body, e, c, rounded)? && !rests_on_a_next_face(body, e, c, other, rounded)?)
}

/// Whether the ball of `rounded`, the round of edge `e` of `body` with the flat face `c` carried on, touches
/// `c` itself and not only its plane past its outline: whether an edge of the round has both its ends within
/// `LINEAR_TOL` of `c`. Only the contact line has: the arcs at the round's two ends come down to it from the
/// other face, and the round's far edge lies on that face or its end. `false` where the round has no history to
/// tell its faces by.
fn touches_carried_face(body: &Body, e: usize, c: &scx_blend::CarriedFace, rounded: &Traced) -> Result<bool> {
    use crate::history::FaceOrigin;
    let Some(from) = &rounded.from else { return Ok(false) };
    let Some(face) = body.scx_held()?.ids().face_index(c.face) else { return Ok(false) };
    let made = rounded.body.scx()?;
    for (i, f) in from.faces.iter().enumerate() {
        if !f.origins.contains(&FaceOrigin::Edge { operand: 0, edge: e }) {
            continue;
        }
        for u in made.face(rounded.body.face_id(i)?).into_iter().flat_map(|face| face.uses()) {
            let edge = u.edge();
            let ends = [edge.start(), edge.end()].map(|v| of_point(v.point())).map(|p| [p.x, p.y, p.z]);
            let near = body.closest_to_points(&[face], &ends)?;
            if near.iter().all(|n| n.is_some_and(|n| n.distance <= solidcraft_geom::LINEAR_TOL)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether anything of face `leg` of `body` is left in `joined`, by `joined`'s history `from`: another face
/// level with the leg elsewhere on the part is not the leg. Without a history, whether `joined` has a face on
/// the leg's plane, where the leg is one of the flat faces `found`; else `true`.
fn leg_left(
    body: &Body,
    leg: scx_brep::FaceId,
    found: &[scx_blend::CarriedFace],
    joined: &Body,
    from: Option<&crate::history::History>,
) -> Result<bool> {
    if let Some(from) = from {
        let Some(face) = body.scx_held()?.ids().face_index(leg) else { return Ok(true) };
        let own = crate::history::FaceOrigin::Face { operand: 0, face };
        return Ok(from.faces.iter().any(|f| f.origins.contains(&own)));
    }
    let Some(c) = found.iter().find(|c| c.face == leg) else { return Ok(true) };
    let brep = joined.scx()?;
    crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_blend::plane_face_survives(brep, c.origin, c.along, c.across, &mut budget, cx.stop)
    })
    .map_err(|err| KernelError::Failed(err.to_string()))
}

/// Whether the ball of `rounded`, the round of edge `e` of `body` with the flat face `c` carried on, rests on a
/// face of `body` past the edge's two (`c` and `other`): whether the round runs into one without a corner. Where
/// the ball rolls over a sharp end of `other` instead, the round meets the face past that end at a corner, as
/// it meets the faces at its own two ends. `false` where the round has no history to tell its faces by.
///
/// Not `scx_blend::rolled_off_other_face`: it measures the round against `other`'s surface carried on, up to
/// 0.01 off it, so just past a wall's end on the round of its top edge it reads the turn of that round as
/// rolled off.
fn rests_on_a_next_face(body: &Body, e: usize, c: &scx_blend::CarriedFace, other: scx_brep::FaceId, rounded: &Traced) -> Result<bool> {
    use crate::history::FaceOrigin;
    let Some(from) = &rounded.from else { return Ok(false) };
    let legs = [c.face, other].map(|leg| body.scx_held().ok()?.ids().face_index(leg));
    let [Some(carried), Some(other)] = legs else { return Ok(false) };
    let legs = [carried, other];
    let made = rounded.body.scx()?;
    let ids = rounded.body.scx_held()?.ids();
    let next_face = |f: scx_brep::FaceId| {
        ids.face_index(f).and_then(|i| from.faces.get(i)).is_some_and(|f| {
            let next = |o: &FaceOrigin| matches!(o, FaceOrigin::Face { operand: 0, face } if !legs.contains(face));
            !f.origins.is_empty() && f.origins.iter().all(next)
        })
    };
    for (i, f) in from.faces.iter().enumerate() {
        if !f.origins.contains(&FaceOrigin::Edge { operand: 0, edge: e }) {
            continue;
        }
        for u in made.face(rounded.body.face_id(i)?).into_iter().flat_map(|face| face.uses()) {
            let edge = u.edge();
            if edge.fins().any(|f| next_face(f.face)) && !crate::smooth_edges::sharp_join(made, edge.id()) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `rounded` (the blend of `body` with `slab` joined to it) less what lies outside `body`, `slab`
/// and `keep` within a box `room` larger each way than `bounds` (the added material's box):
/// `body` joined to the added material within `keep`, without taking that material on its own.
/// `None` where a step fails.
fn blended_within(body: &Traced, slab: &Traced, rounded: &Traced, keep: &Traced, bounds: solidcraft_geom::Aabb3, room: f64) -> Option<Traced> {
    let pad = Vec3::new(room, room, room);
    let block = Traced::made(crate::box_solid(bounds.min - pad, bounds.max + pad).ok()?);
    let outside = block.boolean(keep, crate::BoolOp::Cut).ok()??;
    let waste = outside.boolean(slab, crate::BoolOp::Union).ok()??;
    let waste = waste.boolean(body, crate::BoolOp::Cut).ok()??;
    rounded.boolean(&waste, crate::BoolOp::Cut).ok()?
}

/// A body one of the carried-on recipes' steps made ([`carried_on_round`], [`filled_past_rim`]),
/// with where its faces and edges came from: a history over the body the blend was asked on
/// (operand 0) and everything the recipe made of its own, its slabs, boxes and prisms, as one
/// operand after it ([`Traced::MADE`]). Each step's own history is over that step's operands
/// alone, so the steps' are composed as they run. `None` where a step reported no history or its
/// lineage cannot be expressed: never a guess.
struct Traced {
    body: Body,
    from: Option<crate::history::History>,
}

impl Traced {
    /// The operand that stands for what the recipe made of its own.
    const MADE: usize = 1;

    /// The body the blend was asked on.
    fn asked(body: &Body) -> Traced {
        Traced { from: crate::boolean_record::kept(body, 0, 2), body: body.clone() }
    }

    /// A body the recipe made of its own. Which of its faces is which never matters, only that
    /// none is the asked body's.
    fn made(body: Body) -> Traced {
        use crate::history::{BodyHistory, Change, EdgeOrigin, FaceOrigin, FaceProv, History};
        let mut from = History::identity(&body);
        from.operands = 2;
        from.faces.fill(FaceProv { origins: vec![FaceOrigin::Face { operand: Traced::MADE, face: 0 }], change: Change::Generated });
        for e in &mut from.edges {
            e.origins = vec![EdgeOrigin::Edge { operand: Traced::MADE, edge: 0 }];
        }
        Traced { body, from: Some(from) }
    }

    /// `op` of this body and `tool`; `None` where it leaves nothing.
    fn boolean(&self, tool: &Traced, op: crate::BoolOp) -> Result<Option<Traced>> {
        Ok(crate::boolean(&self.body, &tool.body, op)?.map(|body| {
            let from = match (body.history(), &self.from, &tool.from) {
                (Some(h), Some(a), Some(b)) => crate::boolean_record::composed(h.clone().over(&[a, b])),
                _ => None,
            };
            Traced { body, from }
        }))
    }

    /// `blend` of the edges `picks` take on this body, made from `asked`. An edge the recipe cut
    /// again on this body is a new one by its history, but the same pick takes it, so what the
    /// blend makes of it is made of the edge the pick takes on `asked`.
    fn blended(&self, asked: &Body, picks: &[Vec3], blend: impl Fn(&Body) -> Result<Body>) -> Result<Traced> {
        use crate::history::EdgeOrigin;
        let body = blend(&self.body)?;
        // scx gives the edges several picks take in the body's order, so each pick is asked alone.
        let taken = |b: &Body, pick: Vec3| match crate::scx::ops::blend::picked_edges(b, &[pick]).ok()?.0.as_slice() {
            [edge] => Some(*edge),
            _ => None,
        };
        let from = body.history().and_then(|h| {
            let mut before = self.from.clone()?;
            let pairs = picks.iter().map(|&p| Some((taken(&self.body, p)?, taken(asked, p)?))).collect::<Option<Vec<_>>>()?;
            for &(here, _) in &pairs {
                before.edges.get_mut(here)?.origins.clear();
            }
            for &(here, edge) in &pairs {
                let origin = EdgeOrigin::Edge { operand: 0, edge };
                let origins = &mut before.edges.get_mut(here)?.origins;
                if !origins.contains(&origin) {
                    origins.push(origin);
                }
            }
            crate::boolean_record::composed(h.clone().substituted(0, &before))
        });
        Ok(Traced { body, from })
    }
}

/// A step of [`carried_on_round`] that failed, and why.
type FailedStep = (&'static str, String);

/// The failure of a blend carried on past its flat face, at the step `what`, for `why`.
fn carried_on_failure((what, why): FailedStep) -> KernelError {
    KernelError::Failed(format!("the blend runs off the flat face beside its edge, and building it with that face carried on failed {what}: {why}"))
}

/// How far from the edge's line, square to it and signed along `plane`'s y, the blend's material `fill`
/// stands over the flat face `c` carried on (`plane` its frame along and across the edge). `None` where it
/// could not be read.
fn covers_as_far(c: &scx_blend::CarriedFace, plane: &solidcraft_values::Plane, fill: &Body) -> Option<f64> {
    use scx_num::math::Affine;
    let onto = Affine::into_plane_frame(crate::body::xp(plane.origin), crate::body::xv(plane.x), crate::body::xv(plane.y)).ok()?;
    let (x, y, z, by) = (onto.x_axis(), onto.y_axis(), onto.z_axis(), onto.translation_part());
    // By columns, as `place_matrix` takes it: by rows, a wall's frame turns the other way and nothing stands over it.
    let onto = [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [by.x, by.y, by.z, 1.0]];
    let across = crate::place_matrix(fill, onto).ok()?.exact_bounds().ok()?;
    // The face lies on the side of the edge's line away from the other face's material.
    Some(if c.other_side > 0.0 { across.min.y } else { across.max.y })
}

/// How near a line in a carried-on face's plane counts as on it, on a body of size `size`.
fn near_a_line(size: f64) -> f64 {
    (size * 1e-9).max(1e-6)
}

/// Whether the flat face `c`, under the blend's material `fill`, ends at an edge where the next face goes on
/// smoothly (a wall into the round of its top edge). The blend rolls on over that face, and one kept within
/// the flat face's outline ends in a ledge there: what scx refused, it refused for something in the way (a
/// hole in the earlier round), and carrying the flat face on is another shape with nothing said
/// (solidcraft#38511, #38792). Only an edge that scx proves sharp ends the blend. `None` where it could not be read.
fn runs_on_smoothly(body: &Body, c: &scx_blend::CarriedFace, plane: &solidcraft_values::Plane, fill: &Body, size: f64) -> Option<bool> {
    use solidcraft_values::{Loop2, Region2, Vec2};
    let out = covers_as_far(c, plane, fill)?;
    let near = near_a_line(size);
    // What the blend covers of the plane, but for a rim: an edge that only bounds it ends nothing.
    let rim = 10.0 * near;
    if out.abs() <= 2.0 * rim || c.length <= 2.0 * rim {
        return Some(false);
    }
    let ([start, end], side) = (c.ends, out.signum() * rim);
    let at = |across: f64| [Vec2::new(start * across + rim, across), Vec2::new(c.length + end * across - rim, across)];
    let ([a, b], [d, e]) = (at(side), at(out - side));
    let band = Region2 { outer: Loop2::polygon(&[a, b, e, d]), holes: vec![] };
    let band = crate::build::extrude(plane, &[band], -size * 1e-3, 0.0).ok()?.into_iter().next()?;
    let whole: Vec<usize> = (0..band.face_count()).collect();
    let brep = body.scx().ok()?;
    let face = body.scx_held().ok()?.ids().face_index(c.face)?;
    let view = body.view().ok()?;
    for (edge, _) in view.uses(face) {
        let met = band.closest_to_edge_of(&whole, &[], body, edge).ok()??;
        if met.distance <= near && !crate::smooth_edges::sharp_join(brep, body.edge_id(edge).ok()?) {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether the slab that carries a flat face on (`c`, `plane` its frame along and across the edge) closes
/// an opening where the blend's material `fill` stands over it: a hole, a slot, a pocket or a notch, or a
/// bore up through a boss. What the blend covers of the face's plane between the slab's two ends and
/// `body` leaves empty just behind it is what the slab adds under the blend: past an outline that turns
/// away (a rounded corner) that reaches both an end of the slab and as far out as the blend does; any
/// other is an opening. A boss or a pin without one is material, and closes nothing. `size`: the body's.
/// `None` where it could not be read.
fn closes_opening(body: &Body, c: &scx_blend::CarriedFace, plane: &solidcraft_values::Plane, fill: &Body, size: f64) -> Option<bool> {
    use scx_num::{
        math::{Affine, plane_offset_square_to},
        vector2d::Point2,
    };
    use solidcraft_values::{Loop2, Region2, Vec2};
    let out = covers_as_far(c, plane, fill)?;
    let near = near_a_line(size);
    if out.abs() <= near {
        return Some(false);
    }
    let [start, end] = c.ends;
    let band = Region2 {
        outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(c.length, 0.0), Vec2::new(c.length + end * out, out), Vec2::new(start * out, out)]),
        holes: vec![],
    };
    let behind = crate::build::extrude(plane, &[band], -size * 1e-3, 0.0).ok()?.into_iter().next()?;
    let Some(empty) = crate::boolean(&behind, body, crate::BoolOp::Cut).ok()? else { return Some(false) };
    // How far a piece reaches, square to a line in the plane: whether it touches or crosses that line.
    let reaches = |piece: &Region2, through: Vec2, along: Vec2| -> Option<bool> {
        let line = scx_num::frame::Frame2::new(Point2::new(through.x, through.y), scx_num::vector2d::Vec2::new(along.x, along.y))?;
        let square = line.y();
        let (lo, hi) = crate::route::planar::loose_loop(&piece.outer)?.extent_along(square, near).ok()?;
        let normal = crate::body::xv(Vec3::new(square.x, square.y, 0.0));
        let at = plane_offset_square_to(&Affine::IDENTITY, crate::body::xp(Vec3::new(through.x, through.y, 0.0)), normal, normal).ok()??;
        Some(lo - at <= 10.0 * near && hi - at >= -10.0 * near)
    };
    for piece in crate::planar_faces_on(&empty, plane, near).ok()?.iter().flat_map(|f| &f.regions) {
        let far = reaches(piece, Vec2::new(0.0, out), Vec2::new(1.0, 0.0))?;
        let ends = reaches(piece, Vec2::new(0.0, 0.0), Vec2::new(start, 1.0))? || reaches(piece, Vec2::new(c.length, 0.0), Vec2::new(end, 1.0))?;
        if !(far && ends) {
            return Some(true);
        }
    }
    Some(false)
}

/// [`concave_overflow_round`]'s steps, and with `rolls` [`concave_rolling_round`]'s.
fn carried_on_round(body: &Body, pick: Vec3, reach: f64, rolls: bool, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    use solidcraft_values::{Loop2, Plane, Region2, Vec2};
    // Where it applies: one edge picked, a body scx holds, and a face to carry on
    // (`scx_blend::carried_faces`).
    let Ok((picked, _)) = crate::scx::ops::blend::picked_edges(body, &[pick]) else { return Ok(None) };
    let [e] = picked.as_slice() else { return Ok(None) };
    let e = *e;
    let Ok(id) = body.edge_id(e) else { return Ok(None) };
    let Ok(brep) = body.scx() else { return Ok(None) };
    let found = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_blend::carried_faces(brep, id, reach, &mut budget, cx.stop)
    });
    let Ok(found) = found else { return Ok(None) };
    if found.is_empty() {
        return Ok(None);
    }
    let ids = body.scx_held()?.ids().clone();
    let size = body.size();
    // The step `what` failed with `cause`; or gave nothing.
    let failed = |what: &'static str| {
        move |cause: KernelError| -> Option<FailedStep> {
            let why = without_fit_note(&cause.failed_words().unwrap_or_else(|| cause.to_string()));
            Some((what, why))
        }
    };
    let nothing = |what: &'static str| -> Option<FailedStep> { Some((what, "it gave no body".to_owned())) };
    let volume = |x: &Body| crate::measure(x).map(|m| m.volume);
    let asked = Traced::asked(body);
    // A face whose carried-on blend fails at a step gives way to the edge's other face. `None`:
    // the blend itself fails with the face carried on, so carrying it on does not apply.
    let carry = |c: &scx_blend::CarriedFace| -> std::result::Result<Body, Option<FailedStep>> {
        let plane = Plane { origin: of_point(c.origin), x: of_scx(c.along), y: of_scx(c.across) };
        let rect = Loop2::polygon(&c.outline.map(|p| Vec2::new(p[0], p[1])));
        let what = "building the slab that carries the face on";
        let slab = crate::build::extrude(&plane, &[Region2 { outer: rect, holes: vec![] }], c.depth[0], c.depth[1]).map_err(failed(what))?;
        let slab = Traced::made(slab.into_iter().next().ok_or_else(|| nothing(what))?);
        let what = "joining the slab to the body";
        let carried = asked.boolean(&slab, crate::BoolOp::Union).map_err(failed(what))?.ok_or_else(|| nothing(what))?;
        let rounded = carried.blended(body, &[pick], &blend).map_err(|_| None)?;
        let what = "cutting the carried-on body from the blended one";
        #[cfg(test)]
        crate::test_repro::dump_active(&[("rounded", &rounded.body), ("carried", &carried.body)]);
        let fill = rounded.boolean(&carried, crate::BoolOp::Cut).map_err(failed(what))?.ok_or_else(|| nothing(what))?;
        // the face itself, by its index, for its sheet
        let what = "taking the flat face's sheet";
        let face = ids.face_index(c.face).ok_or_else(|| nothing(what))?;
        // Where the slab closes an opening's mouth under the blend, the blend was built for another body, and
        // comes out short or over the opening with nothing said (behaviour decision 170): not this recipe's.
        if closes_opening(body, c, &plane, &fill.body, size) != Some(false) {
            return Err(None);
        }
        if runs_on_smoothly(body, c, &plane, &fill.body, size) != Some(false) {
            return Err(None);
        }
        let sheet = crate::surfaces::face_sheet(body, face).map_err(failed(what))?;
        // The fill touches the edge, so it stands no further off the face's plane or the edge's
        // line than its own box is across.
        let bounds = fill.body.exact_bounds().map_err(failed("measuring the added material's box"))?;
        let room = bounds.min.dist(bounds.max) + size * 1e-3 + 1.0;
        let prism = Traced::made(crate::thicken(&sheet, 2.0 * room, true).map_err(failed("thickening the flat face's sheet"))?);
        // Past the edge's line the fill stands over the other face, not over the flat face's
        // outline, and is kept whole: between the slab's two ends, as far as the slab reaches.
        let what = "building the box past the edge's line";
        let beyond = c.past_edge(room).map_err(|e| failed(what)(KernelError::Failed(e.to_string())))?;
        let beyond = Loop2::polygon(&beyond.map(|p| Vec2::new(p[0], p[1])));
        let beyond = crate::build::extrude(&plane, &[Region2 { outer: beyond, holes: vec![] }], -room, room).map_err(failed(what))?;
        let beyond = Traced::made(beyond.into_iter().next().ok_or_else(|| nothing(what))?);
        let what = "joining the face's prism and the box past the edge's line";
        let keep = prism.boolean(&beyond, crate::BoolOp::Union).map_err(failed(what))?.ok_or_else(|| nothing(what))?;
        let what = "keeping the added material within the face's outline";
        let kept = fill.boolean(&keep, crate::BoolOp::Intersect).map_err(failed(what)).and_then(|k| k.ok_or_else(|| nothing(what)));
        let (joined, from) = match kept {
            Ok(kept) => {
                let what = "joining the added material to the body";
                let joined = crate::boolean(body, &kept.body, crate::BoolOp::Union).map_err(failed(what))?.ok_or_else(|| nothing(what))?;
                let from = joined.history().cloned();
                (joined, from)
            }
            // Where the contact line runs only just past the face's outline, the added material
            // is thinner there than the boolean's tolerance and cutting it at the outline fails.
            // The blended body less what lies outside the body, the slab and the kept region is
            // the same body and does not cut that sliver on its own. Deliberate: where that fails
            // too, the first route's failure is the one reported. Its last step has no operand
            // that is the body, so its history is the steps' composed.
            Err(first) => {
                let whole = blended_within(&asked, &slab, &rounded, &keep, bounds, room).ok_or(first)?;
                (whole.body, whole.from)
            }
        };
        let joined = closed(body, joined).map_err(failed("checking that the result is closed"))?;
        // Neither of the edge's two faces holds the ball any more.
        let what = "checking that the round still rolls on one of its faces";
        if rolls && rolls_on_neither(body, e, c, &found, &rounded, &joined, from.as_ref()).map_err(failed(what))? {
            return Err(None);
        }
        let what = "measuring the result";
        if volume(&joined).map_err(failed(what))? > volume(body).map_err(failed(what))? {
            Ok(over_body_alone(joined, from, body, &[e]))
        } else {
            Err(Some(("checking that the result adds material", "it adds none".to_owned())))
        }
    };
    let mut first: Option<FailedStep> = None;
    for c in &found {
        match carry(c) {
            Ok(b) => return Ok(Some(b)),
            Err(None) => {}
            Err(Some(f)) => {
                first.get_or_insert(f);
            }
        }
    }
    match first {
        Some(step) => Err(carried_on_failure(step)),
        None => Ok(None),
    }
}

/// A concave chamfer of the edges `picks` select (one chain sharing a floor) whose leg along
/// the walls would stand proud of the outside surface past the walls' rims, which scx refuses
/// (#2695): `blend` of the edges on the body with the walls carried on past their rims, of what
/// it adds, what lies inside the outside surface, joined to the body. So the outside surface
/// grows over the groove up to the chamfer, the walls it covers are gone, and no new face
/// appears. `reach`: the chamfer's larger distance.
///
/// scx says where that applies and measures it (`scx_blend::fill_past_rim`: walls ruled along
/// one direction, a floor and an outside surface each a plane or a cylinder holding the
/// material), and this builds its plan as `scx_blend::FillPastRim` lists the steps: the groove
/// filled, the box past the outside surface (cut back to any plane the floor meets past the
/// chain's ends) joined on and the groove cut again as one column down to the floor, so each
/// wall is one face from the floor up; then the chamfer, and what it adds inside the outside
/// surface joined to the body. `Ok(None)` where it does not apply, or where the chamfer fails
/// on the body with the walls carried on: the caller keeps scx's refusal. Where the chamfer
/// builds there but a later step fails, [`KernelError::Failed`] naming that step and why. Its
/// history over `body` is its steps' composed ([`Traced`]). Its steps are checked as they are
/// built whatever the evaluation checks.
fn filled_past_rim(body: &Body, picks: &[Vec3], reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    crate::validation::validating(crate::Validation::EachStep, || filled_past_rim_steps(body, picks, reach, blend)).0
}

/// The failure of a concave chamfer carried on past its walls' rims, at the step `what`, for
/// `why`.
fn filled_past_rim_failure((what, why): FailedStep) -> KernelError {
    KernelError::Failed(format!(
        "the chamfer fills past the rims of the walls beside its edges, and building it clipped at the outside surface failed {what}: {why}"
    ))
}

/// Whether a wall of `plan` goes on smoothly within `reach` of the edges `picked` into a face that is none
/// of the walls (its rim is rounded): the chamfer runs on over that face, and is not clipped at the
/// outside surface ([`runs_on_smoothly`]). `None` where it could not be read.
fn walls_run_on_smoothly(body: &Body, plan: &scx_blend::FillPastRim, picked: &[usize], reach: f64) -> Option<bool> {
    let brep = body.scx().ok()?;
    let own = |f: scx_brep::FaceId| f == plan.floor || plan.walls.contains(&f);
    let mut walls: Vec<scx_brep::EdgeId> =
        brep.edges().filter(|e| e.fins().any(|f| plan.walls.contains(&f.face)) && e.fins().any(|f| !own(f.face))).map(|e| e.id()).collect();
    walls.retain(|&e| !crate::smooth_edges::sharp_join(brep, e));
    let held = body.scx_held().ok()?;
    for e in walls {
        let met = body.closest_to_edge_of(&[], picked, body, held.ids().edge_index(e)?).ok()??;
        if met.distance <= reach {
            return Some(true);
        }
    }
    Some(false)
}

/// [`filled_past_rim`]'s steps.
fn filled_past_rim_steps(body: &Body, picks: &[Vec3], reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    use solidcraft_values::{Loop2, Plane, Region2, Vec2};
    let Ok((picked, _)) = crate::scx::ops::blend::picked_edges(body, picks) else { return Ok(None) };
    if picked.is_empty() {
        return Ok(None);
    }
    let Ok(ids) = picked.iter().map(|&e| body.edge_id(e)).collect::<Result<Vec<_>>>() else { return Ok(None) };
    let Ok(brep) = body.scx() else { return Ok(None) };
    let plan = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_blend::fill_past_rim(brep, &ids, scx_num::units::Length::from_mm(reach), &mut budget, cx.stop)
    });
    let Ok(plan) = plan else { return Ok(None) };
    if walls_run_on_smoothly(body, &plan, &picked, reach) != Some(false) {
        return Ok(None);
    }
    let failed = |what: &'static str| {
        move |cause: KernelError| -> KernelError {
            filled_past_rim_failure((what, without_fit_note(&cause.failed_words().unwrap_or_else(|| cause.to_string()))))
        }
    };
    let nothing = |what: &'static str| filled_past_rim_failure((what, "it gave no body".to_owned()));
    let bool_op = |what: &'static str, a: &Traced, b: &Traced, op: crate::BoolOp| -> Result<Traced> {
        a.boolean(b, op).map_err(failed(what))?.ok_or_else(|| nothing(what))
    };
    let plane_of = |f: &scx_num::frame::Frame| Plane { origin: of_point(f.origin()), x: of_scx(*f.x()), y: of_scx(*f.y()) };
    let solid = |what: &'static str, bound: &scx_blend::RimBound| -> Result<Traced> {
        let made = match *bound {
            scx_blend::RimBound::Prism { frame, half, from, to } => {
                let square = Loop2::polygon(&[Vec2::new(-half, -half), Vec2::new(half, -half), Vec2::new(half, half), Vec2::new(-half, half)]);
                let made = crate::build::extrude(&plane_of(&frame), &[Region2 { outer: square, holes: vec![] }], from, to).map_err(failed(what))?;
                made.into_iter().next().ok_or_else(|| nothing(what))?
            }
            scx_blend::RimBound::Cylinder { base, axis, radius, height } => {
                crate::build::cylinder(of_point(base), of_scx(axis), radius, height).map_err(failed(what))?
            }
            _ => return Err(nothing(what)),
        };
        Ok(Traced::made(made))
    };
    let what = "building the box the walls are carried on within";
    let (lo, hi) = (plan.bounds.min(), plan.bounds.max());
    let mut block = Traced::made(crate::box_solid(of_point(lo), of_point(hi)).map_err(failed(what))?);
    for end in &plan.ends {
        let behind = solid("building the solid behind a face the chain ends on", end)?;
        block = bool_op("cutting the box back to a face the chain ends on", &block, &behind, crate::BoolOp::Intersect)?;
    }
    let inside = solid("building the solid inside the outside surface", &plan.inside)?;
    let inside = bool_op("taking the solid inside the outside surface within the box", &inside, &block, crate::BoolOp::Intersect)?;
    let outside = bool_op("taking what lies outside the outside surface within the box", &block, &inside, crate::BoolOp::Cut)?;
    let what = "building the groove's column";
    let profile = crate::route::planar::region2_of(&plan.profile).ok_or_else(|| nothing(what))?;
    let column = crate::build::extrude(&plane_of(&plan.frame), &[profile], plan.levels[0], plan.levels[1]).map_err(failed(what))?;
    let column = Traced::made(column.into_iter().next().ok_or_else(|| nothing(what))?);
    let asked = Traced::asked(body);
    // The groove filled and the box past the outside surface joined on, then the groove cut
    // again in one piece: each wall is then one face from the floor up.
    let below = solid("building the solid below the floor", &plan.below)?;
    let groove = bool_op("cutting what lies below the floor from the groove's column", &column, &below, crate::BoolOp::Cut)?;
    let filling = bool_op("taking the groove's column inside the outside surface", &column, &inside, crate::BoolOp::Intersect)?;
    let filled = bool_op("filling the groove", &asked, &filling, crate::BoolOp::Union)?;
    let collared = bool_op("joining the box past the outside surface to the body", &filled, &outside, crate::BoolOp::Union)?;
    let carried = bool_op("cutting the groove again, carried on past the rims", &collared, &groove, crate::BoolOp::Cut)?;
    // The chamfer failing with the walls carried on: carrying them on does not apply.
    let Ok(chamfered) = carried.blended(body, picks, &blend) else { return Ok(None) };
    let fill = bool_op("cutting the carried-on body from the chamfered one", &chamfered, &carried, crate::BoolOp::Cut)?;
    let kept = bool_op("keeping what the chamfer adds inside the outside surface", &fill, &inside, crate::BoolOp::Intersect)?;
    let joined = bool_op("joining what the chamfer adds to the body", &asked, &kept, crate::BoolOp::Union)?;
    let (joined, from) = (joined.body, joined.from);
    let joined = closed(body, joined).map_err(failed("checking that the result is closed"))?;
    let what = "measuring the result";
    let volume = |x: &Body| crate::measure(x).map(|m| m.volume);
    if volume(&joined).map_err(failed(what))? > volume(body).map_err(failed(what))? {
        Ok(Some(over_body_alone(joined, from, body, &picked)))
    } else {
        Err(filled_past_rim_failure(("checking that the result adds material", "it adds none".to_owned())))
    }
}

/// What a refusal of a setback too short for its corner says before the least that builds (in
/// mm): scx certifies the corner's fill convex only from that setback on ([`fillet_setback`]).
pub const SETBACK_AT_LEAST: &str = "the smallest setback that builds is ";

/// [`fillet`] with corner setbacks: each `(at, distance)` sets back the corner at the vertex
/// nearest `at`, a vertex where every edge is rounded, so its patch starts `distance` along
/// each of its edges from the vertex (one distance for all of a corner's edges: the kernel keeps one
/// per corner). The rounds run whole up to their sections there, and the patch between them
/// meets each face in a curve from one round's contact line to the next. The distance must reach
/// past where the rounds would meet without it (past the radius at a square corner); a corner
/// where some edge is not rounded is refused as not supported, a setback as long as an edge at
/// its corner as too large.
pub fn fillet_setback(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_setback");
    body.require_brep("fillet")?;
    setbacks_reach(body, edges, radius, setbacks)?;
    crate::scx::ops::blend::fillet_setback(body, edges, radius, setbacks).and_then(|b| closed(body, b))
}

/// [`fillet`] with its corners' styles ([`crate::CornerStyles`]): every corner `corners.all`, the
/// corner at the vertex nearest each of `corners.at` its own; and the corners at `setbacks` set
/// back by their distances, as [`fillet_setback`] sets them. A style scx does not build at a
/// corner (the rolling ball where the radii differ, or where a sharp edge enters the corner) is
/// refused with its reason named.
pub fn fillet_cornered(
    body: &Body,
    edges: &[Vec3],
    radius: f64,
    setbacks: &[(Vec3, f64)],
    corners: &crate::CornerStyles,
    turn: FilletTurn,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_cornered");
    body.require_brep("fillet")?;
    if !setbacks.is_empty() {
        setbacks_reach(body, edges, radius, setbacks)?;
    }
    crate::scx::ops::blend::fillet_cornered(body, edges, radius, setbacks, corners, turn).and_then(|b| closed(body, b))
}

/// `joined` (`body` with the material a blend of its edges `edges` adds) with its history over
/// `body` alone, as a fillet reports it, from `union`, its history over `body` and the added
/// material: a face or an edge of the body, or a blend of one of its edges, stays that; a face only
/// the added material brought is made in place of the edge, and an edge where such a face meets a
/// face of the body is where the edge's round meets that face. Where the blend is of several edges
/// such a face is of no one of them, and is given no origin. Without a history where `union` is
/// none or the rewritten one does not describe the body: a result is never given a guessed history.
fn over_body_alone(joined: Body, union: Option<crate::history::History>, body: &Body, edges: &[usize]) -> Body {
    use crate::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};
    let Some(union) = union.filter(|h| h.operands == 2) else { return joined.without_history() };
    let round = match edges {
        [edge, rest @ ..] if rest.iter().all(|e| e == edge) => Some(FaceOrigin::Edge { operand: 0, edge: *edge }),
        _ => None,
    };
    // What a face came from over the body alone: its origins in the body, where it has any (a face
    // of the body the added material's face was joined to is that face, grown), else the blend.
    let over_body = |origins: &[FaceOrigin]| -> Vec<FaceOrigin> {
        let of_body = |o: &&FaceOrigin| match **o {
            FaceOrigin::Face { operand, .. } | FaceOrigin::Edge { operand, .. } | FaceOrigin::Offset { operand, .. } => operand == 0,
            FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => false,
        };
        let own: Vec<FaceOrigin> = origins.iter().filter(of_body).copied().collect();
        if own.is_empty() { round.into_iter().collect() } else { own }
    };
    let faces: Vec<FaceProv> = union
        .faces
        .iter()
        .map(|f| {
            let origins = over_body(&f.origins);
            let change = match f.change {
                _ if !origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. })) => Change::Generated,
                Change::Merged if origins.len() == 1 => Change::Modified,
                change => change,
            };
            FaceProv { origins, change }
        })
        .collect();
    let meet = |a: Option<Side>, b: Option<Side>| match (a, b) {
        (Some(a), Some(b)) if a != b => Some(EdgeOrigin::meet(a, b)),
        _ => None,
    };
    let edges = union
        .edges
        .iter()
        .map(|e| {
            let mut origins: Vec<EdgeOrigin> = e
                .origins
                .iter()
                .filter_map(|o| match o {
                    EdgeOrigin::Edge { operand: 0, .. } => Some(o.clone()),
                    EdgeOrigin::Edge { .. } => None,
                    EdgeOrigin::Meet { a, b } => meet(Side::new(over_body(a.origins())), Side::new(over_body(b.origins()))),
                })
                .collect();
            // An edge the added material brought is where the two faces it separates now meet.
            if origins.is_empty()
                && let [a, b] = e.faces.as_slice()
            {
                let side = |f: usize| faces.get(f).and_then(|f| Side::new(f.origins.iter().copied()));
                origins.extend(meet(side(*a), side(*b)));
            }
            EdgeProv { faces: e.faces.clone(), origins }
        })
        .collect();
    let history = History { operands: 1, faces, edges };
    match history.check_counts((joined.face_count(), joined.edge_count()), &[(body.face_count(), body.edge_count())]) {
        Ok(()) => joined.clone().with_history_counts(history, &[(body.face_count(), body.edge_count())]).unwrap_or_else(|_| joined.without_history()),
        Err(_) => joined.without_history(),
    }
}

/// Refuses a setback that does not reach past where its corner's rounds meet without one
/// ([`setback_minimum`]), naming the least it must exceed, at a corner where every edge is one
/// of `edges` (the others are scx's to refuse). Before the port to scx, the old kernel failed
/// there with its own status: its patch does not join contact lines that already cross.
fn setbacks_reach(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<()> {
    let faces = Faces::of(body)?;
    let (picked, _) = crate::scx::ops::blend::picked_edges(body, edges)?;
    let picked: BTreeSet<usize> = picked.into_iter().collect();
    for (at, distance) in setbacks {
        let Some(v) = corner_vertex(body, &faces, *at) else { continue };
        let all_rounded = faces.edges_at(v).into_iter().all(|e| picked.contains(&e));
        if !all_rounded {
            continue;
        }
        let Some(least) = setback_minimum(&faces, v, radius) else { continue };
        if *distance <= least * (1.0 + 1e-9) {
            let p = faces.point(v).unwrap_or(*at);
            let shown = format!("{:.4}", least).trim_end_matches('0').trim_end_matches('.').to_string();
            // The pin's words (kernel-solidcore `SetbackTooShort { rails_cross }`): the least by
            // its number, whether or not it equals the radius, so the dialog's flag reads it.
            return Err(KernelError::Invalid(format!(
                    "the setback must be more than {shown} mm at the corner ({:.3}, {:.3}, {:.3}): the rounds' contact lines meet {shown} mm from it along its edges, \
                 and the corner's patch starts past that",
                    p.x, p.y, p.z
                )).at(crate::failure::location::Site::at([p.x, p.y, p.z])));
        }
    }
    Ok(())
}

/// The least setback the corner at the vertex nearest `at` takes with rounds of `radius`
/// ([`setback_minimum`]): a setback there must be more than this, or [`fillet_setback`] and
/// [`fillet_g2_corners`] refuse it. `None` where no vertex is near `at`, or at a corner whose
/// least scx decides (one with a curved face or edge).
pub fn fillet_least_setback(body: &Body, at: Vec3, radius: f64) -> Result<Option<f64>> {
    body.require_brep("fillet")?;
    let faces = Faces::of(body)?;
    Ok(corner_vertex(body, &faces, at).and_then(|v| setback_minimum(&faces, v, radius)))
}

/// The vertex a setback at `at` names: the nearest, within the reach the setbacks take.
fn corner_vertex(body: &Body, faces: &Faces, at: Vec3) -> Option<u32> {
    let reach = body.size() * 0.05 + 1e-3;
    (0..faces.vertex_count())
        .filter_map(|v| u32::try_from(v).ok())
        .filter_map(|v| faces.point(v).map(|p| (p.dist(at), v)))
        .filter(|(d, _)| *d <= reach)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, v)| v)
}

/// The least setback a corner of rounds of `radius` at `vertex` takes: on each face at the
/// corner, the contact lines (rails) of the two rounded edges beside it cross, and a setback
/// must reach past that crossing along both edges. A rail lies
/// r tan(psi / 2) from its edge, psi the angle between the outward normals of the edge's two
/// faces (r on faces square to each other); the rails of edges at angle alpha on a face, d1 and
/// d2 from them, cross (d2 + d1 cos alpha) / sin alpha along the first edge from the vertex.
/// Exact for planar faces and straight edges; `None` for a corner with any other (left to scx)
/// or one it cannot read.
fn setback_minimum(faces: &Faces, vertex: u32, radius: f64) -> Option<f64> {
    let at: Vec<usize> = faces.edges_at(vertex);
    if at.len() < 3 {
        return None;
    }
    // Each edge's direction away from the vertex and its rail's distance from it.
    let mut away = Vec::with_capacity(at.len());
    let mut rail = Vec::with_capacity(at.len());
    for e in &at {
        let [a, b] = faces.edge_vertices(*e)?;
        if a == b || !faces.straight(*e) {
            return None;
        }
        let (pa, pb) = faces.ends(*e)?;
        away.push(if a == vertex { (pb - pa).normalized()? } else { (pa - pb).normalized()? });
        let [f, g]: [u32; 2] = faces.faces_of(*e).into_iter().collect::<Vec<_>>().try_into().ok()?;
        let cos = faces.plane_normal(f as usize)?.dot(faces.plane_normal(g as usize)?).clamp(-1.0, 1.0);
        rail.push(radius * (cos.det_acos() / 2.0).det_tan());
    }
    let mut least: f64 = 0.0;
    let around: BTreeSet<u32> = at.iter().flat_map(|e| faces.faces_of(*e)).collect();
    for f in around {
        let beside: Vec<usize> = (0..at.len()).filter(|i| at.get(*i).is_some_and(|e| faces.faces_of(*e).contains(&f))).collect();
        let [i, j] = beside[..] else { return None };
        let cos = away.get(i)?.dot(*away.get(j)?).clamp(-1.0, 1.0);
        let sin = (1.0 - cos * cos).sqrt();
        if sin <= 1e-9 {
            return None;
        }
        let (di, dj) = (*rail.get(i)?, *rail.get(j)?);
        least = least.max((dj + di * cos) / sin).max((di + dj * cos) / sin);
    }
    (least.is_finite() && least > 0.0).then_some(least)
}

/// [`fillet`] whose corners where three or more rounded edges meet are G2 patches
/// ([`crate::corner_g2`]): each such corner is set back, `setbacks` naming a corner by a point at
/// its vertex and the distance its patch starts along each edge there (the others take
/// [`crate::DEFAULT_SETBACK_FACTOR`] times the radius), scx leaves it open, and a patch that
/// meets the rounds and the faces round it to the second order fills it. The faces are sewn
/// into one solid, convex corners and concave ones alike. Without such a corner this is
/// [`fillet`]. Refused: a corner where an edge is not rounded, or whose edges are not all of one
/// convexity (scx sets back only corners where all are rounded, alike), a setback that does not reach past
/// where the rounds would meet, a hole that is no height field over its plane or a patch that
/// does not meet its neighbours within the tolerances.
pub fn fillet_g2_corners(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    fillet_g2_corners_removing(body, edges, radius, setbacks).map(|(b, _)| b)
}

/// [`fillet_g2_corners`], with the picks whose edges a larger, overflowing round removed whole
/// (only where no corner is set back: a set-back corner keeps every edge).
pub fn fillet_g2_corners_removing(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<(Body, Vec<Vec3>)> {
    g2_corners(body, edges, radius, setbacks, false)
}

/// [`fillet_g2`] (curvature-continuous sections) whose corners where three or more rounded edges
/// meet are G2: each is set back as [`fillet_g2_corners`] sets it back and filled by scx's
/// setback corner, whose fill for these sections between planes meets the rounds, the faces and
/// its own parts to the second order ([`crate::scx::ops::blend::fillet_g2_setback`]). Where scx
/// builds no such fill, the hole is filled with the patch [`fillet_g2_corners`] fits.
/// [`fillet_g2`] alone chooses its own corners, G2 only where it sets one back. Without such a
/// corner this is [`fillet_g2`]. Refused as [`fillet_g2_corners`] is, except that a corner of
/// mixed convexity can build: scx sets one back for its order-2 fill (a saddle). scx's result is
/// taken only where every seam at its set-back corners is shown G2 (`set_back_corners_are_g2`).
pub fn fillet_g2_with_g2_corners(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    fillet_g2_with_g2_corners_removing(body, edges, radius, setbacks).map(|(b, _)| b)
}

/// [`fillet_g2_with_g2_corners`], with the picks whose edges are gone, as
/// [`fillet_g2_corners_removing`] gives them.
pub fn fillet_g2_with_g2_corners_removing(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<(Body, Vec<Vec3>)> {
    g2_corners(body, edges, radius, setbacks, true)
}

/// [`fillet_g2_corners`] (circular sections) or [`fillet_g2_with_g2_corners`] (`curvature`). Stopped
/// or cancelled at any step, picking the edges included, it says that the fillet was cancelled.
fn g2_corners(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)], curvature: bool) -> Result<(Body, Vec<Vec3>)> {
    g2_corners_steps(body, edges, radius, setbacks, curvature).map_err(|e| if cancelled() { stopped_error(e) } else { e })
}

/// [`g2_corners`]'s steps.
fn g2_corners_steps(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)], curvature: bool) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet_g2_corners");
    body.require_brep("fillet")?;
    if !(radius.is_finite() && radius > 0.0) {
        return Err(KernelError::Invalid("the blend radius must be finite and positive".into()));
    }
    let (picked, _) = crate::scx::ops::blend::picked_edges(body, edges)?;
    let rec = Faces::of(body)?;
    let picked: BTreeSet<usize> = picked.into_iter().collect();
    // Each vertex's edges (a closed edge's one vertex once).
    let mut at: std::collections::BTreeMap<u32, BTreeSet<usize>> = std::collections::BTreeMap::new();
    for i in 0..rec.edge_count() {
        if !rec.edge_used(i) {
            continue;
        }
        for v in rec.edge_vertices(i).into_iter().flatten() {
            at.entry(v).or_default().insert(i);
        }
    }
    let point = |v: u32| rec.point(v);
    let mut corners: Vec<Vec3> = Vec::new();
    for (v, around) in &at {
        let rounded = around.iter().filter(|e| picked.contains(e)).count();
        if rounded < 3 {
            continue;
        }
        let p = point(*v).ok_or_else(|| KernelError::Failed("fillet: a vertex reference".into()))?;
        if rounded < around.len() {
            return Err(unsupported(&format!(
                    "a G2 corner at ({:.3}, {:.3}, {:.3}) where an edge is not rounded (the corner is set back, and scx sets back only a corner where every edge is)",
                    p.x, p.y, p.z
                )).at(crate::failure::location::Site::at([p.x, p.y, p.z])));
        }
        corners.push(p);
    }
    if corners.is_empty() {
        if curvature {
            return fillet_g2_removing(body, edges, radius);
        }
        // [`fillet`], keeping what it dropped.
        let (b, gone) = crate::scx::ops::blend::fillet_removing(body, edges, radius, FilletTurn::Mitre)?;
        return Ok((closed(body, b)?, gone));
    }
    // Each corner's setback: the one given at its vertex, else the default.
    let reach = body.size() * 0.05 + 1e-3;
    let mut distance = vec![crate::corner_g2::DEFAULT_SETBACK_FACTOR * radius; corners.len()];
    for (p, d) in setbacks {
        let k = corners
            .iter()
            .enumerate()
            .map(|(k, c)| (c.dist(*p), k))
            .filter(|(d, _)| *d <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, k)| k)
            .ok_or_else(|| {
                KernelError::Invalid(format!(
                    "the setback at ({:.3}, {:.3}, {:.3}) names no G2 corner (a vertex where three or more rounded edges meet)",
                    p.x, p.y, p.z
                ))
                .at(crate::failure::location::Site::at([p.x, p.y, p.z]))
            })?;
        if let Some(slot) = distance.get_mut(k) {
            *slot = *d;
        }
    }
    let set_back: Vec<(Vec3, f64)> = corners.iter().copied().zip(distance).collect();
    setbacks_reach(body, edges, radius, &set_back)?;
    // Curvature-continuous sections: scx's own setback corner fills each hole G2 to the rounds,
    // the faces and its own parts, where the patch fitted below meets curvature only as closely
    // as a fit comes. Where scx builds no such fill, the fitted patch is tried as before. A stop
    // or a cancel is passed on at once, never read as scx's answer. A work budget that ran out is
    // the attempt's own: each scx call has a budget of its own, so the attempt spends none of the
    // patch's.
    if curvature {
        match setback_attempt(body, edges, radius, &set_back) {
            Ok(made) => {
                let g2 = set_back_corners_are_g2(&made, radius, &set_back);
                // A measurement stopped by a cancel is no verdict on the corner.
                if crate::watch::cancelled() {
                    return Err(crate::watch::cancelled_error("fillet"));
                }
                if g2 {
                    return Ok((made, Vec::new()));
                }
            }
            Err(e) if stopped() => return Err(stopped_error(e)),
            Err(_) if crate::watch::cancelled() => return Err(crate::watch::cancelled_error("fillet")),
            Err(_) => {}
        }
    }
    let open = crate::scx::ops::blend::fillet_setback_open(body, edges, radius, &set_back, curvature)?;
    // scx's patch is the sheet with the hole closed, its ids kept: each hole is patched in the
    // body the last left, and the last is the closed solid.
    let mut solid = open.sheet.clone();
    let mut over_sheet: Option<crate::history::History> = None;
    for hole in &open.holes {
        let mut at = Vec::with_capacity(hole.len());
        for (e, forward) in hole {
            let id = open.sheet.edge_id(*e)?;
            let now = solid.edge_index(id).ok_or_else(|| KernelError::Failed("fillet: a G2 corner's edge is gone from the patched sheet".into()))?;
            at.push((now, *forward));
        }
        let (next, _) = crate::corner_g2::corner_patch(&solid, &at, radius)?;
        let step = next.history().ok_or_else(|| KernelError::Failed("fillet: the G2 corner patch has no history".into()))?.clone();
        over_sheet = Some(match over_sheet {
            None => step,
            Some(before) => step.substituted(0, &before)?,
        });
        solid = next;
    }
    let open_shells = solid.validity();
    if !open_shells.is_empty() {
        return Err(KernelError::Failed(format!("fillet: the G2 corners do not close the body: {}", open_shells.join("; "))));
    }
    let history = over_sheet.and_then(|h| corner_history(h, &solid, body, &open.sheet));
    Ok((closed(body, solid.with_checked_history(history, &[(body.face_count(), body.edge_count())]))?, Vec::new()))
}

/// scx's setback corner for curvature sections ([`g2_corners`]), closed.
fn setback_attempt(body: &Body, edges: &[Vec3], radius: f64, set_back: &[(Vec3, f64)]) -> Result<Body> {
    #[cfg(test)]
    if SETBACK_ATTEMPT_REFUSED.with(std::cell::Cell::get) {
        return Err(KernelError::Failed("fillet: the setback attempt is refused for this test".into()));
    }
    crate::scx::ops::blend::fillet_g2_setback(body, edges, radius, set_back).and_then(|b| closed(body, b))
}

#[cfg(test)]
thread_local! {
    /// Test-only: [`setback_attempt`] alone is refused on this thread, so a test can see the patch
    /// tried after it.
    pub(crate) static SETBACK_ATTEMPT_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether every seam at the set-back corners of `made` is curvature-continuous: each edge both
/// of whose ends lie within reach of a corner (its setback cube's half-diagonal, `d·√3`, from
/// the vertex it replaced), sampled, jumps in curvature by at most the G2 corner's own tolerance
/// ([`crate::corner_g2::CURVATURE_SHARE`] / r) at every station. scx's setback fill meets its
/// neighbours to the second order exactly; a corner scx builds some
/// other way where it was asked to set one back (it takes a setback at an N x N corner whose
/// blends it does not set back, curvature sections beside a curved face) is only tangent there,
/// jumping by about 1 / r, and is not taken. A corner with no such edge, or a seam not sampled
/// at every station, is not shown G2 and is not taken either.
fn set_back_corners_are_g2(made: &Body, radius: f64, set_back: &[(Vec3, f64)]) -> bool {
    let Ok(rec) = Faces::of(made) else { return false };
    let tol = crate::corner_g2::CURVATURE_SHARE / radius;
    for &(corner, distance) in set_back {
        let reach = distance * 3f64.sqrt() + 1e-6 * made.size().max(1.0);
        let near: Vec<usize> = (0..rec.edge_count())
            .filter(|&e| {
                // A seam between two faces (a periodic face's own seam is no seam to measure).
                rec.faces_of(e).len() == 2
                    && rec.edge_vertices(e).is_some_and(|ends| ends.iter().all(|&v| rec.point(v).is_some_and(|p| p.dist(corner) <= reach)))
            })
            .collect();
        if near.is_empty() {
            return false;
        }
        const SAMPLES: usize = 17;
        let Ok(report) = crate::continuity::seam_diagnostics(made, &near, SAMPLES, crate::ContinuityTolerances::default()) else { return false };
        // Every seam measured whole: none left out or unmeasured, no station dropped.
        if report.unmeasured > 0
            || report.skipped > 0
            || report.seams.len() != near.len()
            || report.seams.iter().any(|s| s.samples != SAMPLES)
            || !report.seams.iter().flat_map(|s| &s.stations).all(|st| st.curvature_jump_per_mm.is_finite() && st.curvature_jump_per_mm <= tol)
        {
            return false;
        }
    }
    true
}

/// The history of the G2-cornered fillet over `[body]`: the patching's history (`over_sheet`,
/// over the sheet) carried through the sheet's (over the body); each patch face made from the
/// edges whose rounds meet at its corner (those of the sheet's faces around it), as scx's own
/// corner patch is.
fn corner_history(over_sheet: crate::history::History, solid: &Body, body: &Body, sheet: &Body) -> Option<crate::history::History> {
    use crate::history::{EdgeOrigin, FaceOrigin};
    let inner = sheet.history()?;
    let mut h = over_sheet;
    let patches: Vec<usize> = (0..h.faces.len()).filter(|i| h.faces.get(*i).is_some_and(|f| f.change == crate::history::Change::Generated)).collect();
    for fi in patches {
        let mut origins: BTreeSet<FaceOrigin> = BTreeSet::new();
        for e in h.edges.iter().filter(|e| e.faces.contains(&fi)) {
            for o in &e.origins {
                let EdgeOrigin::Edge { edge, .. } = o else { continue };
                for f in inner.edges.get(*edge).map(|x| x.faces.as_slice()).unwrap_or_default() {
                    let beside = inner.faces.get(*f).map(|x| x.origins.as_slice()).unwrap_or_default();
                    origins.extend(beside.iter().copied().filter(|g| matches!(g, FaceOrigin::Edge { .. })));
                }
            }
        }
        if let Some(slot) = h.faces.get_mut(fi) {
            slot.origins = origins.into_iter().collect();
        }
    }
    let h = h.substituted(0, inner).ok()?;
    h.check_counts((solid.face_count(), solid.edge_count()), &[(body.face_count(), body.edge_count())]).ok()?;
    Some(h)
}

/// The step of the radius search: three significant digits of the requested radius.
fn radius_step(radius: f64) -> f64 {
    10f64.det_powf(radius.det_log10().floor() - 3.0)
}

/// The largest radius below `radius` (to three significant digits) at which the fillet of
/// these edges works, with its result; `Ok(None)` when none does. Each candidate is a real fillet
/// of the edges, so the radius returned is one that was built; the search runs up to 22 of
/// them, with up to 6 led by the sizes the refusals name (a refusal of a fillet feature's exact
/// fit runs it to name the largest that fits, and so does `fit: reduce`). The budget is that
/// count of candidates, never time, so the radius found is the same on every computer and
/// however busy it is. A refusal as too large or a failed operation permits another size;
/// bad input and kernel faults stop the search. The rounds turn at side edges as `turn` says.
pub fn fillet_max(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<Option<(f64, Body)>> {
    fillet_max_why(body, edges, radius, turn, None).map(|search| search.found)
}

/// [`fillet_max`], with what the search found when nothing builds ([`FitSearch`]). `hint`: the
/// largest radius the refusal of `radius` named ([`named_fit`]), tried first.
///
/// The largest radius that builds may be far wider than the faces beside the edges: its rounds touch
/// neither, and cut across the body to leave a sliver of it (#38866: 20.36 on a 7 x 5 strip). Where
/// the search ends on such rounds ([`cuts_across`]) and they leave little of the body ([`SLIVER`]),
/// the radius is the largest whose rounds stay on the faces on both sides of their edges, if one
/// builds.
pub fn fillet_max_why(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn, hint: Option<f64>) -> Result<FitSearch> {
    let _span = solidcraft_profile::span("kernel", "fillet_max");
    let blend = |r: f64| fillet_turning(body, edges, r, turn);
    let widest = largest_that_fits(radius, hint, blend)?;
    let off = match &widest.found {
        Some((r, rounded)) => leaves_a_sliver(body, rounded)? && cuts_across(body, edges, rounded, *r, radius_step(radius), blend)?,
        None => false,
    };
    if !off {
        return Ok(widest);
    }
    let beside = largest_that_fits(radius, hint, |r| {
        let rounded = blend(r)?;
        match contact(body, edges, &rounded)? {
            Some(Contact::BothSides) => Ok(rounded),
            _ => Err(too_large("the round runs off the faces beside its edge")),
        }
    })?;
    let tried = widest.tried + beside.tried;
    let kept = if beside.found.is_some() { beside } else { widest };
    Ok(FitSearch { tried, ..kept })
}

/// The part of a body's volume under which rounds that touch none of its faces leave a sliver of it.
/// Rounds over narrow facets on a thick body are wider than those facets too, and leave more.
const SLIVER: f64 = 0.1;

/// Whether `rounded` has less than [`SLIVER`] of the volume of `body`; not where one of them cannot
/// be measured.
fn leaves_a_sliver(body: &Body, rounded: &Body) -> Result<bool> {
    let measured = (crate::measure(body), crate::measure(rounded));
    if cancelled() {
        return Err(crate::watch::cancelled_error("the search for the largest size that fits"));
    }
    Ok(matches!(measured, (Ok(was), Ok(now)) if now.volume < SLIVER * was.volume))
}

/// Whether `rounded`, the fillet of `edges` at the radius `r` that a search in steps of `step` ended
/// on, only cuts across the body: none of its rounds touches a face ([`Contact::Off`]), nor would they
/// a step smaller. Rounds that would are as wide as their faces, as near as the search comes to it
/// (four that meet in a point over the middle of a square face), and leave a body to use.
fn cuts_across(body: &Body, edges: &[Vec3], rounded: &Body, r: f64, step: f64, blend: impl Fn(f64) -> Result<Body>) -> Result<bool> {
    if contact(body, edges, rounded)? != Some(Contact::Off) {
        return Ok(false);
    }
    // the search's own size, bit for bit
    let under = ((r / step).round() - 1.0) * step;
    if under <= 0.0 {
        return Ok(false);
    }
    // built as the search builds its candidates
    let smaller = crate::validation::validating(crate::Validation::EachStep, || blend(under)).0;
    if cancelled() {
        return Err(crate::watch::cancelled_error("the search for the largest size that fits"));
    }
    match smaller {
        Ok(smaller) => Ok(contact(body, edges, &smaller)? == Some(Contact::Off)),
        Err(_) => Ok(true),
    }
}

/// Where the rounds of a fillet touch the body: where they run on smoothly into its faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Contact {
    /// Nowhere: every contact line has left its face, and the rounds end on sharp edges alone.
    Off,
    /// Somewhere, though not every round on both sides of its edge.
    Partly,
    /// Every round on both sides of its edge.
    BothSides,
}

/// Whether the two faces of edge `e` meet tangentially all along it (within [`TANGENT`]), or scx cannot
/// decide that they do not (`scx_bodyq::tangent_all_along`).
fn touches_smoothly(rec: &Faces, e: usize) -> Result<bool> {
    let Some(id) = rec.edge_id(e) else { return Ok(true) };
    let found = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_bodyq::tangent_all_along(rec.brep(), id, TANGENT, &mut budget, cx.stop)
    });
    match found {
        Ok(found) => Ok(!matches!(found, scx_bodyq::Tangency::NotTangent { .. })),
        Err(e) => smoothness_stopped(e).map(|()| true),
    }
}

/// Where the rounds of `edges` touch `body` in `rounded`, its fillet: read from the fillet's history
/// (a face that comes from no face of the body is a round) and scx's exact test of a smooth
/// edge ([`touches_smoothly`]). A round that runs over the far edge of its face onto a face smooth with
/// it touches that one, and one that meets the round of an edge it shares no vertex with touches it
/// (two rounds as wide as half the face between them); the rounds of edges that run on into each
/// other always join smoothly, which says nothing.
///
/// The history does not say which edge a round that took both faces beside it is of (it names
/// another edge, or none): with one edge picked every round is that edge's, with more such a round
/// is on no known side. What is left undecided counts as touching. `None` where it cannot be read.
fn contact(body: &Body, edges: &[Vec3], rounded: &Body) -> Result<Option<Contact>> {
    match read_contact(body, edges, rounded) {
        Err(e) if cancelled() || matches!(e.peeled(), KernelError::Stopped(_)) => Err(e),
        read => Ok(read.ok().flatten()),
    }
}

/// [`contact`]'s work.
fn read_contact(body: &Body, edges: &[Vec3], rounded: &Body) -> Result<Option<Contact>> {
    use crate::history::FaceOrigin;
    let (was, now) = (Faces::of(body)?, Faces::of(rounded)?);
    let Some(history) = rounded.history().filter(|h| h.faces.len() == now.face_count()) else { return Ok(None) };
    let picked: BTreeSet<usize> = crate::scx::ops::blend::picked_edges(body, edges)?.0.into_iter().collect();
    // Per face of the result, the edges it is the round of; `None` for a face of the body.
    let rounds: Vec<Option<BTreeSet<usize>>> = history
        .faces
        .iter()
        .map(|f| {
            if f.origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. })) {
                return None;
            }
            if picked.len() == 1 {
                return Some(picked.clone());
            }
            let edge = |o: &FaceOrigin| if let FaceOrigin::Edge { operand: 0, edge } = o { Some(*edge) } else { None };
            Some(f.origins.iter().filter_map(edge).collect())
        })
        .collect();
    if rounds.iter().all(Option::is_none) {
        return Ok(None);
    }
    let ends = |e: usize| was.edge_vertices(e);
    let apart = |e: usize, f: usize| matches!((ends(e), ends(f)), (Some(a), Some(b)) if e != f && !a.iter().any(|v| b.contains(v)));
    // Each edge of the result beside a round, with the round's edges and what it would touch there.
    let mut beside: Vec<(usize, &BTreeSet<usize>, Option<FaceOrigin>)> = Vec::new();
    for e in 0..now.edge_count() {
        let faces: Vec<usize> = now.faces_of(e).into_iter().filter_map(|f| usize::try_from(f).ok()).collect();
        let [a, b] = faces.as_slice() else { continue };
        for (round, other) in [(*a, *b), (*b, *a)] {
            let Some(Some(own)) = rounds.get(round) else { continue };
            let touches = match rounds.get(other) {
                Some(Some(others)) => own.iter().all(|&e| others.iter().all(|&f| apart(e, f))),
                _ => true,
            };
            if touches {
                // a face of several origins is one face
                beside.push((e, own, history.faces.get(other).and_then(|f| f.origins.iter().min().copied())));
            }
        }
    }
    let asked: BTreeSet<usize> = beside.iter().map(|(e, ..)| *e).collect();
    let mut smooth: BTreeSet<usize> = BTreeSet::new();
    for e in asked {
        if touches_smoothly(&now, e)? {
            smooth.insert(e);
        }
    }
    if smooth.is_empty() {
        return Ok(Some(Contact::Off));
    }
    let mut touched: std::collections::BTreeMap<usize, BTreeSet<Option<FaceOrigin>>> = std::collections::BTreeMap::new();
    for (_, own, face) in beside.iter().filter(|(e, ..)| smooth.contains(e)) {
        for &edge in *own {
            touched.entry(edge).or_default().insert(*face);
        }
    }
    // an edge a larger round took whole has no round to look at
    let left: Vec<usize> = picked.iter().copied().filter(|e| rounds.iter().flatten().any(|own| own.contains(e))).collect();
    let known = !left.is_empty() && rounds.iter().flatten().all(|own| !own.is_empty());
    let both = known && left.iter().all(|e| touched.get(e).is_some_and(|faces| faces.len() > 1));
    Ok(Some(if both { Contact::BothSides } else { Contact::Partly }))
}

/// [`fillet_max`] for an equal-distance chamfer of these edges: the largest distance below
/// `distance` (to three significant digits) at which it works, with its result.
pub fn chamfer_max(body: &Body, edges: &[Vec3], distance: f64) -> Result<Option<(f64, Body)>> {
    chamfer_max_why(body, edges, distance, None).map(|search| search.found)
}

/// [`chamfer_max`], with what the search found when nothing builds ([`FitSearch`]). `hint` as
/// for [`fillet_max_why`].
pub fn chamfer_max_why(body: &Body, edges: &[Vec3], distance: f64, hint: Option<f64>) -> Result<FitSearch> {
    let _span = solidcraft_profile::span("kernel", "chamfer_max");
    largest_that_fits(distance, hint, |d| chamfer(body, edges, d))
}

/// The largest scale below 1 (to three significant digits) of both of a two-sided chamfer's
/// sizes at which [`chamfer_sides_carrying_face`] builds, with its result: by distance and
/// distance both scale, by angle the distance does (the angle stays). Each candidate is a real
/// chamfer of the edges, as for [`chamfer_max_why`]: where the kernel fails a chamfer too large
/// for the faces beside its edges inside the blend instead of refusing it as too large,
/// a candidate that builds says it was its size (#18545).
pub fn chamfer_sides_max_why(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: impl Into<FirstFace>) -> Result<FitSearch> {
    let first = first.into();
    let _span = solidcraft_profile::span("kernel", "chamfer_sides_max");
    largest_that_fits(1.0, None, |scale| {
        let side = match side {
            ChamferSide::Distance(d2) => ChamferSide::Distance(d2 * scale),
            angle => angle,
        };
        chamfer_sides_carrying_face(body, edges, d1 * scale, side, first)
    })
}

/// Whether the chamfer of `distance` and `angle`, a distance a refusal named, builds: a refusal may
/// name an estimate there, not a size it built. Where it does not, [`chamfer_sides_max_why`] looks
/// for one that does.
pub fn chamfer_angle_builds(body: &Body, edges: &[Vec3], distance: f64, angle: f64, first: impl Into<FirstFace>) -> bool {
    chamfer_sides_carrying_face(body, edges, distance, ChamferSide::Angle(angle), first).is_ok()
}

/// The largest fitting size reported by a blend refusal: a length in mm (radius, chord width, or
/// chamfer distance) or a scale factor on a two-sided chamfer's distances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlendFit {
    /// A constant or curvature fillet radius (mm).
    Radius(f64),
    /// A chord-length fillet width (mm).
    Chord(f64),
    /// An equal or fixed-angle chamfer distance (mm).
    Distance(f64),
    /// A scale factor on a two-sided chamfer's distances.
    Scale(f64),
}

impl BlendFit {
    /// The fitting length in mm for a radius, chord width, or chamfer distance (`None` for a
    /// two-sided scale factor).
    pub fn length_mm(self) -> Option<f64> {
        match self {
            BlendFit::Radius(v) | BlendFit::Chord(v) | BlendFit::Distance(v) => Some(v),
            BlendFit::Scale(_) => None,
        }
    }
}

/// The largest size in mm a refusal names ([`largest_fit_note`]): 3 for "...; the largest radius
/// that fits is 3 mm". `None` where it names none, or names a scale ("2 times the distances").
/// A size it builds at ([`built_fit_note`]) is read alike: 2.5 for "it builds at a radius of 2.5 mm".
pub fn named_fit(why: &str) -> Option<f64> {
    let rest = why
        .split_once("that fits is ")
        .map(|(_, r)| r)
        .or_else(|| why.split_once("it builds at a ").and_then(|(_, r)| r.split_once(" of ")).map(|(_, r)| r))?;
    let (number, _) = rest.split_once(" mm")?;
    number.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

/// The point a blend refusal names, `at (x, y, z)`, as its words carry it (3 decimals). For tests:
/// `KernelError::TooLarge` carries no typed point yet.
#[cfg(test)]
pub(crate) fn named_point(why: &str) -> Option<Vec3> {
    let (_, rest) = why.split_once(" at (")?;
    let (inside, _) = rest.split_once(')')?;
    let mut n = inside.split(',').map(|v| v.trim().parse::<f64>().ok().filter(|v| v.is_finite()));
    let p = Vec3::new(n.next()??, n.next()??, n.next()??);
    n.next().is_none().then_some(p)
}

/// The typed largest fitting size a refusal names ([`largest_fit_note`] or [`scale_fit_note`]).
/// `None` where the refusal names no usable positive size.
pub fn named_blend_fit(why: &str) -> Option<BlendFit> {
    let positive = |n: &str| n.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0);
    let scale = |after: &str| after.split_once(" times the distances given").and_then(|(number, _)| positive(number)).map(BlendFit::Scale);
    // A size it builds at ([`built_fit_note`]), typed as the largest that fits is.
    if let Some((_, built)) = why.split_once("it builds at a ") {
        let (kind, after) = built.split_once(" of ")?;
        let (number, _) = after.split_once(" mm")?;
        let v = positive(number)?;
        return match kind {
            "radius" => Some(BlendFit::Radius(v)),
            "chord width" => Some(BlendFit::Chord(v)),
            "distance" => Some(BlendFit::Distance(v)),
            _ => None,
        };
    }
    if let Some((_, after)) = why.split_once("it builds at ") {
        return scale(after);
    }
    let (_, rest) = why.split_once("the largest ")?;
    if let Some(after) = rest.strip_prefix("radius that fits is ") {
        let (number, _) = after.split_once(" mm")?;
        return positive(number).map(BlendFit::Radius);
    }
    if let Some(after) = rest.strip_prefix("chord width that fits is ") {
        let (number, _) = after.split_once(" mm")?;
        return positive(number).map(BlendFit::Chord);
    }
    if let Some(after) = rest.strip_prefix("distance that fits is ") {
        let (number, _) = after.split_once(" mm")?;
        return positive(number).map(BlendFit::Distance);
    }
    if let Some(after) = rest.strip_prefix("that fits is ") {
        return scale(after);
    }
    None
}

/// What [`largest_that_fits`] found: the largest size it built, with its result, or (none built)
/// the smallest size it tried and that candidate's own refusal, so a caller can describe what
/// was tried instead of repeating the first refusal's estimate.
pub struct FitSearch {
    /// The largest size built, with its result.
    pub found: Option<(f64, Body)>,
    /// When nothing built: the smallest size tried and how it failed.
    pub smallest_refused: Option<(f64, KernelError)>,
    /// How many candidates were built or refused (the search's work).
    pub tried: usize,
}

/// The largest size n·q below `size` (q: three significant digits of it) at which `blend` works,
/// over a bounded number of blends. A candidate refused as too large or failing as an operation
/// (its check refusing the result, say) narrows the search: a size that does not build is not one
/// that fits, so the size found is one that was built, and (unless the cap stops the search) the
/// next size up, n·q + q, was refused. With none built, the smallest size tried and its failure are
/// kept ([`FitSearch::smallest_refused`]). Bad input and the kernel's own faults are errors.
///
/// The usual first midpoint keeps the established fast path, but its refusal does not discard
/// the upper half. Before anything builds, the search samples integer geometric midpoints between
/// halving levels. Halving skipped the entire working band in the fuzzer's seed 242. These probes are
/// capped by the number of grid intervals the remaining probes can bisect, so even the smallest
/// grid size stays reachable. A failed estimate does not discard larger untested sizes, and
/// suspends following estimates until a candidate builds.
/// Once a candidate builds, the search brackets it with the nearest larger refusal and refines
/// by bisection. This finds a validated local maximum, not every disconnected band. A
/// refusal as too large names the largest size it estimates fits ([`named_fit`]; `hint` for the
/// request's own refusal), usually within a step or two of it: that size is tried next (unless it
/// is within 1% of the size refused, which says nothing of where the largest lies), and once
/// it builds the sizes above it are tried 1, 2, 4, ... steps up until one is refused, so a
/// close estimate settles the search in two or three blends where bisection takes eleven or
/// more. Where building is monotone in the size (everything below the largest that fits builds),
/// the size found is the one bisection finds; it never depends on how the bracket narrowed.
///
/// Building is not monotone in the size: a narrow band of sizes can build between sizes that fail,
/// so a search that found nothing has not shown that nothing smaller builds.
///
/// The search's budget is [`FIT_CANDIDATES`] candidates and nothing else. It reads no clock: a
/// time limit would make the size depend on how fast the computer is and how busy it is, and
/// `fit: reduce` keeps that size in the model. A cancelled evaluation stops the search with an
/// error, before its next candidate or as the candidate it stopped returns.
///
/// Before anything builds, [`SAME_FAILURES`] candidates in a row that fail for one cause, none of
/// them as too large, end it: the cause is not the size (decision 184).
fn largest_that_fits(size: f64, hint: Option<f64>, blend: impl Fn(f64) -> Result<Body>) -> Result<FitSearch> {
    largest_that_fits_within(size, hint, blend, FIT_CANDIDATES)
}

/// The most candidates [`largest_that_fits`] builds: enough to bisect the grid of up to 10,000
/// sizes (14), with room for the estimates and the exploration below a failed first midpoint.
const FIT_CANDIDATES: usize = 22;

/// How many candidates in a row may fail for one cause that is not the size before the search
/// ends with nothing built. Eight reach from 0.71 of the size asked down to an eleventh.
const SAME_FAILURES: usize = 8;

/// The cause a refusal's words give, without the numbers in them: a size or a place that moves with
/// it differs from one candidate to the next.
fn cause_words(e: &KernelError) -> String {
    e.to_string().chars().filter(|c| !matches!(c, '0'..='9' | '.' | '-')).collect()
}

/// The same search with a budget of `budget` candidates (blends built or refused).
fn largest_that_fits_within(size: f64, hint: Option<f64>, blend: impl Fn(f64) -> Result<Body>, budget: usize) -> Result<FitSearch> {
    if !(size.is_finite() && size > 1e-6) {
        return Ok(FitSearch { found: None, smallest_refused: None, tried: 0 });
    }
    let q = radius_step(size);
    // Sizes n·q for n in [0, hi): hi is too large (it is the request, or above it), lo works.
    let mut hi = (size / q).ceil() as u64;
    let mut lo = 0u64;
    let mut best: Option<Body> = None;
    let mut smallest_refused: Option<(f64, KernelError)> = None;
    let mut attempted = BTreeSet::new();
    // The cause of the last failures that were not of size, and how many had it in a row.
    let mut same_cause = (String::new(), 0);
    // The step on the grid at or below an estimate (a hair over, so 1.24 / 0.001 is 1240), for an
    // estimate that says where the largest size lies: one at least 1% below the size refused. An
    // estimate a margin below it (2.99 for 3: solidcore names the size less a margin where the
    // ball is as wide as a face it rolls on) says only that the size was refused, and the blend
    // just under such a limit can be the slowest to try: on the engine fuzzer's seed-2 design a
    // 2.99 mm round ran 834 s before it failed, where bisection's 1.5 mm took 2 s.
    let lead = |estimate: f64, refused: f64| (estimate < 0.99 * refused).then(|| (estimate / q * (1.0 + 1e-12)).floor() as u64);
    let mut next_hint = hint.and_then(|e| lead(e, size));
    // Steps up from `lo` while climbing from a built estimate.
    let mut climb: Option<u64> = None;
    // Share the budget between exploration and refinement. Reserve enough calls to bisect the
    // remaining grid even when an estimate fails without narrowing it.
    let (mut led, mut tried) = (0, 0);
    let mut failed_hint = false;
    let last = u32::try_from(budget.saturating_sub(1)).unwrap_or(u32::MAX);
    while hi - lo > 1 && tried < budget {
        let cap = 2u64.saturating_pow(last.saturating_sub(u32::try_from(tried).unwrap_or(u32::MAX)));
        let guided = if led < 6 && hi - lo <= cap && (best.is_some() || !failed_hint) {
            match next_hint.take().filter(|h| lo < *h && *h < hi && !attempted.contains(h)) {
                Some(h) => Some((h, true)),
                None => climb.map(|step| (lo.saturating_add(step).min(hi - 1), false)),
            }
        } else {
            None
        };
        let (n, from_hint) = match guided {
            Some(g) => {
                led += 1;
                g
            }
            None => {
                let n = if best.is_some() || tried == 0 {
                    lo + (hi - lo) / 2
                } else {
                    // floor(hi / sqrt(2)) places a probe between each pair of halving
                    // levels using exact integer arithmetic. Either outcome leaves at
                    // most `cap` grid intervals for the remaining calls to bisect.
                    (hi.saturating_mul(hi) / 2).isqrt().min(cap)
                };
                (n, false)
            }
        };
        let was_guided = guided.is_some();
        if !attempted.insert(n) {
            // A previously refused estimate can also be an ordinary probe. Its refusal
            // already supplies this bound; rebuilding the same candidate adds no evidence.
            hi = n;
            climb = None;
            continue;
        }
        // Stopped by its watch (the user or an agent cancelled the evaluation): no further
        // candidate, and no smaller size than the full search finds.
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("the search for the largest size that fits"));
        }
        tried += 1;
        // A candidate fits only as a body the kernel's check accepts: each is checked as it is built,
        // whatever the evaluation's validation mode (`crate::validation`).
        let outcome = crate::validation::validating(crate::Validation::EachStep, || blend(n as f64 * q)).0;
        // Cancelled while the candidate ran: its failure says nothing of its size.
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("the search for the largest size that fits"));
        }
        match outcome {
            Ok(b) => {
                let step = n - lo;
                lo = n;
                best = Some(b);
                // Estimates below the working band failed without narrowing exploration.
                // Only refusals above this validated success bound its upward refinement.
                hi = attempted.range(n.saturating_add(1)..).next().copied().unwrap_or(hi).min(hi);
                // Climb from a built estimate, doubling the step each time one builds.
                climb = if from_hint {
                    Some(1)
                } else if was_guided {
                    Some(step.saturating_mul(2))
                } else {
                    None
                };
            }
            Err(e) if matches!(e.peeled(), KernelError::TooLarge(_)) || e.failed_or_refused() => {
                // The initial midpoint can fail below a working band. Keep the upper
                // interval for exploration, as with an unvalidated estimate. Its width
                // fits in 14 bits, within the remaining calls' initial cap of 2^21.
                if best.is_some() || (!from_hint && tried > 1) {
                    hi = n;
                } else if from_hint {
                    // A failed estimate is not evidence for another estimate chain.
                    // Resume exploring the grid until there is a validated bracket.
                    failed_hint = true;
                }
                climb = None;
                if let KernelError::TooLarge(why) = e.peeled() {
                    next_hint = named_fit(why).and_then(|est| lead(est, n as f64 * q));
                    same_cause.1 = 0;
                } else {
                    let cause = cause_words(&e);
                    same_cause = if same_cause.0 == cause { (cause, same_cause.1 + 1) } else { (cause, 1) };
                }
                if smallest_refused.as_ref().is_none_or(|(at, _)| n as f64 * q < *at) {
                    smallest_refused = Some((n as f64 * q, e));
                }
                if best.is_none() && same_cause.1 >= SAME_FAILURES {
                    break;
                }
            }
            // Not a size the blend could not take: bad input, or the kernel's own fault.
            Err(e) => return Err(e),
        }
    }
    let found = best.map(|b| (lo as f64 * q, b));
    let smallest_refused = if found.is_some() { None } else { smallest_refused };
    Ok(FitSearch { found, smallest_refused, tried })
}

/// [`fillet_max`] for each group of the edges that may limit each other's radius (sharing a
/// face or a vertex, directly or through other edges in the group), so a round that fits isn't
/// reduced for a tight edge elsewhere. The radius per edge (in `edges`' order) and the result,
/// `Ok(None)` when no radius fits. One radius for all (as [`fillet_max`]) when the groups,
/// each reduced to fit, are too large together, or there are too many to search (each search is
/// up to 22 fillets, and this runs in the live preview). A group that fails as an operation at
/// `radius` is searched as one refused as too large is; any other failure is the error. `hint`: the largest radius the refusal of `radius` for all the edges named
/// ([`named_fit`]), tried first when they are searched together, as [`fillet_max_why`] takes it
/// (T-5606: without it the search bisects from half the radius, each size refused above the
/// largest that fits costing a whole blend).
pub fn fillet_max_each(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn, hint: Option<f64>) -> Result<Option<(Vec<f64>, Body)>> {
    let _span = solidcraft_profile::span("kernel", "fillet_max_each");
    const MAX_GROUPS: usize = 8;
    const MAX_SEARCHES: usize = 2;
    let one =
        || -> Result<Option<(Vec<f64>, Body)>> { Ok(fillet_max_why(body, edges, radius, turn, hint)?.found.map(|(r, b)| (vec![r; edges.len()], b))) };
    let Some(groups) = interacting_groups(body, edges).filter(|g| g.len() > 1 && g.len() <= MAX_GROUPS) else { return one() };
    let mut radii = vec![radius; edges.len()];
    let mut searches = 0;
    for g in &groups {
        let pts: Vec<Vec3> = g.iter().filter_map(|i| edges.get(*i).copied()).collect();
        let (tried, at) = crate::failure::location::set_apart(fillet_turning(body, &pts, radius, turn));
        let r = match tried {
            Ok(_) => continue,
            Err(e) if permits_another_size(&e) && searches < MAX_SEARCHES => {
                searches += 1;
                let named = if let KernelError::TooLarge(why) = e.peeled() { named_fit(why) } else { None };
                match fillet_max_why(body, &pts, radius, turn, named)?.found {
                    Some((r, _)) => r,
                    None => return one(),
                }
            }
            Err(e) if permits_another_size(&e) => return one(),
            Err(e) => return crate::failure::location::placed_again(Err(e), at),
        };
        for i in g {
            if let Some(x) = radii.get_mut(*i) {
                *x = r;
            }
        }
    }
    let (each, at) = crate::failure::location::set_apart(fillet_each(body, edges, &radii, turn));
    match each {
        Ok(b) => Ok(Some((radii, b))),
        Err(e) if permits_another_size(&e) => one(),
        Err(e) => crate::failure::location::placed_again(Err(e), at),
    }
}

/// Whether a blend that failed with `e` may build at another size: it was refused as too large, or
/// failed as an operation. Bad input, a stop and the kernel's own faults say nothing of the size.
fn permits_another_size(e: &KernelError) -> bool {
    matches!(e.peeled(), KernelError::TooLarge(_)) || e.failed_or_refused()
}

/// The fillet of each edge at its own radius (`radii` in `edges`' order), all in one scx
/// blend.
pub fn fillet_each(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_each");
    if radii.len() != edges.len() {
        return Err(KernelError::Invalid("one radius per edge".into()));
    }
    if let Some(r) = radii.first().filter(|r| radii.iter().all(|x| x.to_bits() == r.to_bits())) {
        return fillet_turning(body, edges, *r, turn);
    }
    body.require_brep("fillet")?;
    crate::scx::ops::blend::fillet_each(body, edges, radii, turn).and_then(|b| closed(body, b))
}

/// The edges a blend picks at `pts` (each point's nearest edge), in groups whose rounds may meet:
/// edges that share a face or a vertex, directly or through other picked edges. Indices into
/// `pts`, each in exactly one group. Edges in different groups touch no common face or vertex, so
/// one blend of all of them changes each group's faces as a blend of that group alone does (a
/// pattern's copies of a round are blended together on this, #27889). `None` when a point has no
/// edge near it or the body is not a B-rep.
pub fn blend_edge_groups(body: &Body, pts: &[Vec3]) -> Option<Vec<Vec<usize>>> {
    interacting_groups(body, pts)
}

/// The points' edges (each the edge a blend's pick there takes) grouped where they share a face
/// or a vertex, directly or through other points' edges: indices into `pts`. `None` when a point
/// has no edge near it.
fn interacting_groups(body: &Body, pts: &[Vec3]) -> Option<Vec<Vec<usize>>> {
    let rec = Faces::of(body).ok()?;
    let (picked, _) = crate::scx::ops::blend::picked_edges(body, pts).ok()?;
    // What each point's edge touches: its faces and its ends.
    let mut groups: Vec<(BTreeSet<u32>, BTreeSet<u32>, Vec<usize>)> = Vec::new();
    for (i, idx) in picked.into_iter().enumerate() {
        let mut faces = rec.faces_of(idx);
        let mut ends: BTreeSet<u32> = rec.edge_vertices(idx)?.into_iter().collect();
        let mut members = vec![i];
        // Join every group touching one of these faces or ends.
        let (meet, rest): (Vec<_>, Vec<_>) = groups.into_iter().partition(|(fs, vs, _)| !fs.is_disjoint(&faces) || !vs.is_disjoint(&ends));
        for (fs, vs, ms) in meet {
            faces.extend(fs);
            ends.extend(vs);
            members.extend(ms);
        }
        groups = rest;
        groups.push((faces, ends, members));
    }
    Some(
        groups
            .into_iter()
            .map(|(_, _, mut ms)| {
                ms.sort_unstable();
                ms
            })
            .collect(),
    )
}

/// Equal-distance chamfer of the edges nearest to the given points, `distance` back along each
/// face, neighbouring chamfers meeting in a mitre.
pub fn chamfer(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "chamfer");
    body.require_brep("chamfer")?;
    if !crate::checks::blend_size_ok(distance) {
        return Err(crate::checks::blend_size_refusal(distance, "chamfer size", "chamfer size must be positive"));
    }
    if edges.is_empty() || edges.len() > MAX_BLEND_EDGES {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges")));
    }
    crate::scx::ops::blend::chamfer(body, edges, distance)
}

/// A tangent conic fillet with a setback on each adjacent face.
pub fn fillet_two_distances(body: &Body, edges: &[Vec3], distances: [f64; 2], flip: bool) -> Result<Body> {
    body.require_brep("fillet")?;
    if let Some(bad) = distances.into_iter().find(|d| !crate::checks::blend_size_ok(*d)) {
        return Err(crate::checks::blend_size_refusal(bad, "fillet distances", "fillet distances must be positive"));
    }
    if edges.is_empty() || edges.len() > MAX_BLEND_EDGES {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges")));
    }
    crate::scx::ops::blend::fillet_two_distances(body, edges, distances, flip)
}

/// For a two-sided chamfer of `seams` (each its edges, by a point on each) of a surface body
/// sewn from two (by [`crate::stitch`], whose history it carries), all chamfered together with
/// `first` as [`chamfer_sides`] builds them: the first seam across more than one face of either
/// body whose first distance would run along one body at some of its edges and along the other
/// at the rest, by its index in `seams`; `None` when each such seam keeps one. A seam between one
/// face of each body is never asked: it keeps the side each of its edges takes, so a body of two
/// faces (one surface each) is `None` before anything else is read. The face each edge takes its
/// first distance along is the one the chamfer takes (the one leaning most along up, down with
/// `flip`: `scx_blend::edge_faces_along`; or the one `first` names, [`first_faces`]), and its body
/// the stitch operand the history gives it.
///
/// # Errors
/// Only where a seam crosses more than two faces: its points do not each take their own edge, the
/// kernel cannot tell the faces or the history does not say which body a face was sewn from
/// (invalid input), or, along up, the edge's two faces lean alike, which the scx adapter does not order yet
/// (unported, as the chamfer itself).
pub fn sewn_seam_changing_chamfer_side(sewn: &Body, seams: &[Vec<Vec3>], first: impl Into<FirstFace>) -> Result<Option<usize>> {
    let first = first.into();
    sewn.require_brep("chamfer sides")?;
    // One face of each surface, as before #32028: nothing to ask, the old result kept.
    if sewn.face_count() <= 2 {
        return Ok(None);
    }
    let untold = || KernelError::Invalid("the chamfer's reference surface could not be told along a seam across several faces".into());
    let picks: Vec<Vec3> = seams.concat();
    let (picked, _) = crate::scx::ops::blend::picked_edges(sewn, &picks).map_err(|_| untold())?;
    if picked.len() != picks.len() {
        return Err(untold());
    }
    // The seams across more than one face of either body, each with its edges; the rest keep
    // each edge's own side.
    let topology = sewn.topology();
    let mut asked: Vec<(usize, &[usize])> = Vec::new();
    let mut at = 0;
    for (k, seam) in seams.iter().enumerate() {
        let these = picked.get(at..at + seam.len()).ok_or_else(untold)?;
        at += seam.len();
        let faces: BTreeSet<usize> = these.iter().flat_map(|&e| topology.edge_faces(e)).collect();
        if faces.len() > 2 {
            asked.push((k, these));
        }
    }
    if asked.is_empty() {
        return Ok(None);
    }
    // The face each edge of the asked seams takes, where `first` names one of its own.
    let mut once: Vec<usize> = Vec::new();
    for &e in asked.iter().flat_map(|(_, these)| these.iter()) {
        if !once.contains(&e) {
            once.push(e);
        }
    }
    let named = if of_its_own(first) { Some(first_faces(sewn, &once, first).ok_or_else(untold)?) } else { None };
    let brep = sewn.scx()?;
    let up = to_scx(looking(first));
    // The stitch operand of the face edge `e` takes its first distance along.
    let side = |e: usize| -> Result<usize> {
        if let Some(faces) = &named {
            let face = once.iter().position(|&g| g == e).and_then(|i| faces.get(i)).copied().ok_or_else(untold)?;
            return sewn_from(sewn, face).map(|(operand, _)| operand).ok_or_else(untold);
        }
        let id = sewn.edge_id(e)?;
        let [(f0, l0), (f1, l1)] = crate::scx::with_cx(|cx| {
            let mut budget = cx.budget();
            scx_blend::edge_faces_along(brep, id, up, &mut budget, cx.stop)
        })
        .map_err(|_| untold())?;
        if (l1 - l0).abs() <= scx_blend::SIDES_LEAN_APART {
            return Err(KernelError::from(crate::scx::gaps::unported(
                crate::scx::gaps::Gap::ChamferSides,
                "scx adapter: a seam's edge has two faces that lean alike along the chooser's direction",
            )));
        }
        let face = sewn.face_index(if l1 > l0 { f1 } else { f0 }).ok_or_else(untold)?;
        sewn_from(sewn, face).map(|(operand, _)| operand).ok_or_else(untold)
    };
    for (k, these) in asked {
        let sides = these.iter().map(|&e| side(e)).collect::<Result<Vec<usize>>>()?;
        if sides.iter().any(|s| Some(s) != sides.first()) {
            return Ok(Some(k));
        }
    }
    Ok(None)
}

pub use solidcraft_kernel_api::{ChamferSide, FirstFace};

/// A chamfer with different setbacks on the two faces of each edge: `d1` along the first face
/// (the one facing up most, the other with `flip`; or the one `first` names: the one facing most
/// along its direction, or the one sewn from its surface), the second side by distance or angle.
pub fn chamfer_sides(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: impl Into<FirstFace>) -> Result<Body> {
    let first = first.into();
    let _span = solidcraft_profile::span("kernel", "chamfer_sides");
    body.require_brep("chamfer")?;
    // Each refusal names the size that is wrong: a second distance of 0 is not an angle.
    if !crate::checks::blend_size_ok(d1) {
        return Err(crate::checks::blend_size_refusal(d1, "chamfer size", "chamfer size must be positive"));
    }
    match side {
        ChamferSide::Distance(d) if !crate::checks::blend_size_ok(d) => {
            return Err(crate::checks::blend_size_refusal(d, "the chamfer's second distance", "the chamfer's second distance must be positive"));
        }
        ChamferSide::Angle(a) if !(a.is_finite() && a > 1e-3 && a < std::f64::consts::PI - 1e-3) => {
            return Err(KernelError::Invalid("the chamfer angle must be more than 0° and less than 180°".into()));
        }
        _ => {}
    }
    if edges.is_empty() || edges.len() > MAX_BLEND_EDGES {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges")));
    }
    if !of_its_own(first) {
        return match directions_by_up(body, edges, first.flip, false) {
            Some(firsts) => crate::scx::ops::blend::chamfer_sides_each_along(body, edges, d1, side, &firsts),
            None => crate::scx::ops::blend::chamfer_sides(body, edges, d1, side, first.flip),
        };
    }
    match first_directions(body, edges, first) {
        Some(firsts) => crate::scx::ops::blend::chamfer_sides_each_along(body, edges, d1, side, &firsts),
        // Never by up instead: that could be the other surface.
        None if first.sewn_from.is_some() => {
            Err(KernelError::Invalid("which surface the chamfer's first distance is along cannot be told at an edge of the seam".into()))
        }
        None => crate::scx::ops::blend::chamfer_sides_along(body, edges, d1, side, looking(first)),
    }
}

/// Whether `first` names a direction or a surface of its own, not the body's up.
fn of_its_own(first: FirstFace) -> bool {
    first.along.is_some() || first.sewn_from.is_some()
}

/// The direction the face `first` names looks along most: up, (0, 0, 1), or the one it gives,
/// turned round with `flip`.
fn looking(first: FirstFace) -> Vec3 {
    let way = if first.flip { -1.0 } else { 1.0 };
    first.along.map_or(Vec3::new(0.0, 0.0, way), |d| Vec3::new(way * d.x, way * d.y, way * d.z))
}

/// Edge `e`'s two faces, by index, each with how far it leans along `dir`
/// (`scx_blend::edge_faces_along`); `None` where they cannot be told.
fn leans_along(body: &Body, e: usize, dir: Vec3) -> Option<[(usize, f64); 2]> {
    let (id, brep) = (body.edge_id(e).ok()?, body.scx().ok()?);
    let [(f0, l0), (f1, l1)] = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_blend::edge_faces_along(brep, id, to_scx(dir), &mut budget, cx.stop)
    })
    .ok()?;
    Some([(body.face_index(f0)?, l0), (body.face_index(f1)?, l1)])
}

/// The face of each of `once` (distinct edges of `body`) that takes the first distance of a
/// two-sided chamfer whose `first` names a direction or a surface: the one that looks most along
/// the direction, or the one sewn from the surface; the other one with `flip`. Along a direction,
/// faces that lean alike but for rounding ([`LEANS_APART`]) are a tie, which the surfaces set
/// ([`ties_by_surface`]). `None` where the kernel, or the stitch's history, cannot tell.
fn first_faces(body: &Body, once: &[usize], first: FirstFace) -> Option<Vec<usize>> {
    let along = looking(FirstFace { flip: false, ..first });
    let mut sides = Vec::with_capacity(once.len());
    for &e in once {
        sides.push(leans_along(body, e, along)?);
    }
    let firsts: Vec<usize> = match first.sewn_from {
        Some(surface) => {
            let takes = |face: usize| sewn_from(body, face).map(|(operand, _)| operand == surface);
            sides
                .iter()
                .map(|&[(f, _), (g, _)]| match (takes(f)?, takes(g)?) {
                    (true, false) => Some(f),
                    (false, true) => Some(g),
                    _ => None,
                })
                .collect::<Option<_>>()?
        }
        None => ties_by_surface(body, once, &sides),
    };
    if !first.flip {
        return Some(firsts);
    }
    Some(firsts.iter().zip(&sides).map(|(&face, &[(f, _), (g, _)])| if face == f { g } else { f }).collect())
}

/// The body `face` was sewn from (the stitch's operand) and its face there, by `body`'s history.
pub(crate) fn sewn_from(body: &Body, face: usize) -> Option<(usize, usize)> {
    body.history()?.faces.get(face)?.origins.iter().find_map(|o| match o {
        crate::history::FaceOrigin::Face { operand, face } => Some((*operand, *face)),
        _ => None,
    })
}

/// The face of each of `once` that leans more, from `sides` (each edge's two faces and their
/// leans), with every tie set by the surfaces `body` is sewn from: the kernel's own choice goes
/// with the way the seam's edge runs, and so with how the surfaces were drawn (#38421). The
/// surface sewn first takes it, but where every edge of the same seam that is no tie has the
/// other, that one does, so a tie never makes a seam change sides.
///
/// The surface a face is of is the operand the stitch had it as ([`sewn_from`]). With no history to
/// say it, the faces' order on `body` sets a tie.
fn ties_by_surface(body: &Body, once: &[usize], sides: &[[(usize, f64); 2]]) -> Vec<usize> {
    let from = |face: usize| sewn_from(body, face).unwrap_or((0, face));
    let topology = body.topology();
    // Each edge's two faces, the first surface's first; whether the second leans more (`None`: a
    // tie); and the edges in the seam it is of, joined at their vertices.
    let ordered: Vec<([usize; 2], Option<bool>)> = sides
        .iter()
        .map(|&[(f, l), (g, m)]| {
            let second = ((m - l).abs() > LEANS_APART).then_some(m > l);
            if from(g) < from(f) { ([g, f], second.map(|s| !s)) } else { ([f, g], second) }
        })
        .collect();
    let mut seam: Vec<usize> = (0..once.len()).collect();
    let mut at: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for (i, &e) in once.iter().enumerate() {
        for v in topology.edge_vertices(e).into_iter().flatten() {
            let Some(&j) = at.get(&(v as usize)) else {
                at.insert(v as usize, i);
                continue;
            };
            let (Some(&own), Some(&other)) = (seam.get(i), seam.get(j)) else { continue };
            for s in &mut seam {
                if *s == own {
                    *s = other;
                }
            }
        }
    }
    let led = |of: usize| -> BTreeSet<bool> { seam.iter().zip(&ordered).filter(|(s, _)| **s == of).filter_map(|(_, (_, second))| *second).collect() };
    ordered.iter().zip(&seam).map(|(&([one, two], second), &s)| if second.unwrap_or_else(|| led(s).iter().eq([&true])) { two } else { one }).collect()
}

/// The direction each of `edges` is chamfered along by [`chamfer_sides`] on `body` where `first`
/// names a direction or a surface: its first face's own normal ([`first_faces`],
/// [`face_singled_out`]), so that each takes its first distance along that face on any body, one
/// with faces carried on too, whose faces may be listed in another order. Two picks of one edge
/// take one direction. `None` where the faces cannot be told (a mesh body, picks that find no
/// edge, a face its normal does not single out).
fn first_directions(body: &Body, edges: &[Vec3], first: FirstFace) -> Option<Vec<Vec3>> {
    let (picked, _) = crate::scx::ops::blend::picked_edges(body, edges).ok()?;
    let mut once: Vec<usize> = Vec::with_capacity(picked.len());
    for &e in &picked {
        if !once.contains(&e) {
            once.push(e);
        }
    }
    let faces = first_faces(body, &once, first)?;
    let firsts: Vec<Vec3> = once.iter().zip(&faces).map(|(&e, &face)| face_singled_out(body, e, face)).collect::<Option<_>>()?;
    picked.iter().map(|e| once.iter().position(|g| g == e).and_then(|i| firsts.get(i).copied())).collect()
}

/// The direction each of `edges` is chamfered along by [`chamfer_sides`] on `body` where no
/// direction or surface is named: up, (0, 0, 1), or down with `flip`, where that alone finds the
/// edge's first face, and the face's own normal ([`face_singled_out`]) where it does not. Up does
/// not tell the two faces of an upright edge apart: a tie takes the first face of the edge run
/// upward ([`runs_down`], decision 195), kept on one side along a tangent chain and across a face
/// that tied edges share (`scx_blend::sides_kept_along_chains`, #24995, #25844), and with `flip`
/// the edge's other face, so `flip` swaps the two distances there too.
///
/// With `normals`, every edge is asked along its face's normal. `None` where up (down) finds every
/// face and `normals` is off, and where the faces cannot be told (a mesh body, picks that do not
/// each take an edge, a face its normal does not single out with `normals`).
fn directions_by_up(body: &Body, edges: &[Vec3], flip: bool, normals: bool) -> Option<Vec<Vec3>> {
    let (picked, _) = crate::scx::ops::blend::picked_edges(body, edges).ok()?;
    if picked.len() != edges.len() {
        return None;
    }
    let mut once: Vec<usize> = Vec::with_capacity(picked.len());
    for &e in &picked {
        if !once.contains(&e) {
            once.push(e);
        }
    }
    let brep = body.scx().ok()?;
    let mut leans: Vec<(EdgeId, [(FaceId, f64); 2])> = Vec::with_capacity(once.len());
    // The face up alone finds for each edge: a tie's first face as the edge runs on the body.
    let mut by_up: Vec<FaceId> = Vec::with_capacity(once.len());
    for &e in &once {
        let id = body.edge_id(e).ok()?;
        let [(f0, l0), (f1, l1)] = crate::scx::with_cx(|cx| {
            let mut budget = cx.budget();
            scx_blend::edge_faces_along(brep, id, to_scx(Vec3::new(0.0, 0.0, 1.0)), &mut budget, cx.stop)
        })
        .ok()?;
        // Alike but for rounding is a tie, as where the chamfer itself chooses.
        let apart = (l1 - l0).abs() > LEANS_APART;
        by_up.push(if apart && l1 > l0 { f1 } else { f0 });
        leans.push((
            id,
            match apart {
                true => [(f0, l0), (f1, l1)],
                false if runs_down(brep, id) => [(f1, l0), (f0, l0)],
                false => [(f0, l0), (f1, l0)],
            },
        ));
    }
    let kept = scx_blend::sides_kept_along_chains(brep, &leans).ok()?;
    let up = Vec3::new(0.0, 0.0, if flip { -1.0 } else { 1.0 });
    let mut by_up_alone = true;
    let mut firsts = Vec::with_capacity(once.len());
    for (((&e, &(_, [(f0, l0), (f1, l1)])), &unflipped), &leaning) in once.iter().zip(&leans).zip(&kept).zip(&by_up) {
        if !normals && unflipped == leaning && !(flip && l0 == l1) {
            firsts.push(up);
            continue;
        }
        let other = if unflipped == f0 { f1 } else { f0 };
        let face = if flip { other } else { unflipped };
        match body.face_index(face).and_then(|face| face_singled_out(body, e, face)) {
            Some(n) => {
                by_up_alone = false;
                firsts.push(n);
            }
            None if !normals => firsts.push(up),
            None => return None,
        }
    }
    if by_up_alone && !normals {
        return None;
    }
    picked.iter().map(|e| once.iter().position(|g| g == e).and_then(|i| firsts.get(i).copied())).collect()
}

/// Whether the edge `e` of `brep` ends lower than it starts. Which way an edge runs is how the body
/// was made, and turned round its two faces change places (`scx_blend::edge_faces_along`: the first
/// is the one whose loop, seen from outside, runs against the edge). A tie is settled as if the
/// edge ran up, as solidcore's upright edges do, so the same shape gives the same chamfer however
/// it was made. A level edge keeps the way it runs.
fn runs_down(brep: &scx_brep::Brep, e: EdgeId) -> bool {
    brep.edge(e).is_some_and(|e| e.start().point().z > e.end().point().z + solidcraft_geom::LINEAR_TOL)
}

/// The outward unit normal of `face`, one of the two faces of the edge `e`, at the middle of the
/// edge, where that face leans clearly more along it than the other ([`LEANS_APART`]), so that a
/// chamfer asked along it takes that face on any body; `None` otherwise and where it cannot be told.
fn face_singled_out(body: &Body, e: usize, face: usize) -> Option<Vec3> {
    let middle = crate::curvature_comb::edge_middle(body, e).ok()??;
    let n = body.face_normal_at(face, middle).ok()??;
    let [(f, a), (g, b)] = leans_along(body, e, n)?;
    let (mine, other) = if f == face {
        (a, b)
    } else if g == face {
        (b, a)
    } else {
        return None;
    };
    (mine - other > LEANS_APART).then_some(n)
}

/// [`chamfer`], and where scx refuses the equal chamfer of a single edge as too large or fails
/// it as an operation, the concave chamfer whose contact line runs off the flat face it rolls on,
/// built by carrying that face on ([`concave_overflow_round`]) as [`fillet_removing`] builds such
/// a round; where scx refuses several edges together, the picks whose chamfer carries a face on
/// are chamfered one at a time, after the others ([`lone_blends_in_turn`]), as the rounds are;
/// where none of that applies, scx's error. The search for the largest chamfer that
/// fits ([`chamfer_max_why`]) uses [`chamfer`], without it. The two-distance and
/// distance-and-angle forms are carried on by [`chamfer_sides_carrying_face`].
pub fn chamfer_carrying_face(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    match chamfer_in_one_go(body, edges, distance) {
        Err(e) if edges.len() > 1 && may_carry(&e) => or_refused(e, || {
            let built = lone_blends_in_turn(body, edges, distance, |out, at, stands_for| {
                let next = chamfer_in_one_go(out, at, distance)?;
                if let [i] = stands_for
                    && let Some(&pick) = edges.get(*i)
                {
                    apart_from_the_others([body, &chamfer_in_one_go(body, &[pick], distance)?], [out, &next])?;
                }
                Ok((next, Vec::new()))
            })?;
            Ok(built.map(|(b, _)| b))
        }),
        out => out,
    }
}

/// Whether scx refused a chamfer in a way carrying its face on may cure: as too large, or, just
/// past the largest that fits, failed as an operation; the error kinds say no more than that.
fn may_carry(e: &KernelError) -> bool {
    matches!(e.peeled(), KernelError::TooLarge(_)) || e.failed_or_refused()
}

/// Whether a chamfer built in turn ([`lone_blends_in_turn`]) is the chamfer it is alone: it
/// changes the volume of the body the others left (`in_turn`, before and after it) by what it
/// changes that of the body picked on (`alone`, the same). Where another chamfer took part of the
/// face it runs up (a wall's foot and rim, whose legs together are longer than the wall), it is
/// cut off there, and the part would depend on which came first: refused, so that scx's refusal
/// of the picks together stands.
fn apart_from_the_others(alone: [&Body; 2], in_turn: [&Body; 2]) -> Result<()> {
    let change = |[before, after]: [&Body; 2]| -> Result<(f64, f64)> {
        let before = crate::measure(before)?.volume;
        Ok((crate::measure(after)?.volume - before, before.abs()))
    };
    let ((alone, size), (in_turn, _)) = (change(alone)?, change(in_turn)?);
    // Of the chamfer's own volume, so that a large part does not hide a cut; the body's share is
    // what rounding leaves in the difference of two such volumes.
    if (alone - in_turn).abs() <= 1e-6 * alone.abs() + 1e-12 * size {
        return Ok(());
    }
    Err(KernelError::Failed("a chamfer built after the others is cut off by one of them".into()))
}

/// [`chamfer_carrying_face`] in one go: scx's chamfers of `edges`, or where it refuses them, what
/// carries them on past their faces.
fn chamfer_in_one_go(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    match chamfer(body, edges, distance) {
        Err(e) if may_carry(&e) => {
            if let [pick] = edges
                && let Some(b) = concave_overflow_round(body, *pick, distance, |carried| chamfer(carried, &[*pick], distance))?
            {
                return Ok(b);
            }
            // (#2695) a concave chamfer whose leg stands proud of the outside surface past the
            // walls' rims, clipped there.
            filled_past_rim(body, edges, distance, |carried| chamfer(carried, edges, distance))?.ok_or(e)
        }
        plain => plain,
    }
}

/// [`chamfer_sides`], and where scx refuses the chamfer of a single edge (by two distances, or
/// by a distance and an angle) as too large or fails it as an operation, the concave chamfer
/// whose contact line runs off the flat face it rolls on, built by carrying that face on
/// ([`concave_overflow_round`]) as [`chamfer_carrying_face`] builds the equal one, and several
/// edges refused together in turn as it builds those; where that does not apply, scx's error.
///
/// The first distance stays along the face scx gives it on the body itself
/// ([`directions_by_up`]), and the angle is from that face: the body with the face carried on
/// is another body, whose edge may list its two faces the other way round, so there the chamfer
/// is asked along that face's normal, which only that face leans along.
pub fn chamfer_sides_carrying_face(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: impl Into<FirstFace>) -> Result<Body> {
    let first = first.into();
    let refused = match chamfer_sides(body, edges, d1, side, first) {
        Err(e) if may_carry(&e) => e,
        plain => return plain,
    };
    // Each step is on another body than the one before, so each edge keeps the first face it has
    // on `body`, by that face's normal there. Deliberate: where it cannot be told, scx's refusal
    // stands.
    let firsts: Option<Vec<Vec3>> =
        if of_its_own(first) { first_directions(body, edges, first) } else { directions_by_up(body, edges, first.flip, true) };
    let Some(firsts) = firsts else { return Err(refused) };
    match chamfer_sides_carried(refused, body, edges, d1, side, &firsts) {
        Err(e) if edges.len() > 1 && may_carry(&e) => or_refused(e, || {
            let built = lone_blends_in_turn(body, edges, chamfer_reach(d1, side), |out, at, stands_for| {
                let along: Vec<Vec3> = stands_for.iter().filter_map(|&i| firsts.get(i).copied()).collect();
                let next = chamfer_sides_each_carrying(out, at, d1, side, &along)?;
                if let [i] = stands_for
                    && let Some(&pick) = edges.get(*i)
                {
                    apart_from_the_others([body, &chamfer_sides_each_carrying(body, &[pick], d1, side, &along)?], [out, &next])?;
                }
                Ok((next, Vec::new()))
            })?;
            Ok(built.map(|(b, _)| b))
        }),
        out => out,
    }
}

/// How far a chamfer of `d1` and `side` reaches from its edge, for the faces it is carried on by.
///
/// The reach sizes only the slab the flat face is carried on as (four times the body's size and
/// the reach, each way from the edge). By an angle the second side's contact may lie further than
/// any multiple of the first distance: where it lies past the slab, the chamfer runs off the
/// slab's square end as it ran off the face, scx refuses it on the carried body too, and its
/// refusal stands.
fn chamfer_reach(d1: f64, side: ChamferSide) -> f64 {
    match side {
        ChamferSide::Distance(d2) => d1.max(d2),
        ChamferSide::Angle(_) => d1,
    }
}

/// A step of [`chamfer_sides_carrying_face`]'s turns: the chamfers of `edges`, `d1` along the face
/// of each that leans along its `firsts`, carried on where scx refuses them
/// ([`chamfer_sides_carried`]).
fn chamfer_sides_each_carrying(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, firsts: &[Vec3]) -> Result<Body> {
    match crate::scx::ops::blend::chamfer_sides_each_along(body, edges, d1, side, firsts) {
        Err(e) if may_carry(&e) => chamfer_sides_carried(e, body, edges, d1, side, firsts),
        plain => plain,
    }
}

/// The chamfers of `edges` scx refused with `refused`, `d1` along the face of each that leans
/// along its `firsts`: a single one carried on past its flat face ([`concave_overflow_round`]),
/// several, or a single one all round a pocket's floor, filled past the walls' rims
/// ([`filled_past_rim`]); `refused` where that does not apply.
fn chamfer_sides_carried(refused: KernelError, body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, firsts: &[Vec3]) -> Result<Body> {
    let chamfered = |on: &Body| crate::scx::ops::blend::chamfer_sides_each_along(on, edges, d1, side, firsts);
    let reach = chamfer_reach(d1, side);
    match edges {
        [pick] => or_refused(refused, || match concave_overflow_round(body, *pick, reach, chamfered)? {
            Some(built) => Ok(Some(built)),
            None => filled_past_rim(body, edges, reach, chamfered),
        }),
        _ => or_refused(refused, || filled_past_rim(body, edges, reach, chamfered)),
    }
}

/// How far apart two leans (each a unit normal's component along a unit direction) must be for
/// the face that leans more to be taken as told: far above the rounding of a normal, so that the
/// same face leans more on every copy of the body.
const LEANS_APART: f64 = scx_blend::SIDES_LEAN_APART;

/// Whether the second of an edge's two faces takes a two-sided chamfer's first distance, from
/// how far each leans along the chooser's direction: the second only where it leans more, so the
/// first where they lean alike. `None` where the leans differ by less than [`LEANS_APART`]:
/// rounding decides there, and a copy of the body need not round as the copy asked here.
#[cfg(test)]
fn second_face_first(l0: f64, l1: f64) -> Option<bool> {
    (l0 == l1 || (l1 - l0).abs() > LEANS_APART).then_some(l1 > l0)
}

/// The outward unit normal, at the middle of the edge `pick` takes, of the face [`chamfer_sides`]
/// gives its first distance on `body` ([`directions_by_up`], for this edge alone).
///
/// `None` where the edge, its faces or the choice cannot be told (a mesh body, an edge not
/// between two faces, leans that rounding decides), and where the two faces do not lean clearly
/// apart along that normal ([`LEANS_APART`]), so that it would not single the face out. Where
/// `first` names a direction or a surface, the face is [`first_directions`]'s.
#[cfg(test)]
fn first_face_normal(body: &Body, pick: Vec3, first: impl Into<FirstFace>) -> Option<Vec3> {
    let first = first.into();
    if of_its_own(first) {
        return first_directions(body, &[pick], first)?.first().copied();
    }
    let (picked, _) = crate::scx::ops::blend::picked_edges(body, &[pick]).ok()?;
    let [e] = picked.as_slice() else { return None };
    let [(f0, l0), (f1, l1)] = leans_along(body, *e, Vec3::new(0.0, 0.0, 1.0))?;
    if f0 == f1 {
        return None;
    }
    second_face_first(l0, l1)?;
    directions_by_up(body, &[pick], first.flip, true)?.first().copied()
}

/// The edge each pick takes, as a blend takes it (an index in the body's edge order, the order
/// of its mesh's edges): the nearest, and at a vertex where a seam or a smooth join meets a sharp
/// edge (a cylinder's seam at its rim), the sharp edge. Picks that find no edge are refused.
pub fn blend_edges(body: &Body, picks: &[Vec3]) -> Result<Vec<usize>> {
    crate::scx::ops::blend::picked_edges(body, picks).map(|(edges, _)| edges)
}

/// Whether each pick takes a smooth edge, as a blend takes it ([`blend_edges`]): its faces meet
/// tangentially all along it, so a blend of it is refused (there is nothing to round).
pub fn smooth_picks(body: &Body, picks: &[Vec3]) -> Result<Vec<bool>> {
    let (edges, _) = crate::scx::ops::blend::picked_edges(body, picks)?;
    let rec = Faces::of(body)?;
    edges.into_iter().map(|e| smooth_join(&rec, e)).collect()
}

/// The picked edges' tangent chains, for a blend that is to run along them: `picks` (each the
/// nearest edge of `body` to it), then a point on every other edge that continues one of them
/// tangentially (within 2°, [`solidcraft_geom::TANGENT_CHAIN`], at a shared vertex), until no more do. Each pick takes its edge as a
/// blend does (a pick at a vertex where a seam meets a rim takes the rim). An edge only one face
/// uses ends a chain, and so do a seam and a smooth edge (its two faces meet tangentially, within
/// 0.5°, all along it): they have no corner to round. A chain does not run on into an edge of the
/// other convexity (a boss's concave base running on tangentially as the convex rim of its
/// overhang): a round cannot pass from one side of the faces to the other, so it ends at that
/// vertex.
/// Picks that find no edge are refused.
pub fn tangent_chain(body: &Body, picks: &[Vec3]) -> Result<Vec<Vec3>> {
    tangent_chain_sampled(body, picks).map(|(points, _)| points)
}

/// [`tangent_chain`], and whether the walk took a decision on a sample: an edge it passed over
/// as smooth only by the pin's sampled join test (the proof stopped at one of its ends, as at a
/// setback patch's joins with the walls, PF5626). A body made from such a chain carries the note
/// ([`Body::with_tangent_sampled_note`]), shown as sampled, not proved (D68).
pub fn tangent_chain_sampled(body: &Body, picks: &[Vec3]) -> Result<(Vec<Vec3>, bool)> {
    let (rec, chain, picked, sampled) = picked_chain_sampled(body, picks)?;
    let mut out = picks.to_vec();
    for e in chain.into_iter().skip(picked) {
        out.push(edge_middle(&rec, e).ok_or_else(|| KernelError::Failed("a point on a chain edge".into()))?);
    }
    Ok((out, sampled))
}

/// The middles of the edges of `body` that a rolling offset rounds where both their faces are
/// among `moved`: convex edges for a body grown (`grown`), concave ones for a body shrunk. Smooth
/// edges (faces meeting tangentially) have no corner to round. Decided exactly from the body's
/// faces, edges and surfaces.
pub(crate) fn offset_round_edges(body: &Body, moved: &[usize], grown: bool) -> Result<Vec<Vec3>> {
    let rec = Faces::of(body)?;
    let mut is_moved = vec![false; rec.face_count()];
    for &f in moved {
        if let Some(slot) = is_moved.get_mut(f) {
            *slot = true;
        }
    }
    let mut out = Vec::new();
    for e in 0..rec.edge_count() {
        let faces = rec.faces_of(e);
        if faces.len() != 2 || !faces.iter().all(|f| is_moved.get(*f as usize).copied().unwrap_or(false)) || smooth_join(&rec, e)? {
            continue;
        }
        let Some([start, _]) = rec.edge_vertices(e) else { continue };
        if convex_at(&rec, e, start) == Some(grown) {
            out.push(edge_middle(&rec, e).ok_or_else(|| KernelError::Failed("a point on an offset edge".into()))?);
        }
    }
    Ok(out)
}

/// The point halfway along the edge each of `picks` takes, as a blend takes it ([`blend_edges`]),
/// one per pick and in their order: where a moved copy of the body finds the same edge again. A
/// pick itself need not: at the vertex two edges share (the halves of a rim a seam splits) it is
/// as near to each, and on a copy rounding takes either (#16934). The middle is on the edge's own
/// curve, at the middle of its parameter interval. Picks that find no edge are refused.
pub fn blend_edge_middles(body: &Body, picks: &[Vec3]) -> Result<Vec<Vec3>> {
    let rec = Faces::of(body)?;
    let (edges, _) = crate::scx::ops::blend::picked_edges(body, picks)?;
    edges.into_iter().map(|e| edge_middle(&rec, e).ok_or_else(|| KernelError::Failed("a point on a picked edge".into()))).collect()
}

/// [`tangent_chain`] as the body's edge indices (the display's edge indices,
/// [`Body::edges`]): the edges `picks` take, each once, then the edges that continue them.
/// For a caller that shows the chain: it needs no point looked up on a tessellated edge.
pub fn tangent_chain_edges(body: &Body, picks: &[Vec3]) -> Result<Vec<usize>> {
    picked_chain(body, picks).map(|(_, chain, _)| chain)
}

/// [`tangent_chain`] of each of `groups` on its own, each point with the edge it takes: a pattern's
/// copies, every one with its picks. The picks are looked up and the body is made ready for the walk
/// once for all of them, where a [`tangent_chain`] for each does both again.
pub fn tangent_chains(body: &Body, groups: &[Vec<Vec3>]) -> Result<Vec<Vec<(usize, Vec3)>>> {
    let picks: Vec<Vec3> = groups.iter().flatten().copied().collect();
    if groups.iter().any(Vec::is_empty) || picks.is_empty() || picks.len() > MAX_BLEND_EDGES || picks.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges by finite points")));
    }
    let rec = Faces::of(body)?;
    let (edges, hidden) = crate::scx::ops::blend::picked_edges(body, &picks)?;
    let mut taken = edges.into_iter().zip(picks);
    let mut out = Vec::with_capacity(groups.len());
    for group in groups {
        let mut points: Vec<(usize, Vec3)> = taken.by_ref().take(group.len()).collect();
        let mut seeds: Vec<usize> = Vec::with_capacity(points.len());
        for (e, _) in &points {
            if !seeds.contains(e) {
                seeds.push(*e);
            }
        }
        let (chain, _) = chain_of(&rec, &seeds, &hidden)?;
        for e in chain.into_iter().skip(seeds.len()) {
            points.push((e, edge_middle(&rec, e).ok_or_else(|| KernelError::Failed("a point on a chain edge".into()))?));
        }
        out.push(points);
    }
    Ok(out)
}

/// Whether the tangent chain of the edge at `pick` ([`tangent_chain`]) closes on itself: each
/// vertex of its edges is an end of two of them, as on a rim rounded at every corner. One radius
/// law runs along an open chain only ([`crate::fillet_variable_spline_chain`]).
pub fn tangent_chain_closes(body: &Body, pick: Vec3) -> Result<bool> {
    let (rec, chain, _) = picked_chain(body, &[pick])?;
    let mut ends: Vec<(u32, usize)> = Vec::new();
    for e in &chain {
        let vertices = rec.edge_vertices(*e).ok_or_else(|| KernelError::Failed("an edge of the chain".into()))?;
        for v in vertices {
            match ends.iter_mut().find(|(w, _)| *w == v) {
                Some((_, n)) => *n += 1,
                None => ends.push((v, 1)),
            }
        }
    }
    Ok(!ends.is_empty() && ends.iter().all(|&(_, n)| n == 2))
}

/// The most points [`tangent_chain_beyond_points`] gives along one edge.
const EDGE_POINTS_MAX: usize = 64;

/// Points along each edge that `picks`' tangent chains run on into beyond the picked edges
/// themselves ([`tangent_chain`]): one list per such edge, in chain order, of `per_edge` points
/// spread evenly over the edge's parameter, never at its ends (`per_edge` is held to 1 …
/// [`EDGE_POINTS_MAX`]). For a caller that checks which of those edges a blend left as they
/// were: a blend may take part of an edge it runs past the end of, so its middle alone does not
/// tell. Picks that find no edge are refused; a mesh body has no chain.
pub fn tangent_chain_beyond_points(body: &Body, picks: &[Vec3], per_edge: usize) -> Result<Vec<Vec<Vec3>>> {
    if body.is_mesh() {
        return Err(KernelError::Invalid("a mesh body has no tangent chain".into()));
    }
    let (rec, chain, picked) = picked_chain(body, picks)?;
    let per_edge = per_edge.clamp(1, EDGE_POINTS_MAX);
    chain
        .into_iter()
        .skip(picked)
        .map(|e| {
            let (curve, [lo, hi]) = rec.curve(e).ok_or_else(|| KernelError::Failed("points along a chain edge: the edge has no curve".into()))?;
            Ok((1..=per_edge).map(|i| of_point(curve.point(lo + (hi - lo) * i as f64 / (per_edge + 1) as f64))).collect())
        })
        .collect()
}

/// The body's faces, the picked edges' tangent chain as its edge indices (the picked edges
/// first, each once), and how many of those the picks took.
fn picked_chain(body: &Body, picks: &[Vec3]) -> Result<(Faces, Vec<usize>, usize)> {
    picked_chain_sampled(body, picks).map(|(rec, chain, picked, _)| (rec, chain, picked))
}

/// [`picked_chain`], and whether the walk passed over an edge smooth only by a sample
/// ([`chain_of`]).
fn picked_chain_sampled(body: &Body, picks: &[Vec3]) -> Result<(Faces, Vec<usize>, usize, bool)> {
    if picks.is_empty() || picks.len() > MAX_BLEND_EDGES || picks.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges by finite points")));
    }
    let rec = Faces::of(body)?;
    let (seeds, hidden) = crate::scx::ops::blend::picked_edges(body, picks)?;
    let mut picked: Vec<usize> = Vec::new();
    for e in seeds {
        if !picked.contains(&e) {
            picked.push(e);
        }
    }
    let (chain, sampled) = chain_of(&rec, &picked, &hidden)?;
    Ok((rec, chain, picked.len(), sampled))
}

/// Faces meeting at an angle (radians) below this meet tangentially, a smooth edge with nothing
/// to round: the shaded view's ([`crate::smooth_edges::ANGLE`], half a degree), so an edge the
/// view draws can be rounded and one it hides is smooth. Which edges a chain continues through
/// is wider ([`solidcraft_geom::TANGENT_CHAIN`], 2°).
const TANGENT: f64 = crate::smooth_edges::ANGLE;

/// The point halfway along edge `e` (`scx_bodyq::edge_middle`).
fn edge_middle(rec: &Faces, e: usize) -> Option<Vec3> {
    scx_bodyq::edge_middle(rec.brep(), rec.edge_id(e)?).map(of_point)
}

/// Whether edge `e`'s two uses meet tangentially (within [`TANGENT`]) all along it: a
/// smooth edge, with no corner to blend (a seam a face meets itself across is one). An edge
/// whose faces are tangent at one end only (a round running into a wall it is tangent to where
/// the wall meets its face) is a crease everywhere else, which is not smooth; nor is a cusp, its
/// faces folded back on each other (outward normals opposite). Decided exactly by
/// `scx_bodyq::tangent_all_along`; an edge of one face is never smooth. One it cannot decide is
/// smooth only where that place is an end of the edge and the pin's sampled join test reads it
/// tangent ([`sampled_tangent`]):
/// a setback patch's join with a wall starts at the cusp where the sharp edge set back ends,
/// where no face has a normal, so the proof stops there whatever the angle (PF5626); any other
/// undecided edge is taken as not smooth (the blend decides it).
fn smooth_join(rec: &Faces, e: usize) -> Result<bool> {
    Ok(join(rec, e)? != Join::Crease)
}

/// Whether the faces at each of `edges` meet tangentially all along it ([`smooth_join`]).
pub(crate) fn smooth_joins(body: &Body, edges: &[usize]) -> Result<Vec<bool>> {
    let rec = Faces::of(body)?;
    edges.iter().map(|&e| smooth_join(&rec, e)).collect()
}

/// How edge `e`'s faces meet, as [`smooth_join`] decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Join {
    /// Not smooth: a crease, a cusp, an edge of one face, or one left undecided away from its ends.
    Crease,
    /// Smooth, proved all along the edge.
    Smooth,
    /// Smooth by the pin's sampled join test where the proof stopped at an end
    /// ([`sampled_tangent`]): a decision on a sample (scx's `Owed::TangentSampled`).
    Sampled,
}

/// [`smooth_join`]'s reading of edge `e`, with whether a smooth answer is proved or sampled.
fn join(rec: &Faces, e: usize) -> Result<Join> {
    let Some(id) = rec.edge_id(e) else { return Ok(Join::Crease) };
    if rec.faces_of(e).is_empty() {
        return Ok(Join::Crease);
    }
    let found = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_bodyq::tangent_all_along(rec.brep(), id, TANGENT, &mut budget, cx.stop)
    });
    match found {
        Ok(scx_bodyq::Tangency::Tangent { .. }) => Ok(Join::Smooth),
        Ok(scx_bodyq::Tangency::Undecided { at, .. }) if at_an_end(rec, e, at) => {
            Ok(if sampled_tangent(rec, id)? { Join::Sampled } else { Join::Crease })
        }
        Ok(scx_bodyq::Tangency::Undecided { .. } | scx_bodyq::Tangency::NotTangent { .. }) => Ok(Join::Crease),
        Err(e) => smoothness_stopped(e).map(|()| Join::Crease),
    }
}

/// An error deciding whether an edge is smooth: a work budget that ran out or a stop is passed
/// on (the question was not answered); any other is the answer "not smooth" (the blend decides it).
fn smoothness_stopped(e: scx_bodyq::BodyqError) -> Result<()> {
    match e {
        scx_bodyq::BodyqError::Exhausted { .. } => Err(KernelError::Failed("deciding whether an edge is smooth: the work budget ran out".into())),
        scx_bodyq::BodyqError::Cancelled => Err(KernelError::Stopped("deciding whether an edge is smooth: stopped".into())),
        _ => Ok(()),
    }
}

/// The pin's sampled join test on edge `id` (`scx_bodyq::tangent_sampled`, its stations along the
/// edge, an end without a normal saying nothing): tangent within [`TANGENT`] at every station.
/// A sample (scx's `Owed::TangentSampled`), read only where the proof stopped at an end.
/// No answer (`None`) is not tangent; a budget run out or a stop is passed on.
fn sampled_tangent(rec: &Faces, id: EdgeId) -> Result<bool> {
    let found = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_bodyq::tangent_sampled(rec.brep(), id, TANGENT, &mut budget, cx.stop)
    });
    match found {
        Ok(tangent) => Ok(tangent == Some(true)),
        Err(e) => smoothness_stopped(e).map(|()| false),
    }
}

/// Whether `at`, a parameter of edge `e`'s curve, is one of its interval's ends (to 1e-6 of its
/// length).
fn at_an_end(rec: &Faces, e: usize, at: f64) -> bool {
    let Some((_, [lo, hi])) = rec.curve(e) else { return false };
    let near = 1e-6 * (hi - lo).abs();
    (at - lo).abs() <= near || (at - hi).abs() <= near
}

/// `seeds` (edges in the body's order, each once), then every other edge that continues one
/// of them tangentially, as [`tangent_chain`] follows them; `hidden` marks the edges a pick
/// passes over.
/// Whether edges `a` and `b` lie between the same two faces.
fn same_faces(rec: &Faces, a: usize, b: usize) -> bool {
    let (fa, fb) = (rec.faces_of(a), rec.faces_of(b));
    fa.len() == 2 && fa == fb
}

/// Whether edge `e`'s two faces touch at its end `v`, their outward normals there within
/// [`TANGENT`] of one line: the crease closes up, as two tubes meeting at a mitre are tangent at
/// the ends of its ellipse's minor axis. A chain ends there: the edge past it is another to blend
/// (there of the other convexity, which [`convex_at`] cannot tell at `v`, where the faces are
/// alike). No where a normal cannot be found.
fn closes_at(rec: &Faces, e: usize, v: u32) -> bool {
    let accept = rec.brep().resolution().zone().mm().max(1e-7) * 10.0;
    let faces: Vec<u32> = rec.faces_of(e).into_iter().collect();
    let [fa, fb] = faces.as_slice() else { return false };
    let Some(p) = rec.point(v) else { return false };
    match (rec.normal_at(*fa as usize, p, accept), rec.normal_at(*fb as usize, p, accept)) {
        (Some(a), Some(b)) => a.dot(b).abs() >= TANGENT.det_cos(),
        _ => false,
    }
}

/// The tangent chain of `seeds` ([`tangent_chain`]), and whether it passed over an edge at one of
/// its ends that is smooth only by a sample ([`Join::Sampled`]): its extent was then decided on a
/// sample.
fn chain_of(rec: &Faces, seeds: &[usize], hidden: &[bool]) -> Result<(Vec<usize>, bool)> {
    let mut sampled = false;
    let mut chain = seeds.to_vec();
    // Which edges `chain` holds, beside it, so the walk asks in one step rather than scanning the
    // chain for every edge it looks at, which made it slow down with the square of the chain's
    // length (#19245).
    let mut in_chain = vec![false; rec.edge_count()];
    for &s in seeds {
        if let Some(slot) = in_chain.get_mut(s) {
            *slot = true;
        }
    }
    // Each edge's smoothness, decided once.
    let mut smooth: Vec<Option<Join>> = vec![None; rec.edge_count()];
    let mut join_at = |f: usize| -> Result<Join> {
        if let Some(known) = smooth.get(f).copied().flatten() {
            return Ok(known);
        }
        let s = join(rec, f)?;
        if let Some(slot) = smooth.get_mut(f) {
            *slot = Some(s);
        }
        Ok(s)
    };
    let leaving = |e: usize, v: u32| leaving(rec.brep(), rec.edge_id(e)?, rec.vertex_id(v)?);
    let cos = solidcraft_geom::TANGENT_CHAIN.det_cos();
    let convex = |e: usize, v: u32| convex_at(rec, e, v);
    let mut k = 0;
    while k < chain.len() {
        let Some(&e) = chain.get(k) else { break };
        k += 1;
        let Some(vertices) = rec.edge_vertices(e) else { continue };
        for v in vertices {
            let Some(d) = leaving(e, v) else { continue };
            let closing = closes_at(rec, e, v);
            for f in rec.edges_at(v) {
                let passed_over = hidden.get(f).copied().unwrap_or(false);
                let held = in_chain.get(f).copied().unwrap_or(true);
                if passed_over || held || rec.faces_of(f).len() < 2 {
                    continue;
                }
                match join_at(f)? {
                    Join::Crease => {}
                    Join::Smooth => continue,
                    Join::Sampled => {
                        sampled = true;
                        continue;
                    }
                }
                // the same two faces past a point where they touch: the crease turned over
                if closing && same_faces(rec, e, f) {
                    continue;
                }
                let turns_over = matches!((convex(e, v), convex(f, v)), (Some(a), Some(b)) if a != b);
                if !turns_over && leaving(f, v).is_some_and(|g| d.dot(g) < -cos) {
                    if let Some(slot) = in_chain.get_mut(f) {
                        *slot = true;
                    }
                    chain.push(f);
                }
            }
        }
    }
    Ok((chain, sampled))
}

/// Whether edge `e` is convex at its end `v` (its faces meet at less than 180° inside the body),
/// `scx_bodyq::convex_at`. None for an edge without exactly two faces, or where it is not decided.
fn convex_at(rec: &Faces, e: usize, v: u32) -> Option<bool> {
    match scx_bodyq::convex_at(rec.brep(), rec.edge_id(e)?, rec.vertex_id(v)?, TANGENT).ok()? {
        scx_bodyq::Convexity::Convex => Some(true),
        scx_bodyq::Convexity::Concave => Some(false),
        _ => None,
    }
}

/// Before blending exactly `edges` (the body's edges `picks` took, in order): refuses an edge
/// whose faces meet tangentially (a smooth edge, nothing to round), and names the first edge a
/// picked one runs on into tangentially without being blended with it, if any (tangent
/// propagation off). scx blends the picked edges alone where it can end a blend there (a round
/// ending on the round it runs into); where it can't, [`with_continuation`] says why.
pub(crate) fn unfinished_chain(body: &Body, picks: &[Vec3], edges: &[usize], hidden: &[bool]) -> Result<Option<Vec3>> {
    let rec = Faces::of(body)?;
    // The pick's point and the edge it picked, as the refusal's place (decision 86).
    let at = |i: usize, e: usize| {
        picks.get(i).map(|p| {
            let site = crate::failure::location::Site { point: Some(*p), edge: Some(e), body: Some(body.clone()), ..Default::default() };
            crate::failure::location::place(format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z), site)
        })
    };
    for (i, &e) in edges.iter().enumerate() {
        if smooth_join(&rec, e)? {
            let (words, place) = at(i, e).unwrap_or_default();
            return Err(
                KernelError::Invalid(format!("the edge at {words} is smooth: its faces meet tangentially, so there is nothing to round")).at(place)
            );
        }
    }
    let mut seeds: Vec<usize> = Vec::new();
    for &e in edges {
        if !seeds.contains(&e) {
            seeds.push(e);
        }
    }
    Ok(chain_of(&rec, &seeds, hidden)?.0.get(seeds.len()).and_then(|&next| edge_middle(&rec, next)))
}

/// A blend's failure where a picked edge continues tangentially into `next`, an edge left out
/// ([`unfinished_chain`]): scx rounds a tangent chain as one sequence and cannot end the
/// blend there, so the reason and the way out are named.
pub(crate) fn with_continuation(e: KernelError, next: Option<Vec3>) -> KernelError {
    let Some(p) = next else { return e };
    let code = crate::failure::code_for(&e);
    let (why, place) = crate::failure::location::place(
        format!(
            " (a picked edge continues tangentially into the edge at ({:.3}, {:.3}, {:.3}), which is not blended with it, and the blend \
         cannot end there: with tangent propagation on, tangent_chain: true, its tangent chain is blended as one)",
            p.x, p.y, p.z
        ),
        crate::failure::location::Site::at([p.x, p.y, p.z]),
    );
    let error = match e {
        e @ KernelError::Located(_) => e.map_peeled(|e| match e {
            KernelError::Invalid(m) => KernelError::Invalid(m + &why),
            e if e.failed_or_refused() => e.failed_and(&why),
            KernelError::TooLarge(m) => KernelError::TooLarge(m + &why),
            e => e,
        }),
        KernelError::Invalid(m) => KernelError::Invalid(m + &why),
        e if e.failed_or_refused() => e.failed_and(&why),
        KernelError::TooLarge(m) => KernelError::TooLarge(m + &why),
        e => e,
    };
    // Where the edge it runs into is, where the refusal names no place of its own.
    let error = if error.is_located() { error } else { error.at(place) };
    crate::failure::remember(error, code)
}

/// [`with_continuation`], then [`noting_loose_edge`]: what may be behind a blend's failure `e`
/// on exactly `edges` of `body`, which run on into `next` ([`unfinished_chain`]).
pub(crate) fn noting_causes(e: KernelError, next: Option<Vec3>, body: &Body, edges: &[usize]) -> KernelError {
    noting_loose_edge(with_continuation(e, next), body, edges)
}

/// How many times the body's tolerance an imported edge's has to be to count as off its faces, so that
/// a failed blend on it, or on an edge it meets at a corner, may be put down to it
/// ([`noting_loose_edge`]). Measured on a cylinder wider than its rims and a block with a bowed
/// edge, in files read at scx's zone of 1e-5 mm: blends of 0.05 to 2 mm on a rim fail from a gap of
/// 1.5 times that on, whatever their size, and one of 8 mm beside the bowed edge at twice it. An edge
/// within the tolerance reads as exactly that far off.
const OFF_ITS_FACES: f64 = 1.2;

/// A blend's failure `e` on `edges` of `body`, naming the loosest imported edge among them where
/// it is loose enough to stop a blend ([`OFF_ITS_FACES`]), or else among those they meet at a
/// corner (#39712), a face's own seam aside: the import takes such an edge and most operations work
/// on it, but a blend trims both faces back to it and can find them apart. A closer edge is not
/// named: the blend failed for something else. Only a failure of the operation gets the note, as scx
/// fails it, refuses it or does not build it yet: a refusal of the input or the size names its own
/// reason. An edge counts as imported where every face beside it is
/// ([`crate::FaceSource::Imported`]); a step that keeps no sources, as a blend does, leaves none to
/// name.
pub(crate) fn noting_loose_edge(e: KernelError, body: &Body, edges: &[usize]) -> KernelError {
    if !e.failed_or_refused() || e.to_string().contains(LOOSE_EDGE) {
        return e;
    }
    match loose_imported_edge(body, edges) {
        Some((at, tolerance)) => {
            let code = crate::failure::code_for(&e);
            let (note, place) = loose_edge_note(at, tolerance, body.tolerance());
            let error = crate::failure::and_said(e, &format!(" ({note})"));
            // Where the loose edge is, where the refusal names no place of its own.
            let error = if error.is_located() { error } else { error.at(place) };
            crate::failure::remember(error, code)
        }
        None => e,
    }
}

/// `made`, a blend `what` of `edges` of `body`. Beside a loose imported edge scx can build the blend and
/// leave an edge at that corner looser than the check takes: there the check a feature runs at its end
/// is run at once, so that its refusal names the edge and the file ([`noting_loose_edge`]).
pub(crate) fn sound_beside_loose_edge(what: &str, body: &Body, edges: &[usize], made: Body) -> Result<Body> {
    if crate::validation::step() == crate::validation::Step::Skip || loose_imported_edge(body, edges).is_none() {
        return Ok(made);
    }
    match crate::validation::check_made(what, &made, body) {
        Ok(()) => Ok(made),
        Err(e) => Err(noting_loose_edge(e, body, edges)),
    }
}

/// The edge [`noting_loose_edge`] names: a point on it and its tolerance (mm).
fn loose_imported_edge(body: &Body, edges: &[usize]) -> Option<(Vec3, f64)> {
    let sources = body.face_sources()?;
    let rec = Faces::of(body).ok()?;
    let over = OFF_ITS_FACES * body.tolerance();
    let corners: BTreeSet<u32> = edges.iter().filter_map(|&e| rec.edge_vertices(e)).flatten().collect();
    let (edge, tolerance) = loosest_imported_edge(body, &rec, sources, over, |e| edges.contains(&e)).or_else(|| {
        // (a face's own seam, and a free edge, lie on one face)
        let beside = |e: usize| {
            !edges.contains(&e) && rec.faces_of(e).len() > 1 && rec.edge_vertices(e).is_some_and(|ends| ends.iter().any(|v| corners.contains(v)))
        };
        loosest_imported_edge(body, &rec, sources, over, beside)
    })?;
    Some((edge_middle(&rec, edge)?, tolerance))
}

/// The loosest edge of `body` (`rec` its faces) that `wanted` takes, between imported faces only
/// (`sources`, one per face) and with a tolerance of more than `over` mm, with that tolerance.
fn loosest_imported_edge(
    body: &Body,
    rec: &Faces,
    sources: &[Option<crate::FaceSource>],
    over: f64,
    wanted: impl Fn(usize) -> bool,
) -> Option<(usize, f64)> {
    let imported = |face: u32| matches!(sources.get(face as usize), Some(Some(crate::FaceSource::Imported { .. })));
    (0..rec.edge_count())
        .filter_map(|e| Some((e, body.edge_tolerance(e).filter(|t| *t > over)?)))
        .filter(|&(e, _)| {
            let faces = rec.faces_of(e);
            !faces.is_empty() && faces.iter().all(|&f| imported(f)) && wanted(e)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// What a note on a loose edge says of it: also how a failure that already has one is told.
const LOOSE_EDGE: &str = "meets its faces only to within";

/// A failure's words on the edge through `at`, whose tolerance is `tolerance` mm in a body accurate
/// to `body` mm, and what to change, with the place. The tolerance covers the gap the import found
/// and a margin.
fn loose_edge_note(at: Vec3, tolerance: f64, body: f64) -> (String, crate::failure::location::Placed) {
    crate::failure::location::place(
        format!(
            "the edge at ({:.3}, {:.3}, {:.3}) {LOOSE_EDGE} {} mm, in a part accurate to {} mm, which may be why: rebuild \
             the faces at that edge in the program that made the file so that they meet, then export it again",
            at.x,
            at.y,
            at.z,
            short_mm(tolerance),
            short_mm(body)
        ),
        crate::failure::location::Site::point(at),
    )
}

/// `v` mm to two significant digits, without an exponent.
fn short_mm(v: f64) -> String {
    // the exponent of `v` as it is written to two digits: 9.99e-5 is 0.00010
    let exponent = format!("{v:.1e}").split_once('e').and_then(|(_, e)| e.parse::<i32>().ok()).unwrap_or(0);
    let digits = usize::try_from(1 - exponent).unwrap_or(0);
    let shown = format!("{v:.digits$}");
    if shown.contains('.') { shown.trim_end_matches('0').trim_end_matches('.').to_string() } else { shown }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use solidcraft_math::det::DetMath;
    use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::f64::consts::PI;

    /// A refusal that names the size that fits outlives a second way that fails to build; any
    /// other failure of the second way is its own, and what it builds stands.
    #[test]
    fn a_failed_second_way_keeps_a_refusal_that_names_a_size() {
        let own = || Err::<Option<u8>, _>(KernelError::Failed("the second way".into()));
        let named = || {
            KernelError::TooLarge(format!("the fillet is larger than the faces beside its edges allow; {}", largest_fit_note("radius", 0.625)).into())
        };
        assert_eq!(or_refused(named(), own).unwrap_err().to_string(), named().to_string());
        assert_eq!(or_refused(named(), || Ok(Some(3_u8))).unwrap(), 3);
        // #39163: a named size over a fallback that failed without the proofs is not final
        for rigor in [crate::rigor::Rigor::Fast, crate::rigor::Rigor::Certified] {
            let retry = crate::rigor::CertifiedRetry::follows(true);
            assert_eq!(crate::rigor::with_rigor(rigor, || or_refused(named(), own)).unwrap_err().to_string(), named().to_string());
            assert_eq!(retry.worded_by_rigor(), rigor == crate::rigor::Rigor::Fast);
        }
        let unnamed = KernelError::TooLarge("the fillet is too large".into());
        assert_eq!(or_refused(unnamed, own).unwrap_err().to_string(), KernelError::Failed("the second way".into()).to_string());
    }

    /// The plate with its r16 corner, boss and cut (SolidCraft's filletfile.sc).
    fn boss_on_rounded_plate() -> Body {
        let plate = crate::box_solid(Vec3::new(0.0, -10.5, -100.0), Vec3::new(48.5, 0.0, 0.0)).unwrap();
        let plate = fillet(&plate, &[Vec3::new(48.5, -5.25, 0.0)], 16.0).unwrap();
        let boss = crate::cylinder(Vec3::new(14.388009991673611, -14.038301415494109, -24.0), Vec3::Z, 12.90348790056394, 24.0).unwrap();
        let body = crate::boolean(&plate, &boss, crate::BoolOp::Union).unwrap().unwrap();
        let cut = crate::box_solid(Vec3::new(-1.0, -11.0, -64.0), Vec3::new(26.796894836538296, 1.0, -24.0)).unwrap();
        crate::boolean(&body, &cut, crate::BoolOp::Cut).unwrap().unwrap()
    }

    /// The boss's concave base edge on the rounded plate: rounded 5 (its contact line on the
    /// plate's front face stays short of x 32.5, where the face's top edge turns into the r16
    /// corner's arc) it builds plain; rounded 6 and 8 the line runs past there (before the port to
    /// scx, the old kernel refused it, solidcore#3252), and the round is built by carrying the face on: its
    /// material is the round's section between the plane and the boss (exact, by integration
    /// below) over the boss's 24 mm, less the sliver past the arc. At 5 the carried-on build
    /// gives the plain round's volume. Closed, one shell, inside the plate's box.
    #[test]
    fn a_concave_round_runs_on_past_where_its_face_turns_into_a_round() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap();
        let pick = Vec3::new(26.796894836538296, -10.5, -12.0);
        // the round's section between the plate's plane, the boss's circle and the round's arc
        let section = |r: f64| {
            let (cx, cy, big, yp) = (14.388009991673611, -14.038301415494109, 12.90348790056394, -10.5);
            let (bx, by) = (cx + ((big + r).det_powi(2) - (yp - r - cy).det_powi(2)).sqrt(), yp - r);
            let k = big / (big + r);
            let (tx, ty) = (cx + (bx - cx) * k, cy + (by - cy) * k);
            let ex = cx + (big * big - (yp - cy).det_powi(2)).sqrt();
            let mut pts = vec![(ex, yp), (bx, yp)];
            let n = 4000;
            let (a0, a1) = ((yp - by).det_atan2(0.0), (ty - by).det_atan2(tx - bx));
            pts.extend((1..=n).map(|i| {
                let t = a0 + (a1 - a0) * f64::from(i) / f64::from(n);
                (bx + r * t.det_cos(), by + r * t.det_sin())
            }));
            let (c0, c1) = ((ty - cy).det_atan2(tx - cx), (yp - cy).det_atan2(ex - cx));
            pts.extend((1..n).map(|i| {
                let t = c0 + (c1 - c0) * f64::from(i) / f64::from(n);
                (cx + big * t.det_cos(), cy + big * t.det_sin())
            }));
            let twice: f64 = pts.iter().zip(pts.iter().cycle().skip(1)).map(|(p, q)| p.0 * q.1 - q.0 * p.1).sum();
            twice.abs() / 2.0
        };
        let plain = crate::measure(&fillet(&body, &[pick], 5.0).unwrap()).unwrap().volume;
        let (carried, _) = fillet_removing(&body, &[pick], 5.0, FilletTurn::Mitre).unwrap();
        assert!((crate::measure(&carried).unwrap().volume - plain).abs() < 1e-6);
        assert!((plain - before.volume - section(5.0) * 24.0).abs() < 1e-3, "{}", plain - before.volume);
        for r in [6.0, 8.0] {
            // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
            assert!((fillet(&body, &[pick], r)).is_ok());
            let (rounded, gone) = fillet_removing(&body, &[pick], r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("r {r}: {e}"));
            assert!(gone.is_empty());
            // its history is a fillet's, over the body alone: a face made in place of the edge
            let (picked, _) = crate::scx::ops::blend::picked_edges(&body, &[pick]).unwrap();
            let h = rounded.history().expect("a history");
            assert_eq!(h.operands, 1);
            assert!(h.faces.iter().any(|f| f.origins == [crate::history::FaceOrigin::Edge { operand: 0, edge: picked[0] }]), "r {r}");
            // and every face of the body is still there, under its own origin
            let still = |i: usize| h.faces.iter().any(|f| f.origins.contains(&crate::history::FaceOrigin::Face { operand: 0, face: i }));
            assert!((0..body.face_count()).all(still), "r {r}");
            let m = crate::measure(&rounded).unwrap();
            let added = m.volume - before.volume;
            let full = section(r) * 24.0;
            assert!(m.shells == 1 && (full - added).abs() < 0.05, "r {r}: added {added} of {full}");
            assert!(m.bbox.min.dist(before.bbox.min) < BOX_SLACK && m.bbox.max.dist(before.bbox.max) < BOX_SLACK, "r {r}: {:?}", m.bbox);
        }
    }

    /// A plate 30 x `width` x 10 below z = 0, a step `high` on it from y = `wall` to its back, and a hole of
    /// radius `q` right down through both at (`x`, `y`).
    fn low_step_with_hole([width, wall, high]: [f64; 3], hole: Option<[f64; 3]>) -> Body {
        let plate = crate::box_solid(Vec3::new(0.0, 0.0, -10.0), Vec3::new(30.0, width, 0.0)).unwrap();
        let step = crate::box_solid(Vec3::new(0.0, wall, 0.0), Vec3::new(30.0, width, high)).unwrap();
        drilled(crate::boolean(&plate, &step, crate::BoolOp::Union).unwrap().unwrap(), hole)
    }

    fn drilled(body: Body, hole: Option<[f64; 3]>) -> Body {
        let Some([x, y, q]) = hole else { return body };
        let drill = crate::cylinder(Vec3::new(x, y, -30.0), Vec3::Z, q, 80.0).unwrap();
        crate::boolean(&body, &drill, crate::BoolOp::Cut).unwrap().unwrap()
    }

    /// The volume of a part 30 long whose section stands `height(y)` over its underside for y in 0 to `width`,
    /// less a hole of radius `q` straight down through it at (x, `y`).
    fn section_volume(width: f64, height: impl Fn(f64) -> f64, hole: Option<[f64; 3]>) -> f64 {
        let n = 210_000_u32; // a whole number of steps up to every jump of the sections below
        let part = |i: u32| (f64::from(i) + 0.5) / f64::from(n);
        let section: f64 = (0..n).map(|i| height(width * part(i)) * width / f64::from(n)).sum();
        let column = hole.map_or(0.0, |[_, y, q]| {
            (0..n)
                .map(|i| {
                    let (sin, cos) = (std::f64::consts::PI * (part(i) - 0.5)).det_sin_cos();
                    height(y + q * sin) * 2.0 * q * q * cos * cos * std::f64::consts::PI / f64::from(n)
                })
                .sum::<f64>()
        });
        30.0 * section - column
    }

    /// Whether carrying a face on closes an opening is read in that face's own plane, a wall's as well as a
    /// floor's. The material stands 5 out from the foot and 5 up: with nothing in the way both faces go on
    /// under it, and a bore into the wall, or one down through the floor, is closed there.
    #[test]
    fn an_opening_in_a_carried_on_wall_is_seen() {
        let fill = crate::box_solid(Vec3::new(0.0, 9.0, 0.0), Vec3::new(30.0, 14.0, 5.0)).unwrap();
        let bore = |from: Vec3, along: Vec3| crate::cylinder(from, along, 1.0, 14.0).unwrap();
        let (into_wall, down) = (bore(Vec3::new(15.0, 10.0, 3.0), Vec3::Y), bore(Vec3::new(15.0, 11.0, -12.0), Vec3::Z));
        let plain = low_step_with_hole([30.0, 14.0, 8.0], None);
        for (tool, wall_opens, floor_opens) in [(None, false, false), (Some(&into_wall), true, false), (Some(&down), false, true)] {
            let body = tool.map_or_else(|| plain.clone(), |t| crate::boolean(&plain, t, crate::BoolOp::Cut).unwrap().unwrap());
            let (picked, _) = crate::scx::ops::blend::picked_edges(&body, &[Vec3::new(5.0, 14.0, 0.0)]).unwrap();
            let id = body.edge_id(picked[0]).unwrap();
            let found = crate::scx::with_cx(|cx| scx_blend::carried_faces(body.scx().unwrap(), id, 5.0, &mut cx.budget(), cx.stop)).unwrap();
            assert_eq!(found.len(), 2, "the wall and the floor");
            for c in &found {
                let plane = solidcraft_values::Plane { origin: of_point(c.origin), x: of_scx(c.along), y: of_scx(c.across) };
                let is_wall = c.across.z.abs() > 0.5;
                let far = covers_as_far(c, &plane, &fill).unwrap();
                assert!((far + 5.0 * c.other_side).abs() < 1e-9, "wall {is_wall}: the material reaches {far}");
                let opens = if is_wall { wall_opens } else { floor_opens };
                assert_eq!(
                    closes_opening(&body, c, &plane, &fill, body.size()),
                    Some(opens),
                    "wall {is_wall}, an opening in the wall {wall_opens}, in the floor {floor_opens}"
                );
            }
        }
    }

    /// Both long edges of a low step rounded by more than half its height: the wall goes on smoothly into the top's
    /// round, and the foot's rolls on over that one. scx refuses it where a hole is in the way; the wall
    /// carried on as if it were flat gave another shape then, cut off in a ledge, 72.312 mm3 short of
    /// 8539.188437 for the first (solidcraft#38511, #38792). Built, it is right; without the hole it builds. By
    /// hand: the circles' centres are 2 r apart and they touch halfway.
    #[test]
    fn a_low_step_s_rounds_beside_a_hole_are_right_or_refused() {
        let (a, b, c) = ([20.0, 8.114, 7.728], [13.958055, 7.800868, 2.912008], [9.25858, 5.237359, 2.461561]);
        for (step, hole, r) in [
            (a, [17.0, 9.6, 0.17], 7.307_f64),
            (a, [17.0, 9.514, 0.6], 7.307),
            (a, [17.0, 9.562, 0.6], 7.307),
            (a, [17.0, 8.914, 0.3], 7.307),
            (b, [18.147398, 8.152621612, 0.073098], 2.672721),
            (b, [18.147398, 8.042974612, 0.073098], 2.672721),
            (c, [14.922623, 5.381040663, 0.041934], 1.870414),
        ] {
            let [width, wall, high] = step;
            let top_y = wall + r;
            let foot_y = top_y - (4.0 * r * r - (2.0 * r - high) * (2.0 * r - high)).sqrt();
            let height = |y: f64| {
                10.0 + if y < foot_y {
                    0.0
                } else if y < (foot_y + top_y) / 2.0 {
                    r - (r * r - (y - foot_y) * (y - foot_y)).sqrt()
                } else if y < top_y {
                    high - r + (r * r - (top_y - y) * (top_y - y)).sqrt()
                } else {
                    high
                }
            };
            let (foot, top) = (Vec3::new(2.0, wall, 0.0), Vec3::new(2.0, wall, high));
            let round = |b: &Body, at: &[Vec3]| fillet_removing(b, at, r, FilletTurn::Mitre).map(|(b, _)| b);
            for hole in [None, Some(hole)] {
                let want = section_volume(width, height, hole);
                let body = low_step_with_hole(step, hole);
                let in_turn = round(&round(&body, &[top]).unwrap(), &[foot]);
                for (how, made) in [("at once", round(&body, &[foot, top])), ("the top first", in_turn)] {
                    match made {
                        Ok(b) => {
                            let got = crate::measure(&b).unwrap().volume;
                            assert!((got - want).abs() < 1e-3, "{step:?}, {hole:?}, {how}: {got}, not {want}");
                        }
                        Err(e) => assert!(hole.is_some(), "{step:?}, no hole, {how}: {e}"),
                    }
                }
            }
        }
    }

    /// The same with the floor for the wall: 5 deep, its front rounded 3, and a round of 4 at the wall's foot
    /// that rolls on over that round. With a hole up through the front round it came out 15.425 mm3 over
    /// 6916.450899. By hand: the ball touches the wall, so its axis is 1 from the front, and it is 7 from the
    /// front round's.
    #[test]
    fn a_foot_s_round_past_a_hole_in_the_floor_s_front_is_right_or_refused() {
        let slab = crate::box_solid(Vec3::new(0.0, 0.0, -10.0), Vec3::new(30.0, 15.0, 8.0)).unwrap();
        let gap = crate::box_solid(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(31.0, 5.0, 9.0)).unwrap();
        let body = crate::boolean(&slab, &gap, crate::BoolOp::Cut).unwrap().unwrap();
        let front = fillet_removing(&body, &[Vec3::new(15.0, 0.0, 0.0)], 3.0, FilletTurn::Mitre).unwrap().0;
        let axis = 45.0_f64.sqrt() - 3.0;
        let height = |y: f64| {
            10.0 + if y < 15.0 / 7.0 {
                (9.0 - (3.0 - y) * (3.0 - y)).sqrt() - 3.0
            } else if y < 5.0 {
                axis - (16.0 - (y - 1.0) * (y - 1.0)).sqrt()
            } else {
                8.0
            }
        };
        for hole in [None, Some([17.0, 2.0, 0.3])] {
            let want = section_volume(15.0, height, hole);
            match fillet_removing(&drilled(front.clone(), hole), &[Vec3::new(15.0, 5.0, 0.0)], 4.0, FilletTurn::Mitre) {
                Ok((b, _)) => {
                    let got = crate::measure(&b).unwrap().volume;
                    assert!((got - want).abs() < 1e-3, "{hole:?}: {got}, not {want}");
                }
                Err(e) => assert!(hole.is_some(), "no hole: {e}"),
            }
        }
    }

    /// The other blends that carry a flat face on ([`concave_overflow_round`]), at the foot of a wall 5 high that
    /// goes on into a round of 3, with a hole down through that round: refused, or the blend made before
    /// the hole, less the hole.
    #[test]
    fn a_foot_s_blend_past_a_wall_that_turns_smoothly_is_right_or_refused() {
        let step = low_step_with_hole([30.0, 14.0, 8.0], None);
        let step = fillet_removing(&step, &[Vec3::new(15.0, 14.0, 8.0)], 3.0, FilletTurn::Mitre).unwrap().0;
        let foot = [Vec3::new(5.0, 14.0, 0.0)];
        let angle = std::f64::consts::FRAC_PI_4;
        type Blend<'a> = (&'a str, &'a dyn Fn(&Body) -> Result<Body>);
        for size in [5.1, 5.75, 6.75] {
            let blends: [Blend<'_>; 6] = [
                ("round", &|b| fillet_removing(b, &foot, size, FilletTurn::Mitre).map(|(b, _)| b)),
                ("G2", &|b| fillet_g2(b, &foot, size)),
                ("chord", &|b| crate::blend_variable::fillet_chord(b, &foot, size * 2.0_f64.sqrt())),
                ("chamfer", &|b| chamfer_carrying_face(b, &foot, size)),
                ("two distances", &|b| chamfer_sides_carrying_face(b, &foot, size, ChamferSide::Distance(0.9 * size), false)),
                ("angle", &|b| chamfer_sides_carrying_face(b, &foot, size, ChamferSide::Angle(angle), false)),
            ];
            for hole in [[17.0, 14.03, 0.02], [17.0, 14.2, 0.1], [17.0, 14.6, 0.4]] {
                for (kind, blend) in &blends {
                    let Ok(made) = blend(&drilled(step.clone(), Some(hole))) else { continue };
                    let before = blend(&step).unwrap_or_else(|e| panic!("{kind} {size}: built with the hole {hole:?} and not without: {e}"));
                    let (got, want) = [made, drilled(before, Some(hole))].map(|b| crate::measure(&b).unwrap().volume).into();
                    assert!((got - want).abs() < 1e-3, "{kind} {size}, {hole:?}: {got}, not {want}");
                }
            }
        }
    }

    /// The pick on the boss's concave base edge of [`boss_on_rounded_plate`].
    const BOSS_EDGE: Vec3 = Vec3::new(26.796894836538296, -10.5, -12.0);

    /// How far a rounded body's exact box may stand past the box it was rounded inside: scx's
    /// rounds are NURBS within their accuracy, standing up to about 1e-6 off the plane faces
    /// they meet, under the resolution (1e-5) within which two points are one (solidcore's were
    /// within 1e-9).
    const BOX_SLACK: f64 = 1e-5;

    /// scx's refusal of a blend whose overflow past its face it does not build (row BL16, the
    /// concave chain): where, before the port to scx, the old kernel sized the blend as too large.
    /// The row is read from the failure's code (`row`), read right after the call: the error's
    /// words no longer carry scx's row (Test change, round 24: row codes are kept out of the
    /// user's words, in the log and the code alone).
    fn scx_overflow_gap(e: &KernelError, row: Option<&str>) -> bool {
        e.failed_or_refused() && row == Some("BL16")
    }

    /// The row of the last failed kernel call on this thread ([`crate::failure::last`]).
    fn last_row() -> Option<String> {
        crate::failure::last().and_then(|c| c.row)
    }

    /// The chamfer `d` of the boss's base edge on the rounded plate, each foot `d` along its
    /// face's section square to the edge (decision 99, scx PF5783): `d` along the plate's
    /// front face (the plane y = -10.5) and the arc `d` round the boss's circle. Its contact on
    /// the plane `p` and on the boss's circle `q` (in xy), and the area of its section between the
    /// plane, the chamfer's line from `p` to `q` and the circle.
    fn boss_chamfer_section(d: f64) -> ((f64, f64), (f64, f64), f64) {
        boss_chamfer_sides_section(d, d)
    }

    /// [`boss_chamfer_section`] of the two-distance chamfer `plate` along the plate's front face
    /// and `boss` on the boss's circle: the foot on the plane is `plate` from the edge along it,
    /// the foot on the circle the arc `boss` from the edge round it, a turn of `boss / radius`.
    /// Test change (decision 99, scx PF5783): the foot on the circle was the chord `boss` from
    /// the edge, a turn of `2 asin(boss / 2 radius)`, the pin's law. The section is exact in
    /// either law (a triangle less the circle's segment), so every test below re-derives its
    /// volume from the new turn; on the plane the two laws are one.
    fn boss_chamfer_sides_section(plate: f64, boss: f64) -> ((f64, f64), (f64, f64), f64) {
        let radius = 12.90348790056394_f64;
        boss_section_by_turn(plate, boss / radius)
    }

    /// The section of the chamfer with `plate` along the plane and the circle's foot a `turn` (radians) from the edge.
    fn boss_section_by_turn(plate: f64, turn: f64) -> ((f64, f64), (f64, f64), f64) {
        let (cx, cy, big, yp): (f64, f64, f64, f64) = (14.388009991673611, -14.038301415494109, 12.90348790056394, -10.5);
        let ex = cx + (big * big - (yp - cy).det_powi(2)).sqrt();
        let from = (yp - cy).det_atan2(ex - cx);
        let p = (ex + plate, yp);
        let q = (cx + big * (from - turn).det_cos(), cy + big * (from - turn).det_sin());
        let triangle = 0.5 * ((p.0 - ex) * (q.1 - yp) - (q.0 - ex) * (p.1 - yp)).abs();
        (p, q, triangle - 0.5 * big * big * (turn - turn.det_sin()))
    }

    /// The chamfer `plate` along the plane with its line at `angle` to the plane: the line leaves
    /// the plane's foot back towards the edge and meets the boss's circle where [`boss_section_by_turn`]'s
    /// turn says.
    fn boss_chamfer_angle_section(plate: f64, angle: f64) -> ((f64, f64), (f64, f64), f64) {
        let (cx, cy, big, yp): (f64, f64, f64, f64) = (14.388009991673611, -14.038301415494109, 12.90348790056394, -10.5);
        let ex = cx + (big * big - (yp - cy).det_powi(2)).sqrt();
        let from = (yp - cy).det_atan2(ex - cx);
        let (px, py) = (ex + plate - cx, yp - cy);
        let (ux, uy) = (-angle.det_cos(), -angle.det_sin());
        // |(px, py) + l (ux, uy)|^2 = big^2, the nearer root
        let half = px * ux + py * uy;
        let l = -half - (half * half - (px * px + py * py - big * big)).sqrt();
        let (hx, hy) = (px + l * ux, py + l * uy);
        boss_section_by_turn(plate, from - hy.det_atan2(hx))
    }

    /// z of the r16 corner's arc on the plate's front face at x (x >= 32.5): it lies on
    /// (x - 32.5)^2 + (z + 16)^2 = 256.
    fn on_corner_arc(x: f64) -> f64 {
        -16.0 + (256.0 - (x - 32.5).det_powi(2)).sqrt()
    }

    /// The boss's base edge chamfered 5.75, measured along each face: its contact line on
    /// the plate's front face (5.75 from the edge at x 26.797, so at x 32.547) runs past x 32.5, where the face's top edge turns into the r16 corner's arc, and the old kernel refuses it.
    /// Carried on, the chamfer's contact line on the plate ends on the arc, its top edge meets
    /// the corner at x 32.5, and its material is its section over the boss's 24 mm less the
    /// sliver past the arc (under 0.01 mm³ here). One shell.
    /// Test change (decision 99, scx PF5783): the foot on the boss is 5.75 round its circle,
    /// not the chord 5.75 ([`boss_chamfer_sides_section`]): the full section over the 24 mm is
    /// 363.706115 mm³, 366.274015 with the chord. The plate's foot (x 32.547) is the same in
    /// either law.
    #[test]
    fn a_concave_chamfer_runs_on_past_where_its_face_turns_into_a_round() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((chamfer(&body, &[BOSS_EDGE], 5.75)).is_ok());
        let out = chamfer_carrying_face(&body, &[BOSS_EDGE], 5.75).unwrap();
        let m = crate::measure(&out).unwrap();
        let (p, q, area) = boss_chamfer_section(5.75);
        let short = 24.0 * area - (m.volume - before);
        assert!(m.shells == 1 && (0.0..0.01).contains(&short), "short of the full section by {short}");
        let top = p.1 + (32.5 - p.0) * (q.1 - p.1) / (q.0 - p.0);
        for v in [Vec3::new(p.0, -10.5, on_corner_arc(p.0)), Vec3::new(32.5, top, 0.0), Vec3::new(q.0, q.1, 0.0)] {
            assert!(has_vertex(&out, v, 1e-6), "no vertex at {v:?}");
        }
    }

    /// solidcraft#39492: the foot of a wall that leans over the floor by 112.714 degrees, rounded by
    /// 5.346 over a hole of radius 0.932 square through the wall, 2.179 up it. The wall is carried on
    /// for it, after the floor filled the hole behind the wall; what that first blend had over the
    /// hole ends on the hole's own wall, and cutting it there failed, so the fillet was refused.
    ///
    /// By hand: the round adds the section `reach r - r^2 (pi - turn) / 2` along the wall, less the
    /// hole's column through it, `r - sqrt(r^2 - (reach - u)^2)` over the hole's circle, `u` up the
    /// wall and `reach = r / tan(turn / 2)`.
    #[test]
    fn a_leaning_wall_s_foot_is_rounded_over_a_hole_whose_wall_the_first_try_ended_on() {
        let (turn, r, bore, up, long, width) = (112.714_f64.to_radians(), 5.346_f64, 0.932_f64, 2.179_f64, 24.894, 27.282);
        let (cos, sin) = (turn.det_cos(), turn.det_sin());
        let top = Vec2::new(-long * cos, long * sin);
        let far = top.x + 12.0;
        let outline = [Vec2::new(-23.539, -12.0), Vec2::new(far, -12.0), Vec2::new(far, top.y), top, Vec2::new(0.0, 0.0), Vec2::new(-23.539, 0.0)];
        // across is y, up is z, along the wall is x
        let side = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
        let block = crate::build::extrude(&side, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, width).unwrap().pop().unwrap();
        let normal = Vec3::new(0.0, -sin, -cos);
        let mouth = Vec3::new(9.549, -up * cos, up * sin);
        let drill = crate::cylinder(mouth - normal * 40.0, normal, bore, 60.0).unwrap();
        let body = crate::boolean(&block, &drill, crate::BoolOp::Cut).unwrap().unwrap();
        let before = crate::measure(&body).unwrap().volume;
        let (built, gone) = fillet_removing(&body, &[Vec3::new(0.7, 0.0, 0.0)], r, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty());
        let reach = r / (turn / 2.0).det_tan();
        let steps = 20_000_u32;
        let column: f64 = (0..steps)
            .map(|i| {
                let a = PI * (f64::from(i) + 0.5) / f64::from(steps);
                let short = (reach - (up - bore * a.det_cos())).max(0.0);
                (r - (r * r - short * short).sqrt()) * 2.0 * (bore * a.det_sin()).det_powi(2) * PI / f64::from(steps)
            })
            .sum();
        let expected = width * (reach * r - r * r * (PI - turn) / 2.0) - column;
        let added = crate::measure(&built).unwrap().volume - before;
        assert!((added - expected).abs() < 1e-4, "{added} against {expected}");
    }

    /// tangency-labs/solidcraft#39741: the foot of a wall that leans over the floor by 20 degrees,
    /// rounded by 2.22 over a tube that runs into the wall, its bore right through the floor or
    /// ending in it. The round goes on over the tube's top, where its outside no longer cuts it, and
    /// was refused.
    ///
    /// By hand: the round's section between the floor, the wall and the ball, along the wall, less
    /// what of it the tube holds already, up to its top, and all that is over the bore.
    #[test]
    fn a_leaning_wall_s_foot_is_rounded_over_a_tube_that_runs_into_the_wall() {
        let (lean, r, outside, bore, out, top, width) = (20_f64.to_radians(), 2.22_f64, 0.73_f64, 0.23_f64, 0.83_f64, 2.47_f64, 30.0);
        let (long, slope) = (10.0, lean.det_tan());
        let brow = Vec2::new(-long * lean.det_sin(), long * lean.det_cos());
        let outline = [Vec2::new(-25.0, -12.0), Vec2::new(25.0, -12.0), Vec2::new(25.0, brow.y), brow, Vec2::new(0.0, 0.0), Vec2::new(-25.0, 0.0)];
        // across is y, up is z, along the wall is x
        let side = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
        let block = crate::build::extrude(&side, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, width).unwrap().pop().unwrap();
        let post = crate::cylinder(Vec3::new(12.0, -out, -1.0), Vec3::Z, outside, top + 1.0).unwrap();
        let block = crate::boolean(&block, &post, crate::BoolOp::Union).unwrap().unwrap();

        // the corner's angle is a right one less the lean; the ball's centre is `reach` out, `r` up
        let corner = PI / 2.0 - lean;
        let reach = r / (corner / 2.0).det_tan();
        // the round over the floor, `y` out from the foot: the ball's underside, and where the ball
        // stands under the wall, what is over it too
        let round = |y: f64| -> [[f64; 2]; 2] {
            let half = (r * r - (reach - y).det_powi(2)).max(0.0).sqrt();
            let wall = y / slope;
            if half <= 0.0 && y < reach { [[0.0, wall], [0.0, 0.0]] } else { [[0.0, r - half], [r + half, wall.max(r + half)]] }
        };
        let within = y_section(reach, corner, r) * width;
        let steps = 1000_u32;
        let mut taken = 0.0;
        for i in 0..steps {
            let from = outside * (f64::from(i) + 0.5) / f64::from(steps);
            for j in 0..steps {
                let a = PI * (f64::from(j) + 0.5) / f64::from(steps);
                let y = out - from * a.det_cos();
                let up_to = if from < bore { f64::INFINITY } else { top };
                let held: f64 = round(y).iter().map(|&[lo, hi]| (hi.min(up_to) - lo).max(0.0)).sum();
                // both halves of the tube
                taken += 2.0 * held * from * (outside / f64::from(steps)) * (PI / f64::from(steps));
            }
        }
        let expected = within - taken;
        for below in [12.5, 5.0] {
            let drill = crate::cylinder(Vec3::new(12.0, -out, -below), Vec3::Z, bore, below + top + 1.0).unwrap();
            let body = crate::boolean(&block, &drill, crate::BoolOp::Cut).unwrap().unwrap();
            let before = crate::measure(&body).unwrap().volume;
            let (built, gone) = fillet_removing(&body, &[Vec3::new(3.0, 0.0, 0.0)], r, FilletTurn::Mitre).unwrap();
            assert!(gone.is_empty());
            let added = crate::measure(&built).unwrap().volume - before;
            assert!((added - expected).abs() < 1e-3, "bore {below} deep: {added} against {expected}");
        }
    }

    /// The area between two lines that meet at the angle `corner` and the arc of radius `r` that
    /// touches both, `reach` from where they meet.
    fn y_section(reach: f64, corner: f64, r: f64) -> f64 {
        reach * r - 0.5 * r * r * (PI - corner)
    }

    /// Chamfered 5.7 the contact line stays on the plate's face (x 32.4969 < 32.5) and it builds
    /// plain: carrying the face on does not run and the body is the plain one, its material the section.
    /// Test change: 7 fitted only under solidcore's wedge offsets; measured as the straight
    /// distance from the edge (main's 23047a0068, scx's PF2094), the face ends 5.7031 from it.
    /// Test change (decision 99, scx PF5783): the foot on the boss is 5.7 round its circle,
    /// not the chord 5.7 ([`boss_chamfer_sides_section`]): the section over the 24 mm adds
    /// 357.666322 mm³, 360.153319 with the chord.
    #[test]
    fn a_concave_chamfer_that_fits_its_face_is_the_plain_chamfer() {
        let body = boss_on_rounded_plate();
        let plain = chamfer(&body, &[BOSS_EDGE], 5.7).unwrap();
        let out = chamfer_carrying_face(&body, &[BOSS_EDGE], 5.7).unwrap();
        assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap());
        let (_, _, area) = boss_chamfer_section(5.7);
        let added = crate::measure(&out).unwrap().volume - crate::measure(&body).unwrap().volume;
        assert!((24.0 * area - added).abs() < 1e-3, "{added}");
    }

    /// #37903: a wall 4 thick on a plate, its top dipping from 14 at its ends to a point in the
    /// middle or beside it, its sides leaning out by a hair, chamfered 7 along its foot. The
    /// chamfer's top, at 7, is below the whole of the wall's, so it adds its triangle over the
    /// wall's length, 7 x 7 / 2 = 24.5 for each mm, whatever the lean. Each side leans out by
    /// less than the hair, so what that adds is within 24.5 of the hair at each end. Built with
    /// the wall's foot carried on, it lost what stands past the plane of each slope of the top
    /// beside the other slope: at a dip to 8 in the middle of 20, two corners 5 x 5 x 8.3333 / 6.
    #[test]
    fn a_chamfer_at_the_foot_of_a_v_topped_wall_is_whole_at_every_lean() {
        let across = Plane { origin: Vec3::new(-4.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        // the wall's length, where its top dips and to what height, and the hair; that of
        // 0.00015 beside 0.0001 is the last before the wall itself is refused, and from 0.0003
        // on the wall and the plate have sides apart
        let cases = [
            (20.0, 0.0, 8.0, 0.0),
            (20.0, 0.0, 8.0, 0.00003),
            (20.0, 0.0, 8.0, 0.00008),
            (20.0, 0.0, 8.0, 0.0001),
            (20.0, 0.0, 8.0, 0.00015),
            (20.0, 0.0, 8.0, 0.0003),
            (20.0, 0.0, 7.5, 0.0001),
            (20.0, 3.0, 8.0, 0.0001),
            (40.0, 0.0, 8.0, 0.0001),
            (40.0, 5.0, 8.0, 0.0001),
            (40.0, -6.0, 8.0, 0.00015),
        ];
        let mut wrong = Vec::new();
        for (length, at, dip, hair) in cases {
            let h = length / 2.0;
            let plate = crate::box_solid(Vec3::new(-4.0, -h, -2.0), Vec3::new(16.0, h, 0.0)).unwrap();
            let corners = [[-h, -1.0], [h, -1.0], [h + hair, 14.0], [at, dip], [-h - hair, 14.0]].map(|[y, z]| Vec2::new(y, z));
            let sides = corners.iter().zip(corners.iter().cycle().skip(1));
            let outer = Loop2 { segs: sides.map(|(&a, &b)| Seg2::Line { a, b }).collect() };
            let wall = crate::build::extrude(&across, &[Region2 { outer, holes: vec![] }], 0.0, 4.0).unwrap().pop().unwrap();
            let body = crate::boolean(&plate, &wall, crate::BoolOp::Union).unwrap().unwrap();
            let out = match chamfer_carrying_face(&body, &[Vec3::new(0.0, 0.0, 0.0)], 7.0) {
                Ok(out) => out,
                Err(e) => {
                    wrong.push(format!("{length} long, dip to {dip} at {at}, lean {hair}: {e}"));
                    continue;
                }
            };
            assert!(out.validity().is_empty(), "{:?}", out.validity());
            let m = crate::measure(&out).unwrap();
            let added = m.volume - crate::measure(&body).unwrap().volume;
            let want = 24.5 * length;
            if m.shells != 1 || !(want - 1e-6..=want + 2.0 * 24.5 * hair + 1e-6).contains(&added) {
                wrong.push(format!("{length} long, dip to {dip} at {at}, lean {hair}: added {added}, want {want}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// `out`, `body` blended at `picks`, says where each of its faces and edges came from, and
    /// that is so: every origin holds against the geometry of `body` (a face made of an edge
    /// within `made` of it, a face grown over the blend's room within `grown` of what it was), the
    /// faces made of an edge are made of the picked edges and of no other, all of them, and every
    /// other face is of the body's faces, a flat one still in the plane it was in. Where several
    /// edges are blended at once, a face that cuts the blend off where the body has none to carry
    /// on is of no one edge, and may have no origin.
    fn assert_faces_known(case: &str, body: &Body, out: &Body, picks: &[Vec3], made: f64, grown: f64) {
        use crate::boolean_record::tests::{Reach, checked};
        use crate::history::FaceOrigin;
        assert!(out.history().is_some(), "{case}: no history");
        let h = checked(out, &[body], 0.01, Reach { made, moved: grown }, &|_| picks.len() > 1);
        let (picked, _) = crate::scx::ops::blend::picked_edges(body, picks).unwrap();
        let mut blended = BTreeSet::new();
        for (i, f) in h.faces.iter().enumerate() {
            for o in &f.origins {
                match *o {
                    FaceOrigin::Edge { operand: 0, edge } => {
                        blended.insert(edge);
                        assert!(f.origins.iter().all(|o| matches!(o, FaceOrigin::Edge { .. })), "{case}: face {i} {f:?}");
                    }
                    FaceOrigin::Face { operand: 0, face } => {
                        if let (Some(now), Some(was)) = (out.planar_face(i), body.planar_face(face)) {
                            let (n, m) = (now.x.cross(now.y), was.x.cross(was.y));
                            assert!(n.cross(m).length() < 1e-9 && (now.origin - was.origin).dot(m).abs() < 1e-6, "{case}: face {i} {f:?}");
                        }
                    }
                    _ => panic!("{case}: face {i} {f:?}"),
                }
            }
        }
        assert_eq!(blended, picked.into_iter().collect(), "{case}: the edges blended");
    }

    /// A 60 x 40 x 30 block with a notch `deep` deep, 15 wide and 15 tall in its side y = 40, and
    /// the middle of the edge along the notch's back under its ceiling.
    fn notched_block(deep: f64) -> (Body, Vec3) {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 30.0)).unwrap();
        let notch = crate::box_solid(Vec3::new(20.0, 40.0 - deep, 5.0), Vec3::new(35.0, 50.0, 20.0)).unwrap();
        (crate::boolean(&block, &notch, crate::BoolOp::Cut).unwrap().unwrap(), Vec3::new(27.5, 40.0 - deep, 20.0))
    }

    /// #29481: a chamfer of an inside edge wider than the face beside it (the ceiling of a notch
    /// 2 deep) is clipped at the block's side, and said where none of its faces came from, so
    /// none of them could keep a sketch. Now each is the block's face it was, or the chamfer of
    /// the picked edge, as for a chamfer that fits (1.5). By `d` down the notch's back and `e`
    /// along its ceiling the section is the triangle `d e / 2`, less, past the side, the one it is
    /// similar to by `(e - 2) / e`, over the notch's 15. The ceiling is covered and the chamfer is
    /// new, so there are as many faces as before.
    ///
    /// Test change (scx 0.2.0): the plain chamfer refused 2.5 and 4. It builds them clipped at the
    /// block's side as well, so it is asked for the same volume.
    #[test]
    fn a_chamfer_wider_than_the_face_beside_it_keeps_where_every_face_came_from() {
        use crate::history::FaceOrigin;
        let (body, pick) = notched_block(2.0);
        let before = crate::measure(&body).unwrap().volume;
        assert!((before - (72_000.0 - 450.0)).abs() < 1e-6, "{before}");
        let section = |d: f64, e: f64| d * e / 2.0 * (1.0 - ((e - 2.0).max(0.0) / e).det_powi(2));
        let mut cases = vec![(1.5, 1.5, chamfer_carrying_face(&body, &[pick], 1.5).unwrap())];
        for d in [2.5, 4.0] {
            let plain = chamfer(&body, &[pick], d).unwrap();
            assert!(plain.validity().is_empty(), "{d}: {:?}", plain.validity());
            let (got, want) = (crate::measure(&plain).unwrap().volume - before, 15.0 * section(d, d));
            assert!((got - want).abs() < 1e-6, "{d}: added {got}, want {want}");
            cases.push((d, d, chamfer_carrying_face(&body, &[pick], d).unwrap()));
        }
        // By two distances: which of the two runs along the ceiling is the kernel's choice, and
        // `flip` takes the other.
        let two = [false, true].map(|flip| chamfer_sides_carrying_face(&body, &[pick], 2.5, ChamferSide::Distance(4.0), flip).unwrap());
        let added = |b: &Body| crate::measure(b).unwrap().volume - before;
        let ceiling_long = added(&two[0]) < added(&two[1]);
        for (out, long) in two.into_iter().zip([ceiling_long, !ceiling_long]) {
            let (d, e) = if long { (2.5, 4.0) } else { (4.0, 2.5) };
            cases.push((d, e, out));
        }
        for (d, e, out) in &cases {
            let case = format!("{d} by {e}");
            assert!(out.validity().is_empty(), "{case}: {:?}", out.validity());
            let want = 15.0 * section(*d, *e);
            assert!((added(out) - want).abs() < 1e-6, "{case}: added {}, want {want}", added(out));
            assert_eq!(out.face_count(), if *e > 2.0 { body.face_count() } else { body.face_count() + 1 }, "{case}");
            assert_faces_known(&case, &body, out, &[pick], d.max(*e), d.max(*e));
            // every face of the block but the covered ceiling is still there, each once
            let h = out.history().unwrap();
            let of = |f: usize| h.faces.iter().filter(|p| p.origins.contains(&FaceOrigin::Face { operand: 0, face: f })).count();
            let gone: Vec<usize> = (0..body.face_count()).filter(|&f| of(f) == 0).collect();
            assert!((0..body.face_count()).all(|f| of(f) <= 1), "{case}");
            assert_eq!(gone.len(), usize::from(*e > 2.0), "{case}: {gone:?}");
            for f in gone {
                let plane = body.planar_face(f).unwrap();
                assert!((plane.origin.z - 20.0).abs() < 1e-9 && plane.x.cross(plane.y).z.abs() > 1.0 - 1e-9, "{case}: {plane:?} is gone");
            }
        }
    }

    /// The same of several edges in one chamfer, each face made of its own edge: the four edges
    /// round a racetrack pocket's floor, one circle round a round pocket's, both floor edges of a
    /// slot through a cylinder, and two edges of one notch that meet in its corner.
    ///
    /// Test change (scx 0.2.0): the plain chamfer refused the notch's corner too. It builds it now, clipped
    /// at the block's side: over the 2 to that side each edge's section is `2.5^2 / 2 - 0.5^2 / 2 = 3`,
    /// 15 long, and in the corner the two share `(2.5^3 - 0.5^3) / 3`.
    #[test]
    fn a_chamfer_of_several_edges_past_their_rims_keeps_which_edge_made_each_face() {
        let cut = |a: &Body, b: &Body| crate::boolean(a, b, crate::BoolOp::Cut).unwrap().unwrap();
        let pocketed = |segs: Vec<Seg2>| {
            let plate = crate::box_solid(Vec3::ZERO, Vec3::new(60.0, 60.0, 10.0)).unwrap();
            let pocket = crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 9.5, 11.0).unwrap().pop().unwrap();
            cut(&plate, &pocket)
        };
        let track = pocketed(vec![
            Seg2::Line { a: Vec2::new(20.0, 9.0), b: Vec2::new(40.0, 9.0) },
            Seg2::Arc { center: Vec2::new(40.0, 15.0), radius: 6.0, start: -std::f64::consts::FRAC_PI_2, sweep: PI },
            Seg2::Line { a: Vec2::new(40.0, 21.0), b: Vec2::new(20.0, 21.0) },
            Seg2::Arc { center: Vec2::new(20.0, 15.0), radius: 6.0, start: std::f64::consts::FRAC_PI_2, sweep: PI },
        ]);
        let round = pocketed(vec![Seg2::Arc { center: Vec2::new(30.0, 30.0), radius: 20.0, start: std::f64::consts::FRAC_PI_4, sweep: 2.0 * PI }]);
        let rod = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let slotted = cut(&rod, &crate::box_solid(Vec3::new(9.5, -2.0, -1.0), Vec3::new(11.0, 2.0, 21.0)).unwrap());
        let (notched, under) = notched_block(2.0);
        let cases = [
            (
                "racetrack",
                track,
                vec![Vec3::new(30.0, 9.0, 9.5), Vec3::new(46.0, 15.0, 9.5), Vec3::new(30.0, 21.0, 9.5), Vec3::new(14.0, 15.0, 9.5)],
                1.0,
            ),
            ("round pocket", round, vec![Vec3::new(50.0, 30.0, 9.5)], 1.0),
            ("slot", slotted, vec![Vec3::new(9.5, -2.0, 10.0), Vec3::new(9.5, 2.0, 10.0)], 0.5),
            ("notch corner", notched, vec![under, Vec3::new(20.0, 38.0, 12.5)], 2.5),
        ];
        for (case, body, picks, d) in &cases {
            if *case == "notch corner" {
                let added = crate::measure(&chamfer(body, picks, *d).unwrap()).unwrap().volume - crate::measure(body).unwrap().volume;
                let want = 2.0 * 15.0 * 3.0 - (15.625 - 0.125) / 3.0;
                assert!((added - want).abs() < 1e-6, "{case}: added {added}, want {want}");
            } else {
                assert!(chamfer(body, picks, *d).is_err(), "{case} fits");
            }
            let out = chamfer_carrying_face(body, picks, *d).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_faces_known(case, body, &out, picks, d * 2.0_f64.sqrt(), d * 2.0_f64.sqrt());
            if *case == "notch corner" {
                continue; // by two distances the kernel makes one face of both edges at such a corner, past the rims or not
            }
            let sides = chamfer_sides_carrying_face(body, picks, 0.8 * d, ChamferSide::Distance(*d), false).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_faces_known(&format!("{case} by sides"), body, &sides, picks, d * 2.0_f64.sqrt(), d * 2.0_f64.sqrt());
        }
    }

    /// A round of the edge a ledge makes with a wall it stands out of, 0.004 wider than the ledge,
    /// rolls onto the ledge's far edge, and its faces say where they came from
    /// (tangency-labs/solidcraft#41435: it was built on the ledge carried on and cut off there, up
    /// to a step 3e-6 high, 1.6e-4 mm³ too much). By hand: its centre is `h` over the ledge, with
    /// `h^2 + 0.004^2 = r^2`, and its section is the 2.496 x `h` under the centre less the part of the
    /// ball's disc in it, over the ledge's 20.
    /// A chamfer as wide runs on past the ledge as if that went on, less the 0.004 cut off there.
    #[test]
    fn a_blend_hardly_wider_than_its_ledge_keeps_where_every_face_came_from() {
        let (wide, r) = (2.496_f64, 2.5_f64);
        let wall = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
        let ledge = crate::box_solid(Vec3::new(-wide, 10.0, 1.5), Vec3::new(5.0, 30.0, 16.8)).unwrap();
        let body = crate::boolean(&wall, &ledge, crate::BoolOp::Union).unwrap().unwrap();
        let pick = Vec3::new(0.0, 20.0, 16.8);
        let before = crate::measure(&body).unwrap().volume;
        let past = r - wide;
        let h = (r * r - past * past).sqrt();
        let disc = 0.5 * (r * r * (PI / 2.0 - (past / r).det_asin()) - past * h);
        let (round, gone) = fillet_removing(&body, &[pick], r, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty());
        let chamfered = chamfer_carrying_face(&body, &[pick], r).unwrap();
        let long = r * 2.0_f64.sqrt();
        for (case, out, section, [made, grown]) in
            [("round", round, wide * h - disc, [r, 1.01 * r]), ("chamfer", chamfered, (r * r - past * past) / 2.0, [long, long])]
        {
            assert!(out.validity().is_empty(), "{case}: {:?}", out.validity());
            let added = crate::measure(&out).unwrap().volume - before;
            assert!((added - 20.0 * section).abs() < 1e-6, "{case}: {added} against {}", 20.0 * section);
            assert_faces_known(case, &body, &out, &[pick], made, grown);
        }
    }

    /// #40403: a wall split into flat pieces, as a cut across a bend line leaves it on an unfolded
    /// sheet, is one wall: a chamfer or round of 3 in the inside corner `d` before the split keeps
    /// all it adds, 3 x 3 / 2 a mm of the corner's height, or (1 - pi / 4) x 3 x 3. It stopped at the
    /// split (d = 1: 5 of 9 mm³ on a plate 2 thick). Where the split is past the blend it is
    /// the plain blend's own.
    #[test]
    fn a_concave_blend_runs_on_past_a_split_of_its_wall() {
        let corner = [[-20.0, -20.0], [30.0, -20.0], [30.0, 0.0], [0.0, 0.0], [0.0, 20.0], [-20.0, 20.0]];
        let corner = corner.map(|[x, y]| Vec2::new(x, y));
        let region = Region2 { outer: Loop2::polygon(&corner), holes: vec![] };
        let floor = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        for h in [2.0, 12.0] {
            let whole = crate::build::extrude(&floor, std::slice::from_ref(&region), 0.0, h).unwrap().remove(0);
            let before = crate::measure(&whole).unwrap().volume;
            let pick = Vec3::new(0.0, 0.0, h / 2.0);
            for d in [4.0, 2.0, 1.0, 0.5] {
                let across = Plane { origin: Vec3::new(0.0, d, 0.0), x: Vec3::Z, y: Vec3::X };
                let across = crate::splitface::SplitTool::Plane(across);
                let crossed: Vec<usize> =
                    (0..whole.face_count()).filter(|&f| crate::splitface::split_faces_with_map(&whole, &[f], &across).is_ok()).collect();
                let body = crate::splitface::split_faces_with_map(&whole, &crossed, &across).unwrap().0;
                assert_eq!(body.face_count(), whole.face_count() + 4, "h {h}, d {d}");
                let blends = [
                    ("chamfer", chamfer_carrying_face(&body, &[pick], 3.0), 4.5),
                    ("round", fillet_carrying(&body, &[pick], 3.0, FilletTurn::Mitre).map(|(b, _)| b), (1.0 - std::f64::consts::FRAC_PI_4) * 9.0),
                ];
                for (what, out, section) in blends {
                    let out = out.unwrap_or_else(|e| panic!("{what}, h {h}, d {d}: {e}"));
                    assert!(out.validity().is_empty(), "{what}, h {h}, d {d}: {:?}", out.validity());
                    let added = crate::measure(&out).unwrap().volume - before;
                    assert!((added - section * h).abs() < 1e-6 * h, "{what}, h {h}, d {d}: {added}");
                    // (the wall behind stays in its two pieces)
                    assert!(out.face_count() > whole.face_count() + 1, "{what}, h {h}, d {d}: {} faces", out.face_count());
                }
            }
        }
    }

    /// The carried-on sequence checks each step as it is built, whatever the evaluation around it
    /// checks: a step the check refuses gives the kernel's refusal, not a body the feature's check
    /// refuses later.
    #[test]
    fn a_carried_on_blend_checks_each_step_whatever_the_evaluation_checks() {
        let body = boss_on_rounded_plate();
        for mode in crate::Validation::ALL {
            let seen = std::cell::Cell::new(None);
            let (out, deferred) = crate::validation::validating(mode, || {
                concave_overflow_round(&body, BOSS_EDGE, 8.0, |carried| {
                    seen.set(Some(crate::validation::step()));
                    chamfer(carried, &[BOSS_EDGE], 8.0)
                })
            });
            assert!(matches!(out, Ok(Some(_))), "{mode:?}");
            assert_eq!(seen.get(), Some(crate::validation::Step::Check), "{mode:?}");
            assert!(!deferred, "{mode:?}: no step's check is left for the feature");
        }
    }

    /// Just past the largest chamfer that fits (5.70, the plate's face ending 5.7031 from the edge), the old kernel fails it as an operation instead of
    /// sizing it; carried on it builds, and the chamfer grows with its distance through there.
    /// Test change (decision 99, scx PF5783): each foot on the boss is `d` round its circle,
    /// not the chord `d` ([`boss_chamfer_sides_section`]); the plate's foot, which is what reaches
    /// past the face, is the same in either law.
    #[test]
    fn a_concave_chamfer_just_past_its_face_builds() {
        let body = boss_on_rounded_plate();
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((chamfer(&body, &[BOSS_EDGE], 5.72)).is_ok());
        let before = crate::measure(&body).unwrap().volume;
        let mut last = before;
        for d in [5.69, 5.7, 5.71, 5.72, 5.75, 5.8] {
            let out = chamfer_carrying_face(&body, &[BOSS_EDGE], d).unwrap_or_else(|e| panic!("{d}: {e}"));
            let v = crate::measure(&out).unwrap().volume;
            let (_, _, area) = boss_chamfer_section(d);
            assert!(v > last && (24.0 * area - (v - before)).abs() < 0.01, "{d}: {v}");
            last = v;
        }
    }

    /// tangency-labs/solidcraft#20515: a 40 x 30 x 6 block with a pocket 20 x 10 x 2 in its top
    /// (x 10 to 30, y 10 to 20) and a slot through the pocket's floor from y = 11 to 11 + w, so
    /// that the floor left along the wall y = 10 is a strip 1 wide. A chamfer of that wall's foot
    /// wider than 1 runs on past the strip and is cut off at the slot's wall. Picked with another
    /// edge it was refused, though each builds alone and as features one after the other.
    ///
    /// By hand: a chamfer `f` along the floor and `u` up the wall adds the triangle `f u / 2` over
    /// the pocket's 20, less, over a strip 1 wide, the triangle past it, `(f - 1)^2 u / (2 f)`.
    /// The body before is 7200 - 400 - 80 w: 6160 at w 8 (a strip along both walls), 6400 at w 5
    /// (the floor along the wall y = 20 is 4 wide, so its chamfer fits).
    /// - 1.5 equal: 1.125 - 0.125 = 1 over a strip, 20 mm^3 each, and 22.5 on the wide floor;
    /// - 2 along the floor and 1 up the wall: 1 - 0.25 = 0.75, 15 mm^3 each;
    /// - 1.5 at 45 degrees: as 1.5 equal;
    /// - 1.5 with the block's top edge y = 0 as well: that takes 1.125 x 40 = 45 off.
    #[test]
    fn chamfers_wider_than_a_strip_of_floor_build_together_as_one_after_the_other() {
        let block = |w: f64| {
            let b = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 6.0)).unwrap();
            let pocket = crate::box_solid(Vec3::new(10.0, 10.0, 4.0), Vec3::new(30.0, 20.0, 7.0)).unwrap();
            let slot = crate::box_solid(Vec3::new(10.0, 11.0, -1.0), Vec3::new(30.0, 11.0 + w, 5.0)).unwrap();
            let b = crate::boolean(&b, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
            crate::boolean(&b, &slot, crate::BoolOp::Cut).unwrap().unwrap()
        };
        let [front, back, top] = [Vec3::new(20.0, 10.0, 4.0), Vec3::new(20.0, 20.0, 4.0), Vec3::new(20.0, 0.0, 6.0)];
        let equal: &dyn Fn(&Body, &[Vec3]) -> Result<Body> = &|b, at| chamfer_carrying_face(b, at, 1.5);
        let two: &dyn Fn(&Body, &[Vec3]) -> Result<Body> = &|b, at| chamfer_sides_carrying_face(b, at, 2.0, ChamferSide::Distance(1.0), false);
        let angle: &dyn Fn(&Body, &[Vec3]) -> Result<Body> =
            &|b, at| chamfer_sides_carrying_face(b, at, 1.5, ChamferSide::Angle(std::f64::consts::FRAC_PI_4), false);
        for (name, w, picks, make, want) in [
            ("equal", 8.0, vec![front, back], equal, 6200.0),
            ("two distances", 8.0, vec![front, back], two, 6190.0),
            ("an angle", 8.0, vec![front, back], angle, 6200.0),
            ("one on a wide floor", 5.0, vec![front, back], equal, 6442.5),
            ("with the top edge", 8.0, vec![front, back, top], equal, 6155.0),
        ] {
            let body = block(w);
            for reversed in [false, true] {
                let mut at = picks.clone();
                if reversed {
                    at.reverse();
                }
                let together = make(&body, &at).unwrap_or_else(|e| panic!("{name}, reversed {reversed}: {e}"));
                let in_turn = at.iter().fold(body.clone(), |b, p| make(&b, &[*p]).unwrap_or_else(|e| panic!("{name}, {p:?} alone: {e}")));
                for (how, out) in [("together", together), ("one after the other", in_turn)] {
                    assert!(out.validity().is_empty(), "{name}, {how}, reversed {reversed}: {:?}", out.validity());
                    let got = crate::measure(&out).unwrap().volume;
                    assert!((got - want).abs() < 1e-6, "{name}, {how}, reversed {reversed}: {got}, not {want}");
                }
            }
        }
    }

    /// A pocket's floor chamfered past its rim, picked with an edge beside a strip of floor: the
    /// floor's edges are built together and clipped at the top, then the strip's edge alone.
    ///
    /// A 100 x 30 x 10 plate with a racetrack pocket 0.5 deep (straights 20 long, ends r 6) and,
    /// apart from it, a pocket 2 deep with a slot through its floor that leaves strips 1 wide.
    /// By hand, 2 along the floor and 1 up the wall: on the racetrack the section below the top,
    /// s / 2 + z <= 1 and z <= h = 0.5, is 2 (h - h^2 / 2) = 0.75, over 2 x 20 of straights and
    /// turned about the ends' axes, by Pappus 2 pi (6 x 0.75 - 2^2 (1 - (1 - h)^3) / 6); over the
    /// strip the triangle 1 less what runs past it, 0.25, along 20: 15.
    #[test]
    fn a_two_distance_chamfer_past_a_pockets_rim_builds_with_an_edge_beside_a_strip() {
        let (h, r) = (0.5, 6.0);
        let cut = |b: &Body, tool: &Body| crate::boolean(b, tool, crate::BoolOp::Cut).unwrap().unwrap();
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(100.0, 30.0, 10.0)).unwrap();
        let track = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(20.0, 9.0), b: Vec2::new(40.0, 9.0) },
                Seg2::Arc { center: Vec2::new(40.0, 15.0), radius: r, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
                Seg2::Line { a: Vec2::new(40.0, 21.0), b: Vec2::new(20.0, 21.0) },
                Seg2::Arc { center: Vec2::new(20.0, 15.0), radius: r, start: std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
            ],
        };
        let floor = 10.0 - h;
        let racetrack = crate::build::extrude(&Plane::XY, &[Region2 { outer: track, holes: vec![] }], floor, 11.0).unwrap().pop().unwrap();
        let pocket = crate::box_solid(Vec3::new(60.0, 10.0, 8.0), Vec3::new(80.0, 20.0, 11.0)).unwrap();
        let slot = crate::box_solid(Vec3::new(60.0, 11.0, -1.0), Vec3::new(80.0, 19.0, 9.0)).unwrap();
        let body = cut(&cut(&cut(&plate, &racetrack), &pocket), &slot);
        let picks = [
            Vec3::new(30.0, 9.0, floor),
            Vec3::new(46.0, 15.0, floor),
            Vec3::new(30.0, 21.0, floor),
            Vec3::new(14.0, 15.0, floor),
            Vec3::new(70.0, 10.0, 8.0),
        ];
        let out = chamfer_sides_carrying_face(&body, &picks, 2.0, ChamferSide::Distance(1.0), false).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        let section = 2.0 * (h - h * h / 2.0);
        let turn = 2.0 * std::f64::consts::PI * (r * section - 4.0 * (1.0 - (1.0 - h).det_powi(3)) / 6.0);
        let want = 2.0 * 20.0 * section + turn + 15.0;
        let added = crate::measure(&out).unwrap().volume - crate::measure(&body).unwrap().volume;
        assert!((added - want).abs() < 1e-9 * want, "added {added}, want {want}");
    }

    /// The same on larger blocks: whether the two chamfers cut each other off is told from what they
    /// take and add, not from the size of the part. A pocket 5 x 14 x 4 in the middle of a block `s`
    /// x `s` x `s / 2`, and a slot that leaves 4 of its floor along the walls. By hand, at 2 mm the
    /// legs just meet on the wall and the foot adds what the rim takes (5 x 2 x 2 / 2 = 10 each); 0.05
    /// more each and they overlap by 0.1, so one cuts 0.1 off the other. The block is flat all round,
    /// or has a bore or a spline side away from the pocket, whose volume is integrated.
    #[test]
    fn a_walls_foot_and_rim_overlap_the_same_on_a_part_of_any_size() {
        let cut = |b: &Body, tool: &Body| crate::boolean(b, tool, crate::BoolOp::Cut).unwrap().unwrap();
        let mut wrong = Vec::new();
        for s in [40.0, 100.0, 400.0, 1000.0] {
            let (x, y, h) = (s / 2.0 - 2.5, s / 2.0 - 7.0, s / 2.0);
            let flat = crate::box_solid(Vec3::ZERO, Vec3::new(s, s, h)).unwrap();
            let bore = crate::cylinder(Vec3::new(s / 8.0, s / 8.0, -1.0), Vec3::Z, s / 16.0, h + 2.0).unwrap();
            let [a, b, c, d] = [[0.0, 0.0], [s, 0.0], [s, s], [0.0, s]].map(|[x, y]| Vec2::new(x, y));
            let side = Seg2::Cubic { p0: b, p1: Vec2::new(1.2 * s, 0.3 * s), p2: Vec2::new(0.9 * s, 0.7 * s), p3: c };
            let outer = Loop2 { segs: vec![Seg2::Line { a, b }, side, Seg2::Line { a: c, b: d }, Seg2::Line { a: d, b: a }] };
            let spline = crate::build::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, h).unwrap().remove(0);
            for (name, block) in [("bore", cut(&flat, &bore)), ("flat", flat), ("spline", spline)] {
                let pocket = crate::box_solid(Vec3::new(x, y, h - 4.0), Vec3::new(x + 5.0, y + 14.0, h + 1.0)).unwrap();
                let b = cut(&block, &pocket);
                let slotted =
                    |strip: f64| cut(&b, &crate::box_solid(Vec3::new(x, y + strip, -1.0), Vec3::new(x + 5.0, y + 14.0 - strip, h - 1.0)).unwrap());
                let [foot, rim] = [Vec3::new(s / 2.0, y, h - 4.0), Vec3::new(s / 2.0, y, h)];
                // a strip of 1: the two chamfers don't meet, and both are built
                let (wide, narrow) = (slotted(4.0), slotted(1.0));
                let before = crate::measure(&narrow).unwrap().volume;
                for at in [[foot, rim], [rim, foot]] {
                    for d in [2.05, 2.25] {
                        let out = chamfer_carrying_face(&wide, &at, d);
                        if !out.as_ref().is_err_and(|e| matches!(e.peeled(), KernelError::TooLarge(_))) {
                            wrong.push(format!("{name} {s}, {at:?}, {d}: {:?}", out.map(|b| crate::measure(&b).unwrap().volume)));
                        }
                    }
                    let got = chamfer_carrying_face(&narrow, &at, 1.5).map(|b| crate::measure(&b).unwrap().volume - before);
                    // the foot adds 5 (1.125 - 0.125) and the rim takes 5 x 1.125
                    if !got.as_ref().is_ok_and(|g| (g + 0.625).abs() < 1e-6 + 1e-12 * before) {
                        wrong.push(format!("{name} {s}, {at:?}, strip: {got:?}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The foot and the rim of one wall, picked together with legs that overlap on it, stay refused:
    /// one after the other they give two different parts. The block is 40 x 30 x 10 with a pocket
    /// 20 x 14 x 4 and a slot through its floor that leaves `strip` of it along the walls. By hand
    /// the two chamfers of `d` are independent while `2 d <= 4`: at 1.5 over a strip of 1 the foot
    /// adds 20 (1.125 - 0.125) and the rim takes 20 x 1.125, 9440 - 2.5.
    #[test]
    fn a_walls_foot_and_rim_chamfered_past_each_other_stay_refused() {
        let block = |strip: f64| {
            let b = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
            let pocket = crate::box_solid(Vec3::new(10.0, 8.0, 6.0), Vec3::new(30.0, 22.0, 15.0)).unwrap();
            let slot = crate::box_solid(Vec3::new(10.0, 8.0 + strip, -1.0), Vec3::new(30.0, 22.0 - strip, 8.0)).unwrap();
            let b = crate::boolean(&b, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
            crate::boolean(&b, &slot, crate::BoolOp::Cut).unwrap().unwrap()
        };
        let [foot, rim] = [Vec3::new(20.0, 8.0, 6.0), Vec3::new(20.0, 8.0, 10.0)];
        for at in [[foot, rim], [rim, foot]] {
            let apart = chamfer_carrying_face(&block(1.0), &at, 1.5).unwrap();
            let got = crate::measure(&apart).unwrap().volume;
            assert!((got - 9437.5).abs() < 1e-6, "{at:?}: {got}");
            for d in [2.5, 3.5] {
                let equal = chamfer_carrying_face(&block(4.0), &at, d);
                assert!(equal.as_ref().is_err_and(|e| matches!(e.peeled(), KernelError::TooLarge(_))), "{at:?}, {d}: {:?}", equal.as_ref().err());
                let two = chamfer_sides_carrying_face(&block(4.0), &at, 1.5, ChamferSide::Distance(d), false);
                assert!(two.as_ref().is_err_and(|e| matches!(e.peeled(), KernelError::TooLarge(_))), "{at:?}, 1.5 by {d}: {:?}", two.as_ref().err());
            }
        }
    }

    /// A round likewise: rounded 5.29 its contact on the plate's front face stays short of x 32.5
    /// (at 32.4970) and the body is the plain round; just past there the old kernel failed the
    /// round as an operation before the port to scx, and carried on it builds and grows with its radius. Its
    /// contact reaches under 0.05 past x 32.5, where the round stands under 2e-4 off the plate
    /// and the corner's arc drops under 1e-4: what it leaves out past the arc is far under the
    /// tolerance, and its material is its section over the boss's 24 mm.
    /// Test change: one face from the edge alone, not two: scx bfe147b99 extends the boss's bottom
    /// face over the end triangle at z -24, as solidcore did (a probe of 5.7 at 45° on this boss:
    /// the bottom face's origins are [Face 8, Edge 18], 14 faces in all, volume unchanged).
    #[test]
    fn a_concave_round_just_past_its_face_builds() {
        let body = boss_on_rounded_plate();
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((fillet(&body, &[BOSS_EDGE], 5.32)).is_ok());
        let (fits, _) = fillet_removing(&body, &[BOSS_EDGE], 5.29, FilletTurn::Mitre).unwrap();
        let plain = fillet(&body, &[BOSS_EDGE], 5.29).unwrap();
        assert_eq!(crate::encode_native_body(&fits).unwrap(), crate::encode_native_body(&plain).unwrap());
        let before = crate::measure(&body).unwrap();
        let mut last = before.volume;
        for r in [5.29, 5.32, 5.33, 5.34] {
            let (out, gone) = fillet_removing(&body, &[BOSS_EDGE], r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("r {r}: {e}"));
            assert!(gone.is_empty());
            let (p, _, area) = boss_round_section(r);
            assert!(p.0 < 32.55, "r {r}: contact at x {}", p.0);
            let m = crate::measure(&out).unwrap();
            let added = m.volume - before.volume;
            assert!(m.shells == 1 && m.volume > last && (24.0 * area - added).abs() < 1e-3, "r {r}: added {added}");
            assert!(m.bbox.min.dist(before.bbox.min) < BOX_SLACK && m.bbox.max.dist(before.bbox.max) < BOX_SLACK, "r {r}: {:?}", m.bbox);
            // one face from the edge alone: the chamfer's, whole. Its end where the boss stops at
            // z -24, a triangle in the plane of the boss's bottom face, is the bottom face extended
            // over it, which lists the edge among its origins as well (as solidcore did)
            assert_eq!(faces_from_edge(&out, &body, BOSS_EDGE), 1, "r {r}");
            last = m.volume;
        }
    }

    /// An L 20 long, 5 thick, its floor reaching `floor` and its wall `wall` past the inside edge at x = y = 5.
    fn ell(floor: f64, wall: f64) -> Body {
        let foot = crate::box_solid(Vec3::ZERO, Vec3::new(5.0 + floor, 5.0, 20.0)).unwrap();
        let back = crate::box_solid(Vec3::ZERO, Vec3::new(5.0, 5.0 + wall, 20.0)).unwrap();
        crate::boolean(&foot, &back, crate::BoolOp::Union).unwrap().unwrap()
    }

    /// The L's inside edge.
    const ELL_EDGE: Vec3 = Vec3::new(5.0, 5.0, 10.0);

    /// [`ell`]'s volume without a blend.
    fn ell_volume(floor: f64, wall: f64) -> f64 {
        20.0 * (5.0 * (5.0 + floor) + 5.0 * wall)
    }

    /// The area under a circle of radius `r` about the origin, from x = `from` to `r`.
    fn circle_past(r: f64, from: f64) -> f64 {
        0.5 * (r * r * (PI / 2.0 - (from / r).det_asin()) - from * (r * r - from * from).sqrt())
    }

    /// The section between two square faces and a circle of radius `r` tangent to both, less what stands past
    /// an end `leg` from the corner, for each of `legs`.
    fn round_cut_at(r: f64, legs: &[f64]) -> f64 {
        let past = |leg: f64| if leg < r { r * (r - leg) - (PI / 4.0 * r * r - circle_past(r, r - leg)) } else { 0.0 };
        (1.0 - PI / 4.0) * r * r - legs.iter().map(|&l| past(l)).sum::<f64>()
    }

    /// The section under a ball of radius `r` that touches the long leg and the end of the short one, `short`
    /// from the corner. It touches the long leg sqrt(2 r short - short^2) from the corner.
    fn round_over_an_end(r: f64, short: f64) -> f64 {
        let touch = (2.0 * r * short - short * short).sqrt();
        short * touch - circle_past(r, r - short)
    }

    fn ell_rounded(floor: f64, wall: f64, r: f64) -> Result<Body> {
        fillet_removing(&ell(floor, wall), &[ELL_EDGE], r, FilletTurn::Mitre).map(|(b, _)| b)
    }

    fn volume_of(b: &Body) -> f64 {
        crate::measure(b).unwrap().volume
    }

    /// Decision 256 (APP-193, scx #2624): a round longer than both legs of an L touches neither. It is refused,
    /// and the refusal names 35, which builds; up to there each round is the round's section over the length.
    /// The round of 36 came out at 13052.574 mm^3, higher at the one end than at the other.
    #[test]
    fn a_round_longer_than_both_legs_is_refused_and_names_the_one_that_fits() {
        for r in [20.0, 34.9, 35.0] {
            let v = volume_of(&ell_rounded(35.0, 35.0, r).unwrap_or_else(|e| panic!("r {r}: {e}")));
            let by_hand = ell_volume(35.0, 35.0) + 20.0 * round_cut_at(r, &[]);
            assert!((v - by_hand).abs() < 1e-3, "r {r}: {v}, by hand {by_hand}");
        }
        for r in [35.001, 35.05, 35.14, 35.5, 36.0, 40.0, 60.0] {
            let e = ell_rounded(35.0, 35.0, r).err().unwrap_or_else(|| panic!("r {r} built"));
            assert!(matches!(e.peeled(), KernelError::TooLarge(_)), "r {r}: {e}");
            let fits = e.largest_fit().unwrap_or_else(|| panic!("r {r} names no radius: {e}"));
            assert!((fits - 35.0).abs() < 0.02, "r {r} names {fits}: {e}");
            assert!(ell_rounded(35.0, 35.0, fits).is_ok(), "r {r}: {fits} is said to build");
        }
        // Longer than the long leg too, whichever of the two it is.
        for (floor, wall) in [(35.0, 60.0), (60.0, 35.0)] {
            let e = ell_rounded(floor, wall, 70.0).err().unwrap_or_else(|| panic!("{floor} x {wall} built"));
            assert!(matches!(e.peeled(), KernelError::TooLarge(_)), "{floor} x {wall}: {e}");
        }
    }

    /// Where one leg is long enough the ball rolls on over the short one's end, by hand: as scx builds it, and
    /// with a face carried on, whichever face that is (with the short one the round is cut off at its end).
    #[test]
    fn a_round_longer_than_one_leg_builds() {
        for (floor, wall) in [(35.0, 60.0), (60.0, 35.0)] {
            let (body, before) = (ell(floor, wall), ell_volume(floor, wall));
            for r in [36.0, 40.0, 59.0, 61.0] {
                let over = before + 20.0 * round_over_an_end(r, 35.0);
                let v = volume_of(&ell_rounded(floor, wall, r).unwrap_or_else(|e| panic!("{floor} x {wall}, r {r}: {e}")));
                assert!((v - over).abs() < 1e-3, "{floor} x {wall}, r {r}: {v}, by hand {over}");
                let blend = |b: &Body| crate::scx::ops::blend::fillet(b, &[ELL_EDGE], r, FilletTurn::Mitre);
                let carried = concave_rolling_round(&body, ELL_EDGE, r, blend).unwrap().unwrap_or_else(|| panic!("{floor} x {wall}, r {r}"));
                let (v, cut) = (volume_of(&carried), before + 20.0 * round_cut_at(r, &[35.0]));
                assert!((v - over).abs() < 1e-3 || (v - cut).abs() < 1e-3, "{floor} x {wall}, r {r}: {v}, by hand {over} or {cut}");
            }
        }
    }

    /// The ball over the short leg's end that touches the long one exactly at its own end uses both legs up, and
    /// is right (scx's own case). With the long leg 0.001 shorter it touches neither; 0.1 longer, some is left.
    #[test]
    fn a_round_that_uses_the_long_leg_up_exactly_builds() {
        let (r, short) = (36.0, 35.0);
        let long = 1295.0_f64.sqrt();
        for more in [0.0, 0.1] {
            for (floor, wall) in [(short, long + more), (long + more, short)] {
                let v = volume_of(&ell_rounded(floor, wall, r).unwrap_or_else(|e| panic!("{floor} x {wall}: {e}")));
                let by_hand = ell_volume(floor, wall) + 20.0 * round_over_an_end(r, short);
                assert!((v - by_hand).abs() < 1e-3, "{floor} x {wall}: {v}, by hand {by_hand}");
            }
        }
        for (floor, wall) in [(short, long - 1e-3), (long - 1e-3, short)] {
            assert!(ell_rounded(floor, wall, r).is_err(), "{floor} x {wall} built");
        }
    }

    /// Another face level with a leg, elsewhere on the part, is not the leg: the round past both legs is refused
    /// all the same.
    #[test]
    fn a_face_level_with_a_leg_elsewhere_does_not_let_a_round_past_both_legs_through() {
        let add = |to: Body, lo: Vec3, hi: Vec3| crate::boolean(&to, &crate::box_solid(lo, hi).unwrap(), crate::BoolOp::Union).unwrap().unwrap();
        // A block on a lower bar, its top level with the floor's; and turned, its side level with the wall's.
        let floor = add(ell(35.0, 35.0), Vec3::new(-25.0, 0.0, 0.0), Vec3::new(5.0, 2.0, 20.0));
        let floor = add(floor, Vec3::new(-30.0, 0.0, 0.0), Vec3::new(-20.0, 5.0, 20.0));
        let wall = add(ell(35.0, 35.0), Vec3::new(0.0, -25.0, 0.0), Vec3::new(2.0, 5.0, 20.0));
        let wall = add(wall, Vec3::new(0.0, -30.0, 0.0), Vec3::new(5.0, -20.0, 20.0));
        // The bar's 20 x 2 beside the L and outside the block, and the block's 10 x 5.
        let before = ell_volume(35.0, 35.0) + 20.0 * (20.0 * 2.0 + 10.0 * 5.0);
        for (name, body) in [("floor", floor), ("wall", wall)] {
            assert!((volume_of(&body) - before).abs() < 1e-6, "{name}: {}", volume_of(&body));
            let round = |r: f64| fillet_removing(&body, &[ELL_EDGE], r, FilletTurn::Mitre).map(|(b, _)| b);
            let (v, by_hand) = (volume_of(&round(35.0).unwrap()), before + 20.0 * round_cut_at(35.0, &[]));
            assert!((v - by_hand).abs() < 1e-3, "{name}: {v}, by hand {by_hand}");
            for r in [35.1, 36.0] {
                let e = round(r).err().unwrap_or_else(|| panic!("{name}, r {r} built"));
                assert!(matches!(e.peeled(), KernelError::TooLarge(_)), "{name}, r {r}: {e}");
            }
        }
    }

    /// A wall that runs on smoothly into the round of its top: the ball touches that round with the wall's flat
    /// part gone and the floor too short, and the blend, cut at the floor's end, is right by hand.
    #[test]
    fn a_round_that_rolls_on_from_the_wall_onto_its_rounded_top_builds() {
        // The floor 30, the wall flat to 32 and then rounded 4 to its top at 36.
        let (floor, flat, top) = (30.0, 32.0, 4.0);
        let body = crate::fillet(&ell(floor, flat + top), &[Vec3::new(5.0, 5.0 + flat + top, 10.0)], top).unwrap();
        let before = ell_volume(floor, flat + top) - 20.0 * (1.0 - PI / 4.0) * top * top;
        assert!((volume_of(&body) - before).abs() < 1e-3);
        for r in [33.0_f64, 34.0, 36.0] {
            // The ball's centre from the wall's plane, and its contact on the top's round, just behind that plane.
            let centre = ((r + top) * (r + top) - (r - flat) * (r - flat)).sqrt() - top;
            let contact = (centre + top) * top / (r + top) - top;
            let under = r * (floor - contact) - (circle_past(r, centre - floor) - circle_past(r, centre - contact));
            let behind = -contact * flat + circle_past(top, top + contact);
            let by_hand = before + 20.0 * (under - behind);
            let v = volume_of(&fillet_removing(&body, &[ELL_EDGE], r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("r {r}: {e}")).0);
            assert!((v - by_hand).abs() < 1e-3, "r {r}: {v}, by hand {by_hand}");
        }
    }

    /// An outside edge's round past both far edges leaves the ball touching neither face too, and is right: what
    /// is left of a 10 x 10 bar under a circle of 12 about (-2, -2).
    #[test]
    fn an_outside_round_past_both_far_edges_still_builds() {
        let bar = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 20.0)).unwrap();
        let (body, _) = fillet_removing(&bar, &[Vec3::new(10.0, 10.0, 10.0)], 12.0, FilletTurn::Mitre).unwrap();
        let end = 140.0_f64.sqrt();
        let by_hand = 20.0 * (circle_past(12.0, 2.0) - circle_past(12.0, end) - 2.0 * (end - 2.0));
        assert!((volume_of(&body) - by_hand).abs() < 1e-3, "{}, by hand {by_hand}", volume_of(&body));
    }

    /// A chamfer, and a round given by its chord, keep their section past the legs' ends and are cut off there,
    /// at both alike: right as they are, and not refused with the rolling round of the same size.
    #[test]
    fn a_chamfer_and_a_chord_round_longer_than_both_legs_are_cut_off_at_both_ends() {
        let (body, before) = (ell(35.0, 35.0), ell_volume(35.0, 35.0));
        // 36 x 36 / 2 less a triangle of 1 x 1 past each leg's end
        let v = volume_of(&chamfer_carrying_face(&body, &[ELL_EDGE], 36.0).unwrap());
        assert!((before - 7500.0).abs() < 1e-9 && (v - 20440.0).abs() < 1e-3, "{v}");
        let v = volume_of(&crate::blend_variable::fillet_chord(&body, &[ELL_EDGE], 36.0 * 2.0_f64.sqrt()).unwrap());
        let by_hand = before + 20.0 * round_cut_at(36.0, &[35.0, 35.0]);
        assert!((v - by_hand).abs() < 1e-3, "{v}, by hand {by_hand}");
    }

    /// An L-shaped prism 40 tall, its notch's faces at x = 8 and y = 8, whose arm ends at x = -22
    /// in a face rounded 18 along its bottom and top edges: the arm's face in the notch (y = 8,
    /// 30 wide) turns into those rounds' arcs 12 from the notch's concave edge, at both caps.
    /// Rounded 22, the edge's contact line on that face (at x = -14) runs past both arcs (the old
    /// kernel refused it before the port to scx), and the round is built by carrying the face on. Its material is its section
    /// r^2 (1 - pi/4) over the edge's 40, less what stands past each arc: u past the contact
    /// line the round stands r - sqrt(r^2 - u^2) off the face and the arc lies
    /// 18 - sqrt(18^2 - (10 - u)^2) off the cap, for u from 0 to 10, where the arc starts (their
    /// product by Simpson's rule). The rounds' cylinders carry on over what is cut off there and
    /// the caps over the round's ends: one face more (11); the concave edge and the face's two
    /// cap edges gone, the round's two contact lines, two cap arcs and two edges on the
    /// cylinders new (27 edges); the edge's two ends gone, the contact lines' four new (18
    /// vertices). The face's sheet, whose two quarter circles each run on round their circle
    /// when continued, has to thicken for it.
    #[test]
    fn a_concave_round_runs_on_past_both_rounded_corners_of_its_face() {
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let outline = [(-22.0, 8.0), (8.0, 8.0), (8.0, -32.0), (70.0, -32.0), (70.0, 32.0), (-22.0, 32.0)].map(|(x, y)| Vec2::new(x, y));
        let prism = crate::build::extrude(&plane, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, 40.0).unwrap();
        let prism = prism.into_iter().next().unwrap();
        let body = fillet(&prism, &[Vec3::new(-22.0, 20.0, 0.0), Vec3::new(-22.0, 20.0, 40.0)], 18.0).unwrap();
        let before = crate::measure(&body).unwrap();
        let quarter = 1.0 - std::f64::consts::FRAC_PI_4;
        // the L's 4688 mm² over 40, less the two rounds along the arm's 24 mm end, to the
        // measure's accuracy (1e-8 of the volume)
        let rounded_prism = 187_520.0 - 2.0 * quarter * 324.0 * 24.0;
        assert!((before.volume - rounded_prism).abs() < 1e-8 * rounded_prism, "{}", before.volume);
        assert_eq!((before.faces, before.edges, before.vertices), (10, 24, 16));
        let pick = Vec3::new(8.0, 8.0, 20.0);
        let (r, corner, reach): (f64, f64, f64) = (22.0, 18.0, 10.0);
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((fillet(&body, &[pick], r)).is_ok());
        let past = |u: f64| (r - (r * r - u * u).sqrt()) * (corner - (corner * corner - (reach - u).det_powi(2)).sqrt());
        let n = 2000;
        let h = reach / f64::from(n);
        let past_arc =
            h / 3.0 * (past(0.0) + past(reach) + (1..n).map(|i| f64::from(if i % 2 == 1 { 4 } else { 2 }) * past(h * f64::from(i))).sum::<f64>());
        let (rounded, gone) = fillet_removing(&body, &[pick], r, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty());
        let m = crate::measure(&rounded).unwrap();
        let added = m.volume - before.volume;
        let full = quarter * r * r * 40.0;
        // the difference of two measures, each to its accuracy
        assert!(m.shells == 1 && (full - 2.0 * past_arc - added).abs() < 2e-8 * m.volume, "added {added} of {full} less {}", 2.0 * past_arc);
        assert_eq!((m.faces, m.edges, m.vertices), (11, 27, 18));
        assert!(m.bbox.min.dist(before.bbox.min) < BOX_SLACK && m.bbox.max.dist(before.bbox.max) < BOX_SLACK, "{:?}", m.bbox);
        assert_eq!(faces_from_edge(&rounded, &body, pick), 1);
        // the contact lines: on the notch's other face from cap to cap, on the arm's face between the arcs
        let on_arc = corner - (corner * corner - reach * reach).sqrt();
        for v in [Vec3::new(8.0, -14.0, 0.0), Vec3::new(8.0, -14.0, 40.0), Vec3::new(-14.0, 8.0, on_arc), Vec3::new(-14.0, 8.0, 40.0 - on_arc)] {
            assert!(has_vertex(&rounded, v, 1e-6), "no vertex at {v:?}");
        }
    }

    /// The L-shaped prism above with the top of its arm cut off by a plane that rises 1 in 2 from
    /// z = 24 at the arm's end (x = -22) to the top at x = 10, and the arm's end rounded 11 along
    /// its bottom edge and along its edge with that plane. The notch's concave edge now ends on
    /// the sloped plane, at z = 39, which is not square to it. Rounded 22, its contact line on the
    /// arm's face (at x = -14) runs past where that face turns into the bottom round's arc
    /// (x = -11) (the old kernel refused the round before the port to scx), and it is built by carrying the face on between the
    /// bottom and the sloped plane, whose plane holds the face's normal.
    ///
    /// Its material: s from the contact line toward the edge the round stands
    /// r - sqrt(r^2 - s^2) off the face and the plane is 28 + s / 2 up, which over the round's 22
    /// is 28 r^2 (1 - pi/4) + r^3 / 12; less what stands past the arc, u past the contact line
    /// r - sqrt(r^2 - u^2) off the face and 11 - sqrt(11^2 - (3 - u)^2) off the bottom, for u
    /// from 0 to 3 (Simpson's rule). One face more (12). The concave edge and the face's bottom
    /// edge are gone; the round's two contact lines, its arcs on the bottom and on the sloped
    /// plane and its edge on the bottom round's cylinder are new (30 edges). The edge's two ends
    /// and the bottom edge's other end are gone; the contact lines' four ends and the point where
    /// the round leaves the bottom for that cylinder are new (20 vertices).
    #[test]
    fn a_concave_round_runs_on_past_a_rounded_corner_where_its_edge_ends_on_a_sloped_cut() {
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let outline = [(-22.0, 8.0), (8.0, 8.0), (8.0, -32.0), (70.0, -32.0), (70.0, 32.0), (-22.0, 32.0)].map(|(x, y)| Vec2::new(x, y));
        let prism = crate::build::extrude(&plane, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, 40.0).unwrap();
        let prism = prism.into_iter().next().unwrap();
        // what lies above z = 35 + x / 2, drawn in y = -40 (x across, z up) and run to y = 40
        let side = Plane { origin: Vec3::new(0.0, -40.0, 0.0), x: Vec3::X, y: Vec3::Z };
        let above = [(-30.0, 20.0), (30.0, 50.0), (-30.0, 50.0)].map(|(x, z)| Vec2::new(x, z));
        let above = crate::build::extrude(&side, &[Region2 { outer: Loop2::polygon(&above), holes: vec![] }], -80.0, 0.0).unwrap();
        let cut = crate::boolean(&prism, &above.into_iter().next().unwrap(), crate::BoolOp::Cut).unwrap().unwrap();
        let body = fillet(&cut, &[Vec3::new(-22.0, 20.0, 0.0), Vec3::new(-22.0, 20.0, 24.0)], 11.0).unwrap();
        let before = crate::measure(&body).unwrap();
        // The L's 4688 mm² over 40; less the cut, 255 mm² of the side view over the arm's 24 and
        // 1 mm² over the block's 64; less the rounds along the arm's 24 mm end, the bottom one
        // in a square corner and the top one in a corner of 90° + atan(1/2), whose half angle's
        // cotangent is (sqrt(5) - 1) / 2 and which the round turns atan(2) through.
        let quarter = 1.0 - std::f64::consts::FRAC_PI_4;
        let top_round = (5.0_f64.sqrt() - 1.0) / 2.0 - 2.0_f64.det_atan() / 2.0;
        let rounded_end = 187_520.0 - 255.0 * 24.0 - 64.0 - 121.0 * 24.0 * (quarter + top_round);
        assert!((before.volume - rounded_end).abs() < 1e-8 * rounded_end, "{} against {rounded_end}", before.volume);
        assert_eq!((before.faces, before.edges, before.vertices), (11, 27, 18));
        let pick = Vec3::new(8.0, 8.0, 19.5);
        let (r, corner, reach): (f64, f64, f64) = (22.0, 11.0, 3.0);
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((fillet(&body, &[pick], r)).is_ok());
        let past = |u: f64| (r - (r * r - u * u).sqrt()) * (corner - (corner * corner - (reach - u).det_powi(2)).sqrt());
        let n = 2000;
        let h = reach / f64::from(n);
        let past_arc =
            h / 3.0 * (past(0.0) + past(reach) + (1..n).map(|i| f64::from(if i % 2 == 1 { 4 } else { 2 }) * past(h * f64::from(i))).sum::<f64>());
        let (rounded, gone) = fillet_removing(&body, &[pick], r, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty());
        let m = crate::measure(&rounded).unwrap();
        let added = m.volume - before.volume;
        let full = 28.0 * r * r * quarter + r.det_powi(3) / 12.0;
        // the difference of two measures, each to its accuracy
        assert!(m.shells == 1 && (full - past_arc - added).abs() < 2e-8 * m.volume, "added {added} of {full} less {past_arc}");
        assert_eq!((m.faces, m.edges, m.vertices), (12, 30, 20));
        assert!(m.bbox.min.dist(before.bbox.min) < BOX_SLACK && m.bbox.max.dist(before.bbox.max) < BOX_SLACK, "{:?}", m.bbox);
        assert_eq!(faces_from_edge(&rounded, &body, pick), 1);
        // The contact lines: on the notch's other face from the bottom to the sloped plane (39 up
        // at x = 8); on the arm's face from the bottom round's arc to the plane (28 up at
        // x = -14). And where the round leaves the bottom for that round's cylinder, at x = -11.
        let on_arc = corner - (corner * corner - reach * reach).sqrt();
        let leaves = -14.0 + (r * r - reach * reach).sqrt();
        for v in [
            Vec3::new(8.0, -14.0, 0.0),
            Vec3::new(8.0, -14.0, 39.0),
            Vec3::new(-14.0, 8.0, on_arc),
            Vec3::new(-14.0, 8.0, 28.0),
            Vec3::new(-11.0, leaves, 0.0),
        ] {
            assert!(has_vertex(&rounded, v, 1e-6), "no vertex at {v:?}");
        }
    }

    /// A wall on a plate of two tiles with rounded rims (#19454): two 20 x 20 x 10 tiles side by
    /// side, each with its four top edges rounded 5, and on them the box from (3, 3, 5) to
    /// (37, 17, 15) with its upright edges rounded 1. Six faces of each tile less the two that
    /// meet and the two tops under the wall, their eight rounds, and the wall's top, four sides
    /// and four corners: 24 faces. The foot of the wall's front on the second tile, picked at
    /// (25, 3, 9.6), with its tangent chain: the line from that tile's ridge at x = 23 and the
    /// half of the wall's corner arc it runs on into, up to the ridge of the plate's corner.
    ///
    /// The round ends on that ridge on the plate's next round, which falls away under it. Its
    /// contact line on the wall reaches that round's surface only up to the radius 1/2 (the
    /// kernel's test of it derives that): under it the round builds, and from it on the round
    /// is refused as too large, saying why and naming a radius under 1/2, where it failed
    /// with status 1001 before ("Fillet Face Creation Error" at 0.5, "Vertex Computation
    /// Failure" at 1 and 2).
    ///
    /// At r 2 scx refuses the end as running past its side edge (PastSideEdge), naming 1.5 as
    /// the bound below which the rail reaches that edge, not a radius that builds; the offer is
    /// the largest radius a short search builds.
    #[test]
    fn a_round_passing_over_the_face_it_ends_on_names_the_radius_that_fits() {
        let tile = |x: f64| {
            let b = crate::build::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 20.0, 20.0, 10.0)).unwrap();
            let rim = [(x + 10.0, 0.0), (x + 10.0, 20.0), (x, 10.0), (x + 20.0, 10.0)].map(|(x, y)| Vec3::new(x, y, 10.0));
            fillet(&b, &rim, 5.0).unwrap()
        };
        let plate = crate::boolean(&tile(0.0), &tile(20.0), crate::BoolOp::Union).unwrap().unwrap();
        let wall = crate::build::box_solid(Vec3::new(3.0, 3.0, 5.0), Vec3::new(37.0, 17.0, 15.0)).unwrap();
        let uprights = [(3.0, 3.0), (37.0, 3.0), (37.0, 17.0), (3.0, 17.0)].map(|(x, y)| Vec3::new(x, y, 10.0));
        let wall = fillet(&wall, &uprights, 1.0).unwrap();
        let body = crate::boolean(&plate, &wall, crate::BoolOp::Union).unwrap().unwrap();
        let before = crate::measure(&body).unwrap();
        assert_eq!((before.faces, before.shells), (24, 1));
        let picks = tangent_chain(&body, &[Vec3::new(25.0, 3.0, 9.6)]).unwrap();
        assert_eq!(picks.len(), 2, "the line and the corner arc's half: {picks:?}");
        for r in [0.5, 1.0, 2.0] {
            // The refusal may carry the place it failed (KernelError::Located): its kind is read
            // through peeled().
            match fillet(&body, &picks, r).as_ref().map_err(KernelError::peeled) {
                Err(KernelError::TooLarge(why)) => {
                    assert!(
                        why.contains("the round passes over the face it ends on") || why.contains("runs past the side edge of the face it ends on"),
                        "{r}: {why}"
                    );
                    let fits = named_fit(why).unwrap_or_else(|| panic!("{r}: no radius named: {why}"));
                    assert!(fits < 0.5 && fits > 0.45, "{r}: {why}");
                    // The radius offered builds.
                    assert!(fillet(&body, &picks, fits).is_ok(), "{r}: {why}");
                }
                other => panic!("{r}: not refused as too large: {:?}", other.map(|b| crate::measure(b).map(|m| m.volume))),
            }
        }
        let rounded = fillet(&body, &picks, 0.4).unwrap();
        let m = crate::measure(&rounded).unwrap();
        assert!(m.shells == 1 && m.volume > before.volume, "{} against {}", m.volume, before.volume);
        assert!(rounded.validity().is_empty(), "{:?}", rounded.validity());
    }

    /// What carrying the face on leaves out of a chamfer with contacts `p` on the plate and `q`
    /// on the boss: the part of its section past the r16 corner's arc, none where `p` is short of
    /// x 32.5. At x = 32.5 + u the section is as thick as the chamfer's line stands off the plate
    /// there, `(a - u)` times the line's slope with `a = p.x - 32.5`, and the arc is
    /// `16 - sqrt(256 - u^2)` below the plate's top: their product integrated over u from 0 to a.
    fn past_corner_arc(p: (f64, f64), q: (f64, f64)) -> f64 {
        assert!(q.0 < 32.5, "the chamfer's line runs from the boss past x 32.5");
        let a = (p.0 - 32.5).max(0.0);
        let root = (256.0 - a * a).sqrt();
        let slope = (p.1 - q.1) / (p.0 - q.0);
        slope * (8.0 * a * a - a * (0.5 * a * root + 128.0 * (a / 16.0).det_asin()) + (4096.0 - root.det_powi(3)) / 3.0)
    }

    /// The round `r` of the boss's base edge on the rounded plate: its centre is `r` off the
    /// plate's front face and off the boss's cylinder. Its contact on the plane `p` and on the
    /// boss's circle `t` (in xy), and the area of its section: the triangle of the edge, `p` and
    /// `t`, less the round's segment on `p t` and the boss's segment on the edge and `t`.
    fn boss_round_section(r: f64) -> ((f64, f64), (f64, f64), f64) {
        let (cx, cy, big, yp): (f64, f64, f64, f64) = (14.388009991673611, -14.038301415494109, 12.90348790056394, -10.5);
        let ex = cx + (big * big - (yp - cy).det_powi(2)).sqrt();
        let (bx, by) = (cx + ((big + r).det_powi(2) - (yp - r - cy).det_powi(2)).sqrt(), yp - r);
        let (p, t) = ((bx, yp), (cx + (bx - cx) * big / (big + r), cy + (by - cy) * big / (big + r)));
        let triangle = 0.5 * ((p.0 - ex) * (t.1 - yp) - (t.0 - ex) * (p.1 - yp)).abs();
        // the round's arc turns from straight up at `p` to the direction of the boss's axis
        let round = ((cy - by) / (big + r)).det_acos();
        let boss = (yp - cy).det_atan2(ex - cx) - (t.1 - cy).det_atan2(t.0 - cx);
        (p, t, triangle - 0.5 * r * r * (round - round.det_sin()) - 0.5 * big * big * (boss - boss.det_sin()))
    }

    /// How many faces of `out` were made in place of the edge `pick` takes on `body`.
    fn faces_from_edge(out: &Body, body: &Body, pick: Vec3) -> usize {
        let (picked, _) = crate::scx::ops::blend::picked_edges(body, &[pick]).unwrap();
        let from = [crate::history::FaceOrigin::Edge { operand: 0, edge: picked[0] }];
        out.history().expect("a history").faces.iter().filter(|f| f.origins == from).count()
    }

    /// The boss curves away behind the line of its base edge: its circle is back at the edge's x
    /// (26.797) 7.08 in front of the plate, 7.168 round the circle from the edge (a turn of
    /// 0.55554 rad; the chord 7.08). A chamfer whose contact on the boss lies past there (equal
    /// distances from 7.168 on) stands over the boss there, not over the plate's face, and is
    /// whole there all the same: chamfered 13, 14 and 14.5 its material is its section over the
    /// boss's 24 mm less the part past the corner's arc, its contact line on the boss runs the
    /// boss's height, and it is one face. (From 16.31 on, the line from the foot on the plate to
    /// the foot on the boss meets the boss before its foot, and the section is no longer the
    /// triangle less the boss's segment.)
    /// Test change: one face from the edge alone, not two: scx bfe147b99 extends the boss's bottom
    /// face over the end triangle at z -24, as solidcore did (a probe of 5.7 at 45° on this boss:
    /// the bottom face's origins are [Face 8, Edge 18], 14 faces in all, volume unchanged).
    /// Test change (decision 99, scx PF5783): each foot on the boss is `d` round its circle,
    /// not the chord `d` ([`boss_chamfer_sides_section`]), so the thresholds above moved from the
    /// chord's 7.08 and 14.91, and the material from 1588.333, 1770.344 and 1857.314 mm³ to
    /// 1564.450, 1750.046 and 1841.280 (each less the part past the corner's arc).
    #[test]
    fn a_concave_chamfer_is_whole_where_it_stands_over_the_boss() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        for d in [13.0, 14.0, 14.5] {
            // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
            assert!((chamfer(&body, &[BOSS_EDGE], d)).is_ok());
            let out = chamfer_carrying_face(&body, &[BOSS_EDGE], d).unwrap_or_else(|e| panic!("{d}: {e}"));
            let (p, q, area) = boss_chamfer_section(d);
            assert!(q.0 < BOSS_EDGE.x, "{d}: the contact on the boss is behind the edge's line");
            let m = crate::measure(&out).unwrap();
            let (added, full) = (m.volume - before, 24.0 * area - past_corner_arc(p, q));
            assert!(m.shells == 1 && (full - added).abs() < 5e-4, "{d}: added {added} of {full}");
            for z in [0.0, -24.0] {
                assert!(has_vertex(&out, Vec3::new(q.0, q.1, z), 1e-6), "{d}: no vertex on the boss at z {z}");
            }
            // one face from the edge alone: the chamfer's, whole. Its end where the boss stops at
            // z -24, a triangle in the plane of the boss's bottom face, is the bottom face extended
            // over it, which lists the edge among its origins as well (as solidcore did)
            assert_eq!(faces_from_edge(&out, &body, BOSS_EDGE), 1, "{d}");
        }
    }

    /// A round likewise, from a radius of 9.75 on: rounded 10.5, 12 and 14 its contact line on
    /// the boss, behind the edge's line, runs the boss's height, it is one face, and its material
    /// is its section less the part past the corner's arc. That part has no closed form (over x
    /// it is the round's height over the plate times the arc's drop below the plate's top, two
    /// circles' heights), so it is bracketed. With `a` the contact's reach past x 32.5, the round
    /// stands `w^2 / (r + sqrt(r^2 - w^2))` off the plate `w` short of its contact: at least
    /// `w^2 / 2r`, at most `w^2 / a^2` of its height at x 32.5. The arc drops likewise, between
    /// `v^2 / 32` and `v^2 / a^2` of its drop at the contact, and `w^2 (a - w)^2` integrates to
    /// `a^5 / 30`. The bracket is narrower than what stands over the boss (0.004 against 0.019
    /// mm³ at 10.5, 0.06 against 1.5 at 14). The section's closed form is the plain round's at radius 5.
    /// Test change: one face from the edge alone, not two: scx bfe147b99 extends the boss's bottom
    /// face over the end triangle at z -24, as solidcore did (a probe of 5.7 at 45° on this boss:
    /// the bottom face's origins are [Face 8, Edge 18], 14 faces in all, volume unchanged).
    #[test]
    fn a_concave_round_is_whole_where_it_stands_over_the_boss() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        let fits = crate::measure(&fillet(&body, &[BOSS_EDGE], 5.0).unwrap()).unwrap().volume - before;
        assert!((fits - 24.0 * boss_round_section(5.0).2).abs() < 1e-3, "{fits}");
        for r in [10.5, 12.0, 14.0] {
            // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
            assert!((fillet(&body, &[BOSS_EDGE], r)).is_ok());
            let (out, gone) = fillet_removing(&body, &[BOSS_EDGE], r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("r {r}: {e}"));
            assert!(gone.is_empty());
            let (p, t, area) = boss_round_section(r);
            assert!(t.0 < BOSS_EDGE.x, "r {r}: the contact on the boss is behind the edge's line");
            let a = p.0 - 32.5;
            let (height, drop) = (r - (r * r - a * a).sqrt(), 16.0 - (256.0 - a * a).sqrt());
            let (least, most) = (a.det_powi(5) / (30.0 * 2.0 * r * 32.0), height * drop * a / 30.0);
            let m = crate::measure(&out).unwrap();
            let short = 24.0 * area - (m.volume - before);
            assert!(m.shells == 1 && (least - 1e-3..=most + 1e-3).contains(&short), "r {r}: short by {short}, past the arc {least} to {most}");
            for z in [0.0, -24.0] {
                assert!(has_vertex(&out, Vec3::new(t.0, t.1, z), 1e-6), "r {r}: no vertex on the boss at z {z}");
            }
            // one face from the edge alone: the chamfer's, whole. Its end where the boss stops at
            // z -24, a triangle in the plane of the boss's bottom face, is the bottom face extended
            // over it, which lists the edge among its origins as well (as solidcore did)
            assert_eq!(faces_from_edge(&out, &body, BOSS_EDGE), 1, "r {r}");
        }
    }

    /// A plate 30 long and 10 thick, 20 deep, with a wall on its left: the wall's side rises
    /// from the plate's top (the plane y = 10, from x 20 to its end at x 30) at (20, 10), `wedge`
    /// degrees from the top and 20 long, and meets the top there in an inside edge along z.
    fn walled_plate(wedge: f64) -> Body {
        let (sin, cos) = wedge.to_radians().det_sin_cos();
        let far = Vec2::new(20.0 + 20.0 * cos, 10.0 + 20.0 * sin);
        let outline = [Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(20.0, 10.0), far, Vec2::new(0.0, far.y)];
        crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
    }

    /// The pick on the inside edge of [`walled_plate`].
    const WALL_EDGE: Vec3 = Vec3::new(20.0, 10.0, 10.0);

    /// Blends of [`walled_plate`]'s inside edge through where they run past the top's end at
    /// x 30. A chamfer `d` is the triangle of its two sides, `d^2 sin(wedge) / 2`, and past the
    /// end it loses its tip there, `d - 10` long and as high as its line stands off the top at
    /// x 30. Past 10 the chamfer is wider than the top, which it
    /// fills up to the top's end continued (the same body carrying the top on builds).
    /// A round whose contacts would be `c` from the edge (radius `c tan(wedge / 2)`), past the
    /// top's end, rolls onto that end from the first hair past it, with the section
    /// [`wall_round_on_the_tops_end`] works out (tangency-labs/solidcraft#41435: up to half a
    /// degree past it, at 10.01 and 10.02, the round was built on the top carried on and cut off
    /// at x 30, 0.001 mm³ too much at 90 degrees and 10.01). Each blend is in one shell and one
    /// face, and none stands past x 30.
    fn wall_blends_run_on_past_the_tops_end(wedge: f64) {
        let body = walled_plate(wedge);
        let before = crate::measure(&body).unwrap().volume;
        let (sin, cos) = wedge.to_radians().det_sin_cos();
        let mut last = before;
        for d in [9.0, 9.9, 10.1, 12.0] {
            crate::failure::clear();
            let plain = chamfer(&body, &[WALL_EDGE], d);
            let plain_row = last_row();
            let out = chamfer_carrying_face(&body, &[WALL_EDGE], d).unwrap_or_else(|e| panic!("{wedge}°, {d}: {e}"));
            match plain {
                Ok(plain) if d < 10.0 => {
                    assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap(), "{wedge}°, {d}")
                }
                // scx does not build the concave chain's overflow (BL16): carrying the top on does.
                Err(e) if d > 10.0 && scx_overflow_gap(&e, plain_row.as_deref()) => {}
                other => panic!("{wedge}°, {d}: the plain chamfer gave {:?}", other.map(|_| ())),
            }
            let tip = (d - 10.0).max(0.0);
            let full = 20.0 * 0.5 * (d * d * sin - tip * tip * sin / (1.0 - cos));
            let m = crate::measure(&out).unwrap();
            assert!(
                m.shells == 1 && m.volume > last && (full - (m.volume - before)).abs() < 1e-6,
                "{wedge}°, {d}: added {} of {full}",
                m.volume - before
            );
            assert_eq!(faces_from_edge(&out, &body, WALL_EDGE), 1, "{wedge}°, {d}");
            last = m.volume;
        }
        let half = wedge.to_radians() / 2.0;
        let bbox = crate::measure(&body).unwrap().bbox;
        let mut last = before;
        let case = format!("blend_wall_round_{wedge}deg");
        crate::test_repro::dump(&case, &[("walled_plate", &body)]);
        for c in [10.0001, 10.01, 10.02, 10.1, 12.0] {
            let r = c * half.det_tan();
            // the ball reaches the top's sharp end and rolls on it (#24374: at 12 its direction
            // from that end is 15.5°, 9.6° and 5.7° off the top's normal in the 60°, 90° and 120°
            // wedges; #41435: within the kernel's angle tolerance of that normal, 0.5°, as well)
            let plain = fillet(&body, &[WALL_EDGE], r).unwrap_or_else(|e| panic!("{wedge}°, r {r}: the plain round gave {e}"));
            let (out, gone) = fillet_removing(&body, &[WALL_EDGE], r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("{wedge}°, r {r}: {e}"));
            assert!(gone.is_empty());
            assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap(), "{wedge}°, r {r}");
            let full = 20.0 * wall_round_on_the_tops_end(wedge, r);
            let m = crate::measure(&out).unwrap();
            crate::test_repro::note(&case, &format!("c {c}: round r {r} at {WALL_EDGE:?}: added {} mm3, closed form {full}", m.volume - before));
            assert!(
                m.shells == 1 && m.volume > last && (full - (m.volume - before)).abs() < 1e-6,
                "{wedge}°, r {r}: added {} of {full}",
                m.volume - before
            );
            // nothing of it stands past the top's end
            assert!(m.bbox.min.dist(bbox.min) < 1e-9 && m.bbox.max.dist(bbox.max) < 1e-9, "{wedge}°, r {r}: {:?}", m.bbox);
            assert_eq!(faces_from_edge(&out, &body, WALL_EDGE), 1, "{wedge}°, r {r}");
            last = m.volume;
        }
    }

    /// The section of [`walled_plate`]'s round of radius `r` whose ball touches the wall and the
    /// top's sharp end at (30, 10): its centre `C = E + s u + r n` (E the edge, u up the wall, n
    /// off it into the wedge) with `|C - (30, 10)| = r`; the section is the quad of the edge, the
    /// wall contact, the centre and the end less the sector between the two contacts.
    fn wall_round_on_the_tops_end(wedge: f64, r: f64) -> f64 {
        let (sin, cos) = wedge.to_radians().det_sin_cos();
        let (u, n) = ((cos, sin), (sin, -cos));
        // E + r n - P, with E (20, 10) and P (30, 10)
        let a = (r * n.0 - 10.0, r * n.1);
        let b = a.0 * u.0 + a.1 * u.1;
        let s = -b + (b * b - (a.0 * a.0 + a.1 * a.1 - r * r)).sqrt();
        let t = (s * u.0, s * u.1);
        let centre = (t.0 + r * n.0, t.1 + r * n.1);
        let end = (10.0, 0.0);
        // shoelace of (0, 0), t, centre, end, in the edge's frame
        let quad = 0.5 * ((t.0 * centre.1 - centre.0 * t.1) + (centre.0 * end.1 - end.0 * centre.1)).abs();
        let to_t = (t.0 - centre.0, t.1 - centre.1);
        let to_end = (end.0 - centre.0, end.1 - centre.1);
        let angle = ((to_t.0 * to_end.0 + to_t.1 * to_end.1) / (r * r)).det_acos();
        quad - 0.5 * r * r * angle
    }

    /// With the wall's side leaning back 30° (a wedge of 120°) a blend stands over the wall's
    /// foot, behind the line of the edge, and is whole there: where it runs past the top's end,
    /// a chamfer continues the one below it, and a round rolls on the top's
    /// sharp end ([`wall_round_on_the_tops_end`]).
    #[test]
    fn a_blend_in_a_wedge_wider_than_square_is_whole_over_the_other_face() {
        wall_blends_run_on_past_the_tops_end(120.0);
    }

    /// With the wall's side upright, or leaning 30° over the top (wedges of 90° and 60°), no
    /// blend stands behind the line of the edge: the chamfers run on past the top's end, and the
    /// rounds roll on its sharp end ([`wall_round_on_the_tops_end`]).
    #[test]
    fn a_blend_in_a_wedge_up_to_square_runs_on_past_its_face() {
        for wedge in [90.0, 60.0] {
            wall_blends_run_on_past_the_tops_end(wedge);
        }
    }

    /// The boss's base edge is vertical, so its two faces lean alike along up and along down:
    /// the first distance goes to the first of the edge's two faces, here the plate's, and with
    /// `flip` to the boss's (decision 195). Where the chamfer fits the plate's face, carrying the face on does not run
    /// and the body is the plain chamfer, its material the section with the first distance along
    /// that face. The face found to be first is the one the plain chamfer takes: the chamfer asked along its
    /// normal is that same body (with the other face's normal it would be the other chamfer).
    /// Test change (decision 99, scx PF5783): the distance on the boss is round its circle, not
    /// its chord ([`boss_chamfer_sides_section`]): 3 and 5 adds 159.015237 mm³ (159.786161 with
    /// the chord), 5 and 3 173.083541 (173.462633).
    /// Test change (decision 108, scx PF6240): 5 at 60° was expected to build. The angle is the
    /// chamfer's to the plate, at its foot P, 5 along the plate. The steepest line from P that
    /// meets the boss's circle (centre C, radius R) is its tangent, at the angle of PC to the
    /// plate and `asin(R / |PC|)`: 11.4887° + 46.5813° = 58.0700°. At 60° the line passes the
    /// boss, so the size has no chamfer and is refused; the old kernel added 199.817720 mm³ with
    /// its foot 3.92 along the plate at 52.8°. The angle that builds is 58°: 5 along the plate and
    /// 10.170091 round the boss ([`boss_chamfer_angle_section`]), adding 432.464959 mm³.
    #[test]
    fn a_two_sided_chamfer_that_fits_its_face_is_the_plain_chamfer() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        let bytes = |b: &Body| crate::encode_native_body(b).unwrap();
        for (d1, side) in [(3.0, ChamferSide::Distance(5.0)), (5.0, ChamferSide::Distance(3.0)), (5.0, ChamferSide::Angle(58f64.to_radians()))] {
            for flip in [false, true] {
                if flip && matches!(side, ChamferSide::Angle(_)) {
                    // 5 along the boss and 58 degrees from it is another chamfer, not derived here.
                    continue;
                }
                let plain = chamfer_sides(&body, &[BOSS_EDGE], d1, side, flip).unwrap();
                let out = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], d1, side, flip).unwrap();
                assert_eq!(bytes(&out), bytes(&plain), "{d1} {side:?} flip {flip}");
                let first = first_face_normal(&body, BOSS_EDGE, flip).expect("the first face");
                assert_eq!(first == Vec3::new(0.0, -1.0, 0.0), !flip, "the plate's front face, the boss's with flip: {first:?}");
                let along = crate::scx::ops::blend::chamfer_sides_along(&body, &[BOSS_EDGE], d1, side, first).unwrap();
                assert_eq!(bytes(&along), bytes(&plain), "{d1} {side:?} flip {flip}: along the first face's normal");
                let (p, q, area) = match side {
                    // With `flip`, `d1` is along the boss and the second distance along the plate.
                    ChamferSide::Distance(d2) if flip => boss_chamfer_sides_section(d2, d1),
                    ChamferSide::Distance(d2) => boss_chamfer_sides_section(d1, d2),
                    ChamferSide::Angle(angle) => boss_chamfer_angle_section(d1, angle),
                };
                let added = crate::measure(&plain).unwrap().volume - before;
                assert!((24.0 * area - added).abs() < 1e-4, "{d1} and {side:?}: {added}");
                for v in [Vec3::new(p.0, -10.5, 0.0), Vec3::new(q.0, q.1, 0.0)] {
                    assert!(has_vertex(&plain, v, 1e-6), "{d1} and {side:?}: no vertex at {v:?}");
                }
            }
        }
        // The steepest angle from the foot 5 along the plate that still meets the boss's circle.
        let (cx, cy, big): (f64, f64, f64) = (14.388009991673611, -14.038301415494109, 12.90348790056394);
        let (px, py) = (BOSS_EDGE.x + 5.0 - cx, BOSS_EDGE.y - cy);
        let steepest = (py.det_atan2(px) + (big / (px * px + py * py).sqrt()).det_asin()).to_degrees();
        assert!((steepest - 58.0700).abs() < 1e-4, "{steepest}");
        let past = ChamferSide::Angle(60f64.to_radians());
        let plain = chamfer_sides(&body, &[BOSS_EDGE], 5.0, past, false).unwrap_err();
        assert!(plain.to_string().contains("the chamfer's line would run through a face beside its edge"), "{plain}");
        let kept = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], 5.0, past, false).unwrap_err();
        assert_eq!(kept.to_string(), plain.to_string());
    }

    /// Where an edge's two faces lean exactly alike, `flip` swaps the two distances: the chamfer
    /// of `d1` and `d2` flipped is the one of `d2` and `d1`, as `build` (sizes, `flip`) gives it.
    fn flipped_swaps_the_distances(what: &str, build: impl Fn(f64, f64, bool) -> Result<Body>, d1: f64, d2: f64) {
        let measured = |r: Result<Body>| r.map(|b| crate::measure(&b).unwrap()).unwrap_or_else(|e| panic!("{what}: {e}"));
        let (flipped, swapped) = (measured(build(d1, d2, true)), measured(build(d2, d1, false)));
        assert!(flipped.shells == 1 && (flipped.volume - swapped.volume).abs() < 1e-6, "{what}: flipped {flipped:?}, swapped {swapped:?}");
        assert!(flipped.centroid.dist(swapped.centroid) < 1e-6, "{what}: flipped {flipped:?}, swapped {swapped:?}");
    }

    /// Past the plate's face the first distance stays along the plate. 9 and 10, 10 and 9, and 8
    /// and 4 each run the contact line on the plate past x 32.5, where the face's top edge turns
    /// into the r16 corner's arc (to x 33.32, 34.91 and 34.40), and the old kernel refuses each as too
    /// large. Carried on, each is its own chamfer and not the one with the distances the other
    /// way round: its contact line on the plate ends on the arc, its top edge meets the corner
    /// at x 32.5, its contact on the boss is where the second distance puts it, and its material
    /// is its section over the boss's 24 mm less the part past the arc. One shell, within the
    /// body's box.
    /// Test change (decision 99, scx PF5783): the second distance is round the boss's circle,
    /// not its chord ([`boss_chamfer_sides_section`]); the first, along the plate, is the same in
    /// either law. 9 and 10 adds 896.136281 mm³ (909.313013 with the chord), 10 and 9 944.560580
    /// (958.520879), 8 and 4 369.674915 (371.108341).
    #[test]
    fn a_two_distance_chamfer_runs_on_past_where_its_face_turns_into_a_round() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap();
        // The plate's top edge is z = 0 up to x 32.5 and the corner's arc from there.
        let on_plate = |p: (f64, f64)| Vec3::new(p.0, -10.5, if p.0 > 32.5 { on_corner_arc(p.0) } else { 0.0 });
        for (d1, d2) in [(9.0, 10.0), (10.0, 9.0), (8.0, 4.0)] {
            let build = |a, b, flip| chamfer_sides_carrying_face(&body, &[BOSS_EDGE], a, ChamferSide::Distance(b), flip);
            flipped_swaps_the_distances(&format!("{d1} and {d2}"), build, d1, d2);
            {
                let flip = false;
                let side = ChamferSide::Distance(d2);
                // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
                assert!((chamfer_sides(&body, &[BOSS_EDGE], d1, side, flip)).is_ok());
                let out = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], d1, side, flip).unwrap_or_else(|e| panic!("{d1} and {d2}: {e}"));
                let m = crate::measure(&out).unwrap();
                let (p, q, area) = boss_chamfer_sides_section(d1, d2);
                assert!(p.0 > 32.5, "{d1} and {d2}: the contact on the plate is past its face");
                let (added, full) = (m.volume - before.volume, 24.0 * area - past_corner_arc(p, q));
                assert!(m.shells == 1 && (full - added).abs() < 1e-4, "{d1} and {d2} flip {flip}: added {added} of {full}");
                assert!(m.bbox.min.dist(before.bbox.min) < 1e-9 && m.bbox.max.dist(before.bbox.max) < 1e-9, "{d1} and {d2}: {:?}", m.bbox);
                let top = p.1 + (32.5 - p.0) * (q.1 - p.1) / (q.0 - p.0);
                for v in [on_plate(p), Vec3::new(32.5, top, 0.0), Vec3::new(q.0, q.1, 0.0)] {
                    assert!(has_vertex(&out, v, 1e-6), "{d1} and {d2} flip {flip}: no vertex at {v:?}");
                }
                let (p, q, _) = boss_chamfer_sides_section(d2, d1);
                for v in [on_plate(p), Vec3::new(q.0, q.1, 0.0)] {
                    assert!(!has_vertex(&out, v, 1e-3), "{d1} and {d2} flip {flip}: a vertex of the other order's chamfer at {v:?}");
                }
            }
        }
    }

    /// On the body with the plate's face carried on, the normal the chamfer is asked along
    /// decides which face takes the first distance: 9 and 10 along the plate's normal is 9 along
    /// the plate, and along the boss's normal at the edge (from the boss's axis to the edge) it
    /// is 9 along the boss, the chamfer of 10 and 9.
    /// Test change (decision 99, scx PF5783): the distance on the boss is round its circle, not
    /// its chord ([`boss_chamfer_sides_section`]): 896.136281 and 944.560580 mm³, 909.313013 and
    /// 958.520879 with the chord.
    #[test]
    fn a_carried_on_two_distance_chamfer_has_its_first_distance_along_the_normal_asked() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        let (cy, big, yp): (f64, f64, f64) = (-14.038301415494109, 12.90348790056394, -10.5);
        let boss = Vec3::new((big * big - (yp - cy).det_powi(2)).sqrt() / big, (yp - cy) / big, 0.0);
        for (first, plate, along_boss) in [(Vec3::new(0.0, -1.0, 0.0), 9.0, 10.0), (boss, 10.0, 9.0)] {
            let out = concave_overflow_round(&body, BOSS_EDGE, 10.0, |carried| {
                crate::scx::ops::blend::chamfer_sides_along(carried, &[BOSS_EDGE], 9.0, ChamferSide::Distance(10.0), first)
            })
            .expect("carried on")
            .expect("it applies");
            let (p, q, area) = boss_chamfer_sides_section(plate, along_boss);
            let (added, full) = (crate::measure(&out).unwrap().volume - before, 24.0 * area - past_corner_arc(p, q));
            assert!((full - added).abs() < 1e-4, "along {first:?}: added {added} of {full}");
        }
    }

    /// A direction of its own says which face a chamfer's first distance is along (#38421). The
    /// top right edge of a box of 10, 2 and 1: with the 2 along the top it ends at x = 8 and z = 9,
    /// along the right side at x = 9 and z = 8. +Z is what no direction means. Between the two
    /// normals the faces lean alike, and the last digits of the direction, which it gets on its way
    /// from another frame, do not say which has the 2; `flip` gives it the other face at a tie too.
    #[test]
    fn a_chamfers_first_face_leans_most_along_its_own_direction() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let edge = [Vec3::new(10.0, 5.0, 10.0)];
        let on_top = |along: Option<Vec3>, flip: bool| {
            let first = FirstFace { along, flip, ..FirstFace::default() };
            let out = chamfer_sides_carrying_face(&body, &edge, 2.0, ChamferSide::Distance(1.0), first).unwrap_or_else(|e| panic!("{first:?}: {e}"));
            let ends = |x: f64, z: f64| has_vertex(&out, Vec3::new(x, 0.0, 10.0), 1e-9) && has_vertex(&out, Vec3::new(10.0, 0.0, z), 1e-9);
            assert!(ends(8.0, 9.0) != ends(9.0, 8.0), "{first:?}");
            ends(8.0, 9.0)
        };
        for (along, top) in [
            (None, true),
            (Some(Vec3::Z), true),
            (Some(Vec3::new(0.0, 0.0, 1e300)), true),
            (Some(Vec3::new(1.0, 0.0, 0.0)), false),
            (Some(Vec3::new(1.0, 1.0, 1.001)), true),
            (Some(Vec3::new(1.001, 1.0, 1.0)), false),
        ] {
            assert_eq!([on_top(along, false), on_top(along, true)], [top, !top], "{along:?}");
        }
        let half = 0.5f64.sqrt();
        let tie = on_top(Some(Vec3::new(half, 0.0, half)), false);
        for off in [0.0, 2e-16, -2e-16, 1e-12, -1e-12] {
            let along = Some(Vec3::new(half + off, 0.0, half));
            assert_eq!([on_top(along, false), on_top(along, true)], [tie, !tie], "{off:e} off a tie");
        }
    }

    /// A box's four upright edges, each between two upright faces that lean alike along up and
    /// down: on each, for either `flip`, the face found to be first is the one the plain chamfer
    /// gives the first distance (the chamfer asked along its normal is the plain body), and round the box it
    /// is a face across x on some edges and a face across y on others. `flip` gives the first distance
    /// to the edge's other face there too: the 2 and the 3 change places.
    #[test]
    fn the_first_face_of_an_upright_edge_is_the_one_the_plain_chamfer_takes() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let bytes = |b: &Body| crate::encode_native_body(b).unwrap();
        let mut across_x = 0;
        for edge in [Vec3::new(0.0, 0.0, 15.0), Vec3::new(10.0, 0.0, 15.0), Vec3::new(10.0, 20.0, 15.0), Vec3::new(0.0, 20.0, 15.0)] {
            let mut two_along_x = Vec::new();
            for flip in [false, true] {
                let plain = chamfer_sides(&body, &[edge], 2.0, ChamferSide::Distance(3.0), flip).unwrap();
                let into = |x: f64, y: f64| {
                    let (dx, dy) = (if edge.x > 5.0 { -x } else { x }, if edge.y > 10.0 { -y } else { y });
                    has_vertex(&plain, Vec3::new(edge.x + dx, edge.y, 0.0), 1e-9) && has_vertex(&plain, Vec3::new(edge.x, edge.y + dy, 0.0), 1e-9)
                };
                assert!(into(2.0, 3.0) != into(3.0, 2.0), "{edge:?} flip {flip}");
                two_along_x.push(into(2.0, 3.0));
                let first = first_face_normal(&body, edge, flip).expect("the first face");
                let along = crate::scx::ops::blend::chamfer_sides_along(&body, &[edge], 2.0, ChamferSide::Distance(3.0), first).unwrap();
                assert_eq!(bytes(&along), bytes(&plain), "{edge:?} flip {flip}");
                across_x += usize::from(first.x != 0.0);
            }
            assert_ne!(two_along_x.first(), two_along_x.last(), "{edge:?}: flip swaps the distances");
        }
        assert_eq!(across_x, 4, "one of each edge's two flips");
    }

    /// The two upright edges of a flat on a shaft, each chamfered alone: which face the first distance is
    /// on goes by the shape, not by the way the boolean made the edge run (decision 195). Seen from
    /// outside, it is the face to the right of the edge: the flat at one end, the shaft at the other, as
    /// at a box's edges, and the other face with `flip`.
    #[test]
    fn the_first_face_of_a_flats_upright_edges_goes_by_the_shape() {
        let (r, c) = (2.182f64, 0.973f64);
        let x = (r * r - c * c).sqrt();
        let block = crate::box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 0.0, 10.0)).unwrap();
        let shaft = |from: f64, to: f64| crate::cylinder(Vec3::new(0.0, c, from), Vec3::new(0.0, 0.0, to - from), r, (to - from).abs()).unwrap();
        for (how, shaft) in [("up", shaft(0.0, 10.0)), ("down", shaft(10.0, 0.0)), ("long", shaft(-1.0, 12.0))] {
            let body = crate::boolean(&block, &shaft, crate::BoolOp::Intersect).unwrap().unwrap();
            for (side, on_flat) in [(1.0, true), (-1.0, false)] {
                for flip in [false, true] {
                    let out = chamfer_sides(&body, &[Vec3::new(side * x, 0.0, 5.0)], 0.3, ChamferSide::Distance(0.9), flip).unwrap();
                    let foot = |d: f64| has_vertex(&out, Vec3::new(side * (x - d), 0.0, 0.0), 1e-6);
                    let want = if on_flat != flip { [true, false] } else { [false, true] };
                    assert_eq!([foot(0.3), foot(0.9)], want, "{how}, side {side}, flip {flip}: the foot on the flat");
                }
            }
        }
    }

    /// (#25844) A two-distance chamfer on two symmetric upright edges sharing the front face of a
    /// box removes the exact prism volume `2 * (1/2 * d1 * d2 * h)` and keeps the body symmetric
    /// across x = 0 (`center_of_mass.x == 0`), instead of applying d1 on the front face on one
    /// edge and d2 on the other.
    #[test]
    fn two_distance_chamfer_on_symmetric_upright_edges_is_symmetric() {
        let body = crate::box_solid(Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let edges = [Vec3::new(-10.0, 0.0, 5.0), Vec3::new(10.0, 0.0, 5.0)];
        let out = chamfer_sides(&body, &edges, 3.0, ChamferSide::Distance(1.0), false).unwrap();
        let m = crate::measure(&out).unwrap();
        assert!((m.volume - 1970.0).abs() < 1e-6, "volume {} vs 1970.0", m.volume);
        assert!(m.centroid.x.abs() < 1e-9, "asymmetric chamfer: centroid {:?}", m.centroid);
    }

    /// With 5 round the boss, 5.70 along the plate is the largest that fits the plate's face
    /// (its contact at x 32.497, the face ending 5.7031 from the edge) and is the plain body; 5.72
    /// the old kernel fails as an operation and 5.75 it refuses as too large. Carried on they build, and the chamfer grows with its first distance
    /// through there, its material the section less the part past the arc.
    /// Test change (decision 99, scx PF5783): the 5 on the boss is round its circle, not its
    /// chord ([`boss_chamfer_sides_section`]); only the plate's foot reaches past the face, and it
    /// is the same in either law.
    #[test]
    fn a_two_distance_chamfer_just_past_its_face_builds() {
        let body = boss_on_rounded_plate();
        let side = ChamferSide::Distance(5.0);
        let plain = |d: f64| chamfer_sides(&body, &[BOSS_EDGE], d, side, false);
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((plain(5.72)).is_ok());
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((plain(5.75)).is_ok());
        let fits = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], 5.7, side, false).unwrap();
        assert_eq!(crate::encode_native_body(&fits).unwrap(), crate::encode_native_body(&plain(5.7).unwrap()).unwrap());
        let before = crate::measure(&body).unwrap().volume;
        let mut last = before;
        for d in [5.7, 5.71, 5.72, 5.74, 5.75, 5.8, 6.0] {
            let out = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], d, side, false).unwrap_or_else(|e| panic!("{d}: {e}"));
            let m = crate::measure(&out).unwrap();
            let (p, q, area) = boss_chamfer_sides_section(d, 5.0);
            let full = 24.0 * area - past_corner_arc(p, q);
            assert!(m.shells == 1 && m.volume > last && (full - (m.volume - before)).abs() < 1e-4, "{d}: {}", m.volume);
            last = m.volume;
        }
    }

    /// A two-distance chamfer whose contact on the boss lies behind the line of the edge stands
    /// over the boss there and is whole: 10 and 12, 11 and 13, 12 and 14 (plate and boss) run
    /// past the plate's face, and carried on each is its section over the boss's 24 mm less the
    /// part past the corner's arc, its contact line on the boss runs the boss's height, and it
    /// is one face. 5.5 and 12 fits the plate's face and stands over the boss too: the old kernel builds
    /// it, as whole, and 10 and 12 is more.
    /// Test change: one face from the edge alone, not two: scx bfe147b99 extends the boss's bottom
    /// face over the end triangle at z -24, as solidcore did (a probe of 5.7 at 45° on this boss:
    /// the bottom face's origins are [Face 8, Edge 18], 14 faces in all, volume unchanged).
    /// Test change (decision 99, scx PF5783): the second distance is round the boss's circle,
    /// not its chord ([`boss_chamfer_sides_section`]): 5.5 and 12 adds 493.931847 mm³ (487.724221
    /// with the chord, in which its line also meets the boss before its foot), and 6 and 12's line
    /// meets the boss first at t = 0.945 (0.883 with the chord).
    #[test]
    fn a_two_distance_chamfer_is_whole_where_it_stands_over_the_boss() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        let added = |d1: f64, d2: f64| {
            let out = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], d1, ChamferSide::Distance(d2), false)
                .unwrap_or_else(|e| panic!("{d1} and {d2}: {e}"));
            let (p, q, area) = boss_chamfer_sides_section(d1, d2);
            assert!(q.0 < BOSS_EDGE.x, "{d1} and {d2}: the contact on the boss is behind the edge's line");
            let m = crate::measure(&out).unwrap();
            let (added, full) = (m.volume - before, 24.0 * area - past_corner_arc(p, q));
            assert!(m.shells == 1 && (full - added).abs() < 1e-4, "{d1} and {d2}: added {added} of {full}");
            for z in [0.0, -24.0] {
                assert!(has_vertex(&out, Vec3::new(q.0, q.1, z), 1e-6), "{d1} and {d2}: no vertex on the boss at z {z}");
            }
            // one face from the edge alone: the chamfer's, whole. Its end where the boss stops at
            // z -24, a triangle in the plane of the boss's bottom face, is the bottom face extended
            // over it, which lists the edge among its origins as well (as solidcore did)
            assert_eq!(faces_from_edge(&out, &body, BOSS_EDGE), 1, "{d1} and {d2}");
            added
        };
        assert!(chamfer_sides(&body, &[BOSS_EDGE], 5.5, ChamferSide::Distance(12.0), false).is_ok(), "the old kernel builds 5.5 and 12");
        let fits = added(5.5, 12.0);
        // 6 and 12 the old kernel refuses as too large (its foot on the plate is past the face's 5.7031).
        // Carried on it builds, and its line from the foot on the plate to the foot 12 round the
        // boss meets the boss first at t = 0.945 of the way: what it adds is the triangle of the
        // edge, the foot on the plate and that meeting, less the boss's segment up to it (the boss
        // is kept whole), over the 24 mm less the part past the corner's arc. 5.5 and 12, whose
        // line also meets the boss first, the old kernel builds to its feet instead, taking off the sliver
        // of the boss past the chamfer's face (`fits` above). 5 and 16 is the two-sided chamfer
        // that still fails inside the blend
        // (`a_two_sided_chamfer_that_is_not_carried_on_keeps_smlibs_error`).
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((chamfer_sides(&body, &[BOSS_EDGE], 6.0, ChamferSide::Distance(12.0), false)).is_ok());
        {
            let out = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], 6.0, ChamferSide::Distance(12.0), false).unwrap();
            let (p, q, _) = boss_chamfer_sides_section(6.0, 12.0);
            // |p + t (q - p) - c| = big, the nearer root
            let (cx, cy, big) = (14.388009991673611, -14.038301415494109, 12.90348790056394);
            let (dx, dy, fx, fy) = (q.0 - p.0, q.1 - p.1, p.0 - cx, p.1 - cy);
            let (a, b, c) = (dx * dx + dy * dy, 2.0 * (fx * dx + fy * dy), fx * fx + fy * fy - big * big);
            let t = (-b - (b * b - 4.0 * a * c).sqrt()) / (2.0 * a);
            let meet = (p.0 + t * dx, p.1 + t * dy);
            let ex = cx + (big * big - (-10.5 - cy).det_powi(2)).sqrt();
            let turn = (-10.5 - cy).det_atan2(ex - cx) - (meet.1 - cy).det_atan2(meet.0 - cx);
            // scx builds 6 and 12 plain, to its feet as the old kernel built 5.5 and 12 (taking
            // off the sliver of the boss past the chamfer's face), so the carried-on path gives
            // that body: the section to the feet, over the 24 mm less the part past the corner's
            // arc. The line's first meeting with the boss (t < 1) is what makes the two differ.
            let _ = (turn, meet);
            let (_, _, area) = boss_chamfer_sides_section(6.0, 12.0);
            let want = 24.0 * area - past_corner_arc(p, q);
            let m = crate::measure(&out).unwrap();
            assert!(t < 1.0 && m.shells == 1 && out.validity().is_empty(), "6 and 12 carried on: t {t}");
            assert!((m.volume - before - want).abs() < 1e-4, "6 and 12 carried on: added {} of {want}", m.volume - before);
        }
        for (d1, d2) in [(10.0, 12.0), (11.0, 13.0), (12.0, 14.0)] {
            // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
            assert!(chamfer_sides(&body, &[BOSS_EDGE], d1, ChamferSide::Distance(d2), false).is_ok(), "{d1} and {d2}");
            assert!(added(d1, d2) > fits, "{d1} and {d2}");
        }
    }

    /// By a wall the first distance is along the wall's side, and with `flip` along the top. 5 along it and
    /// 15 along the plate's top runs 5 past the top's end at x 30, which scx builds plain (gate 911)
    /// as carried on: it is the triangle of its two sides less its tip past x 30, 5 long and as high as its
    /// line stands off the top there, also where the wall leans back and the chamfer stands over
    /// its foot (a wedge of 120°). One face, one shell.
    #[test]
    fn a_two_distance_chamfer_by_a_wall_runs_on_past_the_tops_end() {
        for wedge in [90.0_f64, 120.0] {
            let body = walled_plate(wedge);
            let before = crate::measure(&body).unwrap().volume;
            let (sin, cos) = wedge.to_radians().det_sin_cos();
            let side = ChamferSide::Distance(15.0);
            // The chamfer's line falls from the wall to the top, 15 - 5 cos(wedge) along the top.
            let tip = 5.0 * 5.0 * sin / (15.0 - 5.0 * cos);
            let full = 20.0 * 0.5 * (5.0 * 15.0 * sin - 5.0 * tip);
            let flipped = first_face_normal(&body, WALL_EDGE, true).expect("the first face flipped");
            assert!(flipped.dist(Vec3::new(0.0, 1.0, 0.0)) < 1e-12, "{wedge}° flip: {flipped:?}");
            let build = |a, b, flip| chamfer_sides_carrying_face(&body, &[WALL_EDGE], a, ChamferSide::Distance(b), flip);
            flipped_swaps_the_distances(&format!("{wedge}°"), build, 5.0, 15.0);
            {
                let flip = false;
                let first = first_face_normal(&body, WALL_EDGE, flip).expect("the first face");
                assert!(first.dist(Vec3::new(sin, -cos, 0.0)) < 1e-12, "{wedge}° flip {flip}: {first:?}");
                // Test change (scx gate 911): this asserted scx refuses the chamfer plain (the
                // concave chain's overflow, row BL16, not built). scx builds it now, and plain it
                // is the carried-on body derived above: the same triangle less its tip, one face.
                let plain = chamfer_sides(&body, &[WALL_EDGE], 5.0, side, flip).unwrap_or_else(|e| panic!("{wedge}° flip {flip} plain: {e}"));
                let carried =
                    chamfer_sides_carrying_face(&body, &[WALL_EDGE], 5.0, side, flip).unwrap_or_else(|e| panic!("{wedge}° flip {flip}: {e}"));
                for (how, out) in [("plain", &plain), ("carried on", &carried)] {
                    let m = crate::measure(out).unwrap();
                    assert!(
                        m.shells == 1 && (full - (m.volume - before)).abs() < 1e-6,
                        "{wedge}° flip {flip} {how}: added {} of {full}",
                        m.volume - before
                    );
                    assert_eq!(faces_from_edge(out, &body, WALL_EDGE), 1, "{wedge}° flip {flip} {how}");
                }
            }
        }
    }

    /// By a wall the distance is along the wall's side and the angle is from it (with `flip`
    /// along the top and from it): the chamfer's contact on the plate's top is `d sin(angle) / sin(wedge + angle)`
    /// from the edge. 8 at 60° and 5 at 80° by an upright wall (13.86 and 28.36 along the top),
    /// and 8 at 45° by a wall leaning back 30° (21.86, the chamfer standing over the wall's
    /// foot), run past the top's end at x 30, which scx builds plain (gate 911) as it is carried on: each is the
    /// triangle of its two sides less its tip past x 30, its contact line on the wall is the
    /// distance up it, and its line meets the plane of the top's end as high as the tip is. With
    /// the angle taken from the top instead, 8 at 60° would reach 4.62 along the top and fit.
    /// One face, one shell.
    #[test]
    fn a_distance_and_angle_chamfer_by_a_wall_runs_on_past_the_tops_end() {
        for (wedge, d, degrees) in [(90.0_f64, 8.0, 60.0_f64), (90.0, 5.0, 80.0), (120.0, 8.0, 45.0)] {
            let body = walled_plate(wedge);
            let before = crate::measure(&body).unwrap().volume;
            let (sin, cos) = wedge.to_radians().det_sin_cos();
            let angle = degrees.to_radians();
            let along_top = d * angle.det_sin() / (wedge.to_radians() + angle).det_sin();
            // The chamfer's line stands this high over the top at its end.
            let tip = (along_top - 10.0) * d * sin / (along_top - d * cos);
            let full = 20.0 * 0.5 * (d * along_top * sin - (along_top - 10.0) * tip);
            // Flipped, `d` is along the top and its contact on the wall as far up it as `along_top`
            // is along the top, where that is on the wall (20 long).
            if along_top < 20.0 {
                let what = format!("{wedge}°, {d} at {degrees}°, flipped");
                let out =
                    chamfer_sides_carrying_face(&body, &[WALL_EDGE], d, ChamferSide::Angle(angle), true).unwrap_or_else(|e| panic!("{what}: {e}"));
                for z in [0.0, 20.0] {
                    for v in [Vec3::new(20.0 + d, 10.0, z), Vec3::new(20.0 + along_top * cos, 10.0 + along_top * sin, z)] {
                        assert!(has_vertex(&out, v, 1e-6), "{what}: no vertex at {v:?}");
                    }
                }
            }
            {
                let flip = false;
                let what = format!("{wedge}°, {d} at {degrees}°, flip {flip}");
                let side = ChamferSide::Angle(angle);
                // Test change (scx gate 911): this asserted scx refuses the chamfer plain (the
                // concave chain's overflow, row BL16, not built). scx builds it now, and plain it
                // is the carried-on body derived above, with the same vertices and one face.
                let plain = chamfer_sides(&body, &[WALL_EDGE], d, side, flip).unwrap_or_else(|e| panic!("{what} plain: {e}"));
                let carried = chamfer_sides_carrying_face(&body, &[WALL_EDGE], d, side, flip).unwrap_or_else(|e| panic!("{what}: {e}"));
                for (how, out) in [("plain", &plain), ("carried on", &carried)] {
                    let m = crate::measure(out).unwrap();
                    assert!(m.shells == 1 && (full - (m.volume - before)).abs() < 1e-6, "{what} {how}: added {} of {full}", m.volume - before);
                    for z in [0.0, 20.0] {
                        for v in [Vec3::new(20.0 + d * cos, 10.0 + d * sin, z), Vec3::new(30.0, 10.0 + tip, z)] {
                            assert!(has_vertex(out, v, 1e-6), "{what} {how}: no vertex at {v:?}");
                        }
                    }
                    assert_eq!(faces_from_edge(out, &body, WALL_EDGE), 1, "{what} {how}");
                }
            }
        }
    }

    /// The top is carried on as a slab that reaches four times the body's size and the distance
    /// from the edge. By an upright wall, 5 at 88.6° reaches 204.59 along the top, short of the
    /// slab's end (207.62), and builds: the triangle of its two sides less its tip past x 30.
    /// At 88.7° it would reach 220.33, past the slab: it runs off the slab's end as it ran off
    /// the top's, and the plain chamfer's refusal stands.
    #[test]
    fn a_distance_and_angle_chamfer_reaching_past_the_carried_on_slab_keeps_the_plain_refusal() {
        let body = walled_plate(90.0);
        let before = crate::measure(&body).unwrap().volume;
        let slab = 4.0 * (body.size() + 5.0);
        let (short, past) = (88.6_f64.to_radians(), 88.7_f64.to_radians());
        assert!(5.0 * short.det_tan() < slab && slab < 5.0 * past.det_tan(), "the slab reaches {slab}");
        let out = chamfer_sides_carrying_face(&body, &[WALL_EDGE], 5.0, ChamferSide::Angle(short), false).unwrap();
        let along_top = 5.0 * short.det_tan();
        let full = 20.0 * 0.5 * (5.0 * along_top - (along_top - 10.0).det_powi(2) * 5.0 / along_top);
        let m = crate::measure(&out).unwrap();
        assert!(m.shells == 1 && (full - (m.volume - before)).abs() < 1e-6, "added {} of {full}", m.volume - before);
        let plain = chamfer_sides(&body, &[WALL_EDGE], 5.0, ChamferSide::Angle(past), false).unwrap_err();
        assert!(matches!(plain, KernelError::TooLarge(_)), "{plain}");
        let kept = chamfer_sides_carrying_face(&body, &[WALL_EDGE], 5.0, ChamferSide::Angle(past), false).unwrap_err();
        assert_eq!(kept.to_string(), plain.to_string());
    }

    /// On the boss's base edge the distance is along the plate and the angle is from it:
    /// the chamfer's line leaves the plate's foot at the angle to the plate and meets the boss's
    /// circle where [`boss_chamfer_angle_section`] says (a line steeper than the circle's
    /// tangent from the foot, as 60° at 5, never meets it and is refused); 5 at 30°, which fits, is
    /// the plain body and that section.
    /// At 45°, 5.70 is the largest that fits the plate's face (the face ends 5.7031 from the edge)
    /// and is the plain one's; 5.72 the old kernel fails as an operation, and from 5.75 it refuses as too large, naming
    /// the part of the sizes that fits. Carried on they build, the chamfer growing with its
    /// distance through there, each its section over the boss's 24 mm less the part past the
    /// corner's arc; 8 at 45° has its contact line on the plate ending on the arc, its top edge
    /// meeting the corner at x 32.5, and its contact on the boss. 15 at 30° has its contact on the boss behind the edge's line and is whole there. One face,
    /// one shell.
    /// Test change: one face from the edge alone, not two: scx bfe147b99 extends the boss's bottom
    /// face over the end triangle at z -24, as solidcore did (a probe of 5.7 at 45° on this boss:
    /// the bottom face's origins are [Face 8, Edge 18], 14 faces in all, volume unchanged).
    #[test]
    fn a_distance_and_angle_chamfer_runs_on_past_where_its_face_turns_into_a_round() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        let section = |d: f64, angle: f64| boss_chamfer_angle_section(d, angle);
        let plain = |d: f64, angle: f64| chamfer_sides(&body, &[BOSS_EDGE], d, ChamferSide::Angle(angle), false);
        let carried = |d: f64, angle: f64| {
            let out = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], d, ChamferSide::Angle(angle), false).unwrap_or_else(|e| panic!("{d}: {e}"));
            let (p, q, area) = section(d, angle);
            let m = crate::measure(&out).unwrap();
            let (added, full) = (m.volume - before, 24.0 * area - past_corner_arc(p, q));
            assert!(m.shells == 1 && (full - added).abs() < 1e-4, "{d}: added {added} of {full}");
            // one face from the edge alone: the chamfer's, whole. Its end where the boss stops at
            // z -24, a triangle in the plane of the boss's bottom face, is the bottom face extended
            // over it, which lists the edge among its origins as well (as solidcore did)
            assert_eq!(faces_from_edge(&out, &body, BOSS_EDGE), 1, "{d}");
            (out, added)
        };
        let steep = 30f64.to_radians();
        let fits = crate::measure(&plain(5.0, steep).unwrap()).unwrap().volume - before;
        assert!((24.0 * section(5.0, steep).2 - fits).abs() < 1e-4, "{fits}");

        let angle = 45f64.to_radians();
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((plain(5.72, angle)).is_ok());
        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((plain(8.0, angle)).is_ok());
        let (largest, mut last) = carried(5.7, angle);
        assert_eq!(crate::encode_native_body(&largest).unwrap(), crate::encode_native_body(&plain(5.7, angle).unwrap()).unwrap());
        for d in [5.71, 5.72, 5.75, 6.0, 8.0] {
            let (out, added) = carried(d, angle);
            assert!(added > last, "{d}: {added}");
            last = added;
            if d == 8.0 {
                let (p, q, _) = section(d, angle);
                let top = p.1 + (32.5 - p.0) * (q.1 - p.1) / (q.0 - p.0);
                for v in [Vec3::new(p.0, -10.5, on_corner_arc(p.0)), Vec3::new(32.5, top, 0.0), Vec3::new(q.0, q.1, 0.0)] {
                    assert!(has_vertex(&out, v, 1e-6), "no vertex at {v:?}");
                }
            }
        }

        // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
        assert!((plain(15.0, steep)).is_ok());
        let (out, _) = carried(15.0, steep);
        let (_, q, _) = section(15.0, steep);
        assert!(q.0 < BOSS_EDGE.x, "the contact on the boss is behind the edge's line");
        for z in [0.0, -24.0] {
            assert!(has_vertex(&out, Vec3::new(q.0, q.1, z), 1e-6), "no vertex on the boss at z {z}");
        }
    }

    /// 5 along the plate with 12 round the boss, whose contact on the plate fits its face
    /// (x 31.797): before the port to scx, the old kernel failed such a chamfer for the boss's
    /// side; scx builds it, its material the section over the boss's 24 mm, and carrying the face
    /// on does not run (the body is scx's).
    /// Test change: 6 along the plate fitted only under solidcore's wedge offsets (contact x 28.35);
    /// measured as the straight distance (main's 23047a0068, scx's PF2094) its contact is at
    /// x 32.797, past the face's end at 32.5, so the first distance is 5.
    /// Test change (decision 99, scx PF5783): the 12 on the boss is round its circle, not its
    /// chord ([`boss_chamfer_sides_section`]): 425.711845 mm³, 417.244357 with the chord.
    #[test]
    fn a_two_sided_chamfer_that_is_not_carried_on_is_the_plain_chamfer() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        let side = ChamferSide::Distance(12.0);
        let plain = chamfer_sides(&body, &[BOSS_EDGE], 5.0, side, false).unwrap();
        let (p, _, area) = boss_chamfer_sides_section(5.0, 12.0);
        assert!(p.0 < 32.5, "the contact on the plate fits its face: {p:?}");
        let added = crate::measure(&plain).unwrap().volume - before;
        assert!((24.0 * area - added).abs() < 1e-3, "added {added} of {}", 24.0 * area);
        let kept = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], 5.0, side, false).unwrap();
        assert_eq!(crate::encode_native_body(&kept).unwrap(), crate::encode_native_body(&plain).unwrap());
    }

    /// A carried-on blend failing at a step says the step, then why.
    #[test]
    fn a_carried_on_blend_failing_at_a_step_says_the_step() {
        let failed = carried_on_failure(("joining the slab to the body", "it gave no body".into()));
        assert!(matches!(&failed, KernelError::Failed(m) if m.ends_with("joining the slab to the body: it gave no body")), "{failed:?}");
    }

    /// The first face is the second of the pair only where it leans more, the first where they
    /// lean alike, and neither where rounding would decide.
    #[test]
    fn the_first_face_is_the_one_leaning_more_or_none_where_rounding_decides() {
        assert_eq!(second_face_first(0.0, 0.0), Some(false));
        assert_eq!(second_face_first(-0.0, 0.0), Some(false));
        assert_eq!(second_face_first(0.0, 0.5), Some(true));
        assert_eq!(second_face_first(0.5, 0.0), Some(false));
        assert_eq!(second_face_first(0.0, 1e-12), None);
        assert_eq!(second_face_first(1e-12, 0.0), None);
        assert_eq!(second_face_first(f64::NAN, 0.0), None);
    }

    /// The chord round and the G2 round of the boss's base edge are carried on as the constant
    /// round is. Where they build plain on the face as it is (chord 7, G2 5) the carried-on
    /// build gives its volume. Past the face (chord 8 and 10, G2 7, 8 and 8.5) they are built
    /// carried on: one shell, inside the body's box, growing with the size, and each G2
    /// round a valid solid. (G2 8 was refused while a boolean of the build failed on its face,
    /// #15417; it builds since the curved-strip drop reads a curve's end on the edge it leaves.)
    #[test]
    fn concave_chord_and_g2_rounds_run_on_past_where_their_face_turns_into_a_round() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap();
        let added = |b: &Body| crate::measure(b).unwrap().volume - before.volume;
        // one shell, inside the body's box, adding more than `least`
        let grown = |b: &Body, least: f64, what: &str| {
            let m = crate::measure(b).unwrap();
            assert!(m.shells == 1 && added(b) > least, "{what}: added {}", added(b));
            assert!(m.bbox.min.dist(before.bbox.min) < BOX_SLACK && m.bbox.max.dist(before.bbox.max) < BOX_SLACK, "{what}: {:?}", m.bbox);
        };
        let plain = added(&crate::fillet_chord(&body, &[BOSS_EDGE], 7.0).unwrap());
        let carried = concave_overflow_round(&body, BOSS_EDGE, 7.0, |c| crate::scx::ops::blend::fillet_chord(c, &[BOSS_EDGE], 7.0)).unwrap().unwrap();
        assert!((added(&carried) - plain).abs() < 1e-6, "chord: carried on {}, plain {plain}", added(&carried));
        let mut last = plain;
        for c in [8.0, 10.0] {
            // scx builds it plain (the old kernel refused it before the port to scx), so the carried-on path gives scx's body, checked below
            assert!((crate::scx::ops::blend::fillet_chord(&body, &[BOSS_EDGE], c)).is_ok());
            let round = crate::fillet_chord(&body, &[BOSS_EDGE], c).unwrap_or_else(|e| panic!("chord {c}: {e}"));
            grown(&round, last, &format!("chord {c}"));
            last = added(&round);
        }
        let plain = added(&fillet_g2(&body, &[BOSS_EDGE], 5.0).unwrap());
        // Repro for scx: the operands of the carried-on G2 round's cut (rounded - carried).
        let case = "boolean_tangent_hit_carried_g2";
        crate::test_repro::dump(case, &[("boss_on_rounded_plate", &body)]);
        let carried = crate::test_repro::active(case, || {
            concave_overflow_round(&body, BOSS_EDGE, 5.0, |c| crate::scx::ops::blend::fillet_g2(c, &[BOSS_EDGE], 5.0))
        });
        crate::test_repro::note(case, &format!("carried-on G2 5: {:?}", carried.as_ref().map(|b| b.as_ref().map(&added))));
        let carried = carried.unwrap().unwrap();
        assert!((added(&carried) - plain).abs() < 1e-6, "G2: carried on {}, plain {plain}", added(&carried));
        // 7, 8 and 8.5 build carried on, on Linux and Windows alike (9 builds on Windows only: a
        // boolean of the build on the G2 face goes either way there)
        let mut last = plain;
        for r in [7.0, 8.0, 8.5] {
            assert!(matches!(crate::scx::ops::blend::fillet_g2(&body, &[BOSS_EDGE], r), Err(KernelError::TooLarge(_))), "scx refuses G2 {r} plain");
            let round = fillet_g2(&body, &[BOSS_EDGE], r).unwrap_or_else(|e| panic!("G2 {r}: {e}"));
            grown(&round, last, &format!("G2 {r}"));
            let valid = crate::validity(&round);
            assert!(valid.ok(), "G2 {r}: {valid:?}");
            last = added(&round);
        }
    }

    /// A search where every candidate is refused as too large keeps the smallest size it tried
    /// and that candidate's own refusal, and builds nothing: the caller can describe the
    /// smallest candidate's failure instead of repeating the first refusal's estimate.
    #[test]
    fn a_search_that_builds_nothing_keeps_its_smallest_refusal() {
        let search = largest_that_fits(0.3, None, |d| Err(KernelError::TooLarge(format!("refused at {d}").into()))).unwrap();
        assert!(search.found.is_none());
        let (at, e) = search.smallest_refused.expect("a refusal");
        assert_eq!(at, radius_step(0.3), "the search reaches the smallest grid size");
        assert_eq!(e.to_string(), KernelError::TooLarge(format!("refused at {at}").into()).to_string());
    }

    /// The fuzzer's seed 242 builds only in a band between failures. Refusing 0.078 must not
    /// discard the interval up to the previous refusal at 0.156: 0.1 builds there.
    #[test]
    fn a_band_of_sizes_that_build_between_failures_is_found() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let in_band = |r: f64| (0.08..=1166.0 * 0.0001).contains(&r);
        // q is 0.001 for requests above 1, and 0.0001 for 0.625 and 0.15. The greatest grid index
        // in [0.08, 0.1166] is respectively 116 and 1166, independent of the search.
        for (asked, expected) in
            [(9.999, 116.0 * 0.001), (2.5, 116.0 * 0.001), (2.02, 116.0 * 0.001), (0.625, 1166.0 * 0.0001), (0.15, 1166.0 * 0.0001)]
        {
            for (hint, estimate_chain) in
                [(None, false), (Some(0.01), false), (Some(0.05), false), (Some(0.1), false), (Some(0.2), false), (Some(9.0), true)]
            {
                let tried = std::cell::RefCell::new(Vec::new());
                let search = largest_that_fits(asked, hint, |r| {
                    tried.borrow_mut().push(r);
                    if in_band(r) {
                        Ok(body.clone())
                    } else {
                        // Even the estimate can point below the band. It is a candidate,
                        // never proof that every larger radius fails.
                        // At 9.999, the chain 9, 8, 7, ... must not consume the
                        // exploration budget before the search reaches the band.
                        let estimate = if estimate_chain { (r - 1.0).max(0.01) } else { 0.01 };
                        Err(KernelError::TooLarge(format!("too large; {}", largest_fit_note("radius", estimate)).into()))
                    }
                })
                .unwrap();
                let (radius, _) = search.found.expect("the search must find the band");
                assert_eq!(radius, expected, "request {asked}, hint {hint:?}, chain {estimate_chain}");
                assert!(tried.borrow().contains(&radius));
                assert!(search.smallest_refused.is_none());
                assert_eq!(search.tried, tried.borrow().len());
                assert!(search.tried <= 22, "{} blends", search.tried);
                let mut unique = tried.borrow().clone();
                unique.sort_by(f64::total_cmp);
                unique.dedup();
                assert_eq!(unique.len(), search.tried, "no candidate is rebuilt");
            }
        }
    }

    /// Exploring between halving levels still reserves enough attempts to reach the smallest
    /// grid size: ceil(log2(9999)) = 14 fits within the shared 22-call budget.
    #[test]
    fn exploring_a_band_keeps_the_smallest_grid_size_reachable() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        for hint in [None, Some(0.01)] {
            let search = largest_that_fits(9.999, hint, |r| {
                if r == 0.001 {
                    Ok(body.clone())
                } else {
                    Err(KernelError::TooLarge(format!("too large; {}", largest_fit_note("radius", r * 0.5)).into()))
                }
            })
            .unwrap();
            assert_eq!(search.found.map(|f| f.0), Some(0.001), "hint {hint:?}");
            assert!(search.tried <= 22, "{} blends", search.tried);
        }
    }

    /// The same round at sizes between those: joining what it adds to the body left the body open
    /// to the outside, and the round came from the fallback that records no face history. Joined
    /// the other way round it builds (#29354).
    #[test]
    fn a_g2_round_at_the_boss_foot_keeps_its_history_where_the_first_join_leaks() {
        let body = boss_on_rounded_plate();
        for r in [6.8, 6.85] {
            let round = fillet_g2(&body, &[BOSS_EDGE], r).unwrap_or_else(|e| panic!("G2 {r}: {e}"));
            assert!(round.history().is_some(), "G2 {r}: no face history");
            let valid = crate::validity(&round);
            assert!(valid.ok(), "G2 {r}: {valid:?}");
        }
    }

    /// A rounded rectangle's prism (19.01 x 12.47, corners 0.5) leaning 2 degrees, cut square at
    /// the heights 0 and 10, its rim at the top chamfered by a distance and 30 degrees. 0.8 is a
    /// little past the largest that fits and is refused as too large; 0.7, which fits, builds (#39073).
    ///
    /// Test change: main also counts the work of solidcore's sampling, which scx has not.
    #[test]
    fn a_distance_angle_chamfer_a_little_too_large_is_refused() {
        let (x, y, r) = (9.505645770165177, 6.233228692674415, 0.5);
        let corner = |cx: f64, cy: f64, start: f64| Seg2::Arc { center: Vec2::new(cx, cy), radius: r, start, sweep: PI / 2.0 };
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let outer = Loop2 {
            segs: vec![
                line([x, r - y], [x, y - r]),
                corner(x - r, y - r, 0.0),
                line([x - r, y], [r - x, y]),
                corner(r - x, y - r, PI / 2.0),
                line([-x, y - r], [-x, r - y]),
                corner(r - x, r - y, PI),
                line([r - x, -y], [x - r, -y]),
                corner(x - r, r - y, 1.5 * PI),
            ],
        };
        let (sin, cos) = (0.03489949670250097, 0.9993908270190958);
        let plane = Plane { origin: Vec3::new(-40.0 * sin, 0.0, -40.0 * cos), x: Vec3::new(cos, 0.0, -sin), y: Vec3::Y };
        let prism = crate::build::extrude(&plane, &[Region2 { outer, holes: vec![] }], 0.0, 120.0).unwrap().pop().unwrap();
        let slab = crate::box_solid(Vec3::new(-60.0, -60.0, 0.0), Vec3::new(60.0, 60.0, 10.0)).unwrap();
        let post = crate::boolean(&prism, &slab, crate::BoolOp::Intersect).unwrap().unwrap();
        // the middles of the walls and rounds, carried along the prism to the height 10
        let k = r * (1.0 - 0.5_f64.sqrt());
        let rim = [[x, 0.0], [0.0, y], [-x, 0.0], [0.0, -y], [x - k, y - k], [k - x, y - k], [k - x, k - y], [x - k, k - y]]
            .map(|[a, b]| Vec3::new((a + 10.0 * sin) / cos, b, 10.0));
        let chamfer = |d: f64| chamfer_sides_carrying_face(&post, &rim, d, ChamferSide::Angle(PI / 6.0), true);
        let refused = chamfer(0.8);
        assert!(matches!(refused, Err(KernelError::TooLarge(_))), "{:?}", refused.map(|_| ()));
        let built = chamfer(0.7).unwrap();
        assert!(crate::measure(&built).unwrap().volume < crate::measure(&post).unwrap().volume);
    }

    #[test]
    fn a_fit_search_stops_starting_candidates_when_its_budget_is_spent() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        for builds in [false, true] {
            let calls = std::cell::Cell::new(0);
            let search = largest_that_fits_within(
                0.3,
                None,
                |r| {
                    calls.set(calls.get() + 1);
                    if builds { Ok(body.clone()) } else { Err(KernelError::TooLarge(format!("refused at {r}").into())) }
                },
                1,
            )
            .unwrap();
            assert_eq!(calls.get(), 1);
            assert_eq!(search.tried, 1);
            if builds {
                assert_eq!(search.found.map(|f| f.0), Some(1500.0 * 0.0001));
                assert!(search.smallest_refused.is_none());
            } else {
                assert!(search.found.is_none());
                assert_eq!(search.smallest_refused.unwrap().0, 1500.0 * 0.0001);
            }
        }
        let search = largest_that_fits_within(0.3, None, |_| panic!("no budget remains for a candidate"), 0).unwrap();
        assert_eq!(search.tried, 0);
        assert!(search.found.is_none() && search.smallest_refused.is_none());
    }

    /// The search's only budget is its count of candidates, so the size it finds does not
    /// depend on how long each candidate takes (a busy or slow computer). A search of 0.3 mm
    /// where sizes up to 0.0123 build needs more than a handful of candidates: it finds that
    /// largest grid size, within the budget, by the same candidates as a search with the budget
    /// passed explicitly.
    #[test]
    fn a_fit_search_finds_the_same_size_on_any_computer() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let run = |search: &dyn Fn(&dyn Fn(f64) -> Result<Body>) -> FitSearch| {
            let tried = std::cell::RefCell::new(Vec::new());
            let found = search(&|r| {
                tried.borrow_mut().push(r);
                if r < 0.01235 { Ok(body.clone()) } else { Err(KernelError::TooLarge(format!("refused at {r}").into())) }
            });
            (found.found.map(|f| f.0), found.tried, tried.into_inner())
        };
        let production = run(&|blend| largest_that_fits(0.3, None, blend).unwrap());
        assert_eq!(production.0, Some(123.0 * radius_step(0.3)), "the largest grid size that fits");
        assert!(production.1 > 5 && production.1 <= FIT_CANDIDATES, "{} candidates", production.1);
        let budgeted = run(&|blend| largest_that_fits_within(0.3, None, blend, FIT_CANDIDATES).unwrap());
        assert_eq!(production, budgeted);
    }

    /// A cancelled evaluation stops the search before its next candidate, with an error that
    /// says so, instead of returning a smaller size than the full search finds.
    #[test]
    fn a_cancelled_fit_search_starts_no_candidate() {
        struct Stopped;
        impl crate::watch::Watch for Stopped {
            fn cancelled(&self) -> bool {
                true
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let e = crate::watch::watching(std::sync::Arc::new(Stopped), || {
            largest_that_fits(0.3, None, |_| panic!("a cancelled search builds no candidate"))
        })
        .err()
        .expect("a cancelled search is an error");
        assert!(e.to_string().contains("cancelled"), "{e}");
        // Cancelled while its last candidate runs (a budget of two): that candidate's failure is
        // the cancel, not a refusal of its size, so the first candidate's size is not returned as
        // the answer.
        struct Flag(std::sync::atomic::AtomicBool);
        impl crate::watch::Watch for Flag {
            fn cancelled(&self) -> bool {
                self.0.load(std::sync::atomic::Ordering::Relaxed)
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let flag = std::sync::Arc::new(Flag(std::sync::atomic::AtomicBool::new(false)));
        let calls = std::cell::Cell::new(0);
        let found = crate::watch::watching(flag.clone(), || {
            largest_that_fits_within(
                0.3,
                None,
                |_| {
                    calls.set(calls.get() + 1);
                    if calls.get() == 1 {
                        return Ok(body.clone());
                    }
                    flag.0.store(true, std::sync::atomic::Ordering::Relaxed);
                    Err(crate::watch::cancelled_error("boolean"))
                },
                2,
            )
        });
        assert_eq!(calls.get(), 2);
        let e = found.err().expect("cancelled during a candidate is an error, not the first size");
        assert!(e.to_string().contains("the search for the largest size that fits cancelled"), "{e}");
    }

    /// Replay seed 242's selected edges, including tangent propagation as the command does.
    /// This asserts search behaviour, not a geometry golden: its returned body must be one of
    /// the validated blends it actually built, regardless of where the kernel's limit moves.
    #[test]
    fn a_fit_search_finds_a_round_on_the_revolved_shelled_ring() {
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(10.0, 0.0), Vec2::new(17.5, 0.0), Vec2::new(17.5, 12.5), Vec2::new(10.0, 12.5)]),
            holes: vec![],
        };
        let body = crate::revolve_whole(&Plane::XZ, &[region], Vec2::ZERO, Vec2::new(0.0, -1.0), 270f64.to_radians()).unwrap().pop().unwrap();
        let picks = tangent_chain(&body, &[Vec3::new(-7.071067811865474, 7.071067811865479, -12.5)]).unwrap();
        let body = fillet_removing(&body, &picks, 1.0, FilletTurn::Mitre).unwrap().0;
        let sphere = crate::sphere(Vec3::new(-17.482601617349225, -10.0, -2.5), 2.5).unwrap();
        let body = crate::boolean(&body, &sphere, crate::BoolOp::Cut).unwrap().unwrap();
        let body = crate::shell(&body, &[Vec3::new(-2.6309939538324246e-15, -13.758822069107328, -6.234902807648744)], 2.0).unwrap();
        let picks = tangent_chain(
            &body,
            &[
                Vec3::new(-2.847303808017596e-15, -15.5, -6.25),
                Vec3::new(-6.791408865864247e-15, -10.292893218813452, -12.207106781186546),
                Vec3::new(-2.525834023241417e-15, -13.749999999999996, -2.0),
            ],
        )
        .unwrap();
        let why = fillet_removing(&body, &picks, 2.5, FilletTurn::Mitre).unwrap_err();
        // too large, with the place it names (decision 86): the kind is read peeled
        assert!(matches!(why.peeled(), KernelError::TooLarge(_)), "{why}");
        let hint = named_fit(&why.to_string());
        let search = largest_that_fits(2.5, hint, |r| fillet_turning(&body, &picks, r, FilletTurn::Mitre)).unwrap();
        let (radius, rounded) = search.found.expect("a working radius between the failures");
        assert!(radius > 0.0 && radius < 2.5, "{radius}");
        assert!(rounded.validity().is_empty(), "{:?}", rounded.validity());
        assert!(search.tried <= 22, "{} blends", search.tried);
    }

    /// Eight failures in a row for one cause that is not the size end a search that has built nothing,
    /// whatever sizes and places their words name. Refusals as too large never do, nor do failures
    /// for different causes; a size at a tenth of the one asked is still found. Work counter:
    /// `FitSearch::tried`.
    #[test]
    fn failures_for_one_cause_that_is_not_the_size_end_the_search() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let search = largest_that_fits(5.0, None, |r| Err(KernelError::Failed(format!("the corner at ({r}, -{r}, 0) is not traced")))).unwrap();
        assert_eq!(search.tried, SAME_FAILURES);
        let (at, _) = search.smallest_refused.expect("a refusal");
        assert!(search.found.is_none() && at < 5.0 / 11.0, "{at}");
        let too_large = largest_that_fits(5.0, None, |_| Err(KernelError::TooLarge("too large".into()))).unwrap();
        assert!(too_large.tried > SAME_FAILURES, "{}", too_large.tried);
        let calls = std::cell::Cell::new(0);
        let changing = |_| {
            calls.set(calls.get() + 1);
            Err(KernelError::Failed(if calls.get() % 2 == 0 { "the check" } else { "the corner" }.into()))
        };
        assert!(largest_that_fits(5.0, None, changing).unwrap().tried > SAME_FAILURES);
        let small =
            largest_that_fits(5.0, None, |r| if r <= 0.5 { Ok(body.clone()) } else { Err(KernelError::Failed("not traced".into())) }).unwrap();
        assert_eq!(small.found.map(|f| f.0), Some(500.0 * 0.001));
    }

    /// A search that builds a candidate reports it and no refusal.
    #[test]
    fn a_search_that_builds_reports_what_it_built() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let search =
            largest_that_fits(0.3, None, |d| if d <= 0.1 { Ok(body.clone()) } else { Err(KernelError::TooLarge("too large".into())) }).unwrap();
        let (at, _) = search.found.expect("built");
        assert!((0.099..=0.1).contains(&at), "{at}");
        assert!(search.smallest_refused.is_none());
    }

    /// A candidate failing another way (the check) narrows the search like a refusal: the size
    /// found is the largest that built, not the request's estimate.
    #[test]
    fn a_candidate_failing_the_check_narrows_the_search() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let search =
            largest_that_fits(1.0, None, |r| if r <= 0.95 { Ok(body.clone()) } else { Err(KernelError::Failed("the check refuses it".into())) })
                .unwrap();
        let (at, _) = search.found.expect("built");
        assert!((0.949..=0.95).contains(&at), "{at}");
    }

    /// A refusal that names an estimate within a step of the largest size that fits settles the
    /// search in two blends (the estimate builds, the next step up is refused) where the ordinary
    /// search takes more, and finds the same size. Work counter: `FitSearch::tried`.
    #[test]
    fn a_close_estimate_settles_the_search_in_two_blends() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        // Builds up to 1.904 mm (q = 0.001 for a 2 mm request); a refusal estimates 1.904762.
        // Sizes are n·q, as the search builds them.
        let blend = |r: f64| {
            if r <= 1.9045 {
                Ok(body.clone())
            } else {
                Err(KernelError::TooLarge(format!("too large; {}", largest_fit_note("radius", 1.904762)).into()))
            }
        };
        // The ordinary search: the same refusals, naming no estimate.
        let unnamed = |r: f64| if r <= 1.9045 { Ok(body.clone()) } else { Err(KernelError::TooLarge("too large".into())) };
        let plain = largest_that_fits(2.0, None, unnamed).unwrap();
        let led = largest_that_fits(2.0, Some(1.904762), blend).unwrap();
        assert_eq!(plain.found.as_ref().map(|f| f.0), Some(1904.0 * 0.001));
        assert_eq!(led.found.as_ref().map(|f| f.0), Some(1904.0 * 0.001));
        assert!(plain.tried > led.tried, "ordinary search: {}", plain.tried);
        assert_eq!(led.tried, 2);
        // With no estimate of its own, the first candidate refused leads with its estimate.
        let after_one = largest_that_fits(2.0, None, blend).unwrap();
        assert_eq!(after_one.found.as_ref().map(|f| f.0), Some(1904.0 * 0.001));
        assert!(after_one.tried < plain.tried, "{} against {}", after_one.tried, plain.tried);
    }

    /// The seed-2 design of the engine's fuzzer refused a 3 mm round naming 2.99 mm (the size less
    /// a margin: the ball was as wide as a face it rolls on), while its candidates' refusals named
    /// 1.24 mm against 1.25 that builds. The 2.99 is not followed (a 2.99 mm round there ran 834 s
    /// before it failed): the search bisects to 1.5 first, then follows 1.24 up a step, then 2,
    /// 4, ... and finds 1.25 as bisection does, in fewer blends. Over every estimate, above or
    /// below the size, the answer is bisection's.
    #[test]
    fn estimates_below_or_above_the_size_find_what_bisection_finds() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        // A refusal naming `names` (none where it is NaN), of a round that builds up to `fits`.
        let refusing = |fits: f64, names: f64| {
            let body = body.clone();
            move |r: f64| {
                if r <= fits + 1e-9 {
                    Ok(body.clone())
                } else if names.is_nan() {
                    Err(KernelError::TooLarge("too large".into()))
                } else {
                    Err(KernelError::TooLarge(format!("too large; {}", largest_fit_note("radius", names)).into()))
                }
            }
        };
        let plain = largest_that_fits(3.0, None, refusing(1.25, f64::NAN)).unwrap();
        let tried = std::cell::RefCell::new(Vec::new());
        let seed2 = refusing(1.25, 1.24);
        let led = largest_that_fits(3.0, Some(2.99), |r| {
            tried.borrow_mut().push(r);
            seed2(r)
        })
        .unwrap();
        assert_eq!(tried.borrow().first().copied(), Some(1500.0 * 0.001), "{:?}", tried.borrow());
        assert!(tried.borrow().iter().all(|r| *r < 2.0), "{:?}", tried.borrow());
        assert_eq!(plain.found.as_ref().map(|f| f.0), Some(1250.0 * 0.001));
        assert_eq!(led.found.as_ref().map(|f| f.0), Some(1250.0 * 0.001));
        assert!(led.tried < plain.tried, "{} against {}", led.tried, plain.tried);
        // Every size the estimates may point at, over and under: the same answer as bisection.
        for fits in [0.5, 1.0, 1.25, 1.999, 2.5, 2.998] {
            let plain = largest_that_fits(3.0, None, refusing(fits, f64::NAN)).unwrap().found.map(|f| f.0);
            for names in [0.001, 0.4, fits - 0.01, fits - 0.001, fits, fits + 0.001, fits + 0.2, 2.99, 5.0] {
                for hint in [None, Some(names), Some(2.99)] {
                    let led = largest_that_fits(3.0, hint, refusing(fits, names)).unwrap();
                    assert_eq!(led.found.map(|f| f.0), plain, "fits {fits}, refusals name {names}, hint {hint:?}");
                    assert!(led.tried <= 22, "{}", led.tried);
                }
            }
        }
    }

    /// #38239: a ball of radius 25 with a bore of radius 15 along y, its axis 8 above the centre, both
    /// rims chamfered 5. The wall between the rims is `2 sqrt(625 - 23^2) = 2 sqrt 96` where it is
    /// narrowest, and the chamfers of both rims meet there at a quarter of that, 4.89898. Sizes go by
    /// whole thousandths, and the last one under that is 4.898: the search names it.
    ///
    /// Test change: main also reads solidcore's estimate and counts its chamfers (at most 5), which
    /// is how solidcore finds the size.
    ///
    /// Test change (r45, D99): the distance is measured along the wall, so the two rims' chamfers meet
    /// there at half the wall, `√96` = 9.79796, not at a quarter of it: 9.8 is asked, and 9.797 is the
    /// last whole thousandth under that.
    #[test]
    fn the_largest_chamfer_of_a_bored_ball_s_rims_is_found() {
        let ball = crate::sphere(Vec3::ZERO, 25.0).unwrap();
        let bore = crate::cylinder(Vec3::new(0.0, -50.0, 8.0), Vec3::Y, 15.0, 100.0).unwrap();
        let body = crate::boolean(&ball, &bore, crate::BoolOp::Cut).unwrap().unwrap();
        let mut rims = Vec::new();
        for turn in 0..18 {
            let angle = (f64::from(turn) * 20.0).to_radians();
            let (x, z) = (15.0 * angle.det_cos(), 8.0 + 15.0 * angle.det_sin());
            let y = (625.0 - x * x - z * z).sqrt();
            rims.extend([Vec3::new(x, y, z), Vec3::new(x, -y, z)]);
        }
        let search = chamfer_max_why(&body, &rims, 9.8, None).unwrap();
        let (size, made) = search.found.unwrap();
        assert!((size - 9.797).abs() < 1e-9 && size < 96_f64.sqrt(), "{size}");
        crate::validation::check_kept(&made).unwrap();
    }

    /// #38749: a post of radius 2.06 whose top slants 45 degrees, a flat top cutting the slant's rim
    /// short, the rim chamfered 0.882. The chamfer measures from `2.06 / tan(67.5 deg)` = 0.85328 at
    /// most, and 0.95 of that, 0.8106 in the search's steps of 0.0001, is made round the whole rim.
    ///
    /// Test change: main expects 0.8106 itself, in two chamfers: the share of the bound solidcore
    /// tries, no limit of the shape. A larger one below the bound is as right.
    ///
    /// Test change (r45, D99): the first distance is measured along the slant, where the rim is an
    /// ellipse of half axes `2.06 √2` and 2.06. Its foot there runs clean until the distance is the
    /// ellipse's least radius, `2.06 / √2` = 1.45664, so 2 is asked and the last thousandth under that
    /// is found.
    #[test]
    fn a_slanted_post_s_rim_is_chamfered_up_to_its_bound() {
        let (at, slant) = (Vec3::new(4.7944, 25.591, 0.0), 22.117 - 6.29);
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(44.064, 44.642, 22.117)).unwrap();
        let block = super::chamfer(&block, &[Vec3::new(0.0, 22.321, 22.117)], 6.29).unwrap();
        let post = crate::cylinder(at - Vec3::Z * 39.0, Vec3::Z, 2.06, 120.0).unwrap();
        let body = crate::boolean(&block, &post, crate::BoolOp::Intersect).unwrap().unwrap();
        let (x, y) = (2.876477, 24.83922);
        let rim = [Vec3::new(x, y, slant + x)];
        let bound = 2.06 * std::f64::consts::FRAC_1_SQRT_2;
        let search = chamfer_max_why(&body, &rim, 2.0, None).unwrap();
        let (size, made) = search.found.unwrap();
        assert!(size > 1.456 - 1e-9 && size < bound, "{size} against {bound}");
        crate::validation::check_kept(&made).unwrap();
        // two distances, 1 along the slant and 0.8 down the wall: they reach the axis at the scale
        // `2.06 cos 45 / (1 + 0.8 sin 45)` = 0.93035, and 0.95 of that is 0.883 in the search's
        // steps of 0.001 below 1
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let bound = 2.06 * half / (1.0 + 0.8 * half);
        let slanted = FirstFace { along: Some(Vec3::new(-half, 0.0, half)), flip: false, sewn_from: None };
        let search = chamfer_sides_max_why(&body, &rim, 1.0, ChamferSide::Distance(0.8), slanted).unwrap();
        let (scale, made) = search.found.unwrap();
        assert!(scale > 0.883 - 1e-9 && scale < bound, "{scale} against {bound}");
        crate::validation::check_kept(&made).unwrap();
    }

    /// A refusal names its estimate as the largest size that fits, and only then.
    #[test]
    fn a_refusal_names_its_estimate() {
        assert_eq!(named_fit("too large, at the edge at (1, 2, 3); the largest radius that fits is 1.904762 mm (tangent chain)"), Some(1.904762));
        assert_eq!(named_fit(&format!("x; {}", largest_fit_note("distance", 0.25))), Some(0.25));
        assert_eq!(named_fit("too large; the largest that fits is 2 times the distances given"), None);
        assert_eq!(named_fit("the trim leaks"), None);
    }

    /// #31451: a round refused as too large names only a size the application keeps. The issue's
    /// own steps, as the CLI runs them: the 60 x 40 x 25 box ([`crate::box_solid`]) with its
    /// corner at (100000, -200000, 50000) (k = 1 of the issue's table; the origin, k = 2 and k = 4
    /// build), its four uprights rounded 5, then the eight edges round its top, picked at the
    /// issue's points, rounded r2. Each round takes the body as the document keeps it. Where
    /// refused, the size named builds at its volume by hand and passes the check of the body kept
    /// ([`crate::validation::check_kept`]); where built, it is at its volume by hand. On 0.67.1
    /// the size named there, 4.999943, failed that check (SmSurfOfRevolution test #8), and 4.999
    /// built at 58474.57652479388 against 58474.576524800350 by hand. Second case: the origin at
    /// r2 = 4.99999, refused on 0.67.1 naming 4.999943, which builds there and passes.
    #[test]
    fn a_refused_round_names_only_a_size_the_kept_body_passes() {
        // by hand, for uprights r1 = 5 and a top loop r2 <= r1: the box less (1 - pi/4) r^2 along
        // each rounded edge, and at each corner the top round about the upright's axis (a torus
        // of tube r2 about a circle of r1 - r2), by Pappus a quarter turn of the corner region
        // (1 - pi/4) r2^2 whose moment about the axis is r1 r2^2 - r2^3/2 - pi/4 r2^2 (r1 - r2) -
        // r2^3/3 (at r2 = r1 the issue's pi r^3/3)
        let by_hand = |r2: f64| {
            let (r1, q, pi) = (5.0, 1.0 - std::f64::consts::FRAC_PI_4, std::f64::consts::PI);
            let moment = r1 * r2 * r2 - r2.det_powi(3) / 2.0 - pi / 4.0 * r2 * r2 * (r1 - r2) - r2.det_powi(3) / 3.0;
            60000.0 - 4.0 * q * r1 * r1 * 25.0 - q * r2 * r2 * (2.0 * (60.0 - 2.0 * r1) + 2.0 * (40.0 - 2.0 * r1)) - 2.0 * pi * moment
        };
        let (near, far) = (1.46446609407, 38.53553390593);
        for (o, r2) in [(Vec3::new(100000.0, -200000.0, 50000.0), 5.0), (Vec3::ZERO, 4.99999)] {
            let block = crate::box_solid(o, o + Vec3::new(60.0, 40.0, 25.0)).unwrap();
            let up = |x: f64, y: f64| o + Vec3::new(x, y, 12.5);
            let rounded = fillet(&block, &[up(0.0, 0.0), up(60.0, 0.0), up(0.0, 40.0), up(60.0, 40.0)], 5.0).unwrap();
            let at = |x: f64, y: f64| o + Vec3::new(x, y, 25.0);
            let top = [
                at(30.0, 0.0),
                at(30.0, 40.0),
                at(0.0, 20.0),
                at(60.0, 20.0),
                at(near, near),
                at(near, far),
                at(60.0 - near, near),
                at(60.0 - near, far),
            ];
            let volume = |b: &Body| crate::measure(b).unwrap().volume;
            match fillet(&rounded, &top, r2) {
                Ok(built) => {
                    let (v, want) = (volume(&built), by_hand(r2));
                    assert!((v - want).abs() < 1e-9 * want, "{o:?}, {r2}: {v} vs {want}");
                }
                Err(e) => {
                    // a refusal naming no size passes: none was shown to build and be kept
                    if let Some(size) = named_fit(&e.to_string()) {
                        assert!(size < r2, "{o:?}, {r2}: the size named, {size}, is not under the size asked: {e}");
                        let built = fillet(&rounded, &top, size).unwrap_or_else(|e| panic!("{o:?}, {r2}: the size named, {size}, refused: {e}"));
                        let (v, want) = (volume(&built), by_hand(size));
                        assert!((v - want).abs() < 1e-9 * want, "{o:?}, {r2}: the size named, {size}: {v} vs {want}");
                        crate::validation::check_kept(&built)
                            .unwrap_or_else(|e| panic!("{o:?}, {r2}: the size named, {size}, fails the check of the body kept: {e}"));
                    }
                }
            }
        }
    }

    /// #41231: the round of a pipe's foot on a ball, beside another pipe, is kept wherever the pipe's
    /// seam is. The round is a whole ring, its two ends meeting over the other pipe. Where the seam
    /// splits its edge near an end, the ring is one face that closes on itself along an edge a hair past
    /// its seam, and the check of the body kept called that face's loop turned over; with the seam past
    /// the ends (330) the round itself was refused.
    #[test]
    fn a_round_of_a_pipes_foot_is_kept_wherever_its_seam_is() {
        let ball = crate::sphere(Vec3::ZERO, 30.0).unwrap();
        let along = crate::cylinder(Vec3::ZERO, Vec3::X, 18.0, 70.0).unwrap();
        let both = crate::boolean(&ball, &along, crate::BoolOp::Union).unwrap().unwrap();
        let axis = Vec3::new(0.422618262, 0.0, 0.906307787);
        for turn in [0.0_f64, 10.0, 90.0, 290.0, 320.0, 330.0, 350.0] {
            let pipe = crate::cylinder(Vec3::ZERO, axis, 15.0, 55.0).unwrap();
            let pipe = crate::ops::transform(&pipe, Vec3::ZERO, Vec3::ZERO, axis, turn.to_radians()).unwrap();
            let part = crate::boolean(&both, &pipe, crate::BoolOp::Union).unwrap().unwrap();
            let foot = crate::tangent_chain(&part, &[Vec3::new(10.979944523, 15.0, 23.546567017)]).unwrap();
            let made = fillet(&part, &foot, 4.0).unwrap_or_else(|e| panic!("seam turned by {turn}: {e}"));
            let volume = crate::measure(&made).unwrap().volume;
            assert!((volume - 175875.0237).abs() < 1e-3, "seam turned by {turn}: {volume}");
            crate::validation::check_kept(&made).unwrap_or_else(|e| panic!("seam turned by {turn}: {e}"));
        }
    }

    /// The largest-fit clause comes out of a refusal with its separator, and nothing else does.
    #[test]
    fn the_fit_note_comes_out_with_its_separator() {
        assert_eq!(
            without_fit_note("larger than the faces allow, at the edge at (1, 2, 3); the largest radius that fits is 3.75 mm (tangent chain)"),
            "larger than the faces allow, at the edge at (1, 2, 3) (tangent chain)"
        );
        assert_eq!(without_fit_note("too large: the largest distance that fits is 1.6 mm"), "too large");
        assert_eq!(without_fit_note("the trim leaks"), "the trim leaks");
        // The words since APP-101: a size it builds at, one a search found, a scale.
        for (note, fit) in [
            (built_fit_note("radius", 3.75), BlendFit::Radius(3.75)),
            (built_fit_note("chord width", 1.25), BlendFit::Chord(1.25)),
            (found_fit_note("distance", 11.99), BlendFit::Distance(11.99)),
            (scale_fit_note(0.6), BlendFit::Scale(0.6)),
        ] {
            let why = format!("too large, at the edge at (1, 2, 3); {note} (tangent chain)");
            assert!(names_largest_fit(&why), "{why}");
            assert_eq!(named_blend_fit(&why), Some(fit), "{why}");
            assert_eq!(without_fit_note(&why), "too large, at the edge at (1, 2, 3) (tangent chain)");
            let found = format!("too large, at the edge at (1, 2, 3); {} (tangent chain)", found_fit_note("radius", 4.0));
            assert_eq!(with_fit_note(&why, "radius", 4.0), found);
        }
        assert_eq!(named_fit(&scale_fit_note(0.6)), None, "a scale is no size");
        assert_eq!(named_fit(&found_fit_note("distance", 11.99)), Some(11.99));
        let old = "too large; the largest radius that fits is 3.75 mm";
        assert_eq!(with_fit_note(old, "radius", 4.0), "too large; it builds at a radius of 4 mm, the largest size found");
    }

    /// Typed blend fit parsing distinguishes radius, chord width, chamfer distance and two-sided
    /// scale, and ignores zero or missing fit sizes.
    #[test]
    fn a_refusal_parses_typed_blend_fit() {
        assert_eq!(named_blend_fit("too large, at the edge at (1, 2, 3); the largest radius that fits is 3 mm"), Some(BlendFit::Radius(3.0)));
        assert_eq!(named_blend_fit(&format!("too large; {}", largest_fit_note("chord width", 1.25))), Some(BlendFit::Chord(1.25)));
        assert_eq!(named_blend_fit(&format!("too large; {}", largest_fit_note("distance", 2.5))), Some(BlendFit::Distance(2.5)));
        assert_eq!(named_blend_fit(&format!("too large; {}", scale_fit_note(0.6))), Some(BlendFit::Scale(0.6)));
        assert_eq!(named_blend_fit("too large; the largest radius that fits is 0 mm"), None);
        assert_eq!(named_blend_fit("the fillet is larger than the faces beside its edges allow"), None);
        assert_eq!(BlendFit::Radius(3.0).length_mm(), Some(3.0));
        assert_eq!(BlendFit::Chord(1.25).length_mm(), Some(1.25));
        assert_eq!(BlendFit::Distance(2.5).length_mm(), Some(2.5));
        assert_eq!(BlendFit::Scale(0.6).length_mm(), None);
    }

    /// A round (`round`) or an equal-distance chamfer of the edges nearest `pts`.
    fn blend(body: &Body, pts: &[Vec3], size: f64, round: bool) -> Result<Body> {
        if round { fillet(body, pts, size) } else { chamfer(body, pts, size) }
    }

    fn vol(b: &Body) -> f64 {
        b.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap().measure().volume
    }

    /// Whether a vertex of `b` lies within `tol` of `p`.
    fn has_vertex(b: &Body, p: Vec3, tol: f64) -> bool {
        b.scx().unwrap().vertices().any(|v| of_point(v.point()).dist(p) < tol)
    }

    /// The ladder's 08-chamfers/008: a boss on a block, rounded where it meets the block, picked
    /// at the top of its seam. The pick takes the top rim, and the chain keeps to it: it never
    /// runs down the seam into the round's own seam, which continues it tangentially.
    #[test]
    fn a_chain_picked_where_a_seam_meets_a_rim_keeps_to_the_rim() {
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let boss = crate::build::cylinder(Vec3::new(15.0, 15.0, 20.0), Vec3::Z, 8.0, 10.0).unwrap();
        let joined = crate::boolean(&block, &boss, crate::BoolOp::Union).unwrap().unwrap();
        let brep = joined.scx().unwrap();
        // The seam: the edge both of whose uses lie on the boss's side.
        let seam = brep.edges().find(|e| e.fins().len() == 2 && e.fins().all(|f| Some(f.face) == e.fins().next().map(|g| g.face))).unwrap();
        let ends = seam.ends().map(|v| of_point(brep.vertex(v).unwrap().point()));
        let (foot, top) = if ends[0].z < ends[1].z { (ends[0], ends[1]) } else { (ends[1], ends[0]) };
        let rounded = fillet(&joined, &[foot], 1.0).unwrap();
        let chain = tangent_chain(&rounded, &[top]).unwrap();
        assert_eq!(chain, vec![top], "the chain left the top rim");
        assert!(chamfer(&rounded, &chain, 1.0).is_ok());
        // Even from a pick on the seam itself, the chain takes no seam: the round's continues
        // the boss's tangentially but has no corner to blend.
        let side = (top + Vec3::new(top.x, top.y, 21.0)) * 0.5;
        assert_eq!(tangent_chain(&rounded, &[side]).unwrap(), vec![side], "the chain ran into the round's seam");
    }

    /// A prism of the regular `n`-gon of circumradius 20, 5 high: its outline turns 360 / n degrees
    /// at every vertex. The point halfway along its first top edge, and the number of top edges.
    fn polygon_prism(n: usize) -> (Body, Vec3) {
        use solidcraft_values::{Loop2, Plane, Region2, Vec2};
        let at = |k: usize| {
            let a = std::f64::consts::TAU * k as f64 / n as f64;
            Vec2::new(20.0 * a.det_cos(), 20.0 * a.det_sin())
        };
        let outer = Loop2::polygon(&(0..n).map(at).collect::<Vec<_>>());
        let body = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 5.0).unwrap().pop().unwrap();
        let (a, b) = (at(0), at(1));
        (body, Vec3::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0, 5.0))
    }

    /// A tangent chain continues through an outline turning 2° or less at a vertex (the one angle
    /// for a chain, [`solidcraft_geom::TANGENT_CHAIN`]): a 240-gon, 1.5° at every vertex, chains
    /// whole from one pick, and so does one that blends; a 120-gon, 3° at every vertex, stops at
    /// the pick's own edge.
    #[test]
    fn a_chain_runs_through_a_one_and_a_half_degree_kink_and_stops_at_three() {
        let (near, pick) = polygon_prism(240);
        assert_eq!(tangent_chain_edges(&near, &[pick]).unwrap().len(), 240, "the whole top outline");
        assert_eq!(tangent_chain(&near, &[pick]).unwrap().len(), 240);
        let (corner, pick) = polygon_prism(120);
        assert_eq!(tangent_chain_edges(&corner, &[pick]).unwrap().len(), 1, "3° is a corner");
    }

    /// The tangent chain walked by scanning the chain for every edge it looks at, as [`chain_of`]
    /// did before it kept a membership array beside the chain (#19245): the order the chain must
    /// keep.
    fn chain_by_scan(rec: &Faces, seeds: &[usize], hidden: &[bool]) -> Vec<usize> {
        let mut chain = seeds.to_vec();
        let cos = solidcraft_geom::TANGENT_CHAIN.det_cos();
        let mut k = 0;
        while k < chain.len() {
            let e = chain[k];
            k += 1;
            let at = |e: usize, v: u32| leaving(rec.brep(), rec.edge_id(e)?, rec.vertex_id(v)?);
            for v in rec.edge_vertices(e).unwrap() {
                let Some(d) = at(e, v) else { continue };
                for f in 0..rec.edge_count() {
                    if hidden.get(f).copied().unwrap_or(false)
                        || chain.contains(&f)
                        || rec.faces_of(f).len() < 2
                        || !rec.edge_vertices(f).unwrap().contains(&v)
                        || smooth_join(rec, f).unwrap()
                    {
                        continue;
                    }
                    let turns_over = matches!((convex_at(rec, e, v), convex_at(rec, f, v)), (Some(a), Some(b)) if a != b);
                    if !turns_over && at(f, v).is_some_and(|g| d.dot(g) < -cos) {
                        chain.push(f);
                    }
                }
            }
        }
        chain
    }

    /// solidcore#3466: the round 2.8 of a window's outer top edge in a wall 3 thick (x 0 to 3,
    /// the window z 15 to 45 through it, its sides `|y| = 15 + 0.2 x` to x = 2.6, then narrowing
    /// by 1.05 a unit of x: filled inner corners), whose rail reaches the corner cuts past the
    /// edge's ends. SMLib refuses it as running into the material (the plain fillet, and the
    /// taper fit's first try), and every fallback of the feature's fillet refuses it too; the
    /// feature's last try builds it cut off by the window's walls carried on up through the
    /// ceiling. What it takes: at `x` in from the outer face the round's section rises
    /// `r - sqrt(r^2 - (r - x)^2)` above the ceiling, over the window's width there with its
    /// sides and corner cuts carried on, `2 (15 + 0.2 x)` to 2.6 and less `2 (0.2 + 1.05)` a
    /// unit of x past it (Simpson's rule in `x = t^2`, split at 2.6; 2000 panels a piece).
    #[test]
    fn a_window_round_the_fallbacks_refuse_builds_cut_off_by_the_window_s_walls() {
        let (r, cut) = (2.8_f64, 2.6_f64);
        let side = |x: f64| 15.0 + 0.2 * x;
        let pts = [(-1.0, side(-1.0)), (cut, side(cut)), (3.5, side(cut) - 1.05 * (3.5 - cut))];
        let mut outline: Vec<Vec2> = pts.iter().map(|&(x, y)| Vec2::new(x, -y)).collect();
        outline.extend(pts.iter().rev().map(|&(x, y)| Vec2::new(x, y)));
        let window = crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 15.0, 45.0).unwrap().pop().unwrap();
        let wall = crate::box_solid(Vec3::new(0.0, -30.0, 0.0), Vec3::new(3.0, 30.0, 60.0)).unwrap();
        let part = crate::boolean(&wall, &window, crate::BoolOp::Cut).unwrap().unwrap();
        let edge = [Vec3::new(0.0, 0.0, 45.0)];
        assert!(matches!(crate::fillet(&part, &edge, r), Err(KernelError::TooLarge(_))), "the plain fillet is refused");
        let (rounded, gone) = fillet_removing(&part, &edge, r, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty());
        assert_eq!(rounded.shell_count(), 1);
        assert!(rounded.validity().is_empty(), "{:?}", rounded.validity());
        let width = |x: f64| 2.0 * if x <= cut { side(x) } else { side(cut) - 1.05 * (x - cut) };
        let f = |t: f64| {
            let x = t * t;
            2.0 * t * (r - (r * r - (r - x) * (r - x)).max(0.0).sqrt()) * width(x)
        };
        let simpson = |lo: f64, hi: f64| {
            let n = 2000;
            let h = (hi - lo) / f64::from(n);
            let inner: f64 = (1..n).map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * f(lo + f64::from(i) * h)).sum();
            (f(lo) + f(hi) + inner) * h / 3.0
        };
        let expect = simpson(0.0, cut.sqrt()) + simpson(cut.sqrt(), r.sqrt());
        let got = crate::measure(&part).unwrap().volume - crate::measure(&rounded).unwrap().volume;
        assert!((got - expect).abs() < 1e-6, "took {got}, expected {expect}");
    }

    /// A 90 x 50 x 12 plate with a 12 thick wall standing on its back, the wall's sides leaning
    /// in 30 over a height of 40 (#12979). The plate's top side edges run on along y into the
    /// wall's side edges at (+-45, -12, 12), where the wall's front lies between the plate's top
    /// and the wall's leaning side: the two rounds end there in a step on that front.
    ///
    /// With t(a) = tan(a/2) - a/2, a round of radius r between faces whose normals are a apart
    /// takes r^2 t(a) off for each unit of length. The plate's edges have a = pi/2 over the
    /// lengths 2 (12 - r) upright, 90 - 2r along the front and 2 (38 - r) along the sides, with a
    /// ball corner of r^3 (1 - pi/6) at each front corner; the wall's have cos a = 4/5, so
    /// tan(a/2) = 1/3, over 12 each.
    #[test]
    fn a_tangent_chain_running_on_past_a_step_rounds_every_edge_of_it() {
        let plate = crate::build::box_solid(Vec3::new(-45.0, -50.0, 0.0), Vec3::new(45.0, 0.0, 12.0)).unwrap();
        // the wall's profile in (x, -z), extruded along +y
        let side = Plane { origin: Vec3::ZERO, x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, -1.0) };
        let outline = [Vec2::new(-45.0, -12.0), Vec2::new(-15.0, -52.0), Vec2::new(15.0, -52.0), Vec2::new(45.0, -12.0)];
        let wall = crate::build::extrude(&side, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], -12.0, 0.0).unwrap().pop().unwrap();
        let body = crate::boolean(&plate, &wall, crate::BoolOp::Union).unwrap().unwrap();
        // 90 * 50 * 12, and the trapezium (90 + 30) / 2 * 40 by 12
        assert!((crate::measure(&body).unwrap().volume - 82800.0).abs() < 1e-6);
        // the report's five picks
        let picks = [
            Vec3::new(0.0, -50.0, 12.0),
            Vec3::new(-45.0, -50.0, 6.0),
            Vec3::new(45.0, -50.0, 6.0),
            Vec3::new(45.0, -31.0, 12.0),
            Vec3::new(-45.0, -31.0, 12.0),
        ];
        let chain = tangent_chain(&body, &picks).unwrap();
        assert_eq!(chain.len(), 7, "the wall's two side edges are in the chain: {chain:?}");
        let pi = std::f64::consts::PI;
        let (square, leaning) = (1.0 - pi / 4.0, 1.0 / 3.0 - 0.8f64.det_acos() / 2.0);
        for r in [1.0, 2.0, 3.0, 5.0] {
            let length = 2.0 * (12.0 - r) + (90.0 - 2.0 * r) + 2.0 * (38.0 - r);
            let taken = r * r * (square * length + leaning * 24.0) + 2.0 * r * r * r * (1.0 - pi / 6.0);
            let (out, gone) = fillet_removing(&body, &chain, r, FilletTurn::Mitre).unwrap();
            assert!(gone.is_empty(), "r {r}: {gone:?}");
            assert!(out.validity().is_empty(), "r {r}: {:?}", out.validity());
            let volume = crate::measure(&out).unwrap().volume;
            assert!((volume - (82800.0 - taken)).abs() < 1e-6, "r {r}: {volume}, not {}", 82800.0 - taken);
            assert!(out.history().is_some(), "r {r}: the rounds' faces come from the picked edges");
        }
    }

    /// Two upright edges in one line at (0, 10): below z = 10 their other face is y = 10, above
    /// it y = 10 + x, and they share x = 0. The rounds' rails on x = 0 are y = 10 - r and
    /// y = 10 + r - r sqrt(2), apart by r (2 - sqrt(2)) at every r, so they end in a step on the
    /// upper block's underside. The narrower wedge goes first, whichever is picked first.
    ///
    /// Each takes off its section over a length of 10: with the faces' normals pi/2 and pi/4
    /// apart, a round r^2 (tan(a/2) - a/2) and a chamfer d^2 sin(a) / 2.
    #[test]
    fn blends_that_end_in_a_step_go_narrower_wedge_first_in_either_pick_order() {
        let lower = crate::build::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let outline = [Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 20.0), Vec2::new(0.0, 10.0)];
        let upper =
            crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 10.0, 20.0).unwrap().pop().unwrap();
        let body = crate::boolean(&lower, &upper, crate::BoolOp::Union).unwrap().unwrap();
        // the box's 1000, and the trapezium (10 + 20) / 2 * 10 by 10
        let whole = 2500.0;
        assert!((crate::measure(&body).unwrap().volume - whole).abs() < 1e-6);
        let (below, above) = (Vec3::new(0.0, 10.0, 5.0), Vec3::new(0.0, 10.0, 15.0));
        let pi = std::f64::consts::PI;
        let round = (1.0 - pi / 4.0) + (2f64.sqrt() - 1.0 - pi / 8.0);
        let bevel = 0.5 + 2f64.sqrt() / 4.0;
        for picks in [[below, above], [above, below]] {
            for size in [1.0, 2.0, 3.0] {
                for (what, built, section) in [("round", fillet(&body, &picks, size), round), ("chamfer", chamfer(&body, &picks, size), bevel)] {
                    let out = built.unwrap();
                    assert!(out.validity().is_empty(), "{what} {size}: {:?}", out.validity());
                    let (volume, want) = (crate::measure(&out).unwrap().volume, whole - 10.0 * size * size * section);
                    assert!((volume - want).abs() < 1e-6, "{what} {size}: {volume}, not {want}");
                }
            }
        }
    }

    /// Keeping chain membership in an array changes neither which edges a tangent chain holds nor
    /// their order (#19245). On a 240-gon prism's top outline (one pick, and two picks on
    /// opposite sides), a box with its vertical edges rounded (a top edge, and a top and a bottom
    /// edge together), a box with one vertical edge rounded and the rounded plate with its boss,
    /// the chain is the one the scanning walk gives, edge for edge. Where the number of edges is
    /// known it is checked too (0: not checked). On a flat pyramid, where two edges run on from
    /// one vertex, it is checked from every lateral edge and every pair of them.
    #[test]
    fn a_tangent_chain_keeps_its_edges_and_their_order() {
        let (prism, pick) = polygon_prism(240);
        let far = Vec3::new(-pick.x, -pick.y, pick.z);
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let corners = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(40.0, 0.0, 10.0), Vec3::new(40.0, 30.0, 10.0), Vec3::new(0.0, 30.0, 10.0)];
        let all_round = fillet(&block, &corners, 5.0).unwrap();
        let one_round = fillet(&block, &[Vec3::new(40.0, 30.0, 10.0)], 5.0).unwrap();
        let plate = boss_on_rounded_plate();
        let cases: [(&str, &Body, Vec<Vec3>, usize); 6] = [
            ("240-gon, one pick", &prism, vec![pick], 240),
            ("240-gon, two picks", &prism, vec![pick, far], 240),
            ("rounded box, top edge", &all_round, vec![Vec3::new(20.0, 30.0, 20.0)], 8),
            ("rounded box, top and bottom", &all_round, vec![Vec3::new(20.0, 30.0, 20.0), Vec3::new(20.0, 0.0, 0.0)], 16),
            ("one rounded corner", &one_round, vec![Vec3::new(20.0, 30.0, 20.0)], 3),
            ("plate and boss", &plate, vec![Vec3::new(26.796894836538296, -10.5, -12.0)], 0),
        ];
        for (name, body, picks, expected) in cases {
            let (rec, chain, _) = picked_chain(body, &picks).unwrap();
            let (seeds, hidden) = crate::scx::ops::blend::picked_edges(body, &picks).unwrap();
            let mut unique: Vec<usize> = Vec::new();
            for e in seeds {
                if !unique.contains(&e) {
                    unique.push(e);
                }
            }
            assert_eq!(chain, chain_by_scan(&rec, &unique, &hidden), "{name}: the chain changed");
            if expected > 0 {
                assert_eq!(chain.len(), expected, "{name}: {chain:?}");
            }
        }
        // several groups at once: each gives the points its own chain gives, with their edges
        let groups =
            vec![vec![Vec3::new(20.0, 30.0, 20.0)], vec![Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 30.0, 0.0)], vec![corners[0], corners[1]]];
        let chains = tangent_chains(&one_round, &groups).unwrap();
        assert_eq!(chains.len(), groups.len());
        for (group, chain) in groups.iter().zip(&chains) {
            let points: Vec<Vec3> = chain.iter().map(|(_, p)| *p).collect();
            assert_eq!(points, tangent_chain(&one_round, group).unwrap(), "{group:?}");
            let edges: Vec<usize> = chain.iter().map(|(e, _)| *e).collect();
            assert_eq!(edges, blend_edges(&one_round, &points).unwrap(), "{group:?}");
        }
        assert!(tangent_chains(&one_round, &[vec![], groups[0].clone()]).is_err(), "a group with no pick");
        // A very flat pyramid over 8 base corners in near-opposite pairs: at the apex every
        // lateral edge runs on into two others (each within 2°), so the chain's order there
        // depends on the order the walk takes them in. From every lateral edge and every ordered
        // pair of them.
        let pyramid = flat_star_pyramid();
        let rec = Faces::of(&pyramid).unwrap();
        let apex = (0..rec.vertex_count() as u32).find(|&v| rec.point(v).is_some_and(|p| p.z > 0.1)).unwrap();
        let lateral: Vec<usize> = (0..rec.edge_count()).filter(|&e| rec.edge_vertices(e).unwrap().contains(&apex)).collect();
        assert_eq!(lateral.len(), 8);
        let none = vec![false; rec.edge_count()];
        let mut most_at_apex = 0;
        let mut seed_sets: Vec<Vec<usize>> = lateral.iter().map(|&e| vec![e]).collect();
        for &a in &lateral {
            seed_sets.extend(lateral.iter().filter(|&&b| b != a).map(|&b| vec![a, b]));
        }
        for seeds in seed_sets {
            let chain = chain_of(&rec, &seeds, &none).unwrap().0;
            assert_eq!(chain, chain_by_scan(&rec, &seeds, &none), "pyramid from {seeds:?}: the chain changed");
            let at_apex = chain.iter().skip(seeds.len()).take_while(|&&e| rec.edge_vertices(e).unwrap().contains(&apex)).count();
            most_at_apex = most_at_apex.max(at_apex);
        }
        assert!(most_at_apex >= 2, "no seed ran on into two edges at the apex");
    }

    /// The four-sided die of #19583: the tetrahedron on a triangle of circumradius 16.3 with
    /// its apex 16.33 above the middle. Its corners are sharp: at a base corner the faces'
    /// normals stand 116.5°, 116.5° and 101.6° apart, past the arccos(-1/3) = 109.47° of a
    /// regular tetrahedron's corner, up to which the kernel's ball between three rounds was one
    /// patch. Rounding every edge at such a corner failed ("Corner Edge Computation Failure").
    ///
    /// The reporter's five edges build at 2 mm, and all six give the solid rounded all over.
    /// Its volume is in closed form (the kernel's own test of this part derives it from the
    /// vertices): the tetrahedron drawn in about its incentre by k = (ρ - r) / ρ with the ball
    /// of radius r rolled over it, V k³ + S k² r + M k r² + 4 π r³ / 3 (Steiner). Here
    /// V = (√3 / 4) 16.3² × 16.33 = 1878.7198740245956, S = 1118.0376853849825, the inradius
    /// ρ = 3 V / S = 5.041117750993379, and M, half the sum of each edge's length times the
    /// angle between its faces' normals, is 147.48907003975233: 1615.6336937306553 at r = 2.
    /// Its faces: the 4 faces, the 6 rounds and one patch for each corner's ball: 14.
    #[test]
    fn every_edge_of_a_tetrahedron_rounds_with_a_ball_at_each_corner() {
        let (radius, height, r) = (16.3_f64, 16.33_f64, 2.0_f64);
        let apex = Vec3::new(0.0, 0.0, height);
        let base = [-30.0_f64, 90.0, 210.0].map(|a| Vec3::new(radius * a.to_radians().det_cos(), radius * a.to_radians().det_sin(), 0.0));
        let mut planes = vec![crate::HalfSpace { n: Vec3::new(0.0, 0.0, -1.0), d: 0.0 }];
        for i in 0..3 {
            let n = (base[i] - apex).cross(base[(i + 1) % 3] - apex).normalized().unwrap();
            let n = if n.z < 0.0 { n * -1.0 } else { n };
            planes.push(crate::HalfSpace { n, d: n.dot(apex) });
        }
        let body = crate::convex_polyhedron(&planes).unwrap();
        let before = crate::measure(&body).unwrap();
        assert_eq!((before.faces, before.edges, before.vertices), (4, 6, 4));
        let (sharp, all_over) = (1878.7198740245956_f64, 1615.6336937306553_f64);
        assert!((before.volume - sharp).abs() < 1e-9 * sharp, "{} against {sharp}", before.volume);
        // a point on each edge: the base's three, then the three to the apex
        let middles =
            [(0, 1), (1, 2), (2, 0)].map(|(i, j)| (base[i] + base[j]) * 0.5).into_iter().chain(base.map(|b| (b + apex) * 0.5)).collect::<Vec<_>>();

        // the reporter's five edges: the base's three and two of the apex's
        let five = fillet(&body, &middles[..5], r).unwrap();
        let m = crate::measure(&five).unwrap();
        assert!(m.shells == 1 && five.validity().is_empty(), "{:?}", five.validity());
        assert!(m.volume < before.volume && m.volume > all_over, "{}", m.volume);
        let all = fillet(&body, &middles, r).unwrap();
        let m = crate::measure(&all).unwrap();
        assert!(m.shells == 1 && all.validity().is_empty(), "{:?}", all.validity());
        assert!((m.volume - all_over).abs() < 1e-9 * all_over, "{} against {all_over}", m.volume);
        // scx closes each corner with one ball patch (solidcore split each base corner's in
        // three): the 4 faces, the 6 rounds and 4 patches.
        assert_eq!(m.faces, 14);
    }

    /// A very flat pyramid (0.42 high over a base of radius 30) whose 8 base corners come in
    /// near-opposite pairs, so from the apex every lateral edge runs on into two others, each
    /// within 2°.
    fn flat_star_pyramid() -> Body {
        let (r, h) = (30.0, 0.42);
        let angles = [0.0f64, 0.6, 89.7, 90.4, 179.6, 180.4, 269.6, 270.3];
        let apex = Vec3::new(0.0, 0.0, h);
        let p: Vec<Vec3> = angles.iter().map(|a| Vec3::new(r * a.to_radians().det_cos(), r * a.to_radians().det_sin(), 0.0)).collect();
        let mut planes = vec![crate::HalfSpace { n: Vec3::new(0.0, 0.0, -1.0), d: 0.0 }];
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let n = (a - apex).cross(b - apex).normalized().unwrap();
            let n = if n.z < 0.0 { n * -1.0 } else { n };
            planes.push(crate::HalfSpace { n, d: n.dot(apex) });
        }
        crate::convex_polyhedron(&planes).unwrap()
    }

    /// Smoothness is decided all along an edge. A bar 40 × 16 × 10 whose front face runs tangent
    /// into a cylinder R8 at its far end, its front top edge rounded r2: the round's contact with
    /// the front face and the front face's tangent line with the wall are smooth (plane against
    /// cylinder, tangent all along); the round's edge with the wall is tangent at its lower end
    /// (40, 0, 8) only, a crease everywhere else; a box edge is a crease. A knife edge (a wall of
    /// radius 21 running out into a plane, #851: its faces tangent all along but folded back on
    /// each other) is a cusp, which is not smooth.
    #[test]
    fn an_edge_is_smooth_only_where_its_faces_are_tangent_all_along_it() {
        let bar = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 16.0, 10.0)).unwrap();
        let post = crate::build::cylinder(Vec3::new(40.0, 8.0, 0.0), Vec3::Z, 8.0, 20.0).unwrap();
        let peg = crate::boolean(&bar, &post, crate::BoolOp::Union).unwrap().unwrap();
        let rounded = fillet(&peg, &[Vec3::new(20.0, 0.0, 10.0)], 2.0).unwrap();
        let rec = Faces::of(&rounded).unwrap();
        let smooth = |p: Vec3| smooth_join(&rec, blend_edges(&rounded, &[p]).unwrap()[0]).unwrap();
        assert!(smooth(Vec3::new(20.0, 0.0, 8.0)), "the round's contact with the front face");
        assert!(smooth(Vec3::new(40.0, 0.0, 4.0)), "the front face's tangent line with the wall");
        assert!(!smooth(Vec3::new(37.2641, 0.4827, 9.3025)), "the round's edge with the wall");
        assert!(!smooth(Vec3::new(20.0, 0.0, 0.0)), "the bar's front bottom edge");
        let tip = 62.0 + 1.0 / 6.0;
        let slab = crate::build::box_solid(Vec3::new(0.0, -21.0, 0.0), Vec3::new(tip, 0.0, 10.0)).unwrap();
        let disc = crate::build::cylinder(Vec3::new(tip, -21.0, 0.0), Vec3::Z, 21.0, 10.0).unwrap();
        let knife = crate::boolean(&slab, &disc, crate::BoolOp::Cut).unwrap().unwrap();
        let rec = Faces::of(&knife).unwrap();
        assert!(!smooth_join(&rec, blend_edges(&knife, &[Vec3::new(tip, 0.0, 5.0)]).unwrap()[0]).unwrap(), "the knife edge");
    }

    /// A round's chain stops at a setback patch's G1 joins (PF5626). A 20 box's two bottom edges
    /// at (0, 0, 0) rounded r 4 with the corner there set back, its upright edge left sharp: the
    /// patch fills the corner and the upright edge ends at a cusp where its two joins with the
    /// walls start. Those joins are G1 all along, but at the cusp no face has a normal, so the
    /// proof of tangency stops there undecided: each is smooth all the same (undecided at an end
    /// only, and the pin's sampled join test reads it tangent), and the upright's chain is the
    /// upright alone.
    #[test]
    fn a_rounds_chain_stops_at_a_setback_patchs_g1_joins() {
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let corners = crate::CornerStyles { all: crate::CornerStyle::Auto, at: vec![(Vec3::ZERO, crate::CornerStyle::Setback)] };
        let bottom = [Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0)];
        let styled = fillet_cornered(&block, &bottom, 4.0, &[], &corners, FilletTurn::Auto).unwrap();
        let (rec, chain, picked) = picked_chain(&styled, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        assert_eq!((chain.len(), picked), (1, 1), "the upright alone: {chain:?}");
        let upright = chain[0];
        let cusp = rec.edge_vertices(upright).unwrap().into_iter().min_by(|a, b| {
            let z = |v: &u32| rec.point(*v).map_or(f64::MAX, |p| p.z);
            z(a).total_cmp(&z(b))
        });
        let joins: Vec<usize> = rec
            .edges_at(cusp.unwrap())
            .into_iter()
            .filter(|&f| f != upright && rec.faces_of(f).len() == 2)
            .filter(|&f| {
                let found = crate::scx::with_cx(|cx| {
                    let mut budget = cx.budget();
                    scx_bodyq::tangent_all_along(rec.brep(), rec.edge_id(f).unwrap(), TANGENT, &mut budget, cx.stop)
                });
                matches!(found, Ok(scx_bodyq::Tangency::Undecided { .. }))
            })
            .collect();
        assert_eq!(joins.len(), 2, "the patch's two joins, undecided at the cusp: {joins:?}");
        for &f in &joins {
            assert_eq!(join(&rec, f).unwrap(), Join::Sampled, "join {f} is smooth by the sampled test");
        }
        // The chain's extent rests on that sample: said, and noted on the round it makes.
        let upright = [Vec3::new(0.0, 0.0, 10.0)];
        let (points, sampled) = tangent_chain_sampled(&styled, &upright).unwrap();
        assert_eq!((points.len(), sampled), (1, true));
        let note = scx_num::cert::Basis::Decided { owed: scx_num::cert::Owed::TangentSampled };
        let rounded = fillet(&styled, &points, 4.0).unwrap();
        assert!(!rounded.scx().unwrap().noted().contains(&note));
        let noted = rounded.with_tangent_sampled_note().unwrap();
        assert!(noted.scx().unwrap().noted().contains(&note), "{:?}", noted.scx().unwrap().noted());
        assert_eq!((noted.face_count(), noted.edge_count()), (rounded.face_count(), rounded.edge_count()));
        // A plain box's upright chain is proved: nothing sampled.
        assert!(!tangent_chain_sampled(&block, &upright).unwrap().1);
        // A budget that runs out in the sampled test is passed on, never read as "not smooth".
        let (stopped, _) = crate::stop::within_polls(1, || sampled_tangent(&rec, rec.edge_id(joins[0]).unwrap()));
        assert!(stopped.is_err(), "{stopped:?}");
        let (stopped, _) = crate::stop::within_polls(1, || join(&rec, joins[0]));
        assert!(stopped.is_err(), "{stopped:?}");
    }

    #[test]
    fn g2_fillet_takes_off_what_the_round_does() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let out = fillet_g2(&body, &[Vec3::new(20.0, 0.0, 10.0)], 2.0).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        assert_eq!(out.face_count(), body.face_count() + 1);
        // The curvature section's default thumbweight is equal area: on the round's rails it takes
        // off what the round does, (1 - pi/4) setback² at a right-angle corner.
        let volume = out.mesh(&crate::MeshTolerance::chord(0.0001)).unwrap().measure().volume;
        let expected = 8000.0 - (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * 20.0;
        assert!((volume - expected).abs() < 0.02, "{volume} vs {expected}");
    }

    #[test]
    fn g2_fillet_handles_concave_edges_and_separate_edges() {
        let lp = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 20.0),
            Vec2::new(0.0, 20.0),
        ]);
        let body = crate::build::extrude(&Plane::XY, &[Region2 { outer: lp, holes: vec![] }], 0.0, 20.0).unwrap().remove(0);
        let out = fillet_g2(&body, &[Vec3::new(10.0, 10.0, 10.0)], 2.0).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        let volume = out.mesh(&crate::MeshTolerance::chord(0.0001)).unwrap().measure().volume;
        let expected = 6000.0 + (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * 20.0;
        assert!((volume - expected).abs() < 0.02, "{volume} vs {expected}");
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let out = fillet_g2(&body, &[Vec3::new(20.0, 0.0, 10.0), Vec3::new(0.0, 20.0, 10.0)], 2.0).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        assert_eq!(out.face_count(), body.face_count() + 2);
    }

    #[test]
    fn g2_fillet_refuses_sections_crossing_a_cap_hole() {
        // The hole lies inside the setback without touching either side face.
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![Loop2::circle(Vec2::new(0.5, 0.5), 0.15)],
        };
        for plane in [Plane::XY, Plane::XZ] {
            let body = crate::extrude(&plane, std::slice::from_ref(&region), 0.0, 20.0).unwrap().remove(0);
            let pick = plane.to_world(Vec2::ZERO) + plane.normal() * 10.0;
            assert_eq!(body.crossed_face_loops().unwrap(), 0);
            let out = fillet_g2(&body, &[pick], 0.5).unwrap();
            assert!(out.validity().is_empty(), "{:?}", out.validity());
            assert_eq!(out.crossed_face_loops().unwrap(), 0);
            assert_eq!(out.face_count(), body.face_count() + 1);
            assert!(fillet_g2(&body, &[pick], 2.0).is_err());
        }
    }

    #[test]
    fn g2_fillet_meets_sloped_planar_ends() {
        // Inward and outward sloping ends, and one square end, in two orientations (#2708).
        for plane in [Plane::XY, Plane::XZ] {
            for (left, right) in [(-0.5, -0.5), (0.5, 0.5), (0.0, 0.5), (-0.25, 0.5)] {
                let region = Region2 {
                    outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(40.0, 0.0), Vec2::new(40.0 - right * 20.0, 20.0), Vec2::new(left * 20.0, 20.0)]),
                    holes: vec![],
                };
                let body = crate::extrude(&plane, &[region], 0.0, 20.0).unwrap().pop().unwrap();
                let pick = plane.to_world(Vec2::new(20.0, 0.0)) + plane.normal() * 20.0;
                let out = fillet_g2(&body, &[pick], 5.0).unwrap();
                assert!(out.validity().is_empty(), "{:?}", out.validity());
                assert_eq!(out.crossed_face_loops().unwrap(), 0);
                assert_eq!(out.face_count(), 7);
                // The block is a trapezoid of height 20 with parallel sides 40 and
                // 40 - 20 (left + right), 20 thick: 16000 - 4000 (left + right). At y in from the
                // picked edge it is 40 - (left + right) y long, so the round takes off
                // 40 A - (left + right) M, its section's area A and first moment M = ∫y dA. The
                // equal-area section has A = (1 - pi/4) r² and M = 0.0474559669443 r³ (Green's
                // theorem on the section at the square corner's equal-area thumbweight).
                let removed = 40.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 25.0 - (left + right) * 0.0474559669443 * 125.0;
                let expected = 16000.0 - 4000.0 * (left + right) - removed;
                // Integrated on the exact faces, to 1e-8 of the volume. A mesh's volume is also
                // wrong where the mesher leaves a face out: without the round's triangles the
                // case with one square end reads 12636.80 for 13788.36.
                let volume = crate::measure(&out).unwrap().volume;
                assert!((volume - expected).abs() < 1e-8 * expected, "{volume} vs {expected}");
            }
        }
    }

    /// The two ends slope by 0.2 and 0.7, so an end met at the other's slope shows in its area.
    #[test]
    fn g2_fillet_between_ends_of_two_slopes_meets_each_on_its_own_plane() {
        let region =
            Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(40.0, 0.0), Vec2::new(26.0, 20.0), Vec2::new(4.0, 20.0)]), holes: vec![] };
        let body = crate::extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().pop().unwrap();
        let out = fillet_g2(&body, &[Vec3::new(20.0, 0.0, 20.0)], 5.0).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        assert_eq!(out.face_count(), 7);
        // The block: (40 + 22) / 2 * 20 * 20 = 12400. The section takes A = (1 - pi/4) 25 =
        // 5.365045915 with first moment M = 0.0474559669443 * 125 = 5.931995868, and at y in from
        // the edge the block is 40 - 0.9 y long: 40 A - 0.9 M = 214.601836603 - 5.338796281 =
        // 209.263040321 off, 12190.736959679 left.
        let volume = crate::measure(&out).unwrap().volume;
        assert!((volume - 12190.736959679).abs() < 1e-8 * 12190.736959679, "{volume}");
        // Seen along the edge each end is the 20 x 20 square less A, 394.634954085, and its plane
        // leans by its slope s: sqrt(1 + s²) times that.
        let end_area = |towards: f64| {
            let ends: Vec<usize> =
                (0..out.face_count()).filter(|&f| out.face_plane_normal(f).unwrap().is_some_and(|n| n.value[0] * towards > 0.5)).collect();
            assert_eq!(ends.len(), 1, "one flat face towards {towards}: {ends:?}");
            out.face_area(ends[0]).unwrap().unwrap()
        };
        for (towards, slope) in [(-1.0, 0.2f64), (1.0, 0.7)] {
            let (area, expected) = (end_area(towards), 394.634954085 * (1.0 + slope * slope).sqrt());
            assert!((area - expected).abs() < 1e-6 * expected, "the end of slope {slope}: {area} vs {expected}");
        }
    }

    /// The mesh of a G2 round between sloped ends has every face, the round's too: its volume is
    /// the exact body's, less what chords of 1e-4 leave out.
    #[test]
    fn a_g2_round_between_sloped_ends_is_meshed_whole() {
        for plane in [Plane::XY, Plane::XZ] {
            for (left, right) in [(-0.5, -0.5), (0.5, 0.5), (0.0, 0.5), (-0.25, 0.5)] {
                let region = Region2 {
                    outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(40.0, 0.0), Vec2::new(40.0 - right * 20.0, 20.0), Vec2::new(left * 20.0, 20.0)]),
                    holes: vec![],
                };
                let body = crate::extrude(&plane, &[region], 0.0, 20.0).unwrap().pop().unwrap();
                let pick = plane.to_world(Vec2::new(20.0, 0.0)) + plane.normal() * 20.0;
                let out = fillet_g2(&body, &[pick], 5.0).unwrap();
                let mesh = out.mesh(&crate::MeshTolerance::chord(0.0001)).unwrap();
                let left_out: Vec<usize> = (0..out.face_count()).filter(|&f| !mesh.tri_face.iter().any(|&t| t as usize == f)).collect();
                assert!(left_out.is_empty(), "faces with no triangles: {left_out:?}");
                let (volume, exact) = (mesh.measure().volume, crate::measure(&out).unwrap().volume);
                assert!((volume - exact).abs() < 0.05, "{volume} vs {exact}");
            }
        }
    }

    #[test]
    fn g2_fillet_on_concave_edge_meets_caps_sloped_in_both_directions() {
        let region = Region2 {
            outer: Loop2::polygon(&[
                Vec2::ZERO,
                Vec2::new(20.0, 0.0),
                Vec2::new(20.0, 10.0),
                Vec2::new(10.0, 10.0),
                Vec2::new(10.0, 20.0),
                Vec2::new(0.0, 20.0),
            ]),
            holes: vec![],
        };
        let body = crate::extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().pop().unwrap();
        // z -> z + 0.3x + 0.4y tilts both caps while leaving the vertical edge
        // and its side planes unchanged. This shear preserves volume.
        let body = crate::transform_matrix(&body, [[1.0, 0.0, 0.3, 0.0], [0.0, 1.0, 0.4, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]).unwrap();
        let out = fillet_g2(&body, &[Vec3::new(10.0, 10.0, 17.0)], 2.0).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        assert_eq!(out.crossed_face_loops().unwrap(), 0);
        let volume = out.mesh(&crate::MeshTolerance::chord(0.0001)).unwrap().measure().volume;
        let expected = 6000.0 + (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * 20.0;
        assert!((volume - expected).abs() < 0.02, "{volume} vs {expected}");
    }

    #[test]
    fn g2_fillet_refuses_invalid_geometry() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let edge = [Vec3::new(20.0, 0.0, 10.0)];
        for radius in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e7] {
            assert!(fillet_g2(&body, &edge, radius).is_err());
        }
        assert!(fillet_g2(&body, &[], 2.0).is_err());
        assert!(fillet_g2(&body, &[Vec3::new(f64::NAN, 0.0, 0.0)], 2.0).is_err());
        assert!(fillet_g2(&body, &[Vec3::new(1000.0, 0.0, 0.0)], 2.0).is_err());
    }

    #[test]
    fn a_g2_fillet_wider_than_its_faces_is_cut_over_the_cliffs() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let edge = [Vec3::new(20.0, 0.0, 10.0)];
        // Wider than the faces (20), over their far edges, cliffs: cut as if they went on. The
        // section is the equal-area one from 25 out on each face; it takes the region between it
        // and the corner inside the 20 x 20 section (the area under the curve clipped to the
        // square, 2e4 strips on a 4e5-piece polygon of the curve), along 20.
        let wide = fillet_g2(&body, &edge, 25.0).unwrap();
        let v = crate::measure(&wide).unwrap().volume;
        assert!((v - 5329.0618943703).abs() < 1e-5 * 5329.0618943703, "{v}");
        assert!(wide.validity().is_empty());
    }

    /// A box with a cylinder joined across one side (#556): the bottom edge of that side runs
    /// into the cylinder, which is curved where the edge ends.
    fn box_and_boss() -> Body {
        let b = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
        let c = crate::build::cylinder(Vec3::new(40.0, 20.0, 0.0), Vec3::Z, 12.0, 40.0).unwrap();
        crate::ops::boolean(&b, &c, crate::BoolOp::Union).unwrap().unwrap()
    }

    /// Test change (decision 102, scx PF6133): the round or chamfer ends square on the plane
    /// y = 8 where its edge meets the cylinder wall (the wall is tangent to that plane there, the
    /// edge running square into it), with a flat cap face; it no longer runs on a little past
    /// y = 8 under the wall onto the cylinder carried on inside the box. So the body gains two
    /// faces (the blend face and its cap), not one, and the removed volume is exactly the
    /// section along the edge's length 8: the round's section is a square of side 0.5 less its
    /// quarter disc, (1 - π/4) · 0.25, the chamfer's the half square 0.5 · 0.5 / 2 = 0.125, each
    /// times 8 (the old bound, area · 8 to area · 8.02, held it a little past the plane). Measured
    /// exactly (the body's mass properties), not on the 1e-4 chord mesh the other tests here read,
    /// whose own error on the cylinder (about 1.6e-4) is past the pin.
    #[test]
    fn a_blend_runs_into_a_cylinder_at_its_end() {
        let exact = |b: &Body| b.volume_at(0.0).unwrap();
        let body = box_and_boss();
        let v0 = exact(&body);
        // The edge (40, 0..8, 0) ends in the cylinder wall at y = 8.
        let len = 20.0 - (144.0f64 - 0.0).sqrt();
        for (round, size, area) in [(true, 0.5, (1.0 - std::f64::consts::PI / 4.0) * 0.25), (false, 0.5, 0.125)] {
            let out = blend(&body, &[Vec3::new(40.0, 4.0, 0.0)], size, round).unwrap();
            assert!(out.validity().is_empty(), "{:?}", out.validity());
            let removed = v0 - exact(&out);
            // The section along the edge, ended square at y = 8.
            assert!((removed - area * len).abs() < 1e-7, "{removed} vs {}", area * len);
            assert_eq!(out.face_count(), body.face_count() + 2);
        }
    }

    #[test]
    fn a_blend_ends_on_a_hole_wall() {
        // A plate with a hole cutting through the middle of its top front edge: each piece of
        // that edge ends on the hole's wall.
        let plate = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        let hole = crate::build::cylinder(Vec3::new(20.0, 0.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
        let body = crate::ops::boolean(&plate, &hole, crate::BoolOp::Cut).unwrap().unwrap();
        let v0 = vol(&body);
        for (round, area) in [(true, (1.0 - std::f64::consts::PI / 4.0)), (false, 0.5)] {
            let out = blend(&body, &[Vec3::new(5.0, 0.0, 10.0)], 1.0, round).unwrap();
            assert!(out.validity().is_empty(), "{:?}", out.validity());
            let removed = v0 - vol(&out);
            assert!(removed > area * 14.0 && removed < area * 15.2, "{removed}");
        }
    }

    #[test]
    fn a_chamfer_of_a_hole_corner_is_one_bevel() {
        let plate = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 10.0)).unwrap();
        let pocket = crate::build::box_solid(Vec3::new(10.0, 10.0, -1.0), Vec3::new(30.0, 30.0, 12.0)).unwrap();
        let body = crate::ops::boolean(&plate, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
        let v0 = vol(&body);
        let one = chamfer(&body, &[Vec3::new(10.0, 10.0, 5.0)], 2.0).unwrap();
        assert!(one.validity().is_empty(), "{:?}", one.validity());
        assert_eq!(one.unmeshed_faces(), 0);
        let added = vol(&one) - v0;
        // The bevel fills the hole corner: a right triangle of legs 2 mm, times the 10 mm edge.
        assert!(added > 19.0 && added < 21.0, "added {added}, want 20");
        assert_eq!(one.face_count(), body.face_count() + 1, "one bevel face");
        let corners = [Vec3::new(10.0, 10.0, 5.0), Vec3::new(30.0, 10.0, 5.0), Vec3::new(30.0, 30.0, 5.0), Vec3::new(10.0, 30.0, 5.0)];
        let all = chamfer(&body, &corners, 2.0).unwrap();
        assert!(all.validity().is_empty(), "{:?}", all.validity());
        let added = vol(&all) - v0;
        assert!(added > 76.0 && added < 84.0, "added {added}, want 80");
        assert_eq!(all.face_count(), body.face_count() + 4, "one bevel face per corner");
    }

    #[test]
    fn a_chamfer_ends_across_two_faces() {
        // A plate's outline chamfered, then the mitre at a corner chamfered: its low end meets
        // both side faces, and the chamfer plane cuts back the vertical edge between them.
        let k = 5.0;
        let b = crate::build::box_solid(Vec3::ZERO, Vec3::new(100.0, 50.0, 20.0)).unwrap();
        let outline = [Vec3::new(50.0, 0.0, 20.0), Vec3::new(100.0, 25.0, 20.0), Vec3::new(50.0, 50.0, 20.0), Vec3::new(0.0, 25.0, 20.0)];
        let c = chamfer(&b, &outline, k).unwrap();
        let out = chamfer(&c, &[Vec3::new(k / 2.0, k / 2.0, 20.0 - k / 2.0)], 1.0).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        assert_eq!(out.lumps().unwrap().len(), 1);
        assert_eq!(out.face_count(), c.face_count() + 1);
        // About the triangle (sides 1 and 1 at 120°) along the mitre; its ends slant.
        let removed = vol(&c) - vol(&out);
        let along = 0.5 * 120f64.to_radians().det_sin() * k * 3f64.sqrt();
        assert!(removed > along * 0.8 && removed < along * 1.2, "{removed} vs {along}");
    }

    #[test]
    fn a_curved_edge_blend_ends_in_a_face_at_an_angle() {
        // A groove of radius 8 along y with its axis 4 below the top: the arcs where it meets the
        // front and back faces end in the top face at 60° to it.
        let b = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 20.0)).unwrap();
        let c = crate::build::cylinder(Vec3::new(20.0, -1.0, 16.0), Vec3::Y, 8.0, 22.0).unwrap();
        let body = crate::ops::boolean(&b, &c, crate::BoolOp::Cut).unwrap().unwrap();
        let v0 = vol(&body);
        for round in [true, false] {
            let out = blend(&body, &[Vec3::new(20.0, 0.0, 8.0)], 0.5, round).unwrap();
            assert!(out.validity().is_empty(), "{:?}", out.validity());
            // About the section along the arc (240°, at the section's distance from the axis).
            let area = if round { (1.0 - std::f64::consts::PI / 4.0) * 0.25 } else { 0.125 };
            let along = 8.2 * 240f64.to_radians();
            let removed = v0 - vol(&out);
            assert!(removed > area * along * 0.9 && removed < area * along * 1.1, "{removed} vs {}", area * along);
        }
    }

    #[test]
    fn a_blend_of_an_edge_running_into_a_rounded_corner_follows_it() {
        // A box with one vertical edge rounded: a top edge meeting that round smoothly is blended
        // with the round's top arc and the next top edge, as one smooth chain (its tangent chain,
        // as the Fillet and Chamfer features ask for it).
        let b = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let rounded = fillet(&b, &[Vec3::new(40.0, 30.0, 10.0)], 5.0).unwrap();
        let chain = tangent_chain(&rounded, &[Vec3::new(20.0, 30.0, 20.0)]).unwrap();
        assert_eq!(chain.len(), 3, "the top edge, the round's top arc and the next top edge");
        for round in [true, false] {
            let out = blend(&rounded, &chain, 1.0, round).unwrap();
            assert!(out.validity().is_empty(), "{:?}", out.validity());
            assert_eq!(out.face_count(), rounded.face_count() + 3);
        }
    }

    #[test]
    fn a_blend_along_a_boss_ends_on_the_box_side_beside_it() {
        // The boss's bottom edge outside the box (a half circle) ends at the box's side, square to
        // it: the side face takes the end section.
        let body = box_and_boss();
        let v0 = vol(&body);
        for (round, area, c) in [
            (true, (1.0 - std::f64::consts::PI / 4.0) * 0.64, 0.8 * (10.0 - 3.0 * std::f64::consts::PI) / (3.0 * (4.0 - std::f64::consts::PI))),
            (false, 0.32, 0.8 / 3.0),
        ] {
            // The half circle's tangent chain, as the Fillet and Chamfer features ask for it.
            let out = blend(&body, &tangent_chain(&body, &[Vec3::new(52.0, 20.0, 0.0)]).unwrap(), 0.8, round).unwrap();
            assert!(out.validity().is_empty(), "{:?}", out.validity());
            // Pappus: the section turned half round the axis at its centroid's radius.
            let want = area * std::f64::consts::PI * (12.0 - c);
            let removed = v0 - vol(&out);
            assert!((removed - want).abs() < want * 2e-3, "{removed} vs {want}");
            // The app's planned mesh must also close, with the same analytic removal.
            let planned = crate::issue_851_tests::planned_volume(&body) - crate::issue_851_tests::planned_volume(&out);
            assert!((planned - want).abs() < want * 2e-3, "display mesh: {planned} vs {want}");
        }
    }

    #[test]
    fn a_blend_ends_on_a_face_running_along_its_seam_twice() {
        // #691: a pocket's floor edge along its straight wall ends on a boss's cylinder, which a
        // STEP file gives as one face running along its seam edge twice.
        let b = crate::build::box_solid(Vec3::new(-55.0, -20.0, -30.0), Vec3::new(55.0, 50.0, 0.0)).unwrap();
        let boss = crate::build::cylinder(Vec3::new(55.0, 15.0, -50.0), Vec3::Z, 25.0, 50.0).unwrap();
        let b = crate::ops::boolean(&b, &boss, crate::BoolOp::Union).unwrap().unwrap();
        let pocket = crate::build::box_solid(Vec3::new(-45.0, -21.0, -15.0), Vec3::new(55.0, 10.0, 1.0)).unwrap();
        let wall = crate::build::cylinder(Vec3::new(55.0, 15.0, -20.0), Vec3::Z, 25.0, 30.0).unwrap();
        let pocket = crate::ops::boolean(&pocket, &wall, crate::BoolOp::Cut).unwrap().unwrap();
        let made = crate::ops::boolean(&b, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
        let body = crate::step_import(&crate::step_export(&[&made], "test").unwrap()).unwrap().bodies.remove(0).body;
        let brep = body.scx().unwrap();
        let seam_twice = brep.faces().flat_map(|f| f.loops()).any(|l| {
            let edges: Vec<_> = l.uses().map(|u| u.record().edge).collect();
            edges.iter().enumerate().any(|(k, x)| edges.iter().skip(k + 1).any(|y| y == x))
        });
        assert!(seam_twice);
        let v0 = vol(&body);
        // The edge runs from x = −45 to where the wall meets the cylinder, x = 55 − √(25² − 5²).
        let len = 45.0 + 55.0 - (600f64).sqrt();
        for (round, area) in [(true, 1.0 - std::f64::consts::PI / 4.0), (false, 0.5)] {
            let out = blend(&body, &[Vec3::new(0.0, 10.0, -15.0)], 1.0, round).unwrap();
            assert!(out.validity().is_empty(), "{:?}", out.validity());
            // A concave edge: the blend adds material.
            let added = vol(&out) - v0;
            assert!((added - area * len).abs() < area * len * 0.01, "{added} vs {}", area * len);
        }
    }

    #[test]
    fn a_chamfer_meets_sloped_end_planes() {
        for slope in [-0.5, 0.5] {
            let region = Region2 {
                outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(40.0, 0.0), Vec2::new(40.0 - slope * 20.0, 20.0), Vec2::new(slope * 20.0, 20.0)]),
                holes: vec![],
            };
            let body = crate::extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().pop().unwrap();
            let pick = [Vec3::new(20.0, 0.0, 20.0)];
            let result = chamfer(&body, &pick, 2.0).unwrap();
            let removed = 2.0 * (40.0 - 2.0 * slope * 2.0 / 3.0);
            let actual = crate::measure(&body).unwrap().volume - crate::measure(&result).unwrap().volume;
            assert!((actual - removed).abs() < 1e-6, "{actual} vs {removed}");
            assert!(result.validity().is_empty());
            // The new corner vertices lie on both original end planes.
            for point in [Vec3::new(slope * 2.0, 2.0, 20.0), Vec3::new(40.0 - slope * 2.0, 2.0, 20.0)] {
                assert!(has_vertex(&result, point, 1e-8));
            }
            // Past the faces (20 deep, 20 high), over their far edges, cliffs: cut as if the
            // faces and the sloped end planes went on. The plane 25 back on each face takes, of
            // the section, z >= y - 5 (y, z in [0, 20]), each line of it 40 - 2 slope y long
            // between the end planes: 11500 - 4625 slope.
            let past = chamfer(&body, &pick, 25.0).unwrap();
            let removed = 11500.0 - 4625.0 * slope;
            let actual = crate::measure(&body).unwrap().volume - crate::measure(&past).unwrap().volume;
            assert!((actual - removed).abs() < 1e-6 * removed, "{actual} vs {removed}");
            assert!(past.validity().is_empty());
            // A fillet ends in each sloped end plane along an ellipse: the removed section's
            // length is taken at its centroid, c from the edge.
            let rounded = fillet(&body, &pick, 2.0).unwrap();
            let (area, c) =
                ((1.0 - std::f64::consts::PI / 4.0) * 4.0, 2.0 * (10.0 - 3.0 * std::f64::consts::PI) / (3.0 * (4.0 - std::f64::consts::PI)));
            let removed = area * (40.0 - 2.0 * slope * c);
            let actual = crate::measure(&body).unwrap().volume - crate::measure(&rounded).unwrap().volume;
            assert!((actual - removed).abs() < 1e-3 * removed, "{actual} vs {removed}");
            assert!(rounded.validity().is_empty());
        }
    }

    /// A block 40 wide and 20 deep (z 0…20) whose top rises from y = 20 at its sides to a
    /// crease along z at x = 20, each half sloping `slope` degrees, so the faces turn by twice
    /// that across the crease; and a point on the crease.
    fn roof(slope: f64) -> (Body, Vec3) {
        let h = 20.0 * slope.to_radians().det_tan();
        let outline = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(20.0, 20.0 + h), Vec2::new(0.0, 20.0)];
        let region = Region2 { outer: Loop2::polygon(&outline), holes: vec![] };
        let body = crate::build::extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().remove(0);
        (body, Vec3::new(20.0, 20.0 + h, 10.0))
    }

    /// A round lies r·(sec(δ/2) − 1) inside the crease it replaces (δ the faces' turn): below the
    /// edge's tolerance it changes nothing and is refused as too small, naming the smallest
    /// radius that rounds. The block's edges were held to 2e-5 mm before the port to scx (the old
    /// kernel's intersection tolerance for a part this size, twice its zone tolerance of 1e-5). At 1° an R0.4 round would lie
    /// 0.4 · (sec 0.5° − 1) = 0.015 µm in, under it: the smallest is 2e-5 / (sec 0.5° − 1) =
    /// 0.52523 mm, named rounded up. At 3° the R2 round is 0.685 µm in and builds: one face more,
    /// the top that much lower, removing 20 · r²(tan(δ/2) − δ/2) = 4.786e-4 mm³.
    #[test]
    fn a_round_too_small_to_change_the_part_is_refused_naming_the_smallest_that_rounds() {
        let (gentle, crease) = roof(0.5);
        let turn = 1f64.to_radians();
        let smallest = 2e-5 / (1.0 / (0.5 * turn).det_cos() - 1.0);
        assert!((smallest - 0.52523).abs() < 1e-5, "{smallest}");
        // scx holds the block to its resolution, 1e-5 mm, not the old kernel's 2e-5: the R0.4 round, 0.0152 µm
        // in, is above it and builds, one face more; an R0.2 round (0.0076 µm in) is under it and
        // refused as too small.
        let e = fillet(&gentle, &[crease], 0.2).unwrap_err().to_string();
        assert!(e.contains("is too small"), "{e}");
        let fine = fillet(&gentle, &[crease], 0.4).unwrap();
        assert_eq!(fine.face_count(), gentle.face_count() + 1);

        let (steeper, crease) = roof(1.5);
        let (r, turn) = (2.0, 3f64.to_radians());
        let rounded = fillet(&steeper, &[crease], r).unwrap();
        assert!(rounded.validity().is_empty(), "{:?}", rounded.validity());
        assert_eq!(rounded.face_count(), steeper.face_count() + 1);
        let (before, after) = (crate::measure(&steeper).unwrap(), crate::measure(&rounded).unwrap());
        let sag = r * (1.0 / (0.5 * turn).det_cos() - 1.0);
        assert!(((before.bbox.max.y - after.bbox.max.y) - sag).abs() < 1e-9, "{} vs {sag}", before.bbox.max.y - after.bbox.max.y);
        let removed = 20.0 * r * r * ((0.5 * turn).det_tan() - 0.5 * turn);
        assert!(((before.volume - after.volume) - removed).abs() < 1e-6, "{} vs {removed}", before.volume - after.volume);
    }

    /// At 1° the crease rounds from 0.526 mm: R2 lies 0.076 µm in and R20 0.76 µm, and each
    /// builds, removing 20 · r²(tan(δ/2) − δ/2).
    /// A box 104 x 64 x 42 hollowed 2 mm from the inside, open at the bottom: 1668's thin wall.
    fn thin_walled_case() -> Body {
        let outer = crate::build::box_solid(Vec3::new(-52.0, -32.0, 0.0), Vec3::new(52.0, 32.0, 42.0)).unwrap();
        let hollow = crate::build::box_solid(Vec3::new(-50.0, -30.0, -1.0), Vec3::new(50.0, 30.0, 40.0)).unwrap();
        crate::ops::boolean(&outer, &hollow, crate::BoolOp::Cut).unwrap().unwrap()
    }

    #[test]
    fn a_round_cutting_through_a_thin_wall_into_the_hollow_is_refused_naming_the_largest_that_fits() {
        let case = thin_walled_case();
        let top = Vec3::new(0.0, 32.0, 42.0);
        // The round's centre is at (32 - r, 42 - r); the hollow's corner (30, 40) leaves its circle
        // where sqrt2 (r - 2) = r: r = 4 + 2 sqrt2 = 6.8284.
        let e = fillet(&case, &[top], 7.0).unwrap_err();
        // Test change (round 26, solidcorex step 4: outcomes, not the pin's words; was re-pinned
        // to them by 42c2a33b10): the refusal is the TooLarge kind, read from the typed error.
        assert!(matches!(e.peeled(), KernelError::TooLarge(_)), "{e}");
        // The typed fit (`KernelError::blend_fit`) is the radius the round builds at: the radius
        // it opens at, 4 + 2 sqrt2, less the fit margin. The margin is scx's FIT_MARGIN (1000)
        // accuracies of the round's rails (scx-blend room.rs `BreaksThrough::fit`); the block's
        // edges are straight lines held to the zone, 1e-5 mm, so it is 1000 x 1e-5 = 0.01 mm. The
        // fit is carried to 6 decimals (`trimmed_mm`), so it is within half a unit there, 5e-7.
        let opens = 4.0 + 2.0 * std::f64::consts::SQRT_2;
        let margin = 1000.0 * 1e-5;
        let Some(BlendFit::Radius(fit)) = e.blend_fit() else { panic!("no typed radius fit: {e}") };
        assert!((fit - (opens - margin)).abs() <= 5e-7, "{fit} vs {}", opens - margin);
        // A round at that radius builds and passes the full check (the margin keeps it short of
        // the corner it opens at).
        let at_fit = fillet(&case, &[top], fit).unwrap();
        assert_eq!(crate::validation::full_check_findings(&at_fit).unwrap(), None, "r {fit}");
        // Test change (PF5315, ruled 12-17 by the coordinator and the SolidCraft peer): the
        // refusal's contract is to name a point where the round breaks through, not which one.
        // The 45-degree deepest point this asserted (8dd870df82) was our own derived choice in
        // step 4, not a promise of the pin, which names no point; the r 7 round crosses the hollow
        // along the ceiling z 40 and at the end walls x +-50 too. So the point named lies on the
        // r 7 round, its section circle about (y, z) = (32 - r, 42 - r), and on or inside the
        // hollow's box (x +-50, y +-30, z -1 to 40). It is carried to 3 decimals (no typed point
        // in KernelError yet): within half a unit there, 5e-4, plus the zone, as before.
        let r = 7.0;
        let tol = 5e-4 + 1e-5;
        let Some(p) = named_point(&e.to_string()) else { panic!("no point named: {e}") };
        let off_round = ((p.y - (32.0 - r)).det_hypot(p.z - (42.0 - r)) - r).abs();
        assert!(off_round <= tol, "{p:?} is {off_round} off the r {r} round");
        let within = |v: f64, lo: f64, hi: f64| (lo - tol..=hi + tol).contains(&v);
        assert!(within(p.x, -50.0, 50.0) && within(p.y, -30.0, 30.0) && within(p.z, -1.0, 40.0), "{p:?} is outside the hollow");
        let (largest, _) = fillet_max(&case, &[top], 7.0, FilletTurn::Mitre).unwrap().unwrap();
        assert!((largest - 6.828).abs() < 1e-9, "{largest}");

        // Just short of the corner it rounds, its whole section along the 104.
        let r = 6.8;
        let rounded = fillet(&case, &[top], r).unwrap();
        let want = 104.0 * 64.0 * 42.0 - 100.0 * 60.0 * 40.0 - (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 104.0;
        let got = crate::measure(&rounded).unwrap().volume;
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");

        // The inside edge rounded with it fills the hollow's corner: the outer round reaches the
        // inner R7's arc (centre (23, 33)) only at sqrt2 (r - 9) + 7 = r, r = 13.83.
        let inside = Vec3::new(0.0, 30.0, 40.0);
        assert!(fillet(&case, &[top, inside], 7.0).is_ok());
        assert!(fillet_each(&case, &[top, inside], &[13.8, 7.0], FilletTurn::Mitre).is_ok());
        let e = fillet_each(&case, &[top, inside], &[13.9, 7.0], FilletTurn::Mitre).unwrap_err();
        assert!(matches!(e.peeled(), KernelError::TooLarge(_)), "{e}");
    }

    #[test]
    fn a_one_degree_crease_rounds_from_the_smallest_radius_named() {
        let (gentle, crease) = roof(0.5);
        let turn = 1f64.to_radians();
        for r in [2.0, 20.0] {
            let rounded = fillet(&gentle, &[crease], r).unwrap();
            assert!(rounded.validity().is_empty(), "r={r}: {:?}", rounded.validity());
            let removed = 20.0 * r * r * ((0.5 * turn).det_tan() - 0.5 * turn);
            let (before, after) = (crate::measure(&gentle).unwrap().volume, crate::measure(&rounded).unwrap().volume);
            assert!(((before - after) - removed).abs() < 1e-6, "r={r}: {} vs {removed}", before - after);
        }
    }

    /// A pin standing in a socket, 3.5 mm from two of its walls, in a large block. The cutters
    /// for its tip reach several times the chamfer's size past each edge (more on a larger part),
    /// into the walls, and their union took bites out of them: 7.2 mm³ instead of the tip's.
    /// A cutter whose far corners are in the material is not used; the tip alone is chamfered.
    #[test]
    fn chamfering_a_pin_in_a_socket_leaves_the_socket_walls() {
        let block = crate::build::box_solid(Vec3::new(0.0, 0.0, -135.0), Vec3::new(82.0, 41.0, 19.0)).unwrap();
        let socket = crate::build::box_solid(Vec3::new(6.0, 11.5, 0.0), Vec3::new(21.0, 35.5, 25.0)).unwrap();
        let pin = crate::build::box_solid(Vec3::new(9.5, 30.5, -1.0), Vec3::new(12.5, 32.0, 10.0)).unwrap();
        let cut = crate::boolean(&block, &socket, crate::BoolOp::Cut).unwrap().unwrap();
        let body = crate::boolean(&cut, &pin, crate::BoolOp::Union).unwrap().unwrap();
        let tip = [Vec3::new(11.0, 30.5, 10.0), Vec3::new(9.5, 31.25, 10.0), Vec3::new(11.0, 32.0, 10.0), Vec3::new(12.5, 31.25, 10.0)];
        let d = 0.5;
        let out = chamfer(&body, &tip, d).unwrap();
        // Four wedges along the tip's edges, less the four corner pyramids each pair shares.
        let removed = 0.5 * d * d * 2.0 * (3.0 + 1.5) - 4.0 * d * d * d / 3.0;
        let actual = crate::measure(&body).unwrap().volume - crate::measure(&out).unwrap().volume;
        assert!((actual - removed).abs() < 1e-3, "{actual} vs {removed}");
        assert_eq!(out.face_count(), body.face_count() + 4);
        assert!(out.validity().is_empty(), "{:?}", out.validity());
    }

    /// A cylinder r 10, h 50 whose top rim is chamfered 10, the top's radius (#17198): the
    /// chamfer takes the whole top and is a cone with its apex on the axis, as a round of 10
    /// is a dome. It was refused as larger than the faces allow. The cone removes the ring
    /// between the r 10, h 10 cylinder and the cone in it, two thirds of that cylinder; the
    /// body keeps the side, the bottom and the cone.
    #[test]
    fn a_chamfer_as_large_as_a_cylinder_top_makes_a_cone_to_its_centre() {
        let can = crate::build::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 50.0).unwrap();
        let out = chamfer(&can, &[Vec3::new(10.0, 0.0, 50.0)], 10.0).unwrap();
        let pi = std::f64::consts::PI;
        let want = pi * 100.0 * 50.0 - 2.0 / 3.0 * pi * 100.0 * 10.0;
        let got = crate::measure(&out).unwrap().volume;
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
        assert_eq!(out.face_count(), 3);
        assert!(out.validity().is_empty(), "{:?}", out.validity());
    }

    /// #22188: `solid.chamfer` 1.5 x 45 deg on a vertical edge meeting a widened recess floor
    /// whose side edge stops short of 1.5 mm while the wall continues past it.
    #[test]
    fn chamfer_1_5_by_45_on_an_edge_meeting_a_widened_recess_floor_builds() {
        for side_edge_len in [1.0, 0.2] {
            let slab = crate::build::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 5.0)).unwrap();
            let wall = crate::build::box_solid(Vec3::new(10.0, 10.0, 5.0), Vec3::new(20.0, 20.0, 15.0)).unwrap();
            let step = crate::boolean(&slab, &wall, crate::BoolOp::Union).unwrap().unwrap();
            let deeper = crate::build::box_solid(Vec3::new(0.0, 10.0 + side_edge_len, 2.0), Vec3::new(10.0, 20.0, 5.0)).unwrap();
            let body = crate::boolean(&step, &deeper, crate::BoolOp::Cut).unwrap().unwrap();
            let before = crate::measure(&body).unwrap().volume;
            let pick = Vec3::new(10.0, 10.0, 10.0);
            let out = chamfer_sides_carrying_face(&body, &[pick], 1.5, ChamferSide::Angle(std::f64::consts::FRAC_PI_4), false).unwrap();
            assert!(out.validity().is_empty(), "len={side_edge_len}: {:?}", out.validity());
            let after = crate::measure(&out).unwrap().volume;
            let removed = 10.0 * 0.5 * 1.5 * 1.5;
            assert!(((before - after) - removed).abs() < 1e-5, "len={side_edge_len}: {} vs {removed}", before - after);
        }
    }

    /// Stepped 3 mm plate (`z` in `63.5..66.5`) with a closed profile of 8 lines and 6 R3 arcs:
    /// main body `x` in `x_step..1027`, `y` in `-48..48` (right corners R3), neck `x` in
    /// `955..x_step`, `|y| <= 32` (sharp 90° corners at `x = 955, y = ±32`), each step
    /// transitioning between `|y| = 32` and `|y| = 48` via concave and convex R3 arcs, plus two
    /// countersunk M4 clearance holes at `(964.5, ±20)`.
    ///
    /// When `kink_rad > 0`, the `+y` step's concave arc passes through the exact same endpoints
    /// `(x_top, 35)` and `(x_top - 3, 32)` with a slightly larger radius so both joints form a
    /// concave kink of `kink_rad` radians (forcing a mitred `Turn` corner when above the
    /// intersection-tolerance join bound).
    fn stepped_plate_with_csk_holes(x_top: f64, x_bot: f64, kink_rad: f64) -> (Body, Vec<Vec3>, f64) {
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

        let r = 3.0;
        let p = Vec2::new;
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };

        // Top step concave arc between (x_top, 35) and (x_top - 3, 32).
        let (top_concave_arc, top_concave_len, top_concave_mid) = if kink_rad > 0.0 {
            let half_chord = 1.5 * std::f64::consts::SQRT_2;
            let alpha = FRAC_PI_4 - kink_rad;
            let rk = half_chord / alpha.det_sin();
            let dist = (rk * rk - half_chord * half_chord).sqrt();
            let mid_chord = p(x_top - 1.5, 33.5);
            let n = p(-std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
            let center = p(mid_chord.x + dist * n.x, mid_chord.y + dist * n.y);
            let start = -kink_rad;
            let sweep = -2.0 * alpha;
            let mid_ang = start + 0.5 * sweep;
            let mid = p(center.x + rk * mid_ang.det_cos(), center.y + rk * mid_ang.det_sin());
            (Seg2::Arc { center, radius: rk, start, sweep }, rk * 2.0 * alpha, mid)
        } else {
            let center = p(x_top - r, 35.0);
            let mid_ang = -FRAC_PI_4;
            let mid = p(center.x + r * mid_ang.det_cos(), center.y + r * mid_ang.det_sin());
            (Seg2::Arc { center, radius: r, start: 0.0, sweep: -FRAC_PI_2 }, r * FRAC_PI_2, mid)
        };

        let segs = vec![
            line(p(955.0, 32.0), p(955.0, -32.0)),
            line(p(955.0, -32.0), p(x_bot - r, -32.0)),
            Seg2::Arc { center: p(x_bot - r, -35.0), radius: r, start: FRAC_PI_2, sweep: -FRAC_PI_2 },
            line(p(x_bot, -35.0), p(x_bot, -45.0)),
            Seg2::Arc { center: p(x_bot + r, -45.0), radius: r, start: PI, sweep: FRAC_PI_2 },
            line(p(x_bot + r, -48.0), p(1024.0, -48.0)),
            Seg2::Arc { center: p(1024.0, -45.0), radius: r, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
            line(p(1027.0, -45.0), p(1027.0, 45.0)),
            Seg2::Arc { center: p(1024.0, 45.0), radius: r, start: 0.0, sweep: FRAC_PI_2 },
            line(p(1024.0, 48.0), p(x_top + r, 48.0)),
            Seg2::Arc { center: p(x_top + r, 45.0), radius: r, start: FRAC_PI_2, sweep: FRAC_PI_2 },
            line(p(x_top, 45.0), p(x_top, 35.0)),
            top_concave_arc,
            line(p(x_top - r, 32.0), p(955.0, 32.0)),
        ];

        let r_bore = 2.25;
        let csk = 1.95;
        let region = Region2 { outer: Loop2 { segs }, holes: vec![Loop2::circle(p(964.5, 20.0), r_bore), Loop2::circle(p(964.5, -20.0), r_bore)] };
        let plate = crate::build::extrude(&Plane::XY, &[region], 63.5, 66.5).unwrap().remove(0);
        // 90° countersinks on the top face (`z = 66.5`) at `(964.5, ±20)`.
        let hole_rims = [Vec3::new(964.5 + r_bore, 20.0, 66.5), Vec3::new(964.5 + r_bore, -20.0, 66.5)];
        let body = chamfer(&plate, &hole_rims, csk).unwrap();

        let s45 = std::f64::consts::FRAC_1_SQRT_2;
        let outline_xy = vec![
            p(955.0, 0.0),
            p(0.5 * (955.0 + x_bot - r), -32.0),
            p(x_bot - r + r * s45, -35.0 + r * s45),
            p(x_bot, -40.0),
            p(x_bot + r - r * s45, -45.0 - r * s45),
            p(0.5 * (x_bot + r + 1024.0), -48.0),
            p(1024.0 + r * s45, -45.0 - r * s45),
            p(1027.0, 0.0),
            p(1024.0 + r * s45, 45.0 + r * s45),
            p(0.5 * (1024.0 + x_top + r), 48.0),
            p(x_top + r - r * s45, 45.0 + r * s45),
            p(x_top, 40.0),
            top_concave_mid,
            p(0.5 * (x_top - r + 955.0), 32.0),
        ];
        let mut all_picks = Vec::with_capacity(28);
        for z in [66.5, 63.5] {
            for &q in &outline_xy {
                all_picks.push(Vec3::new(q.x, q.y, z));
            }
        }
        let perim = 64.0
            + (x_bot - 958.0)
            + 10.0
            + (1021.0 - x_bot)
            + 90.0
            + (1021.0 - x_top)
            + 10.0
            + (x_top - 958.0)
            + 5.0 * (r * FRAC_PI_2)
            + top_concave_len;
        (body, all_picks, perim)
    }

    #[test]
    fn stepped_plate_outline_chamfers_after_step_moves_and_near_tangent_turns() {
        use std::f64::consts::PI;

        let d = 0.5;
        // Exact tangent stepped plate across original, +13 both, +y alone +13, -y alone +13,
        // and -1 both — tested with both default tangent propagation from `(996, 48, 66.5)`
        // (plus bottom `(996, 48, 63.5)`) and explicit 14-edge selection (`tangent_chain: false`).
        for (x_top, x_bot) in [(965.0, 965.0), (978.0, 978.0), (978.0, 965.0), (965.0, 978.0), (964.0, 964.0)] {
            let (body, all_picks, perim) = stepped_plate_with_csk_holes(x_top, x_bot, 0.0);
            let before = crate::measure(&body).unwrap().volume;

            // Tangent chain from one pick on top +y `(996, 48, 66.5)` and bottom `(996, 48, 63.5)`:
            // propagates through all 13 tangent edges per face (stopping at the sharp 90° neck
            // corners `x = 955, y = ±32`).
            let chain_picks = tangent_chain(&body, &[Vec3::new(996.0, 48.0, 66.5), Vec3::new(996.0, 48.0, 63.5)]).unwrap();
            assert_eq!(chain_picks.len(), 26, "({x_top}, {x_bot})");
            let chained = chamfer(&body, &chain_picks, d).unwrap_or_else(|e| panic!("chained ({x_top}, {x_bot}): {e}"));
            assert!(chained.validity().is_empty(), "chained ({x_top}, {x_bot}): {:?}", chained.validity());
            let removed_chain = 2.0 * (0.5 * d * d * (perim - 64.0) - (PI / 6.0) * d * d * d);
            let actual_chain = before - crate::measure(&chained).unwrap().volume;
            assert!((actual_chain - removed_chain).abs() < 1e-3, "chained ({x_top}, {x_bot}): {actual_chain} vs {removed_chain}");

            // Explicit all 14 outline edges on top and bottom (`tangent_chain: false`).
            let explicit = chamfer(&body, &all_picks, d).unwrap_or_else(|e| panic!("explicit ({x_top}, {x_bot}): {e}"));
            assert!(explicit.validity().is_empty(), "explicit ({x_top}, {x_bot}): {:?}", explicit.validity());
            let removed_all = 2.0 * (0.5 * d * d * perim - (PI / 6.0 + 2.0 / 3.0) * d * d * d);
            let actual_all = before - crate::measure(&explicit).unwrap().volume;
            assert!((actual_all - removed_all).abs() < 1e-3, "explicit ({x_top}, {x_bot}): {actual_all} vs {removed_all}");
        }

        // Shallow concave kink (`1e-4 rad` > `behind_deg = 4e-5 rad`, well inside `TANGENT_CHAIN`)
        // on the moved `+y` step (`x_top = 978`): forces mitred `Turn` (`FilletXFillet`) between
        // planar and curved chamfers where the crossing endpoint lies just behind `u_min`.
        let (kinked, all_picks, perim) = stepped_plate_with_csk_holes(978.0, 978.0, 1.0e-4);
        let before = crate::measure(&kinked).unwrap().volume;
        let chain_picks = tangent_chain(&kinked, &[Vec3::new(996.0, 48.0, 66.5), Vec3::new(996.0, 48.0, 63.5)]).unwrap();
        assert_eq!(chain_picks.len(), 26);
        let chained = chamfer(&kinked, &chain_picks, d).unwrap_or_else(|e| panic!("kinked chained: {e}"));
        assert!(chained.validity().is_empty(), "kinked chained: {:?}", chained.validity());
        let removed_chain = 2.0 * (0.5 * d * d * (perim - 64.0) - (PI / 6.0) * d * d * d);
        let actual_chain = before - crate::measure(&chained).unwrap().volume;
        assert!((actual_chain - removed_chain).abs() < 2e-3, "kinked chained: {actual_chain} vs {removed_chain}");

        let explicit = chamfer(&kinked, &all_picks, d).unwrap_or_else(|e| panic!("kinked explicit: {e}"));
        assert!(explicit.validity().is_empty(), "kinked explicit: {:?}", explicit.validity());
        let removed_all = 2.0 * (0.5 * d * d * perim - (PI / 6.0 + 2.0 / 3.0) * d * d * d);
        let actual_all = before - crate::measure(&explicit).unwrap().volume;
        assert!((actual_all - removed_all).abs() < 2e-3, "kinked explicit: {actual_all} vs {removed_all}");
    }

    /// Chamfering both rims of a through-hole cut in a 3 mm bent plate far from the origin must
    /// not depend on the hole's `(x, y)` coordinates or fail `SmFace::Test #36` ("Face Near
    /// missing Seam") when straight seam edges are canonical unbounded lines over finite edge
    /// intervals.
    #[test]
    fn off_origin_through_hole_rim_chamfers_succeed_across_positions() {
        use solidcraft_values::{Loop2, Plane, Region2, Vec2};

        // 3 mm bent L-bracket extruded along X from a (Y, Z) profile far from the origin:
        // horizontal flange in z in [160, 163], vertical leg rising to z = 180.
        let profile = [
            Vec2::new(-220.0, 160.0),
            Vec2::new(-180.0, 160.0),
            Vec2::new(-180.0, 180.0),
            Vec2::new(-183.0, 180.0),
            Vec2::new(-183.0, 163.0),
            Vec2::new(-220.0, 163.0),
        ];
        let plate = crate::extrude(&Plane::YZ, &[Region2 { outer: Loop2::polygon(&profile), holes: vec![] }], -90.0, -30.0).unwrap().remove(0);

        // Sketch plane flush with the horizontal flange's bottom face (z = 160, normal -Z).
        let bottom_plane = Plane { origin: Vec3::new(0.0, 0.0, 160.0), x: Vec3::X, y: Vec3::new(0.0, -1.0, 0.0) };
        let r = 2.25;
        let d = 0.5;
        let both_chamfers_removed = 2.0 * std::f64::consts::PI * d * d * (r + d / 3.0);

        for (cx, cy) in [(-74.0, -200.0), (-64.0, -202.0), (-61.5, -201.3), (-58.2, -199.7), (-52.7, -204.1)] {
            let hole = crate::extrude(&bottom_plane, &[Region2 { outer: Loop2::circle(Vec2::new(cx, -cy), r), holes: vec![] }], -4.0, 0.0)
                .unwrap()
                .remove(0);
            let with_hole = crate::boolean(&plate, &hole, crate::BoolOp::Cut).unwrap().unwrap();
            let vol_before = crate::measure(&with_hole).unwrap().volume;

            let bot_done =
                chamfer(&with_hole, &[Vec3::new(cx + r, cy, 160.0)], d).unwrap_or_else(|e| panic!("bottom chamfer at ({cx}, {cy}) failed: {e}"));
            assert!(bot_done.validity().is_empty(), "bottom at ({cx}, {cy}): {:?}", bot_done.validity());

            let both_done =
                chamfer(&bot_done, &[Vec3::new(cx + r, cy, 163.0)], d).unwrap_or_else(|e| panic!("top chamfer at ({cx}, {cy}) failed: {e}"));
            assert!(both_done.validity().is_empty(), "both at ({cx}, {cy}): {:?}", both_done.validity());

            let removed = vol_before - crate::measure(&both_done).unwrap().volume;
            assert!((removed - both_chamfers_removed).abs() < 1e-4, "at ({cx}, {cy}): {removed} vs {both_chamfers_removed}");
        }
    }

    /// core#3429: an open square tube sharing its sheet body with a separate circular tube.
    fn square_and_circular_tubes() -> Body {
        let p = [Vec2::new(0.0, 0.0), Vec2::new(80.0, 0.0), Vec2::new(80.0, 80.0), Vec2::new(0.0, 80.0)];
        let square = (0..4).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
        let pi = std::f64::consts::PI;
        let circle = vec![
            Seg2::Arc { center: Vec2::new(35.0, 35.0), radius: 15.0, start: 0.0, sweep: pi },
            Seg2::Arc { center: Vec2::new(35.0, 35.0), radius: 15.0, start: pi, sweep: pi },
        ];
        crate::extrude_sheet(&Plane::XY, &[square, circle], 0.0, 10.0).unwrap()
    }

    #[test]
    fn a_corner_chamfer_beside_a_separate_circular_tube_builds() {
        let body = square_and_circular_tubes();
        let pick = [Vec3::new(0.0, 0.0, 5.0)];
        let faces = body.faces(0.01).unwrap().len();
        let open = body.validity();
        for d in [2.0, 5.0, 9.0, 20.0] {
            let made = [
                ("equal", crate::chamfer(&body, &pick, d)),
                ("two distances", crate::chamfer_sides(&body, &pick, d, crate::ChamferSide::Distance(d), false)),
                ("carrying", crate::chamfer_sides_carrying_face(&body, &pick, d, crate::ChamferSide::Distance(d), false)),
            ];
            for (how, made) in made {
                let made = made.unwrap_or_else(|e| panic!("{how} {d}: {e}"));
                assert_eq!(made.validity(), open, "{how} {d}");
                assert_eq!(made.faces(0.01).unwrap().len(), faces + 1, "{how} {d}");
            }
        }
        // Test change: scx names no size here (0), which was worded as "the largest distance that fits is
        // 0 mm". A size is named only where it can be used (behaviour decision 181). 85 is more than the
        // walls' 80.
        let too_large = crate::chamfer(&body, &pick, 85.0).map(|_| ()).unwrap_err().to_string();
        assert!(too_large.contains("larger than the faces beside its edges allow") && !too_large.contains(" 0 mm"), "{too_large}");
        assert!(named_blend_fit(&too_large).is_none_or(|fit| matches!(fit, BlendFit::Distance(d) if d > 0.0 && d <= 80.0)), "{too_large}");
    }

    /// A D-shaped boss (R17.5, flats 16.5 from its axis, 18.5 tall) on a block 67.5 x 40.5 x 47
    /// whose face it stands on is rounded R6.5 at its edges, so the face is flat only to 17 from
    /// its middle. Its whole base rounded R4: the round's contact runs 4 mm out on the face, past
    /// the flat part along the flats and the arcs' ends; carried on round the whole loop it
    /// builds. Bounds by hand: no more than the round on an unbounded face, A L0 + M x turning =
    /// 395.30 (A = (1 - pi/4) 16, M = 64 (5/6 - pi/4), L0 the D outline 109.5011, turning 4.9238
    /// rad of arc and four mitres of 2 tan(0.16985)); no less than the arcs' stretches whose
    /// whole section stays on the flat face, 21.5 |sin phi| <= 17, |phi| <= 52.25 deg each side:
    /// 4 x 0.91193 x (17.5 A + M) = 230.4. One closed shell, in the block and boss's box (main's
    /// test, its solidcore-only first assertion left out). Built through [`concave_loop_round`]
    /// where scx refuses the loop: waits on scx PF4919 (the loop's slab) unless scx builds it
    /// directly.
    #[test]
    fn a_round_round_a_boss_foot_runs_on_past_where_its_face_turns_into_a_round() {
        let (cx, cz, back) = (33.75, 23.5, 40.5);
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(67.5, back, 47.0)).unwrap();
        let block =
            fillet(&block, &[Vec3::new(cx, back, 0.0), Vec3::new(cx, back, 47.0), Vec3::new(0.0, back, cz), Vec3::new(67.5, back, cz)], 6.5).unwrap();
        let boss = crate::cylinder(Vec3::new(cx, back, cz), Vec3::Y, 17.5, 18.5).unwrap();
        let mut body = crate::boolean(&block, &boss, crate::BoolOp::Union).unwrap().unwrap();
        for (lo, hi) in [(cz + 16.5, cz + 40.0), (cz - 40.0, cz - 16.5)] {
            let cut = crate::box_solid(Vec3::new(cx - 25.0, back, lo), Vec3::new(cx + 25.0, back + 25.0, hi)).unwrap();
            body = crate::boolean(&body, &cut, crate::BoolOp::Cut).unwrap().unwrap();
        }
        let before = crate::measure(&body).unwrap();
        let at = |deg: f64| Vec3::new(cx + 17.5 * deg.to_radians().det_cos(), back, cz + 17.5 * deg.to_radians().det_sin());
        // every piece of the loop (the cuts split the base's arcs): points along both arcs, and
        // the flats' lines
        let mut picks: Vec<Vec3> =
            (-6..=6).map(|k| at(f64::from(k) * 10.0 + 5.0)).chain((-6..=6).map(|k| at(180.0 + f64::from(k) * 10.0 + 5.0))).collect();
        picks.retain(|p| (p.z - cz).abs() < 16.0);
        picks.extend([Vec3::new(cx, back, cz + 16.5), Vec3::new(cx, back, cz - 16.5)]);
        let (rounded, gone) = fillet_removing(&body, &picks, 4.0, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty());
        let m = crate::measure(&rounded).unwrap();
        let added = m.volume - before.volume;
        assert!(m.shells == 1 && (230.4..=395.31).contains(&added), "added {added}");
        assert!(m.bbox.min.dist(before.bbox.min) < 1e-6 && m.bbox.max.dist(before.bbox.max) < 1e-6, "{:?}", m.bbox);
        let valid = crate::validity(&rounded);
        assert!(valid.ok(), "{valid:?}");
    }

    /// A blind hole that breaks out through a plate's side, saved as STEP and read back: the round
    /// of its rim goes all the way round (#32169). `removed` is the volume between the ball's
    /// surface and the hole's wall, cut off at the side: the integral over the depth z of the
    /// discs of radius r + f - sqrt(z (2 f - z)) less those of r.
    #[test]
    fn a_round_goes_all_the_way_round_the_rim_of_an_open_hole_after_step() {
        // the hole's radius and depth, its axis to the side, the round, the volume it removes
        for (r, deep, to_side, f, removed) in [
            (8.0, 3.0, 7.0, 3.0, 84.2417),
            (8.0, 3.0, 7.0, 1.0, 9.1420),
            (6.0, 4.0, 5.0, 4.0, 113.0711),
            (6.0, 4.0, 5.5, 4.0, 118.6886),
            (4.0, 2.0, 3.5, 2.0, 18.9599),
            (5.0, 5.0, 4.5, 5.0, 158.2852),
            (10.0, 4.0, 9.0, 4.0, 190.7491),
        ] {
            for side in [Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)] {
                let plate = crate::box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 12.0)).unwrap();
                let at = side * (30.0 - to_side);
                let hole = crate::cylinder(Vec3::new(at.x, at.y, 12.0 - deep), Vec3::new(0.0, 0.0, 1.0), r, deep + 1.0).unwrap();
                let built = crate::boolean(&plate, &hole, crate::BoolOp::Cut).unwrap().unwrap();
                let body = crate::step_import(&crate::step_export(&[&built], "test").unwrap()).unwrap().bodies.remove(0).body;
                let rim = tangent_chain(&body, &[Vec3::new(at.x - side.x * r, at.y - side.y * r, 12.0)]).unwrap();
                let case = format!("radius {r}, depth {deep}, {to_side} from the side {side:?}, round {f}");
                let rounded = fillet(&body, &rim, f).unwrap_or_else(|e| panic!("{case}: {e}"));
                assert!(rounded.validity().is_empty(), "{case}: {:?}", rounded.validity());
                let off = crate::measure(&body).unwrap().volume - crate::measure(&rounded).unwrap().volume;
                assert!((off - removed).abs() < 1e-3, "{case}: {off} for {removed}");
            }
        }
    }

    /// Part of #31631: rounding the foot of the larger of two overlapping cylinder bosses builds
    /// across the 0.7–1.0 mm window and matches the exact slice-integrated volume.
    #[test]
    fn issue_31631_overlapping_bosses_default_cylinder_seam() {
        let disc_union_area = |r1: f64, r2: f64, d: f64| -> f64 {
            let pi = std::f64::consts::PI;
            let a1 = ((d * d + r1 * r1 - r2 * r2) / (2.0 * d * r1)).clamp(-1.0, 1.0).det_acos();
            let a2 = ((d * d + r2 * r2 - r1 * r1) / (2.0 * d * r2)).clamp(-1.0, 1.0).det_acos();
            let overlap = r1 * r1 * a1 + r2 * r2 * a2 - 0.5 * ((-d + r1 + r2) * (d + r1 - r2) * (d - r1 + r2) * (d + r1 + r2)).max(0.0).sqrt();
            pi * (r1 * r1 + r2 * r2) - overlap
        };
        let expected_added_volume = |r1: f64, r2: f64, d: f64, r: f64| -> f64 {
            let base_area = disc_union_area(r1, r2, d);
            // Substitute h = r * (1 - sin(theta)), w = r * (1 - cos(theta)) so the integrand is smooth.
            let n = 128_u32;
            let dt = std::f64::consts::FRAC_PI_2 / f64::from(n);
            let mut sum = 0.0;
            for i in 0..=n {
                let theta = f64::from(i) * dt;
                let c = theta.det_cos();
                let w = r * (1.0 - c);
                let extra = (disc_union_area(r1 + w, r2, d) - base_area) * r * c;
                let weight = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                sum += weight * extra;
            }
            sum * dt / 3.0
        };

        let plate = crate::box_solid(Vec3::new(-40.0, -40.0, 0.0), Vec3::new(40.0, 40.0, 20.0)).unwrap();
        let b1 = crate::cylinder(Vec3::new(0.0, 0.0, 20.0), Vec3::Z, 9.0, 12.0).unwrap();
        let b2 = crate::cylinder(Vec3::new(-13.0, 0.0, 20.0), Vec3::Z, 4.5, 12.0).unwrap();
        let part = crate::boolean(&plate, &b1, crate::BoolOp::Union).unwrap().unwrap();
        let part = crate::boolean(&part, &b2, crate::BoolOp::Union).unwrap().unwrap();
        let base_vol = crate::measure(&part).unwrap().volume;

        for r in [0.7, 0.8, 1.0] {
            let rounded = fillet(&part, &[Vec3::new(9.0, 0.0, 20.0)], r).unwrap_or_else(|e| panic!("r={r} failed: {e}"));
            assert!(rounded.validity().is_empty(), "r={r}: {:?}", rounded.validity());
            let v = crate::validity(&rounded);
            assert!(v.ok(), "r={r}: {v:?}");
            let added = crate::measure(&rounded).unwrap().volume - base_vol;
            let expected = expected_added_volume(9.0, 4.5, 13.0, r);
            assert!((added - expected).abs() < 1e-3, "r={r}: added {added:.6} != expected {expected:.6}");
        }
    }

    /// Three boxes meeting at P = (25, 25, 20) with three concave and three convex edges there
    /// (the three_square user case, plain values): the three concave edges rounded r 2 together
    /// build a smooth setback corner (D61), whose corner face is a NURBS patch beside the planes.
    /// The fillet's crossed-loop check (#871) samples the planes' edges on their curves alone, so
    /// it does not need that patch's curvature bound and does not refuse the build ("edge points:
    /// no curvature bound for a NURBS surface face", gate 1027). The corner volume is not pinned
    /// until PF5230 derives it independently; concave rounds only add material, so V > V0 = 50000.
    #[test]
    fn three_rounds_meeting_in_a_setback_corner_pass_the_crossed_loop_check() {
        let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(25.0, 25.0, 20.0)).unwrap();
        let b = crate::box_solid(Vec3::new(25.0, 0.0, 0.0), Vec3::new(50.0, 25.0, 40.0)).unwrap();
        let c = crate::box_solid(Vec3::new(25.0, 25.0, 0.0), Vec3::new(50.0, 50.0, 20.0)).unwrap();
        let body = crate::union_all(&[&a, &b, &c]).unwrap();
        let picks = [Vec3::new(25.0, 25.0, 10.0), Vec3::new(25.0, 12.0, 20.0), Vec3::new(38.0, 25.0, 20.0)];
        let round = fillet(&body, &picks, 2.0).unwrap();
        assert!(round.validity().is_empty(), "{:?}", round.validity());
        assert_eq!(round.crossed_face_loops().unwrap(), 0);
        assert!(crate::measure(&round).unwrap().volume > 50000.0);
    }

    /// The integral of `f` over `[0, b]` (Simpson).
    fn integral(b: f64, f: impl Fn(f64) -> f64) -> f64 {
        let n = 2000;
        let step = b / f64::from(n);
        let weight = |i: i32| if i == 0 || i == n { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
        (0..=n).map(|i| weight(i) * f(step * f64::from(i))).sum::<f64>() * step / 3.0
    }

    /// The area of the disc of radius `rho` on the near side of a line `gap` from its centre.
    fn disc_within(rho: f64, gap: f64) -> f64 {
        let past = if rho <= gap { 0.0 } else { rho * rho * (gap / rho).det_acos() - gap * (rho * rho - gap * gap).sqrt() };
        PI * rho * rho - past
    }

    /// What a round of `f` takes off the rim of a hole of radius `r` whose axis is `gap` from the
    /// plate's side: over the depth `f (1 - cos a)`, the disc the round leaves less the hole's.
    fn open_rim_round(r: f64, gap: f64, f: f64) -> f64 {
        integral(PI / 2.0, |a| (disc_within(r + f - f * a.det_sin(), gap) - disc_within(r, gap)) * f * a.det_sin())
    }

    /// `plate` less `tool`, as modelled and as a STEP file of it gives it back.
    fn cut_and_read_back(plate: &Body, tool: &Body) -> [(&'static str, Body); 2] {
        let built = crate::boolean(plate, tool, crate::BoolOp::Cut).unwrap().unwrap();
        let read = crate::step_import(&crate::step_export(&[&built], "test").unwrap()).unwrap().bodies.remove(0).body;
        [("modelled", built), ("after STEP", read)]
    }

    /// The blend of the rim through `pick` is a sound body, `taken` smaller than `body`.
    fn assert_rim_blend(case: &str, body: &Body, pick: Vec3, taken: f64, blend: impl Fn(&Body, &[Vec3]) -> Result<Body>) {
        let rim = tangent_chain(body, &[pick]).unwrap();
        let blended = blend(body, &rim).unwrap_or_else(|e| panic!("{case}: {e}"));
        assert!(blended.validity().is_empty(), "{case}: {:?}", blended.validity());
        let off = crate::measure(body).unwrap().volume - crate::measure(&blended).unwrap().volume;
        assert!((off - taken).abs() < 1e-4, "{case}: {off} for {taken}");
    }

    /// Every case of #32012: the rim of a ball's pocket and of a hole open at the plate's side,
    /// blended past that side, on either side of the plate. After STEP the blend was refused where
    /// the rim's split lies on the stretch past the side (y > 0); the other side built.
    ///
    /// Main's one test, its chamfers of the ball's pocket in a test of their own: scx's chamfer
    /// stands its feet the distance along each face, main's the straight distance (scx ruling
    /// D59), so on a ball the two differ and the chamfers' test has its own volumes.
    #[test]
    fn a_rim_s_blend_past_the_plate_s_side_builds_after_step_on_either_side() {
        open_rim_blends(false);
    }

    /// The chamfers of [`a_rim_s_blend_past_the_plate_s_side_builds_after_step_on_either_side`]'s
    /// ball pocket: the cone's foot stands `size` round the ball from the rim.
    ///
    /// Test change: a turn of `size / r`, not main's `2 asin(size / 2r)`, a straight `size`
    /// (decision 99, scx D59 and PF7241). The integral reads no kernel result; for size 2 in a ball
    /// of 5 with the side 6 off it gives 62.128811 removed, main's law 62.454944.
    #[test]
    fn a_ball_pocket_s_chamfer_past_the_plate_s_side_builds_after_step_on_either_side() {
        open_rim_blends(true);
    }

    fn open_rim_blends(chamfers: bool) {
        let r = 5.0_f64;
        let plate = crate::box_solid(Vec3::new(-20.0, -15.0, 0.0), Vec3::new(20.0, 15.0, 10.0)).unwrap();
        for side in [1.0, -1.0] {
            // the pocket: its centre's y, the chamfer or round
            for (y, size) in [(9.0, 2.0), (9.0, 1.0), (9.0, 1.1), (9.0, 3.0), (8.0, 2.0), (8.1, 2.0), (8.5, 2.0), (9.9, 2.0)] {
                let gap = 15.0 - y;
                let ball = crate::sphere(Vec3::new(0.0, side * y, 10.0), r).unwrap();
                let in_ball = |z: f64| PI * (r * r - z * z);
                // the chamfer's cone, from `r + size` on the face to `size` along the ball
                let turn = size / r;
                let (deep, foot) = (r * turn.det_sin(), r * turn.det_cos());
                let cone = integral(deep, |z| disc_within(r + size - (r + size - foot) * z / deep, gap) - in_ball(z));
                // the round's ring, from `contact` on the face to where it touches the ball
                let contact = ((r + size) * (r + size) - size * size).sqrt();
                let ring = integral((size / (r + size)).det_acos(), |a| {
                    (disc_within(contact - size * a.det_sin(), gap) - in_ball(size * (1.0 - a.det_cos()))) * size * a.det_sin()
                });
                for (from, body) in cut_and_read_back(&plate, &ball) {
                    let pick = Vec3::new(0.0, side * (y - r), 10.0);
                    let case = format!("pocket at y = {}, {size}, {from}", side * y);
                    if chamfers {
                        assert_rim_blend(&format!("chamfer, {case}"), &body, pick, cone, |b, e| chamfer(b, e, size));
                    } else {
                        assert_rim_blend(&format!("round, {case}"), &body, pick, ring, |b, e| fillet(b, e, size));
                    }
                }
            }
            if chamfers {
                continue;
            }
            let hole = crate::cylinder(Vec3::new(0.0, side * 11.0, -1.0), Vec3::Z, r, 12.0).unwrap();
            let cone = integral(2.0, |z| disc_within(r + 2.0 - z, 4.0) - disc_within(r, 4.0));
            for (from, body) in cut_and_read_back(&plate, &hole) {
                let pick = Vec3::new(0.0, side * (11.0 - r), 10.0);
                let case = format!("hole at y = {}, {from}", side * 11.0);
                assert_rim_blend(&format!("chamfer, {case}"), &body, pick, cone, |b, e| chamfer(b, e, 2.0));
                assert_rim_blend(&format!("round, {case}"), &body, pick, open_rim_round(r, 4.0, 2.0), |b, e| fillet(b, e, 2.0));
            }
        }
    }

    /// Every case of #31895: the rim of a hole open at a plate's side is two arcs, split 35.13
    /// degrees from the side's direction. After STEP its round was refused where the longer arc
    /// sweeps 180 to 192 degrees.
    #[test]
    fn an_open_hole_s_rim_rounds_after_step_whatever_its_longer_arc_sweeps() {
        let plate = crate::box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 10.0)).unwrap();
        let split = 0.575_405_612_260_173_8_f64.det_atan2(0.817_868_193_157_977_1);
        for r in [3.0, 8.0, 20.0] {
            for sweep in [170.0_f64, 178.0, 179.9, 180.1, 182.0, 185.0, 188.0, 190.0, 192.0, 193.0, 194.0, 196.0, 200.0, 210.0] {
                let gap = r * (PI + split - sweep.to_radians()).det_cos();
                let hole = crate::cylinder(Vec3::new(gap - 30.0, 0.0, 6.0), Vec3::Z, r, 5.0).unwrap();
                for (from, body) in cut_and_read_back(&plate, &hole) {
                    let case = format!("radius {r}, longer arc {sweep} degrees, {from}");
                    let pick = Vec3::new(gap - 30.0 + r, 0.0, 10.0);
                    assert_rim_blend(&case, &body, pick, open_rim_round(r, gap, 0.3), |b, e| fillet(b, e, 0.3));
                }
            }
        }
        // a hole of radius 8 on an axis 7 from each side, blind and through
        let (r, gap) = (8.0, 7.0);
        for out in [-Vec3::X, Vec3::X, -Vec3::Y, Vec3::Y] {
            for floor in [6.0, -1.0] {
                let at = out * (30.0 - gap);
                let hole = crate::cylinder(Vec3::new(at.x, at.y, floor), Vec3::Z, r, 11.0 - floor).unwrap();
                for (from, body) in cut_and_read_back(&plate, &hole) {
                    let case = format!("side {out:?}, from {floor} up, {from}");
                    let on_rim = |z: f64| Vec3::new(at.x - out.x * r, at.y - out.y * r, z);
                    for f in [0.01, 0.05, 0.1, 0.2, 0.5, 1.0] {
                        assert_rim_blend(&format!("round {f}, {case}"), &body, on_rim(10.0), open_rim_round(r, gap, f), |b, e| fillet(b, e, f));
                    }
                    let cone = integral(0.5, |z| disc_within(r + 0.5 - z, gap) - disc_within(r, gap));
                    assert_rim_blend(&format!("chamfer, {case}"), &body, on_rim(10.0), cone, |b, e| chamfer(b, e, 0.5));
                    if floor > 0.0 {
                        // the round at the floor fills its corner
                        let filled =
                            integral(PI / 2.0, |a| (disc_within(r, gap) - disc_within(r - 0.5 + 0.5 * a.det_sin(), gap)) * 0.5 * a.det_sin());
                        assert_rim_blend(&format!("floor, {case}"), &body, on_rim(floor), -filled, |b, e| fillet(b, e, 0.5));
                    }
                }
            }
        }
    }

    /// #35336 (#32352 and #31451 again): a block's four upright edges rounded r, then its eight
    /// top edges r, and a pocket's four upright edges then its eight floor edges, build far from
    /// the origin with the volume they have at it. The second round meets each upright round in a
    /// sphere about the corner, where its rail on the top (or floor) closes to a point: the radius
    /// of the upright round's cylinder minus the ball's is zero there. The body read back after
    /// the first round found that cylinder again from its NURBS form, three points of each iso
    /// circle 1e5 from the origin, so its radius came back a few units in the last place of those
    /// coordinates off (4.99999999998545) and the rail a tiny arc, or past the axis, which the
    /// round refused, offering 4.999943 mm. The round now reads a rail within the rounding of
    /// those coordinates of the axis as the point it is (solidcore's `rail_below_resolution`).
    #[test]
    fn equal_radius_corner_rounds_build_far_from_the_origin() {
        use std::f64::consts::{FRAC_1_SQRT_2, PI};
        // a × b × c block, its uprights and top edges rounded r: the corners are an eighth of a
        // ball, the edges quarter cylinders
        let crown = |a: f64, b: f64, c: f64, r: f64| {
            (a * b - (4.0 - PI) * r * r) * (c - r)
                + (a - 2.0 * r) * (b - 2.0 * r) * r
                + (a + b - 4.0 * r) * 0.5 * PI * r * r
                + 2.0 * PI / 3.0 * r * r * r
        };
        // the box's four upright edges at mid-height and its eight edges at `z` (the four
        // straight ones and the four quarter arcs the first rounds left), rounded r in turn
        let corner_rounds = |body: &Body, o: Vec3, [a, b, c]: [f64; 3], z: f64, r: f64| -> Result<Body> {
            let up: Vec<Vec3> = [[0.0, 0.0], [a, 0.0], [0.0, b], [a, b]].iter().map(|&[x, y]| o + Vec3::new(x, y, 0.5 * c)).collect();
            let upright = fillet(body, &up, r)?;
            let k = r * (1.0 - FRAC_1_SQRT_2);
            let ring = [[0.5 * a, 0.0], [0.5 * a, b], [0.0, 0.5 * b], [a, 0.5 * b], [k, k], [a - k, k], [k, b - k], [a - k, b - k]];
            let ring: Vec<Vec3> = ring.iter().map(|&[x, y]| o + Vec3::new(x, y, z)).collect();
            fillet(&upright, &ring, r)
        };
        let check = |what: &str, made: Result<Body>, want: f64| {
            let made = made.unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(made.validity().is_empty(), "{what}: {:?}", made.validity());
            let got = crate::measure(&made).unwrap().volume;
            assert!((got - want).abs() < 1e-6 * want, "{what}: volume {got}, expected {want}");
        };
        for o in [Vec3::new(0.0, 0.0, 0.0), Vec3::new(30_000.0, -60_000.0, 15_000.0), Vec3::new(100_000.0, -200_000.0, 50_000.0)] {
            for (size, r) in [([60.0, 40.0, 25.0], 5.0), ([60.0, 40.0, 25.0], 8.0), ([30.0, 30.0, 30.0], 10.0), ([0.6, 0.4, 0.25], 0.05)] {
                let [a, b, c] = size;
                let block = crate::box_solid(o, o + Vec3::new(a, b, c)).unwrap();
                check(&format!("crown {size:?} r {r} at {o:?}"), corner_rounds(&block, o, size, c, r), crown(a, b, c, r));
            }
            // an 80 × 60 × 30 block with a 50 × 30 pocket 18 deep in its top
            for (s, r) in [(1.0, 6.0), (1.0, 4.0), (0.01, 0.06)] {
                let (a, b, c, wx, wy, p) = (80.0 * s, 60.0 * s, 30.0 * s, 50.0 * s, 30.0 * s, 18.0 * s);
                let block = crate::box_solid(o, o + Vec3::new(a, b, c)).unwrap();
                let at = o + Vec3::new(0.5 * (a - wx), 0.5 * (b - wy), c - p);
                let tool = crate::box_solid(at, at + Vec3::new(wx, wy, p + s)).unwrap();
                let pocketed = crate::boolean(&block, &tool, crate::BoolOp::Cut).unwrap().unwrap();
                let made = corner_rounds(&pocketed, at, [wx, wy, p], 0.0, r);
                check(&format!("pocket s {s} r {r} at {o:?}"), made, a * b * c - crown(wx, wy, p, r));
            }
        }
    }

    /// A plate with a wall of 5.07 that leans over it by 139.561 degrees, 40 wide, its foot along X,
    /// and a countersunk hole square to the wall, or to the plate, whose mouth of radius 2.699 is
    /// 2.754 from the foot: in the wall it cuts the top edge. `first` is made before the hole, which is
    /// then cut on out of its mouth, `after` after it.
    fn beside_a_countersink(in_wall: bool, first: impl Fn(&Body) -> Result<Body>, after: impl Fn(&Body) -> Result<Body>) -> f64 {
        let (top, out) = ((3.858761637540225, 3.2885952357576453), (-0.6486381135616657, 0.7610969699290384));
        let outline = [(-60.0, -22.0), (15.858761637540224, -22.0), (15.858761637540224, top.1), top, (0.0, 0.0), (-60.0, 0.0)];
        let region = |points: &[(f64, f64)]| Region2 {
            outer: Loop2::polygon(&points.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>()),
            holes: vec![],
        };
        let part = crate::extrude(&Plane::YZ, &[region(&outline)], 0.0, 40.0).unwrap().remove(0);
        let part = first(&part).unwrap();
        // the mouth's middle, 2.754 from the foot along the face, and the way out of it
        let (y, z, out) = if in_wall { (2.754 * out.1, -2.754 * out.0, out) } else { (-2.754, 0.0, (0.0, 1.0)) };
        let half = Plane { origin: Vec3::new(4.874, y, z), x: Vec3::X, y: Vec3::new(0.0, out.0, out.1) };
        let sunk = region(&[(0.0, -1.781), (1.969, -1.781), (1.969, -1.029), (2.699, 0.0), (2.699, 20.0), (0.0, 20.0)]);
        let sunk = crate::revolve(&half, &[sunk], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();
        let part = crate::boolean(&part, &sunk, crate::BoolOp::Cut).unwrap().unwrap();
        let made = after(&part).unwrap();
        crate::check_kept(&made).unwrap();
        crate::measure(&made).unwrap().volume
    }

    /// solidcraft#40756: a chamfer or a round whose contact line crosses a countersink's mouth has the
    /// mouth itself as its opening, as where the hole is made after it. It was cut with the
    /// countersink's cone run on out of the wall, which goes on widening: 8.350 mm³ too small here.
    #[test]
    fn a_blend_over_a_countersink_opens_as_wide_as_its_mouth() {
        let foot = [Vec3::new(2.0, 0.0, 0.0)];
        let equal = |b: &Body| chamfer_carrying_face(b, &foot, 4.631);
        let two = |b: &Body| chamfer_sides_carrying_face(b, &foot, 4.631, ChamferSide::Distance(3.5), false);
        let angle = |b: &Body| chamfer_sides_carrying_face(b, &foot, 4.631, ChamferSide::Angle(0.35), false);
        let round = |b: &Body| fillet_removing(b, &foot, 12.573, FilletTurn::Mitre).map(|(b, _)| b);
        let g2 = |b: &Body| fillet_g2(b, &foot, 12.573);
        let ways: [(&str, &dyn Fn(&Body) -> Result<Body>); 5] =
            [("equal", &equal), ("two distances", &two), ("angle", &angle), ("round", &round), ("G2 round", &g2)];
        for in_wall in [true, false] {
            for (name, blend) in ways {
                let before = beside_a_countersink(in_wall, blend, |b| Ok(b.clone()));
                let after = beside_a_countersink(in_wall, |b| Ok(b.clone()), blend);
                assert!((after - before).abs() < 1e-5, "{name}, in the wall {in_wall}: {after} against {before}");
            }
        }
        // worked out by hand: the chamfer's section, a triangle, times 40, less the part of the
        // mouth's column in it
        let plain = beside_a_countersink(true, |b| Ok(b.clone()), |b| Ok(b.clone()));
        let added = beside_a_countersink(true, |b| Ok(b.clone()), equal) - plain;
        assert!((added - (40.0 * 6.955_399 - 16.091_1)).abs() < 1e-2, "{added}");
    }

    /// The same where the foot is picked with an edge beside a strip of floor narrower than the
    /// chamfer, so that the two are refused together and built one after the other.
    #[test]
    fn a_chamfer_over_a_countersink_picked_with_another_edge_opens_as_wide_as_its_mouth() {
        let picks = [Vec3::new(2.0, 0.0, 0.0), Vec3::new(20.0, -50.0, -8.0)];
        let equal = |b: &Body| chamfer_carrying_face(b, &picks, 4.631);
        let two = |b: &Body| chamfer_sides_carrying_face(b, &picks, 4.631, ChamferSide::Distance(3.5), false);
        let angle = |b: &Body| chamfer_sides_carrying_face(b, &picks, 4.631, ChamferSide::Angle(0.35), false);
        let ways: [(&str, &dyn Fn(&Body) -> Result<Body>); 3] = [("equal", &equal), ("two distances", &two), ("angle", &angle)];
        // a pocket in the plate, and a slot that leaves 2 of its floor along the walls
        let pocketed = |b: &Body| {
            let pocket = crate::box_solid(Vec3::new(5.0, -50.0, -8.0), Vec3::new(35.0, -30.0, 1.0))?;
            let slot = crate::box_solid(Vec3::new(5.0, -48.0, -30.0), Vec3::new(35.0, -32.0, -7.0))?;
            let b = crate::boolean(b, &pocket, crate::BoolOp::Cut)?.unwrap();
            Ok(crate::boolean(&b, &slot, crate::BoolOp::Cut)?.unwrap())
        };
        for in_wall in [true, false] {
            for (name, chamfer) in ways {
                let before = beside_a_countersink(in_wall, |b| chamfer(&pocketed(b)?), |b| Ok(b.clone()));
                let after = beside_a_countersink(in_wall, pocketed, |b| {
                    let made = chamfer(b)?;
                    assert!(made.history().is_some(), "{name}, in the wall {in_wall}: no face says where it came from");
                    Ok(made)
                });
                assert!((after - before).abs() < 1e-4, "{name}, in the wall {in_wall}: {after} against {before}");
            }
        }
    }

    /// tangency-labs/solidcore#3771: an upright inside corner of a plate is rounded or chamfered
    /// although the plate has a hairline hole elsewhere, between a chord and an arc of radius 6
    /// that stands 3e-5 or 6.6e-5 off it. The kept body was refused at every size ("Face has
    /// Coincident Edges", SmFace test #33): the blend left its own tolerance, 4e-5, on an end
    /// face, and each edge of a face is checked at the face's tolerance or above, so the hole's
    /// two sides lay within theirs of each other.
    ///
    /// The outline turns by a, tan a = 4 / 30.8: a round of radius r fills r^2 (tan(a / 2) - a / 2)
    /// of the corner, a chamfer d the triangle d^2 sin(a) / 2, each 10 high. The plate has 5 walls,
    /// the hole's 2 and 2 end faces, with 3 edges a wall; the blend trades the corner's edge for a
    /// face, two edges along it and one at each end.
    #[test]
    fn an_inside_corner_is_blended_beside_a_far_hairline_hole() {
        let a = 4.0_f64.det_atan2(30.8);
        let round = |r: f64| 10.0 * r * r * ((a / 2.0).det_tan() - a / 2.0);
        for sagitta in [3e-5_f64, 6.6e-5] {
            // sagitta = 12 sin^2(half / 2)
            let half = 2.0 * (sagitta / 12.0).sqrt().det_asin();
            let (x, y) = (6.0 * half.det_sin(), 20.0 + 6.0 * half.det_cos());
            let hole = Loop2 {
                segs: vec![
                    Seg2::Arc { center: Vec2::new(20.0, 20.0), radius: 6.0, start: std::f64::consts::FRAC_PI_2 + half, sweep: -2.0 * half },
                    Seg2::Line { a: Vec2::new(20.0 + x, y), b: Vec2::new(20.0 - x, y) },
                ],
            };
            let outline = [Vec2::new(0.0, 0.0), Vec2::new(60.8, 0.0), Vec2::new(60.8, 44.0), Vec2::new(30.0, 40.0), Vec2::new(0.0, 40.0)];
            let plate = crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![hole] }], 0.0, 10.0).unwrap().remove(0);
            crate::validation::check_kept(&plate).unwrap();
            assert_eq!((plate.face_count(), plate.edge_count()), (9, 21), "the plate keeps its hole {sagitta} wide");
            for (what, size, want) in [("fillet", 0.5, round(0.5)), ("fillet", 12.5, round(12.5)), ("chamfer", 1.0, 5.0 * a.det_sin())] {
                let at = [Vec3::new(30.0, 40.0, 5.0)];
                let made = if what == "fillet" { fillet(&plate, &at, size) } else { chamfer(&plate, &at, size) }.unwrap();
                crate::validation::check_kept(&made).unwrap_or_else(|e| panic!("{what} {size} beside a hole {sagitta} wide: {e}"));
                assert_eq!((made.face_count(), made.edge_count()), (10, 24), "{what} {size}");
                let added = crate::measure(&made).unwrap().volume - crate::measure(&plate).unwrap().volume;
                assert!((added - want).abs() < 1e-6, "{what} {size}: {added} added, want {want}");
            }
        }
    }
}

#[cfg(test)]
#[path = "curvecorner_tests.rs"]
mod corner_tests;
