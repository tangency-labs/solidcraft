//! Edge fillets and chamfers. SMLib blends exactly the picked edges in one call
//! ([`crate::blend_smlib`]): the blend faces, the corners where blends meet (a sphere, a patch, a
//! bevel or a mitre, as its fillet corners choose) and the end faces rebuilt round them. A blend
//! whose contact lines would leave the faces it rolls on is SMLib's refusal, reported as
//! [`KernelError::TooLarge`]. A tangent chain is the caller's to select ([`tangent_chain`]).
//!
//! The helpers here read a body's schema 4 record: planar faces' outward normals, the direction
//! into a face across an edge, an edge's tangent at its ends.

use solidcraft_geom::prelude::*;
use std::collections::BTreeSet;

use cad_geom::{fillet_reach, opposite_rounds};
use solidcore_ops::PastTurn;
use solidcore_ops::attempts;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Curve, Loop, OrientedEdge, Shell, Surface};
use solidcraft_kernel_api::picks::{EdgeBeside, EdgeSought};

use crate::body::Body;
use crate::{KernelError, Result};

/// The most edges one fillet or chamfer blends in one step: kernel-api's value, the most points
/// SMLib's blend takes (#35335).
pub use solidcraft_kernel_api::op_values::MAX_BLEND_EDGES;
const _: () = assert!(MAX_BLEND_EDGES == solidcraft_smlib::MAX_POINTS);

pub(crate) use solidcraft_kernel_api::fit::trimmed_mm;
pub use solidcraft_kernel_api::fit::{
    BlendFit, blend_too_large, built_fit_note, largest_fit_note, leading_fit, named_blend_fit, named_fit, names_largest_fit, on_its_faces,
    scale_fit_note, stays_on_its_faces_at, with_fit_note, without_fit_note,
};

pub(crate) fn unsupported(msg: &str) -> KernelError {
    KernelError::Failed(format!("not supported yet: {msg}"))
}

/// A blend too large for the faces around it.
pub(crate) fn too_large(msg: &str) -> KernelError {
    KernelError::TooLarge(msg.into())
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// A body's record as the blends' checks read it: the record (the body's own, shared with it, not
/// a copy) and each face's side in its shell.
pub(crate) struct Faces {
    pub(crate) rec: std::sync::Arc<Brep>,
    /// Whether each face's outward normal is its surface's natural normal (`None`: in no face shell).
    forward: Vec<Option<bool>>,
    /// The body, for what the kernel is asked of it.
    body: Body,
    /// The vertices where a crease closes ([`crease_closings`]), asked the first time one is.
    closings: std::sync::OnceLock<Vec<usize>>,
}

impl Faces {
    pub(crate) fn of(body: &Body) -> Result<Faces> {
        let rec = crate::native::shared_brep_record(body)?;
        let mut forward = vec![None; rec.faces.len()];
        for sh in &rec.shells {
            if let Shell::Faces { faces, .. } = sh {
                for f in faces {
                    if let Some(slot) = forward.get_mut(f.face as usize) {
                        *slot = Some(f.forward);
                    }
                }
            }
        }
        Ok(Faces { rec, forward, body: body.clone(), closings: std::sync::OnceLock::new() })
    }

    /// Whether a crease closes at vertex `v` ([`crease_closings`]).
    fn closes(&self, v: u32) -> bool {
        self.closings.get_or_init(|| crease_closings(&self.body)).binary_search(&(v as usize)).is_ok()
    }

    pub(crate) fn point(&self, v: u32) -> Option<Vec3> {
        self.rec.vertices.get(v as usize).map(|v| v3(v.point)).filter(|p| p.is_finite())
    }

    /// The points of the edge's start and end vertices.
    pub(crate) fn ends(&self, e: usize) -> Option<(Vec3, Vec3)> {
        let [a, b] = self.rec.edges.get(e)?.vertices;
        Some((self.point(a)?, self.point(b)?))
    }

    /// Whether the edge's curve is a straight line.
    pub(crate) fn straight(&self, e: usize) -> bool {
        self.rec.edges.get(e).is_some_and(|x| matches!(x.curve, Curve::Line { .. }))
    }

    /// The unit natural normal of a planar face's surface.
    fn natural_plane_normal(&self, f: usize) -> Option<Vec3> {
        let (du, dv) = match &self.rec.faces.get(f)?.surface {
            Surface::Plane { u_axis, v_axis, .. } => (v3(*u_axis), v3(*v_axis)),
            Surface::PlaneThrough { origin, u_point, v_point } => (v3(*u_point) - v3(*origin), v3(*v_point) - v3(*origin)),
            _ => return None,
        };
        du.cross(dv).normalized().filter(|n| n.is_finite())
    }

    /// The side of the face in its shell: 1 where its outward normal is its surface's natural one.
    fn side(&self, f: usize) -> Option<f64> {
        self.forward.get(f).copied().flatten().map(|fw| if fw { 1.0 } else { -1.0 })
    }

    /// The outward unit normal of a planar face, if planar.
    pub(crate) fn plane_normal(&self, f: usize) -> Option<Vec3> {
        Some(self.natural_plane_normal(f)? * self.side(f)?)
    }

    /// The outward unit normal of face `f` at `p` (a point within `accept` of its surface).
    pub(crate) fn normal_at(&self, f: usize, p: Vec3, accept: f64) -> Option<Vec3> {
        let s = ExactSurface::new(self.rec.faces.get(f)?.parameters()).ok()?;
        let uv = s.project(p, None, accept)?;
        let (_, su, sv) = s.derivs(uv[0], uv[1])?;
        Some(su.cross(sv).normalized()? * self.side(f)?)
    }

    /// Every edge use in the face's loops.
    pub(crate) fn uses(&self, f: usize) -> impl Iterator<Item = &OrientedEdge> {
        self.rec.faces.get(f).into_iter().flat_map(|face| face.loops.iter()).flat_map(|l| match l {
            Loop::Edges { edges } => edges.as_slice(),
            Loop::Vertex { .. } => &[],
        })
    }

    /// The faces that use the edge, each once.
    pub(crate) fn faces_of(&self, e: usize) -> BTreeSet<u32> {
        self.rec.edges.get(e).map(|x| x.uses.iter().map(|u| u.face).collect()).unwrap_or_default()
    }

    /// The unit direction into planar face `f` across the straight edge of `u`, square to the
    /// edge: the face lies to the left of its loop seen from its surface's natural normal.
    pub(crate) fn direction_into_face(&self, f: usize, u: &OrientedEdge) -> Option<Vec3> {
        let (a, b) = self.ends(u.edge as usize)?;
        let dir = if u.forward { b - a } else { a - b };
        self.natural_plane_normal(f)?.cross(dir.normalized()?).normalized()
    }

    /// The edge's unit tangent along its interval (start to end vertex) at its start or end.
    pub(crate) fn tangent(&self, e: usize, at_end: bool) -> Option<Vec3> {
        let edge = self.rec.edges.get(e)?;
        curve_tangent(edge.parameters(), if at_end { edge.interval[1] } else { edge.interval[0] })
    }
}

/// The unit direction record edge `e` leaves its end vertex `v` in, from its exact curve. None
/// for a closed edge (both ends at one vertex) or one that does not end at `v`.
pub(crate) fn leaving(rec: &Brep, e: usize, v: u32) -> Option<Vec3> {
    let edge = rec.edges.get(e)?;
    leaving_on(edge.vertices, edge.parameters(), edge.interval, v)
}

/// [`leaving`] of an edge from `vertices[0]` to `vertices[1]` on `curve` over `interval`.
pub(crate) fn leaving_on(vertices: [u32; 2], curve: &Curve, interval: [f64; 2], v: u32) -> Option<Vec3> {
    let [a, b] = vertices;
    if a == b {
        None
    } else if a == v {
        curve_tangent(curve, interval[0])
    } else if b == v {
        curve_tangent(curve, interval[1]).map(|t| t * -1.0)
    } else {
        None
    }
}

/// The unit tangent of a record curve at `t`, along increasing `t` (solidcore's derivative,
/// [`solidcore_ops::eval_curve::ExactCurve::derivative`]).
pub(crate) fn curve_tangent(c: &Curve, t: f64) -> Option<Vec3> {
    let d = solidcore_ops::eval_curve::ExactCurve::new(c).ok()?.derivative(t)?;
    v3(d).normalized().filter(|d| d.is_finite())
}

/// Curvature-continuous (G2) fillets: each section is SMLib's G2 blend curve between the contact
/// lines the round of `radius` has (zero curvature at the contacts on planar faces), not a
/// circle. A configuration SMLib cannot blend so is refused, never given a circular round. The
/// G2 round of a single concave edge whose contact line runs off the flat face it rolls on is
/// built by carrying that face on ([`or_carried_on`]); a boolean of that build fails on the G2
/// face at some radii, and the refusal stays there.
pub fn fillet_g2(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    fillet_g2_removing(body, edges, radius).map(|(b, _)| b)
}

/// [`fillet_g2`], with the picks whose edges a larger, overflowing round removed whole.
pub(crate) fn fillet_g2_removing(body: &Body, edges: &[Vec3], radius: f64) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet_g2");
    let checked = || crate::checks::fillet_g2(edges, radius);
    body.require_brep("G2 fillet")?;
    checked()?;
    let tried = |body: &Body, radius: f64| {
        then_at_end_rims(|| {
            let mut gone = Vec::new();
            let plain = crate::blend_smlib::fillet_g2_removing(body, edges, radius)
                .and_then(|(b, dropped)| Ok((joined(body, closed(body, b)?)?, dropped)))
                .map(|(b, dropped)| {
                    gone = dropped;
                    b
                });
            let one = |b: &Body| crate::blend_smlib::fillet_g2(b, edges, radius);
            let straight = |b: &Body, made: Body| straight_over_mouths(b, made, edges, (Reaches::Round(radius), Beside::Read), &one);
            let plain = plain.and_then(|made| straight(body, made));
            let b = or_carried_on(plain, body, edges, radius, CarriedKind::Curvature, |carried| straight(carried, one(carried)?))?;
            Ok((b, gone))
        })
    };
    let sized = |radius: f64| crate::blend_smlib::fillet_g2_removing(body, edges, radius).map(drop);
    let named = |e| naming_a_size(e, ("radius", radius), sized, |radius| tried(body, radius).map(drop));
    or_hole_named(body, edges, ("fillet", radius), |b| tried(b, radius), named)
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
    body.require_brep("open boundary edges")?;
    // Each run as the vertices its edges end at; a closed edge may have none.
    let mut runs: Vec<Vec<u32>> = Vec::new();
    for e in body.record().edges.iter().filter(|e| e.uses.len() == 1) {
        let mut run: Vec<u32> = e.vertices.to_vec();
        runs.retain(|other| {
            let meets = other.iter().any(|v| run.contains(v));
            if meets {
                run.extend(other);
            }
            !meets
        });
        runs.push(run);
    }
    Ok(runs.len())
}

/// `plain` (a blend of `edges` as SMLib builds it), and where SMLib refuses the blend of a
/// single edge as too large or fails it as an operation, the concave blend whose contact line
/// runs off the flat face it rolls on, built by carrying that face on
/// ([`concave_overflow_round`]) as [`fillet_removing`] builds such a round, or for a closed loop
/// of edges round a boss's foot, by carrying the foot's face on ([`concave_loop_round`]); where that does not
/// apply, SMLib's error, and where a step of it fails, that step's failure (SMLib's refusal
/// would name a largest size that fits, which a larger one may still beat). `reach` and `blend`
/// as for [`concave_overflow_round`]. For a curvature round and a chord round, whose section changes
/// where the flat face turns back ([`PastTurn::OtherSection`]).
/// How [`or_carried_on`] interprets its size parameter `asked`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CarriedKind {
    /// A curvature-continuous (G2) round sized by `radius`.
    Curvature,
    /// A constant-chord round sized by `chord` width across the two contact lines.
    Chord,
}

pub(crate) fn or_carried_on(
    plain: Result<Body>,
    body: &Body,
    edges: &[Vec3],
    asked: f64,
    kind: CarriedKind,
    blend: impl Fn(&Body) -> Result<Body>,
) -> Result<Body> {
    match (plain, edges) {
        (Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })), [pick]) => {
            let hint = fit_from_error(&e);
            attempts::run_opt("app.carried_on.concave_overflow_round", || {
                concave_overflow_round_hint(body, *pick, asked, PastTurn::OtherSection, Beside::Read, (hint, Some(kind)), blend)
            })?
            .ok_or(e)
        }
        (Err(e), [_, _, ..]) if loop_may_carry(&e) => {
            attempts::run_opt("app.carried_on.concave_loop_round", || concave_loop_round(body, edges, asked, blend))?.ok_or(e)
        }
        (plain, _) => plain,
    }
}

/// A fillet's result, refused when a face's boundary crosses itself (#871): rounds that
/// overlap where a wall is thinner than both leave such faces, which the topology checks
/// don't see but which show as holes in the model. A fillet either closes the solid or is
/// refused. Faces of `input` that crossed already and that the fillet carried over unchanged
/// (a sliver an earlier boolean left far from the rounds, #1488) are not the fillet's doing.
/// A result whose enclosed volume is not positive is refused as too large ([`inside_out`]).
pub(crate) fn closed(input: &Body, b: Body) -> Result<Body> {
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
/// no error and no crossed face (#33882). Nearly every blend clearly encloses volume, which a
/// rough volume shows at a third of a measure's time or less; only where it doesn't is the body
/// measured. That volume is [`crate::measure_mass`]'s, which the body keeps, so a later measure
/// reuses it. That measure refuses a volume that is not positive; its signed volume then decides.
/// A sheet's blend, and a body whose volume cannot be measured at all, are left to the other checks.
fn inside_out(input: &Body, b: &Body) -> bool {
    if input.is_mesh() || input.is_surface() {
        return false;
    }
    if clearly_encloses_volume(b) {
        return false;
    }
    match crate::measure_mass(b) {
        Ok(m) => m.volume <= 0.0,
        Err(_) => b.ops_body().and_then(|form| form.0.volume(solidcraft_smlib::MEASURE_ACCURACY).ok()).is_some_and(|v| v <= 0.0),
    }
}

/// Whether solidcore's cheap test ([`solidcraft_smlib::Brep::clearly_encloses_volume`]) already
/// shows that `b` encloses a positive volume. It runs on the form [`crate::measure_mass`] measures
/// and leaves on it what a measure leaves: the next feature is built from that form, so its result
/// is the same after either. `false` for a body another kernel holds: that kernel measures it.
pub(crate) fn clearly_encloses_volume(b: &Body) -> bool {
    if b.own().is_none() && b.held_body().is_some() {
        return false;
    }
    b.smlib().is_ok_and(|form| form.clearly_encloses_volume().unwrap_or(false))
}

pub use solidcraft_kernel_api::FilletOverflow;
pub use solidcraft_kernel_api::FilletTurn;

/// Every fillet this thread makes takes `overflow` until the returned scope is dropped (with
/// none held, [`FilletOverflow::RollPast`], as fillets were built before the choice, #30466):
/// what a lone round bigger than a face beside its edge does at that face's far edge.
pub fn fillet_overflow_scope(overflow: FilletOverflow) -> solidcraft_smlib::OverflowScope {
    solidcraft_smlib::overflow_scope(match overflow {
        FilletOverflow::KeepEdges => solidcraft_smlib::Overflow::KeepEdges,
        FilletOverflow::RollPast => solidcraft_smlib::Overflow::RollPast,
        FilletOverflow::RideEdges => solidcraft_smlib::Overflow::RideEdges,
    })
}

pub use solidcraft_kernel_api::ChamferCorner;

/// Every equal chamfer this thread makes closes a corner where every edge meeting it is
/// chamfered as `corner` says until the returned scope is dropped (with none held,
/// [`ChamferCorner::Mitre`], as chamfers were built before the choice, #14244).
pub fn chamfer_corner_scope(corner: ChamferCorner) -> solidcraft_smlib::ChamferCornerScope {
    solidcraft_smlib::chamfer_corner_scope(match corner {
        ChamferCorner::Mitre => solidcraft_smlib::ChamferCorner::Mitre,
        ChamferCorner::Facet => solidcraft_smlib::ChamferCorner::Facet,
    })
}

/// Every chamfer this thread makes until the returned scope is dropped is made as chamfers saved
/// before their sizes were measured exactly were built, where `as_before`: a knife edge (two
/// faces tangent along it, folded back on each other) by the ball, the chord between the
/// contacts of the ball of radius the distance. With none held, the sizes asked.
pub fn chamfers_as_before_scope(as_before: bool) -> solidcore_ops::ChamfersAsBeforeScope {
    solidcore_ops::chamfers_as_before(as_before)
}

/// Constant-radius fillet of the edges nearest to the given points. A radius too large for the
/// faces around the edges is refused with [`KernelError::TooLarge`] ([`fillet_max`] finds the
/// largest that works).
pub fn fillet(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    fillet_turning(body, edges, radius, FilletTurn::Mitre)
}

/// [`fillet`], its rounds turning at side edges as `turn` says.
pub(crate) fn fillet_turning(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<Body> {
    fillet_turning_removing(body, edges, radius, turn).map(|(b, _)| b)
}

/// [`fillet_turning`], with the picks whose edges a larger, overflowing round removed whole. The
/// same body as [`fillet_turning`]'s: none of the other constructions [`fillet_removing`] tries
/// where SMLib refuses the round.
pub(crate) fn fillet_turning_removing(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet");
    body.require_brep("fillet")?;
    crate::blend_smlib::fillet_removing(body, edges, radius, turn).and_then(|(b, gone)| Ok((closed(body, b)?, gone)))
}

/// [`fillet`], its rounds turning at side edges as `turn` says, with the picks whose edges are
/// gone: where some of the rounds overflow their faces, those are built first, and a picked edge
/// one of them removes whole is not rounded (the others round what is left of their edges).
/// Where SMLib refuses the round of a single edge as too large or fails it as an operation, the
/// concave round whose contact line runs off the flat face it rolls on is built by carrying that
/// face on ([`concave_overflow_round`]), and the round of a closed loop of edges round a boss's
/// foot by carrying the foot's face on ([`concave_loop_round`]). Where SMLib refuses several
/// edges together, the picks whose round carries a face on are rounded one at a time, after the
/// others ([`lone_blends_in_turn`]). Last, where the rounds of the edges meeting a picked edge at a
/// corner take that edge up exactly, that edge is rounded first and the others after it
/// ([`corners_used_up_in_turn`]). Where none of that applies, SMLib's error.
pub fn fillet_removing(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet");
    body.require_brep("fillet")?;
    let mut op = attempts::begin("app.fillet");
    op.note("picks", &edges.len());
    op.note("radius", &radius);
    op.note("turn", &format_args!("{turn:?}"));
    let tried = |b: &Body, radius: f64| {
        let out = then_at_end_rims(|| fillet_or_in_turn(b, edges, radius, turn));
        or_corners_used_up(out, b, edges, &vec![radius; edges.len()], turn)
    };
    let sized = |radius: f64| crate::blend_smlib::fillet_removing(body, edges, radius, turn).map(drop);
    let named = |e| naming_a_size(e, ("radius", radius), sized, |radius| tried(body, radius).map(drop));
    let out = or_hole_named(body, edges, ("fillet", radius), |b| tried(b, radius), named);
    op.end(&out);
    out
}

/// [`fillet_removing`] as it is without the end-rim trim ([`then_at_end_rims`]): in one go, the
/// picks whose round carries a face on in turn, or last the rounds cut off by square walls.
fn fillet_or_in_turn(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    let counted = solidcore_ops::square_wall_refusals();
    let out = match fillet_carrying(body, edges, radius, turn) {
        Err(e) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => Err(e),
        Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) if edges.len() > 1 => {
            if crate::watch::cancelled() {
                return Err(crate::watch::cancelled_error("fillet"));
            }
            let wall = breaks_through_a_wall(&e);
            let step = |out: &Body, at: &[Vec3], _: &[usize]| attempts::run("app.fillet.lone_rounds_step", || fillet_carrying(out, at, radius, turn));
            or_refused(e, || match attempts::run_opt("app.fillet.lone_rounds_in_turn", || lone_blends_in_turn(body, edges, radius, step))? {
                Some(built) => Ok(Some(built)),
                None => attempts::run_opt("app.fillet.filling_rounds_first", || filling_blends_first(wall, body, edges, step)),
            })
        }
        out => out,
    };
    // last, the rounds cut off by an open run of walls square to their face, after every other
    // answer above (solidcore#3466); not where nothing above was refused for such walls: the
    // same blend would only be refused again ([`solidcore_ops::square_wall_refusals`])
    match out {
        Err(e) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => Err(e),
        Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) => or_refused(e, || {
            if solidcore_ops::square_wall_refusals() == counted {
                return Ok(None);
            }
            attempts::run_opt("app.fillet.into_square_walls", || {
                last_try(
                    crate::blend_smlib::fillet_removing_into_square_walls(body, edges, radius, turn)
                        .and_then(|(b, gone)| Ok((closed(body, b)?, gone))),
                )
            })
        }),
        out => out,
    }
}

/// `build`, and only where all of it is refused, `build` again with its concave rounds trimmed by
/// the rim beside an edge's end wall ([`solidcore_ops::then_at_end_rims`], #32426). `build` holds
/// every way the application has past SMLib's refusal, so a round one of them builds stays the
/// one it was. Refused both times: the first refusal, with its code.
pub(crate) fn then_at_end_rims<T>(build: impl Fn() -> Result<T>) -> Result<T> {
    let coded = || {
        build().map_err(|e| {
            let code = crate::failure::code_for(&e);
            Box::new((e, code))
        })
    };
    solidcore_ops::then_at_end_rims(coded, |_| cancelled()).map_err(|refused| {
        let (e, code) = *refused;
        crate::failure::remember(e, code)
    })
}

/// Two equal rounds on the edges of a step that use up its riser and meet along one edge
/// ([`solidcore_ops::BlendOptions::paired_riser`]). The pair places a round elsewhere than the
/// rounds made one at a time do, so it is for a caller that wants exactly this radius and that
/// [`fillet_removing`] has refused, with `refused`: one that would take a smaller radius searches
/// for it instead.
///
/// # Errors
/// `refused`, with the code it had, where the picks are no such step; or that the work was stopped.
pub fn paired_riser_rounds(refused: KernelError, body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    if cancelled() {
        return Err(crate::watch::cancelled_error("fillet"));
    }
    or_refused(refused, || {
        // Not traced: a problem report's kernel case is the fillet that was refused, the last call
        // of the trace that failed, and a replay of the case has no setting for the pair.
        let made = solidcraft_smlib::trace::scoped(None, || {
            let _pair = solidcraft_smlib::paired_riser_scope();
            crate::blend_smlib::fillet_removing(body, edges, radius, turn)
        });
        Ok(made.and_then(|(b, gone)| Ok((closed(body, b)?, gone))).ok())
    })
}

/// A caller's last try at a refused blend (the blend cut off by an open run of walls square to
/// its face, [`crate::blend_smlib::fillet_removing_into_square_walls`]) as an answer: `None`
/// where that is refused too, the refusal before it standing; a stop or a cancel is passed on.
fn last_try<T>(built: Result<T>) -> Result<Option<T>> {
    match built {
        Ok(built) => Ok(Some(built)),
        Err(e) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => Err(e),
        Err(_) => Ok(None),
    }
}

/// A constant-radius fillet requires opposite rounds to stay separate. Check before
/// construction: cutting both prisms can leave a positive-volume lens with two new
/// creases even though the rounds run through each other.
pub(crate) fn check_opposite_rounds(body: &Body, edges: &[usize], radius: f64) -> Result<()> {
    let overlap = !cancelled() && rounds_overlap(body, edges, radius);
    if cancelled() {
        return Err(crate::watch::cancelled_error("fillet"));
    }
    if overlap {
        return Err(too_large("the rounds are too large for the body: they would run into each other"));
    }
    Ok(())
}

/// Whether two of the picked edges are parallel, have no face in one plane, and
/// have rounds of `radius` that remove a common part of the body, a convex solid with flat faces
/// ([`opposite_rounds`]). `false` for any other body, where nothing is proved. Rounds of several
/// edges roll past the far edge of a face they are bigger than whatever the overflow asked for
/// (only a lone round may keep it), so their shape is the one proved on.
fn rounds_overlap(body: &Body, picked: &[usize], radius: f64) -> bool {
    if picked.len() < 2 || body.is_mesh() || body.is_surface() {
        return false;
    }
    let Ok(f) = Faces::of(body) else { return false };
    let xyz = |p: Vec3| [p.x, p.y, p.z];
    let rounded: Vec<(BTreeSet<u32>, opposite_rounds::RoundedEdge)> = picked
        .iter()
        .filter(|&&e| f.straight(e))
        .filter_map(|&e| {
            let faces = f.faces_of(e);
            let normals: Vec<[f64; 3]> = faces.iter().filter_map(|&x| f.plane_normal(x as usize)).map(xyz).collect();
            let (a, b) = f.ends(e)?;
            Some((faces, opposite_rounds::RoundedEdge { ends: [xyz(a), xyz(b)], normals: normals.try_into().ok()? }))
        })
        .collect();
    let mut pairs = rounded
        .iter()
        .enumerate()
        .flat_map(|(i, a)| rounded.iter().skip(i + 1).map(move |b| (a, b)))
        .filter(|(a, b)| a.0.is_disjoint(&b.0))
        .peekable();
    if pairs.peek().is_none() || f.rec.shells.len() != 1 {
        return false;
    }
    let side = |x: usize| {
        let start = f.uses(x).next()?;
        let (at, _) = f.ends(start.edge as usize)?;
        Some(opposite_rounds::Side { normal: xyz(f.plane_normal(x)?), at: xyz(at) })
    };
    let Some(sides) = (0..f.rec.faces.len()).map(side).collect::<Option<Vec<_>>>() else { return false };
    let vertices: Vec<[f64; 3]> = f.rec.vertices.iter().map(|v| v.point).collect();
    let tol = (body.size() * 1e-6).max(1e-9);
    opposite_rounds::is_convex(&sides, &vertices, tol)
        && pairs.any(|(a, b)| opposite_rounds::rounds_overlap(&sides, &vertices, &a.1, &b.1, radius, tol))
}

/// [`fillet_removing`] in one go: SMLib's rounds of `edges`, or where it refuses them, the round
/// of a single edge or of a closed loop carried on past its flat face.
fn fillet_carrying(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    let first = attempts::run("app.fillet.smlib", || crate::blend_smlib::fillet_removing(body, edges, radius, turn));
    let one = |b: &Body| crate::blend_smlib::fillet(b, edges, radius, turn);
    let straight = |b: &Body, made: Body| straight_over_mouths(b, made, edges, (Reaches::Round(radius), Beside::Read), &one);
    match first {
        Ok((b, gone)) => {
            let b = attempts::run("app.fillet.closed_check", || closed(body, b))?;
            Ok((straight(body, b)?, gone))
        }
        Err(e) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => Err(e),
        // Just past the largest round that fits, SMLib fails it as an operation (its status 1001)
        // rather than sizing it as too large, as it does the chamfer ([`chamfer_carrying_face`]).
        Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) => match edges {
            [pick] => {
                if crate::watch::cancelled() {
                    return Err(crate::watch::cancelled_error("fillet"));
                }
                let hint = fit_from_error(&e);
                or_refused(e, || {
                    attempts::run_opt("app.fillet.concave_overflow_round", || {
                        concave_rolling_round_hint(body, *pick, radius, hint, |carried| straight(carried, one(carried)?))
                    })
                })
                .map(|b| (b, Vec::new()))
            }
            _ if loop_may_carry(&e) => {
                if crate::watch::cancelled() {
                    return Err(crate::watch::cancelled_error("fillet"));
                }
                or_refused(e, || {
                    attempts::run_opt("app.fillet.concave_loop_round", || {
                        concave_loop_round(body, edges, radius, |carried| crate::blend_smlib::fillet(carried, edges, radius, turn))
                    })
                })
                .map(|b| (b, Vec::new()))
            }
            _ => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// Whether the caller's watch or stop token asked this thread's work to stop.
pub(crate) fn cancelled() -> bool {
    crate::watch::cancelled() || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
}

/// Several picks SMLib refuses to blend together (rounds or chamfers), where some of them blend a
/// straight concave edge whose blend can carry a flat face of it on
/// ([`solidcore_ops::carried_faces_ordered`], `reach` its radius or larger distance) and that
/// stands alone among the picks (no other pick takes it or an edge meeting it at a vertex): the
/// other picks blended together first, then each of those on its own, picked by its middle, on
/// the body the step before made, so that each can be carried on past its face where SMLib refuses
/// it. `step` builds one of these: the picks at the points given, and the places in `edges` of the
/// picks they stand for, in one go ([`fillet_carrying`], [`chamfer_in_one_go`]). A round of one
/// such edge whose face has an opening under it (a hole coming up through the floor of a window,
/// by its corner), and a chamfer wider than the strip of floor beside it, are built only that way,
/// and made SMLib refuse every other blend picked with them. Blends that stand alone meet no other
/// blend at a corner, so in turn they are the blends SMLib would make together. The result has the
/// history of the steps composed over `body`, and the picks a step said were removed whole.
/// `Ok(None)` where no pick is such an edge, where a step fails, or where a step's edge is no
/// longer whole where it was (an earlier blend reached it): the caller keeps SMLib's refusal. A
/// cancellation from the watch or stop token is returned as an error instead.
fn lone_blends_in_turn(
    body: &Body,
    edges: &[Vec3],
    reach: f64,
    step: impl Fn(&Body, &[Vec3], &[usize]) -> Result<(Body, Vec<Vec3>)>,
) -> Result<Option<(Body, Vec<Vec3>)>> {
    if cancelled() {
        return Err(crate::watch::cancelled_error("blend"));
    }
    let (picked, middles) = match crate::blend_smlib::picked_middles(body, edges) {
        Ok(picked) => picked,
        Err(e) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => return Err(e),
        Err(_) if crate::watch::cancelled() => return Err(crate::watch::cancelled_error("blend")),
        Err(_) => return Ok(None),
    };
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    let rec = Faces::of(body)?;
    let ends = |e: usize| rec.rec.edges.get(e).map(|x| x.vertices);
    let apart = |e: usize, f: usize| match (ends(e), ends(f)) {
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
        if carries_a_face(crate::watch::under_stop(|| solidcore_ops::carried_faces_ordered(ops, order, e, reach)))? {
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
    blends_in_steps(body, edges, &steps, step)
}

/// The blends of `edges` that fill corners first and then, on the body they made, those that take
/// material off, where the two together were refused because one of the latter would break through
/// a wall (`refused_for_the_wall`, [`breaks_through_a_wall`]): a wall with a
/// chamfer up its one side and one cut into its other is thick enough for the cut only with the
/// first on it (#14977). `step` is as for [`lone_blends_in_turn`]. The picks are told apart only
/// where every one is concave or convex at both of its ends, and no pick of the one kind has a
/// face or an end in common with one of the other: then no blend of the one kind changes what
/// the other's run along, and the order changes nothing but the wall between them.
///
/// `Ok(None)` for any other refusal or pick, where a step fails, or where a step's edge is no
/// longer whole where it was: the caller keeps its refusal. A cancel is returned as an error.
fn filling_blends_first(
    refused_for_the_wall: bool,
    body: &Body,
    edges: &[Vec3],
    step: impl Fn(&Body, &[Vec3], &[usize]) -> Result<(Body, Vec<Vec3>)>,
) -> Result<Option<(Body, Vec<Vec3>)>> {
    if !refused_for_the_wall {
        return Ok(None);
    }
    if cancelled() {
        return Err(crate::watch::cancelled_error("blend"));
    }
    let Ok((picked, middles)) = crate::blend_smlib::picked_middles(body, edges) else {
        return if cancelled() { Err(crate::watch::cancelled_error("blend")) } else { Ok(None) };
    };
    let rec = Faces::of(body)?;
    let mut kinds: [(Vec<Vec3>, Vec<usize>); 2] = Default::default();
    // the faces beside the picks of each kind, and their ends
    let mut beside: [(BTreeSet<u32>, BTreeSet<u32>); 2] = Default::default();
    for (i, (&e, &mid)) in picked.iter().zip(&middles).enumerate() {
        let Some([a, b]) = rec.rec.edges.get(e).map(|x| x.vertices) else { return Ok(None) };
        let (Some(convex), Some(there)) = (convex_at(&rec, e, a), convex_at(&rec, e, b)) else { return Ok(None) };
        if convex != there {
            return Ok(None);
        }
        let ([fills, cuts], [by_fills, by_cuts]) = (&mut kinds, &mut beside);
        let ((at, stands_for), (faces, ends)) = if convex { (cuts, by_cuts) } else { (fills, by_fills) };
        at.push(mid);
        stands_for.push(i);
        faces.extend(rec.faces_of(e));
        ends.extend([a, b]);
    }
    let [(fill_faces, fill_ends), (cut_faces, cut_ends)] = &beside;
    if kinds.iter().any(|(at, _)| at.is_empty()) || !fill_faces.is_disjoint(cut_faces) || !fill_ends.is_disjoint(cut_ends) {
        return Ok(None);
    }
    blends_in_steps(body, edges, &kinds, step)
}

/// Whether a blend was refused with `e` because it would break through a wall into the hollow
/// behind it ([`filling_blends_first`]).
fn breaks_through_a_wall(e: &KernelError) -> bool {
    matches!(e, KernelError::TooLarge(why) if why.contains(solidcraft_smlib::RoomReason::BreaksThrough.words()))
}

/// The blends of `edges` in `steps`, each on the body the one before made: the points it picks,
/// and the places in `edges` of the picks they stand for ([`lone_blends_in_turn`], whose result
/// this is). A step after the first picks its edges by their middles, which the steps before it
/// must have left on them, else `Ok(None)`, as where a step fails.
fn blends_in_steps(
    body: &Body,
    edges: &[Vec3],
    steps: &[(Vec<Vec3>, Vec<usize>)],
    step: impl Fn(&Body, &[Vec3], &[usize]) -> Result<(Body, Vec<Vec3>)>,
) -> Result<Option<(Body, Vec<Vec3>)>> {
    let mut out = body.clone();
    let mut history: Option<crate::history::History> = None;
    let mut gone = Vec::new();
    for (k, (at, stands_for)) in steps.iter().enumerate() {
        if cancelled() {
            return Err(crate::watch::cancelled_error("blend"));
        }
        if k > 0 && !at.iter().all(|mid| crate::blend_smlib::edge_still_at(&out, *mid)) {
            return Ok(None);
        }
        let (next, step_gone) = match step(&out, at, stands_for) {
            Ok(built) => built,
            Err(e) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => {
                return Err(if e.to_string().contains("cancelled") { e } else { crate::watch::cancelled_error("blend") });
            }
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

/// `out`, the fillet of `edges` at `radii` (one per edge), and where every other way to build it
/// was refused, the fillet built in two steps where rounds take up an edge they meet exactly
/// ([`corners_used_up_in_turn`]). Where that does not apply or does not build, `out`'s refusal, with
/// its code. The search for the largest radius that fits does not come here
/// ([`fillet_turning_removing`]): it names a radius built in one go, as before.
fn or_corners_used_up(out: Result<(Body, Vec<Vec3>)>, body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    match out {
        Err(e) if cancelled() => Err(e),
        Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) if edges.len() > 1 => {
            or_refused(e, || attempts::run_opt("app.fillet.corners_used_up_in_turn", || corners_used_up_in_turn(body, edges, radii, turn)))
        }
        out => out,
    }
}

/// A picked edge that the rounds of the picked edges meeting it at one end take up exactly
/// ([`edges_used_up`]). Edges and faces by their index in the body.
struct UsedUp {
    edge: usize,
    /// The one or two picked edges at its end, with their radii.
    beside: Vec<(usize, f64)>,
    /// The face the two of `beside` share; `None` where only one is picked.
    top: Option<u32>,
}

/// The straight edges among `picks` (each edge once, with its radius) that other picks meet at one
/// end only, at a corner of three edges, and whose rounds end at the other end exactly: each of
/// those is straight between two flat faces, and its round's line of contact on the face it shares
/// with the edge runs through that end, within `within`
/// ([`fillet_reach`]). Where two are at the corner they have one radius. Where one is, the edge between
/// is an outside one: at an inside one the round would stop short of what one go gives a hair under
/// that radius, so its refusal stands. None at all where two such
/// edges share a corner: which is to be rounded first is then not told.
fn edges_used_up(rec: &Faces, picks: &[(usize, f64)], within: f64) -> Vec<UsedUp> {
    let ends = |e: usize| rec.rec.edges.get(e).map(|x| x.vertices);
    let at = |e: usize, v: u32| ends(e).is_some_and(|x| x.contains(&v));
    let mut found: Vec<UsedUp> = Vec::new();
    for &(c, _) in picks {
        let Some([a, b]) = ends(c).filter(|[a, b]| a != b) else { continue };
        let others = |v: u32| -> Vec<(usize, f64)> { picks.iter().copied().filter(|&(e, _)| e != c && at(e, v)).collect() };
        let (corner, far, beside) = match (others(a), others(b)) {
            (beside, none) if none.is_empty() => (a, b, beside),
            (none, beside) if none.is_empty() => (b, a, beside),
            _ => continue,
        };
        let faces = rec.faces_of(c);
        if !rec.straight(c) || faces.len() != 2 || (0..rec.rec.edges.len()).filter(|&e| at(e, corner)).count() != 3 {
            continue;
        }
        let top = match beside.as_slice() {
            // in a recess a round after the upright one stops at its arc, and in one go it runs on past
            [_] if convex_at(rec, c, corner) == Some(true) => None,
            [(e, r), (f, q)] if r.to_bits() == q.to_bits() => {
                let shared: Vec<u32> = rec.faces_of(*e).intersection(&rec.faces_of(*f)).copied().filter(|x| !faces.contains(x)).collect();
                let [top] = shared.as_slice() else { continue };
                Some(*top)
            }
            _ => continue,
        };
        let (Some(from), Some(to)) = (rec.point(corner), rec.point(far)) else { continue };
        if beside.iter().all(|&(e, radius)| round_takes_up(rec, &faces, [from, to], (e, radius), within) == Some(true)) {
            found.push(UsedUp { edge: c, beside, top });
        }
    }
    let shared = |u: &UsedUp| found.iter().any(|w| w.edge != u.edge && ends(w.edge).is_some_and(|x| x.iter().any(|&v| at(u.edge, v))));
    if found.iter().any(shared) { Vec::new() } else { found }
}

/// Whether the round of the straight edge `e` at `radius` ends at the far end of the edge between
/// `ends` that it meets at its start, an edge of the faces `beside`, within `within`. `None` where
/// `e` is not straight between two flat faces, one of them among `beside`.
fn round_takes_up(rec: &Faces, beside: &BTreeSet<u32>, ends: [Vec3; 2], (e, radius): (usize, f64), within: f64) -> Option<bool> {
    let xyz = |p: Vec3| [p.x, p.y, p.z];
    let faces = rec.faces_of(e);
    if !rec.straight(e) || faces.intersection(beside).count() != 1 {
        return None;
    }
    let normals: Vec<[f64; 3]> = faces.iter().filter_map(|&f| rec.plane_normal(f as usize)).map(xyz).collect();
    let (start, end) = rec.ends(e)?;
    let [from, to] = ends;
    let reach = fillet_reach::reach_along(normals.try_into().ok()?, xyz(end - start), xyz(to - from), radius)?;
    Some(fillet_reach::takes_up(ends.map(xyz), reach, within))
}

/// The fillet of `edges` at `radii` in two steps, where rounds take up an edge they meet exactly
/// ([`edges_used_up`]): the upright edge of a recess, or of a plate, as long as the radius of its
/// rim's rounds (#42385). In one go nothing is left of that edge's own round for the corner's patch
/// to end on, and SMLib refuses it; a hair smaller it builds. In two steps that edge is rounded
/// first, and then what is left of the other picks. Where both edges beside it are picked, so is the
/// arc the first round left between them: its round is the patch the blend in one go has there.
/// Where one is, at an outside corner, the arc is left sharp and that round runs on past the edge's end until it leaves
/// the body, as in one go, whether the caller followed tangent chains or not (the chain was
/// followed on the body before the first step, where no edge runs on into another at that corner).
///
/// Only within the body's own tolerance: each end of the edge may lie that far off, so its length may
/// be off by twice as much. That tolerance is taken as at least 1e-6 mm, what a solid is modelled
/// to, and at most 5e-5 mm, so that a radius a thousandth of a millimetre too large stays refused on
/// every body.
///
/// `turn` holds in both steps. Both roll past far edges where the caller asks to keep them, as the
/// rounds of several edges do in one go (only a lone round keeps them, and the first step may round
/// one edge alone).
///
/// The picks are followed through the first step by the history, never by their old points, which
/// may lie where nothing of the edge is left. `Ok(None)` where no edge is taken up so, where a step
/// does not build, or where the result is not what was asked: a closed solid of as many pieces,
/// every picked edge rounded, by a history that says so. A cancellation, or a step that ran out of
/// its budget, is returned as an error: neither says that the step does not build.
fn corners_used_up_in_turn(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Option<(Body, Vec<Vec3>)>> {
    if cancelled() {
        return Err(crate::watch::cancelled_error("fillet"));
    }
    if body.is_mesh() || body.is_surface() || edges.len() != radii.len() {
        return Ok(None);
    }
    let Ok((picked, _)) = crate::blend_smlib::picked_edges(body, edges) else { return Ok(None) };
    let Ok(rec) = Faces::of(body) else { return Ok(None) };
    let mut picks: Vec<(usize, f64)> = Vec::new();
    for (e, r) in picked.into_iter().zip(radii.iter().copied()) {
        match picks.iter().find(|(had, _)| *had == e).map(|(_, r)| r.to_bits()) {
            None => picks.push((e, r)),
            Some(had) if had == r.to_bits() => {}
            Some(_) => return Ok(None),
        }
    }
    let used = edges_used_up(&rec, &picks, 2.0 * body.tolerance().clamp(1e-6, 5e-5));
    if used.is_empty() {
        return Ok(None);
    }
    // Rounds that run into each other may fall in different steps, where neither step sees both.
    if let [(_, radius), rest @ ..] = picks.as_slice()
        && rest.iter().all(|(_, r)| r.to_bits() == radius.to_bits())
    {
        let all: Vec<usize> = picks.iter().map(|&(e, _)| e).collect();
        if let Err(e) = check_opposite_rounds(body, &all, *radius) {
            return if cancelled() { Err(e) } else { Ok(None) };
        }
    }
    let _past = (solidcraft_smlib::overflow() == solidcraft_smlib::Overflow::KeepEdges).then(|| fillet_overflow_scope(FilletOverflow::RollPast));
    // Not traced: a problem report's kernel case is the fillet that was refused, the last call of the
    // trace that failed, not a step of this one.
    let built = solidcraft_smlib::trace::scoped(None, || used_up_edges_first(body, &rec, &picks, &used, turn));
    if cancelled() {
        return Err(crate::watch::cancelled_error("fillet"));
    }
    let built = built?;
    if built.is_none() && crate::rigor::rigor() == crate::rigor::Rigor::Fast {
        // with the proofs the steps may build, so the refusal is not the last word
        crate::rigor::worded_by_rigor();
    }
    Ok(built.map(|b| (b, Vec::new())))
}

/// What the first step of [`corners_used_up_in_turn`] left to round.
struct LeftToRound {
    /// The edges of the second step with their radii, by their index in the body between the steps:
    /// what is left of the other picks, then the arcs.
    picks: Vec<(usize, f64)>,
    /// How many of `picks`, the first ones, are what is left of a pick.
    rims: usize,
    /// Each arc, with what is left of the two edges it runs between.
    arcs: Vec<(usize, [Vec<usize>; 2])>,
    /// The first step's history, where each arc comes from the three edges of its corner.
    history: crate::history::History,
}

/// The two steps of [`corners_used_up_in_turn`]: the edges of `used` rounded together, then the rest
/// of `picks` with the arcs between them. The history is over `body`; the round of an arc comes from
/// the three edges of its corner, as the corner patch of a blend in one go does.
fn used_up_edges_first(body: &Body, rec: &Faces, picks: &[(usize, f64)], used: &[UsedUp], turn: FilletTurn) -> Result<Option<Body>> {
    let (first, rest): (Vec<(usize, f64)>, Vec<(usize, f64)>) = picks.iter().copied().partition(|(e, _)| used.iter().any(|u| u.edge == *e));
    let Some(between) = rounds_of(body, &first, turn)? else { return Ok(None) };
    if !leaves_enough(rec, &between, &first, used).unwrap_or(false) {
        return Ok(None);
    }
    let Some(left) = left_to_round(&between, &rest, used) else { return Ok(None) };
    if cancelled() {
        return Ok(None);
    }
    let Some(made) = rounds_of(&between, &left.picks, turn)? else { return Ok(None) };
    Ok(rounded_over(body, picks, &left, made))
}

/// Whether the first step `between`, the edges of `used` rounded at their radii in `first`, leaves more
/// than a hair ([`fillet_reach::leaves_a_hair`]) of the edge beside each that has one there: a round built
/// on a strip that thin gives a wrong part without a word (#45862). The strip is measured, so it doesn't
/// matter which walls the first round rolled on. With two edges beside it the arc between them is rounded
/// too, and that comes out right on a strip this thin. `None` where the strip can't be measured.
fn leaves_enough(rec: &Faces, between: &Body, first: &[(usize, f64)], used: &[UsedUp]) -> Option<bool> {
    use crate::history::EdgeOrigin;
    let history = between.history()?;
    let after = Faces::of(between).ok()?;
    let xyz = |p: Vec3| [p.x, p.y, p.z];
    let along = |rec: &Faces, e: usize| rec.ends(e).map(|(from, to)| to - from);
    for u in used.iter().filter(|u| u.top.is_none()) {
        let (_, radius) = first.iter().find(|(e, _)| *e == u.edge)?;
        let rounded = along(rec, u.edge).map(xyz)?;
        for &(e, _) in &u.beside {
            let whole = [EdgeOrigin::Edge { operand: 0, edge: e }];
            for (piece, _) in history.edges.iter().enumerate().filter(|(_, p)| p.origins == whole) {
                if fillet_reach::leaves_a_hair(along(&after, piece).map(xyz)?, rounded, *radius)? {
                    return Some(false);
                }
            }
        }
    }
    Some(true)
}

/// The edges of `between`, the body the edges of `used` were rounded on, that the second step rounds:
/// what is left of `rest`, and the arcs between them. `None` where nothing is left of one of `rest`,
/// or where an arc is not found.
fn left_to_round(between: &Body, rest: &[(usize, f64)], used: &[UsedUp]) -> Option<LeftToRound> {
    use crate::history::{EdgeOrigin, History};
    let mut history = between.history()?.clone();
    // what the first step left of a pick, in one piece or several
    let left = |h: &History, e: usize| -> Vec<usize> {
        let whole = [EdgeOrigin::Edge { operand: 0, edge: e }];
        h.edges.iter().enumerate().filter(|(_, p)| p.origins == whole).map(|(i, _)| i).collect()
    };
    let mut picks: Vec<(usize, f64)> = Vec::new();
    for &(e, r) in rest {
        let pieces = left(&history, e);
        if pieces.is_empty() {
            return None;
        }
        picks.extend(pieces.into_iter().map(|piece| (piece, r)));
    }
    let rims = picks.len();
    let mut arcs: Vec<(usize, [Vec<usize>; 2])> = Vec::new();
    for u in used {
        let ([(a, r), (b, _)], Some(top)) = (u.beside.as_slice(), u.top) else { continue };
        let sides = [left(&history, *a), left(&history, *b)];
        let arc = arc_between(between, &history, (u.edge, top), &sides)?;
        picks.push((arc, *r));
        arcs.push((arc, sides));
        // the arc stands for its corner's three edges in the history of its round
        history.edges.get_mut(arc)?.origins = [u.edge, *a, *b].map(|edge| EdgeOrigin::Edge { operand: 0, edge }).to_vec();
    }
    Some(LeftToRound { picks, rims, arcs, history })
}

/// `made`, the second step's rounds of `left`, with its history over `body`, where it is what was
/// asked: a closed solid of as many pieces as `body`, and a round for each of `picks`, the edges of
/// `body` that were picked.
fn rounded_over(body: &Body, picks: &[(usize, f64)], left: &LeftToRound, made: Body) -> Option<Body> {
    use crate::history::{Change, EdgeOrigin, FaceOrigin, FaceProv};
    let mut outer = made.history()?.clone();
    let of = |e: usize| FaceOrigin::Edge { operand: 0, edge: e };
    for (arc, sides) in &left.arcs {
        let rounded = |p: &FaceProv| p.change == Change::Generated && p.origins.contains(&of(*arc));
        if outer.faces.iter().any(rounded) {
            continue;
        }
        // named only by the rounds it joins, as a corner's patch is
        let joins = |p: &FaceProv| p.change == Change::Generated && sides.iter().all(|side| side.iter().any(|&piece| p.origins.contains(&of(piece))));
        outer.faces.iter_mut().find(|p| joins(p))?.origins.push(of(*arc));
    }
    // every edge picked is gone, and each but the arcs has a round of its own
    let stays = |e: usize| outer.edges.iter().any(|p| p.origins.contains(&EdgeOrigin::Edge { operand: 0, edge: e }));
    let own = |e: usize| outer.faces.iter().any(|p| p.change == Change::Generated && p.origins == [of(e)]);
    if left.picks.iter().any(|&(e, _)| stays(e)) || !left.picks.iter().take(left.rims).all(|&(e, _)| own(e)) {
        return None;
    }
    let history = outer.substituted(0, &left.history).ok()?;
    let made = made.with_checked_history(Some(history), &crate::record::counts(&[body]));
    let faces = &made.history()?.faces;
    let rounded = |e: usize| faces.iter().any(|p| p.change == Change::Generated && p.origins.contains(&of(e)));
    let whole = picks.iter().all(|&(e, _)| rounded(e)) && !made.is_surface() && made.material_region_count() == body.material_region_count();
    whole.then_some(made)
}

/// The edge of `between` where the round of the body's edge `edge` meets the face `top` of the body,
/// from what is left of one of the edges beside it to what is left of the other (`sides`): one edge,
/// or `None`. `h`: the history of `between` over the body.
fn arc_between(between: &Body, h: &crate::history::History, (edge, top): (usize, u32), sides: &[Vec<usize>; 2]) -> Option<usize> {
    use crate::history::{Change, FaceOrigin};
    let topology = between.topology();
    let meets = |e: usize, side: &[usize]| {
        let Some(ends) = topology.edge_vertices(e) else { return false };
        side.iter().filter_map(|&o| topology.edge_vertices(o)).any(|other| ends.iter().any(|v| other.contains(v)))
    };
    let round = |f: usize| h.faces.get(f).is_some_and(|p| p.change == Change::Generated && p.origins == [FaceOrigin::Edge { operand: 0, edge }]);
    let on_top = |f: usize| h.faces.get(f).is_some_and(|p| p.origins.contains(&FaceOrigin::Face { operand: 0, face: top as usize }));
    let mut found = h.edges.iter().enumerate().filter(|(e, p)| {
        let [f, g] = p.faces.as_slice() else { return false };
        ((round(*f) && on_top(*g)) || (round(*g) && on_top(*f))) && sides.iter().all(|side| meets(*e, side))
    });
    let (arc, _) = found.next()?;
    found.next().is_none().then_some(arc)
}

/// One step of [`corners_used_up_in_turn`]: the edges `picks` of `body`, each at its radius. Each is
/// picked by its middle, and only where that point picks that very edge. `None` where the step does
/// not build, or where a round took a picked edge away. An error only where the step was stopped
/// ([`KernelError::Stopped`]).
fn rounds_of(body: &Body, picks: &[(usize, f64)], turn: FilletTurn) -> Result<Option<Body>> {
    let Some(at) = picks.iter().map(|&(e, _)| edge_point(body, e)).collect::<Option<Vec<Vec3>>>() else { return Ok(None) };
    let radii: Vec<f64> = picks.iter().map(|&(_, r)| r).collect();
    let Some(&first) = radii.first() else { return Ok(None) };
    let built = crate::blend_smlib::picked_edges(body, &at).and_then(|(found, _)| {
        if !found.iter().eq(picks.iter().map(|(e, _)| e)) {
            return Ok(None);
        }
        attempts::run("app.fillet.corners_used_up_step", || {
            if radii.iter().all(|r| r.to_bits() == first.to_bits()) {
                fillet_carrying(body, &at, first, turn)
            } else {
                crate::blend_smlib::fillet_each_removing(body, &at, &radii, turn).and_then(|(b, gone)| Ok((closed(body, b)?, gone)))
            }
        })
        .map(|(b, gone)| gone.is_empty().then_some(b))
    });
    match built {
        Err(e) if !matches!(e, KernelError::Stopped(_)) => Ok(None),
        built => built,
    }
}

/// Whether a pick's blend carries a face on, from [`solidcore_ops::carried_faces_ordered`]'s
/// answer for it ([`lone_blends_in_turn`]). A cancellation, a reentered call or a spent budget
/// stops the work, as in [`edges_within`], so the caller does not get SMLib's refusal instead;
/// any other failure leaves the pick with the rest.
fn carries_a_face<T>(found: std::result::Result<Vec<T>, solidcore_ops::Error>) -> Result<bool> {
    match found {
        Ok(found) => Ok(!found.is_empty()),
        Err(solidcore_ops::Error::Cancelled) => Err(crate::watch::cancelled_error("fillet")),
        Err(e @ (solidcore_ops::Error::Reentered | solidcore_ops::Error::OutOfFuel { .. })) => {
            Err(crate::body::ops_failure("rounding lone picks in turn", e))
        }
        Err(_) if cancelled() => Err(crate::watch::cancelled_error("fillet")),
        Err(_) => Ok(false),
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
        Err(KernelError::Failed(_)) if matches!(&e, KernelError::TooLarge(why) if named_fit(why).is_some()) => {
            // The size is not the last word where the fallback failed without the proofs: with
            // them it can build, so the evaluation must still run the blend again (#39163).
            if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
                crate::rigor::worded_by_rigor();
            }
            Err(crate::failure::remember(e, code))
        }
        Err(failed) => Err(failed),
        Ok(None) => Err(crate::failure::remember(e, code)),
    }
}

/// What a blend made with a face carried on does with the holes in the bosses beside its edge.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Beside {
    /// Not read, for a chamfer.
    Unread,
    /// Read in the finished body, for a round: one that lost a hole is refused, and none is made
    /// on another face instead. It would end where the round without the boss does not, with no
    /// message (solidcraft#38840).
    Read,
}

/// A concave blend (a round or a chamfer) on one straight edge whose contact line runs off the
/// flat face it rolls on (the face's outline turns away there, into a rounded corner or an
/// opening), which SMLib refuses (solidcore#3252), or just past the largest blend that fits fails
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
/// `past_turn`: whether the blend keeps its section where the flat face turns back smoothly.
/// `beside`: what becomes of the holes in the bosses beside it.
///
/// The kernel says where that gives the blend it would build on an unbounded face, and
/// measures the slab ([`solidcore_ops::carried_faces_ordered`]: a straight concave edge, a flat
/// face of it, and at each end a flat face whose plane holds that face's normal, so each end of
/// the slab lies in the plane of the face the blend ends on there and adds no material the blend
/// could run into; such a face is square to the edge, or leans, as a sloped cut the edge ends on
/// does, and the slab's end leans with it). This only sequences the operations, each recording its
/// history. `Ok(None)` where it does not apply, or where the blend itself fails on the body
/// with the face carried on too (carrying the face on does not make room for it): the caller
/// keeps SMLib's refusal. Where the blend builds there but a later step fails for every face,
/// [`KernelError::Failed`] naming that step and why (the first face's, as the kernel lists
/// them), without a largest size that fits: SMLib's refusal names one for the face as it is, which a larger blend carried on may
/// still beat. Its steps are checked as they are built whatever the evaluation checks, also
/// under `Validation::Off`.
fn concave_overflow_round(
    body: &Body,
    pick: Vec3,
    reach: f64,
    past_turn: PastTurn,
    beside: Beside,
    blend: impl Fn(&Body) -> Result<Body>,
) -> Result<Option<Body>> {
    concave_overflow_round_hint(body, pick, reach, past_turn, beside, (None, None), blend)
}

/// [`concave_overflow_round`], with `hint_fit` (the largest size that fits named by SMLib's own
/// refusal, if any) and optional [`CarriedKind`] so a cut-off carried-on round can report the
/// largest fitting size accurately ([`take_cut_off_round`]).
fn concave_overflow_round_hint(
    body: &Body,
    pick: Vec3,
    asked: f64,
    past_turn: PastTurn,
    beside: Beside,
    (hint_fit, kind): (Option<f64>, Option<CarriedKind>),
    blend: impl Fn(&Body) -> Result<Body>,
) -> Result<Option<Body>> {
    // Each step checked as it is built: one whose result the check refuses fails that step, so
    // the caller never gets a body the feature's check refuses later.
    crate::validation::validating(crate::Validation::EachStep, || {
        carried_on_round(body, pick, asked, (false, past_turn, beside, hint_fit, kind), blend)
    })
    .0
}

/// [`concave_overflow_round`] of a round of `radius`, which rolls on over the end of a face lower than
/// it ([`solidcore_ops::blend_over_holes`]).
#[cfg(test)]
fn concave_rolling_round(body: &Body, pick: Vec3, radius: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    concave_rolling_round_hint(body, pick, radius, None, blend)
}

/// [`concave_overflow_round_hint`] of a round of `radius`, which rolls on over the end of a face
/// lower than it ([`solidcore_ops::blend_over_holes`]).
fn concave_rolling_round_hint(
    body: &Body,
    pick: Vec3,
    radius: f64,
    hint_fit: Option<f64>,
    blend: impl Fn(&Body) -> Result<Body>,
) -> Result<Option<Body>> {
    crate::validation::validating(crate::Validation::EachStep, || {
        carried_on_round(body, pick, radius, (true, PastTurn::Round, Beside::Read, hint_fit, None), blend)
    })
    .0
}

/// A step of [`carried_on_round`] that failed, why, and the failed call of the solidcore wrapper
/// it failed with where `why` is that call's words ([`KernelError::Wrapper`]).
type FailedStep = (&'static str, String, Option<KernelError>);

/// The failure of a blend carried on past its flat face, at the step `what`, for `why`: where the
/// step failed with a call of the solidcore wrapper whose words are `why`, that call with its
/// error kept whole, said after the step (#25053). The same words either way.
fn carried_on_failure((what, why, cause): FailedStep) -> KernelError {
    let words = format!("the blend runs off the flat face beside its edge, and building it with that face carried on failed {what}");
    match cause {
        Some(KernelError::Wrapper { call, error, note }) if crate::wrapper_words(&call, &error, &note) == why => {
            KernelError::Wrapper { call: format!("{words}: {call}"), error, note }
        }
        _ => KernelError::Failed(format!("{words}: {why}")),
    }
}

/// Whether `rounded` (the blend of `carried`, which extended `c_face` past its outline) built by
/// rolling off `e`'s other face (`other`) onto a sharp edge of `other`: `other` has no surviving
/// face in `rounded` and the blend face meets `other`'s far edge (parallel to `along`) at an
/// angle past half the kernel's angle tolerance from `other`'s normal (0.25°, whereas an exact fit
/// is tangent to `other` within that bound and edge-contact rollover is at least 0.5°).
fn rolled_off_other_face(body: &Body, rec: &Faces, e: usize, c_face: usize, carried: &Body, rounded: &Body, along: [f64; 3]) -> Result<bool> {
    use crate::history::FaceOrigin;
    let Some(other) = rec.faces_of(e).into_iter().map(|f| f as usize).find(|&f| f != c_face) else {
        return Ok(false);
    };
    let (Some(ch), Some(rh)) = (carried.history(), rounded.history()) else {
        return Ok(false);
    };
    let on_carried = |orig: usize| {
        ch.faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.origins.contains(&FaceOrigin::Face { operand: 0, face: orig }))
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
    };
    let other_on_carried = on_carried(other);
    let survives = |f: usize| rh.faces.iter().any(|rf| rf.origins.contains(&FaceOrigin::Face { operand: 0, face: f }));
    if other_on_carried.iter().any(|&oc| survives(oc)) {
        return Ok(false);
    }
    let own_on_carried = on_carried(c_face);
    let rf = Faces::of(rounded)?;
    let mut candidates = Vec::new();
    for (bf, prov) in rh.faces.iter().enumerate() {
        if !prov.origins.iter().any(|o| matches!(o, FaceOrigin::Edge { operand: 0, .. })) {
            continue;
        }
        for u in rf.uses(bf) {
            let ue = u.edge as usize;
            let adj = rf.faces_of(ue);
            let touches_own = adj.iter().any(|&af| {
                rh.faces
                    .get(af as usize)
                    .is_some_and(|p| own_on_carried.iter().any(|&oc| p.origins.contains(&FaceOrigin::Face { operand: 0, face: oc })))
            });
            if !touches_own {
                candidates.push((bf, ue));
            }
        }
    }
    if candidates.is_empty() {
        return Ok(false);
    }
    let (Some(bform), Some(rform)) = (body.ops_body(), rounded.ops_body()) else {
        return Ok(false);
    };
    solidcore_ops::rolled_off_other_face(&bform.0, &bform.1, other, &rform.0, &rform.1, &candidates, along)
        .map_err(|err| crate::body::ops_failure("checking the rolled face", err))
}

/// How many times [`straight_over_mouths`] carries a face on for one blend: once for each of its
/// edge's two faces.
const BOTH_FACES: u8 = 2;

/// How far a blend reaches from its edge, for [`straight_over_mouths`].
#[derive(Clone, Copy)]
enum Reaches {
    /// The contact of a round of this radius.
    Round(f64),
    /// At most this distance along either face.
    Within(f64),
    /// This distance along one face, and as far along the other as this angle to it (in radians) gives.
    Angle(f64, f64),
}

impl Reaches {
    /// The size that sizes the slab a face is carried on as ([`concave_overflow_round`]).
    fn reach(self) -> f64 {
        match self {
            Reaches::Round(size) | Reaches::Within(size) | Reaches::Angle(size, _) => size,
        }
    }

    /// `c`, a face beside the edge as [`solidcore_ops::carried_faces_ordered`] gives it for
    /// [`Reaches::reach`], with this contact as its own. `None` where the angle meets the other
    /// face nowhere.
    fn on(self, c: &solidcore_ops::CarriedFace) -> Option<solidcore_ops::CarriedFace> {
        let furthest = match self {
            Reaches::Round(_) => return Some(*c),
            Reaches::Within(distance) => distance,
            Reaches::Angle(distance, angle) => solidcore_ops::chamfer_reaches(c, distance, angle)?,
        };
        Some(solidcore_ops::CarriedFace { contact: [furthest; 2], ..*c })
    }
}

/// `made`, the concave blend of `picks` on `body`, with its opening over a countersink the mouth itself.
///
/// Where the contact line crosses a countersink's mouth, SMLib cuts the blend with the hole's own
/// cone, which goes on widening out of the face and takes more than the mouth (solidcraft#40756). The
/// same blend made before the hole, and the one with that face carried on ([`carried_on_found`]), have
/// the mouth straight out of the face. So a single edge's blend that shows such a cone past its face
/// ([`solidcore_ops::flares_run_on`]) is made again with the face carried on; `blend` makes it on that
/// body.
///
/// Where the face ends before the contact line (the blend rolls on over that end, and one carried on
/// would not), and where the blend can't be made so, it stays `made`.
fn straight_over_mouths(body: &Body, made: Body, picks: &[Vec3], at: (Reaches, Beside), blend: &dyn Fn(&Body) -> Result<Body>) -> Result<Body> {
    straight_over_mouths_of(body, made, picks, at, blend, BOTH_FACES)
}

/// [`straight_over_mouths`] with at most `left` faces still to carry on.
fn straight_over_mouths_of(
    body: &Body,
    made: Body,
    picks: &[Vec3],
    (contact, beside): (Reaches, Beside),
    blend: &dyn Fn(&Body) -> Result<Body>,
    left: u8,
) -> Result<Body> {
    let ([pick], Some(left)) = (picks, left.checked_sub(1)) else { return Ok(made) };
    let steps = || {
        let Some((found, rec, e)) = mouths_run_on(body, *pick, contact, &made)? else { return Ok(None) };
        let on_carried = |carried: &Body| straight_over_mouths_of(carried, blend(carried)?, picks, (contact, beside), blend, left);
        let traced = |carried: &Traced| carried.blended(&[*pick], &[e], on_carried);
        for c in &found {
            if let Some(b) = carried_on_found(
                body,
                (&[*c], &rec, e),
                (contact.reach(), contact.reach(), PastTurn::SameSection, beside, false, None, false),
                traced,
            )? && mouths_run_on(body, *pick, contact, &b)?.is_none()
            {
                return Ok(Some(b));
            }
        }
        Ok(None)
    };
    let straight = attempts::run_opt("app.blend.straight_over_mouths", || crate::validation::validating(crate::Validation::EachStep, steps).0);
    match straight {
        Ok(Some(b)) => Ok(b),
        Err(e) if crate::smlib_boolean::stopped(&e) => Err(e),
        // Deliberate: what can't be made that way stays as SMLib made it.
        Ok(None) | Err(_) => Ok(made),
    }
}

/// The faces beside `body`'s concave edge at `pick` that hold the whole contact line and on which a
/// countersink opens whose cone runs on past its mouth in `made`, the edge's blend, with `body`'s
/// record and the edge. `Ok(None)` where there are none.
fn mouths_run_on(body: &Body, pick: Vec3, contact: Reaches, made: &Body) -> Result<Option<(Vec<solidcore_ops::CarriedFace>, Faces, usize)>> {
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    let failed = |err| crate::body::ops_failure("reading the countersinks beside the blend", err);
    if !solidcore_ops::may_have_cones(ops).map_err(failed)? {
        return Ok(None);
    }
    let Ok((picked, _)) = crate::blend_smlib::picked_edges(body, &[pick]) else { return Ok(None) };
    let (&[e], Some(after)) = (picked.as_slice(), made.ops_body()) else { return Ok(None) };
    let found = solidcore_ops::carried_faces_ordered(ops, order, e, contact.reach()).map_err(failed)?;
    let found: Vec<_> = found.iter().filter(|c| !c.squared).filter_map(|c| contact.on(c)).collect();
    if found.is_empty() {
        return Ok(None);
    }
    let found = solidcore_ops::flares_run_on(ops, order, &found, &after.0).map_err(failed)?;
    if found.is_empty() {
        return Ok(None);
    }
    let rec = Faces::of(body)?;
    let steps = CarryOn { body, faces: Some((&rec, e)), beside: None, rolls: false };
    let mut whole = Vec::new();
    for c in found {
        if !solidcore_ops::CarryOnOps::raised(&steps, &c)?.short {
            whole.push(c);
        }
    }
    Ok((!whole.is_empty()).then_some((whole, rec, e)))
}

/// [`concave_overflow_round`]'s steps: where it applies, the kernel's recipe
/// ([`solidcore_ops::carry_on`]) on this body's operations. Where no face builds and the blend with
/// one carried on was refused for a pin or hole it would remove, that refusal: it names what is in
/// the way, which the blend's own first failure may not. `rolls`: whether the blend is a round of
/// radius `reach` ([`concave_rolling_round`]). `past_turn`, `beside`: as for [`concave_overflow_round`].
fn carried_on_round(
    body: &Body,
    pick: Vec3,
    asked: f64,
    (rolls, past_turn, beside, hint_fit, kind): (bool, PastTurn, Beside, Option<f64>, Option<CarriedKind>),
    blend: impl Fn(&Body) -> Result<Body>,
) -> Result<Option<Body>> {
    // Where it applies: one edge picked, a body the kernel holds, and a face to carry on.
    let Ok((picked, _)) = crate::blend_smlib::picked_edges(body, &[pick]) else { return Ok(None) };
    let [e] = picked.as_slice() else { return Ok(None) };
    let e = *e;
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    let reach = if kind == Some(CarriedKind::Chord) {
        solidcore_ops::chord_radius_ordered(ops, order, e, asked).ok().filter(|r| r.is_finite() && *r > 0.0).unwrap_or(asked)
    } else {
        asked
    };
    let curvature = kind == Some(CarriedKind::Curvature);
    let Ok(found) = solidcore_ops::carried_faces_ordered(ops, order, e, reach) else { return Ok(None) };
    if found.is_empty() {
        return Ok(None);
    }
    let rec = Faces::of(body)?;
    // the blend of the edge on a body the recipe made, with what each of its faces came from
    let blend = |carried: &Traced| carried.blended(&[pick], &[e], &blend);
    // A face that ends before the round does, with a hole in it or beside it: the round as it is
    // without the hole, less the hole (solidcraft#39498). Where SMLib refuses it without the hole too, at
    // a face that ends in a thin wedge, the ball rolls on that end (solidcraft#41855).
    let mut keep_found = found;
    if rolls {
        let lost = std::cell::Cell::new(None);
        let bosses = (beside != Beside::Unread).then_some(BossesBeside { edge: e, reach, lost: &lost });
        let steps = CarryOn { body, faces: Some((&rec, e)), beside: bosses, rolls: true };
        // `blend_over_holes` takes any error of the blend for a refusal: work that was stopped is kept here.
        let stop = std::cell::Cell::new(None);
        let over_closed = |closed: &Traced| {
            blend(closed).or_else(|refused| match rolled_over_closed(&steps, closed, (pick, reach)) {
                Ok(rolled) => rolled.ok_or(refused),
                Err(stopped) => {
                    stop.set(Some(stopped));
                    Err(refused)
                }
            })
        };
        let over_holes = solidcore_ops::blend_over_holes(&steps, &Traced::asked(body), &keep_found, body.size(), over_closed);
        if let Some(stopped) = stop.take() {
            return Err(stopped);
        }
        match over_holes {
            Ok(solidcore_ops::OverHoles::Built(c)) => {
                record_cut_off_round(c.cut_off_ratio, hint_fit, asked, curvature);
                return Ok(Some(carried_over_body(c, body, e)));
            }
            Ok(solidcore_ops::OverHoles::Refused) => return lost.take().map_or(Ok(None), |lost| Err(feature_lost(lost))),
            Ok(solidcore_ops::OverHoles::No) => {}
            Err(f) => return Err(carried_on_failure(failed_step(f))),
        }
        // Try faces that hold the round without cutting it off square into a flat ledge first (so
        // carrying a split floor lets the round roll over a low wall), and fall back to
        // `wholly_past_ledge` faces (e.g. a low rib on a split floor where the rolled round stops
        // before the slot, or a curved/notched top #39163); `carry_on` rejects any straight-ledge
        // face whose outline actually clips the built round (#41569).
        let (mut no_ledge, mut past_ledge) = (Vec::with_capacity(keep_found.len()), Vec::new());
        for c in keep_found {
            if c.other.is_some() && c.turn.is_none() && c.other_turns.is_none() && solidcore_ops::CarryOnOps::raised(&steps, &c)?.wholly_past_ledge {
                past_ledge.push(c);
                continue;
            }
            no_ledge.push(c);
        }
        no_ledge.extend(past_ledge);
        keep_found = no_ledge;
    }
    if !rolls {
        return carried_on_found(body, (&keep_found, &rec, e), (reach, asked, past_turn, beside, rolls, hint_fit, curvature), blend);
    }
    let measured = |err| crate::body::ops_failure("measuring the ends of the two faces", err);
    // A ball that needs the ends of both faces: the face to carry on is the one that leaves no ledge,
    // and with none nothing is built with a face carried on (solidcraft#43591).
    let mut keep_found = solidcore_ops::carried_without_ledge(ops, order, e, reach, keep_found).map_err(measured)?;
    // A face the ball never touches, since it ends before that along all of the edge: carried on, it
    // leaves a ledge at its end too, so the round is not taken from there. The ball rolls on that end
    // (solidcraft#41855).
    let short = solidcore_ops::past_sharp_ends_ordered(ops, order, e, reach).map_err(measured)?;
    if let Some(b) = rolled_on_end(body, &rec, e, short.iter().filter(|s| !s.both))? {
        return Ok(Some(b));
    }
    let ledged = |c: &solidcore_ops::CarriedFace| short.iter().any(|s| !s.both && s.face == c.face);
    if keep_found.iter().any(ledged) {
        // Built all the same, for what stands in its way: where the round is refused for a boss or a hole
        // beside the edge, that refusal stands, and none is made on the other face instead
        // (solidcraft#38840). A body from here is not the round, or is made again below.
        not_noting_cut_off_rounds(|| {
            carried_on_found(body, (&keep_found, &rec, e), (reach, asked, past_turn, beside, rolls, None, curvature), blend)
        })?;
        keep_found.retain(|c| !ledged(c));
    }
    if !keep_found.is_empty()
        && let Some(b) = carried_on_found(body, (&keep_found, &rec, e), (reach, asked, past_turn, beside, rolls, hint_fit, curvature), blend)?
    {
        return Ok(Some(b));
    }
    rolled_on_end(body, &rec, e, short.iter().filter(|s| s.both))
}

/// `body` with the round of its edge `e` whose ball rolls on the sharp edge one of the faces `short` ends
/// in ([`solidcore_ops::roll_on_end`]), the first that builds. `Ok(None)` where none does.
fn rolled_on_end<'a>(body: &Body, rec: &Faces, e: usize, short: impl Iterator<Item = &'a solidcore_ops::ShortFace>) -> Result<Option<Body>> {
    let steps = CarryOn { body, faces: Some((rec, e)), beside: None, rolls: true };
    for round in short.filter_map(|s| s.round.as_ref()) {
        match solidcore_ops::roll_on_end(&steps, &Traced::asked(body), round) {
            Ok(Some(c)) => return Ok(Some(carried_over_body(c, body, e))),
            Ok(None) => {}
            // Deliberate: a round that can't be joined is no answer, and the blend's own refusal stands.
            Err(f) => only_stopped(step_error(f))?,
        }
    }
    Ok(None)
}

/// Passes `e` on where it says that the work was stopped. Any other error is a round that can't be made.
fn only_stopped(e: KernelError) -> Result<()> {
    if crate::smlib_boolean::stopped(&e) { Err(e) } else { Ok(()) }
}

/// What a failed step of the kernel's recipe says, as it was said: [`carried_on_failure`]'s words would
/// hide work that was stopped.
fn step_error(f: solidcore_ops::StepFailure<KernelError>) -> KernelError {
    let (_, why, cause) = failed_step(f);
    cause.unwrap_or(KernelError::Failed(why))
}

/// `closed`, the body the blend was asked on with the holes beside its edge closed, with the round of
/// `reach` of the edge at `pick` whose ball rolls on the sharp edge a face too low for it ends in
/// ([`solidcore_ops::roll_on_end`]), where SMLib refuses the round (solidcraft#41855). `None` where that is
/// not certainly the round asked for, and where it can't be joined: SMLib's refusal stands then. An error
/// only where the work was stopped.
fn rolled_over_closed(steps: &CarryOn<'_>, closed: &Traced, (pick, reach): (Vec3, f64)) -> Result<Option<Traced>> {
    let picked = match crate::blend_smlib::picked_edges(&closed.body, &[pick]) {
        Ok((picked, _)) => picked,
        Err(e) => return only_stopped(e).map(|()| None),
    };
    let [e] = picked.as_slice() else { return Ok(None) };
    let Some(form) = closed.body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    let short = match solidcore_ops::past_sharp_ends_ordered(ops, order, *e, reach) {
        Ok(short) => short,
        Err(e) => return only_stopped(crate::body::ops_failure("measuring the ends of the two faces", e)).map(|()| None),
    };
    let Some(round) = short.iter().filter(|s| !s.both).find_map(|s| s.round) else { return Ok(None) };
    match solidcore_ops::roll_on_end(steps, closed, &round) {
        Ok(made) => Ok(made.map(|made| made.body)),
        Err(f) => only_stopped(step_error(f)).map(|()| None),
    }
}

thread_local! {
    /// How often [`carried_on_found`] found no blend on this thread past the end of a face that turns
    /// back smoothly there ([`solidcore_ops::CarriedFace::turn`]).
    static STOPPED_PAST_TURNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The blend of `edges` that `blend` makes of `body`, `what` in words, and where it is refused with a
/// hole beside its edge in the way, a refusal that says so (#42428). Only where the blend runs past the
/// end of a face that turns back smoothly there ([`STOPPED_PAST_TURNS`]): it is built only with nothing
/// in its way, and the refusal then names the largest size under the hole, or none, though larger ones
/// build. That the hole can be made after the blend is tried, not assumed: the body with the holes near
/// its edge closed is blended once. Where that builds, the refusal names the hole and no size. Where it
/// doesn't, a refusal as too large keeps its words but for the size, which may be the one under the hole,
/// and any other says that the blend doesn't build at this size. Not asked in a search for a size, which
/// reads a refusal only for where to look next. `reach`: the blend's radius or larger distance.
///
/// A refusal that names no hole is given to `sized`, which may say a size after its words ([`naming_a_size`]).
pub(crate) fn or_hole_named<T>(
    body: &Body,
    edges: &[Vec3],
    (what, reach): (&str, f64),
    blend: impl Fn(&Body) -> Result<T>,
    sized: impl FnOnce(KernelError) -> KernelError,
) -> Result<T> {
    let stopped = || STOPPED_PAST_TURNS.with(std::cell::Cell::get);
    let counted = stopped();
    let e = match blend(body) {
        Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) => e,
        out => return out,
    };
    if stopped() == counted || solidcore_ops::estimated_sizes() || solidcore_ops::session::tries_sizes() || cancelled() {
        return Err(sized(e));
    }
    // the proofs may build the blend, or the one without the holes, where the fast run does not
    if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
        crate::rigor::worded_by_rigor();
        if crate::rigor::certified_retry_follows() {
            return Err(e);
        }
    }
    let code = crate::failure::code_for(&e);
    // Deliberate: where the holes can't be read, the refusal is the one it was.
    let holes = holes_near(body, edges, reach).unwrap_or_default();
    let Some([x, y, z]) = holes.first().map(|hole| hole.at) else {
        return Err(sized(crate::failure::remember(e, code)));
    };
    let builds = builds_without(body, &holes, blend).is_ok();
    if cancelled() {
        return Err(crate::watch::cancelled_error("blend"));
    }
    let (at, count) = (format!("({x:.3}, {y:.3}, {z:.3})"), holes.len());
    let why = match (builds, count) {
        (true, 1) => format!("the hole at {at} is in the way of the {what}, which builds without it: make the hole after the {what}"),
        (true, _) => format!(
            "a hole is in the way of the {what}, which builds without the {count} holes near its edge, the first at {at}: make them after the {what}"
        ),
        (false, _) => match e {
            KernelError::TooLarge(why) => {
                let why = without_fit_note(&why);
                why.split_once("; the geometry limits the ").map_or(why.as_str(), |(cause, _)| cause).to_owned()
            }
            _ => format!("the {what} does not build at this size beside the hole at {at}"),
        },
    };
    Err(crate::failure::remember(KernelError::Failed(why), code))
}

/// `e`, the refusal of a round of `asked` mm that names no size, with a smaller one that builds said
/// after its words (#10843). The refusal is `main`'s, in its words and after every way the round has:
/// only once it stands is `sized`, the plain round of a size, asked where it stays on its faces, its
/// failures given that size ([`solidcore_ops::with_failures_sized`]), and the size is said only where
/// `build`, the round as it is made for a caller, builds there and at none of a few sizes above it. A
/// size far under one that builds misleads (#36093 review: 0.066 mm was named for a blend that builds
/// at 0.99). `size`: what the size is, in words.
///
/// Not asked in a search for a size, which reads a refusal only for where to look next, nor for a round
/// reduced to fit, which is searched for its size.
pub(crate) fn naming_a_size(
    e: KernelError,
    (size, asked): (&str, f64),
    sized: impl Fn(f64) -> Result<()>,
    build: impl Fn(f64) -> Result<()>,
) -> KernelError {
    use crate::rigor::{Rigor, certified_retry_follows, certified_retry_is_due, retry_follows, rigor, within_retry, worded_by_rigor};
    let words = match &e {
        KernelError::TooLarge(why) => Some(why.clone()).filter(|why| named_fit(why).is_none() && !why.contains("; the geometry limits the ")),
        KernelError::Failed(_) | KernelError::Wrapper { .. } => e.failed_words(),
        _ => None,
    };
    let Some(words) = words else { return e };
    let searching = solidcore_ops::estimated_sizes() || solidcore_ops::searched_sizes() || solidcore_ops::session::tries_sizes();
    let code = crate::failure::code_for(&e);
    if searching || cancelled() || code.as_ref().is_some_and(crate::failure::round_loses_a_feature) {
        return e;
    }
    // A failure of the fast run is not the last word: the proofs may build the round. But for one too
    // large, and one whose corner's edges could not be computed: the evaluation reports those as the
    // fast run has them, since the proofs build none and can take minutes over one. They are searched
    // here, and only where no certified run is due for another reason, which searches then.
    let final_as_it_is = matches!(e, KernelError::TooLarge(_)) || code.as_ref().is_some_and(crate::failure::corner_edges_not_computed);
    if !final_as_it_is && rigor() == Rigor::Fast {
        worded_by_rigor();
        if certified_retry_follows() {
            return e;
        }
    }
    if certified_retry_is_due() {
        return e;
    }
    if crate::rigor::sizes_left_to_a_later_run() {
        return e;
    }
    // Not traced: a problem report's kernel case is the round that was refused, the last call of the
    // trace that failed.
    // What a round of another size leaves to a certified run is not this refusal's ([`within_retry`]).
    let search = || {
        let found = within_retry(retry_follows(), || crate::watch::under_stop(|| size_that_builds(asked, sized, build))).0;
        #[cfg(test)]
        SEARCH_POLLS.with(|c| c.set(solidcraft_smlib::stop::token().and_then(|t| t.polls()).unwrap_or(0)));
        found
    };
    // On memos of its own, so that what the session worked out before doesn't change the count.
    let counted = || solidcore_ops::session::with_memos_of_its_own(|| solidcraft_smlib::stop::within_polls(size_checks(), search));
    let (found, spent) = solidcraft_smlib::trace::scoped(None, counted);
    #[cfg(test)]
    SEARCHES.with(|s| s.borrow_mut().push(SEARCH_POLLS.with(std::cell::Cell::take)));
    let found = found.filter(|_| !spent);
    if cancelled() {
        return crate::watch::cancelled_error("fillet");
    }
    let Some((at, on_faces)) = found else { return crate::failure::remember(e, code) };
    let note = built_fit_note(size, at);
    let note = if on_faces { on_its_faces(note) } else { note };
    crate::failure::remember(KernelError::TooLarge(format!("{words}; {note}")), code)
}

/// The kernel checks the search for a size a refusal can name may take ([`naming_a_size`]), a count of
/// work and not of time, so that a part's refusal says the same on every machine. Past it the refusal
/// names no size: it can't say that none of the sizes above the one it would name builds.
const SIZE_CHECKS: u64 = 170_000;

/// [`SIZE_CHECKS`], or what a test gives a search instead.
fn size_checks() -> u64 {
    #[cfg(test)]
    if let Some(checks) = SIZE_CHECKS_HERE.with(std::cell::Cell::get) {
        return checks;
    }
    SIZE_CHECKS
}

#[cfg(test)]
thread_local! {
    /// Test-only: the kernel checks a search for a size may take on this thread ([`size_checks`]).
    static SIZE_CHECKS_HERE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// Test-only: the kernel checks the search under way has taken, and those of each search this
    /// thread has ended.
    static SEARCH_POLLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static SEARCHES: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The size [`naming_a_size`] says, and whether the blend only stays on its faces there: the one
/// `sized` names for the refusal of `asked`, or the next of a search's sizes over it where that builds
/// too. `None` where it names none, or one that does not build, or where one of three sizes between it
/// and `asked` builds: it is then not the largest that does.
fn size_that_builds(asked: f64, sized: impl Fn(f64) -> Result<()>, build: impl Fn(f64) -> Result<()>) -> Option<(f64, bool)> {
    // Only a size to try: run without the proofs, which can take seconds here. Each size is then
    // built as the caller builds it. No run follows this one, so it leaves nothing out.
    let estimate = || solidcore_ops::with_estimated_sizes(|| solidcore_ops::with_failures_sized(|| sized(asked)));
    let fast = || crate::rigor::with_rigor(crate::rigor::Rigor::Fast, estimate);
    let Err(KernelError::TooLarge(why)) = crate::rigor::within_retry(false, fast).0 else {
        return None;
    };
    // as the note says it, to six decimals, and never more than was named
    let six = |at: f64| (at * 1e6).floor() / 1e6;
    let named = named_fit(&why).map(six).filter(|at| *at > 0.0 && *at < asked)?;
    let builds =
        |at: f64| !cancelled() && not_noting_cut_off_rounds(|| crate::validation::validating(crate::Validation::EachStep, || build(at)).0).is_ok();
    if !builds(named) {
        return None;
    }
    let next = six(named + solidcore_ops::fit_step(asked));
    let at = if next < asked && builds(next) { next } else { named };
    let half = (at * asked).sqrt();
    let larger_builds = [(at * half).sqrt(), half, (half * asked).sqrt()].into_iter().any(builds);
    (!larger_builds).then(|| (at, stays_on_its_faces_at(&why).is_some()))
}

/// The holes that come out near `edges` ([`solidcore_ops::open_holes_ordered`]).
fn holes_near(body: &Body, edges: &[Vec3], reach: f64) -> Result<Vec<solidcore_ops::OpenHole>> {
    let Some(form) = body.ops_body() else { return Ok(Vec::new()) };
    let (picked, _) = crate::blend_smlib::picked_edges(body, edges)?;
    let (ops, order) = &*form;
    solidcore_ops::open_holes_ordered(ops, order, &picked, reach).map_err(|e| crate::body::ops_failure("blend", e))
}

/// Whether `blend` builds on `body` with `holes` closed, all at once: its failure, or that of closing
/// them.
fn builds_without<T>(body: &Body, holes: &[solidcore_ops::OpenHole], blend: impl Fn(&Body) -> Result<T>) -> Result<()> {
    let mut closed = body.clone();
    for hole in holes {
        // each closing gives the faces other numbers
        let points = hole.faces.iter().map(|&f| body.point_inside_face(f)).collect::<Result<Vec<_>>>()?;
        let faces: Vec<usize> = closed.faces_at_points(&points)?.into_iter().flatten().collect();
        closed = crate::delete_face::delete_faces(&closed, &faces)?;
        if cancelled() {
            return Err(crate::watch::cancelled_error("blend"));
        }
    }
    crate::validation::validating(crate::Validation::EachStep, || blend(&closed)).0.map(drop)
}

thread_local! {
    /// `[largest_that_fits, asked]` of a carried-on round this thread built cut off at a sharp
    /// edge beside its face ([`take_cut_off_round`], solidcraft#43654).
    static CUT_OFF_ROUND: std::cell::Cell<Option<[f64; 2]>> = const { std::cell::Cell::new(None) };
}

/// `[largest, asked]` of a carried-on round this thread built cut off at a sharp edge beside its
/// face, forgetting it. `largest` is the largest size that fits without being cut off (or `0.0`
/// when none was determined), and `asked` is the requested size.
#[must_use]
pub fn take_cut_off_round() -> Option<[f64; 2]> {
    CUT_OFF_ROUND.with(std::cell::Cell::take)
}

/// Run `f`, keeping whatever was noted for [`take_cut_off_round`] before and discarding any note
/// from `f`: for trial builds (such as radius searches) whose result is not kept.
fn not_noting_cut_off_rounds<T>(f: impl FnOnce() -> T) -> T {
    let earlier = take_cut_off_round();
    let made = f();
    CUT_OFF_ROUND.with(|c| c.set(earlier));
    made
}

/// Note a cut-off round whose largest fitting size is `largest` where `asked` was requested,
/// keeping the tightest against its size when several edges in one feature are built.
fn note_cut_off_round(largest: f64, asked: f64) {
    CUT_OFF_ROUND.with(|c| {
        if c.get().is_none_or(|[l, a]| largest * a < l * asked) {
            c.set(Some([largest, asked]));
        }
    });
}

/// The largest size that fits named by SMLib's own `TooLarge` refusal, if any.
fn fit_from_error(e: &KernelError) -> Option<f64> {
    match e {
        KernelError::TooLarge(why) => named_fit(why),
        _ => None,
    }
}

/// Record [`CUT_OFF_ROUND`] when a carried-on round was cut off at a sharp edge beside its face.
///
/// Prefers the geometric ratio `sharp_drop_fit_ratio` (so the named size never exceeds the
/// distance to the sharp edge and scales properly for chord fillets), falling back to SMLib's
/// earlier `TooLarge` hint only when no ratio is available (`ratio == 0.0`). For curvature (G2)
/// rounds, takes the smaller of the two when both are known so the named radius builds cleanly.
fn record_cut_off_round(cut_off_ratio: Option<f64>, hint_fit: Option<f64>, asked: f64, curvature: bool) {
    let Some(ratio) = cut_off_ratio else { return };
    let from_ratio = (ratio.is_finite() && ratio > 0.0 && ratio < 1.0).then_some(asked * ratio);
    let from_hint = hint_fit.filter(|&f| f.is_finite() && f > 0.0 && f < asked);
    let largest = match (from_ratio, from_hint) {
        (Some(r), Some(h)) if curvature => r.min(h),
        (Some(r), _) => r,
        (None, Some(h)) => h,
        (None, None) => 0.0,
    };
    note_cut_off_round(largest, asked);
}

/// The recipe [`solidcore_ops::carry_on`] on `body`'s edge `e` with its carried faces `found`, for a
/// blend of `reach`.
///
/// The slab closes the bores through a tube, open again in the finished body, so a round there may
/// fill a hole in a boss: with [`Beside::Read`] the finished body is read for those, and where it lost
/// one the round is refused (solidcraft#38840).
fn carried_on_found(
    body: &Body,
    (found, rec, e): (&[solidcore_ops::CarriedFace], &Faces, usize),
    (reach, asked_size, past_turn, beside, rolls, hint_fit, curvature): (f64, f64, PastTurn, Beside, bool, Option<f64>, bool),
    blend: impl Fn(&Traced) -> Result<Traced>,
) -> Result<Option<Body>> {
    let asked = Traced::asked(body);
    let lost = std::cell::Cell::new(None);
    let bosses = (beside != Beside::Unread).then_some(BossesBeside { edge: e, reach, lost: &lost });
    let steps = CarryOn { body, faces: Some((rec, e)), beside: bosses, rolls };
    let refused = std::cell::RefCell::new(None);
    let keeping = std::cell::Cell::new(beside == Beside::Unread);
    // whether a face was passed over because the round on it would remove a boss or a hole
    let passed_over = std::cell::Cell::new(false);
    let made = |carried: &Traced| {
        let made = if keeping.get() { blend(carried) } else { solidcore_ops::with_bores_unread(|| blend(carried)) };
        made.inspect_err(|e| {
            let code = crate::failure::code_for(e);
            if code.as_ref().is_some_and(crate::failure::round_loses_a_feature) {
                refused.borrow_mut().get_or_insert_with(|| (e.clone(), code));
                passed_over.set(true);
            }
        })
    };
    // A face passed over for a boss or a hole would have carried the round without it: the next
    // face's round ends elsewhere, so it is no answer.
    let mut carried = solidcore_ops::carry_on(&steps, &asked, found, body.size(), past_turn, made);
    // With the holes left unread the round is made on the face as it is, so it has room there and
    // ends there without the boss: on the face carried on it would end elsewhere. Only one that
    // has no room there either is made once more on the faces carried on, keeping the holes.
    let loses = beside == Beside::Read && lost.get().is_some() && carried.is_ok();
    if loses && !cancelled() && solidcore_ops::with_bores_unread(|| blend(&asked)).is_err() {
        let first = lost.take();
        keeping.set(true);
        passed_over.set(false);
        carried = solidcore_ops::carry_on(&steps, &asked, found, body.size(), past_turn, made);
        // the same holds for a face the round is refused on for what it would remove
        if passed_over.get() || !matches!(carried, Ok(Some(_))) {
            lost.set(lost.get().or(first));
        }
    }
    if found.iter().any(|c| c.turn.is_some()) && !(matches!(carried, Ok(Some(_))) && lost.get().is_none()) {
        STOPPED_PAST_TURNS.with(|n| n.set(n.get().saturating_add(1)));
    }
    match carried {
        Ok(Some(c)) if lost.get().is_none() => {
            record_cut_off_round(c.cut_off_ratio, hint_fit, asked_size, curvature);
            Ok(Some(carried_over_body(c, body, e)))
        }
        Ok(_) => match (refused.into_inner(), lost.take()) {
            (Some((e, code)), _) => Err(crate::failure::remember(e, code)),
            (None, Some(lost)) => Err(feature_lost(lost)),
            (None, None) => Ok(None),
        },
        Err(f) => Err(carried_on_failure(failed_step(f))),
    }
}

/// Whether a refusal of a round of several edges may be a loop round a boss's foot running off
/// its flat face ([`concave_loop_round`]): SMLib sized it as too large (a contact line leaves
/// the face it rolls on). Never a refusal of the input, and not a failure of the operation,
/// whose cause may lie elsewhere (a rollover at a notch beside the foot, which carrying the
/// face on would build over).
fn loop_may_carry(e: &KernelError) -> bool {
    matches!(e, KernelError::TooLarge(_))
}

/// A concave round of a closed loop of edges round a boss standing on a flat face (its foot),
/// whose contact line runs off that face where the face turns away within the round's width (a
/// boss's foot near a block's rounded edge), which SMLib refuses: [`concave_overflow_round`]
/// for a whole loop. The kernel says where it applies and measures the slab
/// ([`solidcore_ops::carried_loop_ordered`]); the face is carried on behind its plane as that
/// slab, the loop rounded on that body, and of the material the round adds, what stands over the
/// plane's faces joined to the body ([`solidcore_ops::carry_on_loop`]). So the round ends where
/// the face ends, carried on square to it. `Ok(None)` where that does not apply or the round
/// fails on the carried-on body too. Its steps are checked as they are built whatever the
/// evaluation checks.
fn concave_loop_round(body: &Body, picks: &[Vec3], reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    crate::validation::validating(crate::Validation::EachStep, || carried_on_loop(body, picks, reach, blend)).0
}

/// [`concave_loop_round`]'s steps: where it applies, the kernel's recipe
/// ([`solidcore_ops::carry_on_loop`]) on this body's operations.
fn carried_on_loop(body: &Body, picks: &[Vec3], reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    if picks.len() < 2 {
        return Ok(None);
    }
    let Ok((at, _)) = crate::blend_smlib::picked_edges(body, picks) else { return Ok(None) };
    // several picks along one edge are that edge once
    let mut picked = at.clone();
    picked.sort_unstable();
    picked.dedup();
    let Some(&first) = picked.first() else { return Ok(None) };
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    let Ok(Some(plan)) = solidcore_ops::carried_loop_ordered(ops, order, &picked, reach) else { return Ok(None) };
    let rec = Faces::of(body)?;
    let steps = CarryOn { body, faces: Some((&rec, first)), beside: None, rolls: false };
    let blend = |carried: &Traced| carried.blended(picks, &at, &blend);
    match solidcore_ops::carry_on_loop(&steps, &Traced::asked(body), &plan, body.size(), blend) {
        Ok(Some(b)) => Ok(Some(over_body_alone(b.body, b.from, body, &picked))),
        Ok(None) => Ok(None),
        Err(f) => Err(carried_on_failure(failed_step(f))),
    }
}

/// A body one of [`CarryOn`]'s steps made, with where its faces and edges came from: a history
/// over the body the blend was asked on (operand 0) and everything the recipe made of its own, its
/// slabs, boxes and prisms, as one operand after it ([`Traced::MADE`]). Each step's own history
/// is over that step's operands alone, so the steps' are composed as they run. `None` where a
/// step reported no history or its lineage cannot be expressed: never a guess.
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

    /// `blend` of the edges `picks` take on this body, which on the asked body are `edges`, one a
    /// pick. An edge the recipe cut again on this body is a new one by its history, but the same
    /// picks take it, so what the blend makes of it is made of the asked body's edge.
    fn blended(&self, picks: &[Vec3], edges: &[usize], blend: impl Fn(&Body) -> Result<Body>) -> Result<Traced> {
        use crate::history::EdgeOrigin;
        let body = blend(&self.body)?;
        let from = body.history().and_then(|h| {
            let mut before = self.from.clone()?;
            let (here, _) = crate::blend_smlib::picked_edges(&self.body, picks).ok()?;
            if here.len() != edges.len() {
                return None;
            }
            for &e in &here {
                before.edges.get_mut(e)?.origins.clear();
            }
            for (&e, &edge) in here.iter().zip(edges) {
                let origin = EdgeOrigin::Edge { operand: 0, edge };
                let origins = &mut before.edges.get_mut(e)?.origins;
                if !origins.contains(&origin) {
                    origins.push(origin);
                }
            }
            crate::boolean_record::composed(h.clone().substituted(0, &before))
        });
        Ok(Traced { body, from })
    }
}

/// The operations [`solidcore_ops::carry_on`] and [`solidcore_ops::fill_past_rim`] run on
/// `body`'s blend: this adapter's own, each recording its history. `faces`: `body`'s faces and
/// the picked edge, for the steps that read them. `beside`: for the check that the result keeps the
/// holes in the bosses beside the edge.
struct CarryOn<'a> {
    body: &'a Body,
    faces: Option<(&'a Faces, usize)>,
    beside: Option<BossesBeside<'a>>,
    rolls: bool,
}

/// The picked edge, how far its round reaches, and the first hole or boss the result lost.
struct BossesBeside<'a> {
    edge: usize,
    reach: f64,
    lost: &'a std::cell::Cell<Option<LostFeature>>,
}

/// A boss or a hole a round lost, and the middle of its rim.
type LostFeature = (solidcore_ops::BandFeatureKind, [f64; 3]);

/// The refusal of a round for the boss or hole it lost, with the code the kernel's own refusal of it
/// has.
fn feature_lost((kind, at): LostFeature) -> KernelError {
    use solidcore_ops::{Error, ErrorClass, FailureCode};
    let code = FailureCode { call: "blend", kind: FailureCode::OPS, operation: "BandFeatureLost", class: ErrorClass::Refusal };
    let error = crate::body::ops_failure("fillet", Error::BandFeatureLost { kind, at });
    crate::failure::remember(error, Some(crate::failure::error_code(code)))
}

impl solidcore_ops::CarryOnOps for CarryOn<'_> {
    type Body = Traced;
    type Error = KernelError;

    fn extrude(&self, plane: &solidcore_record::Plane, regions: &[solidcore_record::Region2], from: f64, to: f64) -> Result<Vec<Traced>> {
        Ok(crate::build::extrude(plane, regions, from, to)?.into_iter().map(Traced::made).collect())
    }

    fn cylinder(&self, base: Vec3, axis: Vec3, radius: f64, height: f64) -> Result<Traced> {
        crate::build::cylinder(base, axis, radius, height).map(Traced::made)
    }

    fn box_solid(&self, min: Vec3, max: Vec3) -> Result<Traced> {
        crate::box_solid(min, max).map(Traced::made)
    }

    fn boolean(&self, a: &Traced, b: &Traced, op: solidcore_ops::CarryOnBool) -> Result<Option<Traced>> {
        let op = match op {
            solidcore_ops::CarryOnBool::Union => crate::BoolOp::Union,
            solidcore_ops::CarryOnBool::Cut => crate::BoolOp::Cut,
            solidcore_ops::CarryOnBool::Intersect => crate::BoolOp::Intersect,
        };
        Ok(crate::boolean(&a.body, &b.body, op)?.map(|body| {
            let from = match (body.history(), &a.from, &b.from) {
                (Some(h), Some(a), Some(b)) => crate::boolean_record::composed(h.clone().over(&[a, b])),
                _ => None,
            };
            Traced { body, from }
        }))
    }

    fn closing(&self, lids: &[solidcore_ops::Lids], close: impl FnOnce() -> Result<Option<Traced>>) -> Result<Option<Traced>> {
        let known = self.body.known.lock().ok();
        let before = known.and_then(|k| k.unclosed.iter().find(|(tried, _)| tried == lids).map(|(_, e)| e.clone()));
        if let Some(e) = before {
            return Err(e);
        }
        close().inspect_err(|e| {
            if !crate::smlib_boolean::stopped(e)
                && let Ok(mut known) = self.body.known.lock()
            {
                known.unclosed.push((lids.to_vec(), e.clone()));
            }
        })
    }

    fn raised(&self, c: &solidcore_ops::CarriedFace) -> Result<solidcore_ops::Raised> {
        let (_, picked) = self.faces.ok_or_else(|| KernelError::Invalid("no faces to take a sheet of".into()))?;
        let raised = match self.body.ops_body() {
            Some(form) => solidcore_ops::raised_ordered(&form.0, &form.1, c, picked),
            None => Ok(solidcore_ops::Raised::default()),
        };
        match raised {
            Ok(mut raised) => {
                if !self.rolls {
                    raised.straight_ledge_edge = false;
                }
                Ok(raised)
            }
            Err(solidcore_ops::Error::Cancelled) => Err(crate::watch::cancelled_error("blend")),
            Err(e @ (solidcore_ops::Error::Reentered | solidcore_ops::Error::OutOfFuel { .. })) => {
                Err(crate::body::ops_failure("taking the flat face's sheet", e))
            }
            // Deliberate: where what stands on the face cannot be read, the face's own outline, as
            // it is.
            Err(_) => Ok(solidcore_ops::Raised::default()),
        }
    }

    fn face_sheet(&self, c: &solidcore_ops::CarriedFace) -> Result<(Traced, solidcore_ops::Raised)> {
        let (rec, _) = self.faces.ok_or_else(|| KernelError::Invalid("no faces to take a sheet of".into()))?;
        let raised = self.raised(c)?;
        // the face itself and the pieces of it a split left, by their indices, for one sheet
        let picked: Vec<(usize, bool)> =
            if raised.faces.is_empty() { vec![(c.face, false)] } else { raised.faces.iter().map(|&f| (f, false)).collect() };
        if raised.rims.is_empty() {
            return Ok((Traced::made(crate::surfaces::taken(self.body, &rec.rec, &picked)?), raised));
        }
        let mut whole = Brep::clone(&rec.rec);
        for &(face, _) in &picked {
            if let Some(f) = whole.faces.get_mut(face) {
                f.loops.retain(|l| match l {
                    solidcore_record::brep::Loop::Edges { edges } => !edges.iter().any(|u| raised.rims.contains(&(u.edge as usize))),
                    solidcore_record::brep::Loop::Vertex { .. } => true,
                });
            }
        }
        Ok((Traced::made(crate::surfaces::taken(self.body, &whole, &picked)?), raised))
    }

    fn pieces(&self, b: &Traced) -> Result<Vec<Traced>> {
        // Only ever cut away, so where their faces came from is not worked out.
        Ok(b.body.lumps()?.into_iter().map(|body| Traced { body, from: None }).collect())
    }

    fn faces_sheet(&self, faces: &[usize]) -> Result<Traced> {
        let (rec, _) = self.faces.ok_or_else(|| KernelError::Invalid("no faces to take a sheet of".into()))?;
        // the faces themselves, by their indices, for one sheet
        let picked: Vec<(usize, bool)> = faces.iter().map(|&f| (f, false)).collect();
        crate::surfaces::taken(self.body, &rec.rec, &picked).map(Traced::made)
    }

    fn thicken_both_sides(&self, sheet: &Traced, thickness: f64) -> Result<Traced> {
        // A foot as wide as the flat face parts it into pieces that meet only at the points it
        // touches. Thicken takes such a sheet (#40594), but beyond those points the blend rolls over
        // the faces beside the flat one, which the pieces' walls don't hold (#42380).
        if let Some(v) = solidcore_ops::record_check::parts_meeting_at_a_vertex(sheet.body.record()) {
            let at = sheet.body.record().vertices.get(v as usize).map(|v| v.point);
            return Err(KernelError::Failed(match at {
                Some([x, y, z]) => format!(
                    "the flat face beside the edge ends at ({}, {}, {}) mm, where the edge touches its rim",
                    trimmed_mm(x),
                    trimmed_mm(y),
                    trimmed_mm(z)
                ),
                None => "the flat face beside the edge ends where the edge touches its rim".into(),
            }));
        }
        crate::thicken(&sheet.body, thickness, true).map(Traced::made)
    }

    fn exact_bounds(&self, b: &Traced) -> Result<solidcraft_geom::Aabb3> {
        b.body.exact_bounds()
    }

    fn volume(&self, b: &Traced) -> Result<f64> {
        crate::measure(&b.body).map(|m| m.volume)
    }

    fn closed(&self, b: Traced) -> Result<Traced> {
        Ok(Traced { body: closed(self.body, b.body)?, from: b.from })
    }

    fn rolled_off_other_face(&self, c: &solidcore_ops::CarriedFace, carried: &Traced, rounded: &Traced) -> Result<bool> {
        let Some((rec, e)) = self.faces else { return Ok(false) };
        rolled_off_other_face(self.body, rec, e, c.face, &carried.body, &rounded.body, c.along)
    }

    fn keeps_features(&self, joined: &Traced) -> Result<bool> {
        let (Some(beside), Some(before), Some(after)) = (&self.beside, self.body.ops_body(), joined.body.ops_body()) else { return Ok(true) };
        let lost = solidcore_ops::lost_beside(&before.0, &before.1, beside.edge, beside.reach, &after.0)
            .map_err(|err| crate::body::ops_failure("checking the holes in the bosses beside the edge", err))?;
        if beside.lost.get().is_none() {
            beside.lost.set(lost);
        }
        Ok(lost.is_none())
    }

    fn carried_face_survives(&self, c: &solidcore_ops::CarriedFace, joined: &Traced, history: bool) -> Result<bool> {
        if history {
            let Some(h) = joined.body.history() else { return Ok(false) };
            if h.faces.iter().any(|f| f.origins.contains(&crate::history::FaceOrigin::Face { operand: 0, face: c.face })) {
                return Ok(true);
            }
            let raised = solidcore_ops::CarryOnOps::raised(self, c)?;
            return Ok(h
                .faces
                .iter()
                .any(|f| raised.faces.iter().any(|&face| f.origins.contains(&crate::history::FaceOrigin::Face { operand: 0, face }))));
        }
        let what = "checking the carried face";
        let jform = joined.body.ops_body_result(what, || KernelError::Invalid("a mesh body has no faces".into()))?;
        solidcore_ops::plane_face_survives(&jform.0, c.origin, c.along, c.across).map_err(|err| crate::body::ops_failure(what, err))
    }
}

/// A failed step of the kernel's carried-on recipe as this adapter words it: what the step
/// does, why (a failed call's own words without its fit note), and the failed call.
fn failed_step(f: solidcore_ops::StepFailure<KernelError>) -> FailedStep {
    let because = |cause: KernelError| -> FailedStep {
        let why = without_fit_note(&cause.failed_words().unwrap_or_else(|| cause.to_string()));
        (f.what, why, Some(cause))
    };
    match f.cause {
        solidcore_ops::StepCause::Failed(cause) => because(cause),
        solidcore_ops::StepCause::Kernel(err) => because(KernelError::Failed(err.to_string())),
        solidcore_ops::StepCause::Nothing => (f.what, "it gave no body".to_owned(), None),
        solidcore_ops::StepCause::AddsNone => (f.what, "it adds none".to_owned(), None),
    }
}

/// A concave chamfer of the edges `picks` select (one chain sharing a floor) whose leg along
/// the walls would stand proud of the outside surface past the walls' rims, which SMLib refuses
/// as larger than the walls (#2695): `blend` of the edges on the body with the walls carried on
/// past their rims, of what it adds, what lies inside the outside surface, joined to the body.
/// So the outside surface grows over the groove up to the chamfer, the walls it covers are
/// gone, and no new face appears. A chamfer that removes material is never this: past a rim it
/// builds as if the faces went on (the owner's ruling of 2026-10-30, d7). `reach`: the
/// chamfer's larger distance.
///
/// The kernel says where that applies and measures it
/// ([`solidcore_ops::fill_past_rim_ordered`]: walls ruled along one direction, as an extruded
/// cut's are, a floor and an outside surface each a plane or a cylinder holding the material).
/// The walls are carried on by filling the groove, joining on the box past the outside surface
/// (cut back to any plane the floor meets past the chain's ends) and cutting the groove again
/// as one column down to the floor, so that each wall is one face from the floor up. This only
/// sequences the operations. `Ok(None)` where it does not apply, or where the chamfer fails on
/// the body with the walls carried on: the caller keeps SMLib's refusal. Where the chamfer
/// builds there but a later step fails, [`KernelError::Failed`] naming that step and why. Its
/// history over `body` is its steps' composed ([`Traced`]). Its steps are checked as they are
/// built whatever the evaluation checks.
fn filled_past_rim(body: &Body, picks: &[Vec3], reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    crate::validation::validating(crate::Validation::EachStep, || filled_past_rim_steps(body, picks, reach, blend)).0
}

/// The failure of a concave chamfer carried on past its walls' rims, at the step `what`, for
/// `why`.
fn filled_past_rim_failure((what, why, _): FailedStep) -> KernelError {
    KernelError::Failed(format!(
        "the chamfer fills past the rims of the walls beside its edges, and building it clipped at the outside surface failed {what}: {why}"
    ))
}

/// [`filled_past_rim`]'s steps: where it applies, the kernel's recipe
/// ([`solidcore_ops::fill_past_rim`]) on this body's operations.
fn filled_past_rim_steps(body: &Body, picks: &[Vec3], reach: f64, blend: impl Fn(&Body) -> Result<Body>) -> Result<Option<Body>> {
    let Ok((picked, _)) = crate::blend_smlib::picked_edges(body, picks) else { return Ok(None) };
    if picked.is_empty() {
        return Ok(None);
    }
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    let plan = solidcore_ops::fill_past_rim_ordered(ops, order, &picked, reach);
    let Ok(Some(plan)) = plan else { return Ok(None) };
    let steps = CarryOn { body, faces: None, beside: None, rolls: false };
    let blend = |carried: &Traced| carried.blended(picks, &picked, &blend);
    solidcore_ops::fill_past_rim(&steps, &Traced::asked(body), &plan, blend)
        .map(|joined| joined.map(|b| over_body_alone(b.body, b.from, body, &picked)))
        .map_err(|f| filled_past_rim_failure(failed_step(f)))
}

/// What a refusal of a setback too short for its corner says before the least that builds (in
/// mm): SMLib certifies the corner's fill convex only from that setback on ([`fillet_setback`]).
pub use solidcraft_kernel_api::op_values::SETBACK_AT_LEAST;

/// [`fillet`] with corner setbacks: each `(at, distance)` sets back the corner at the vertex
/// nearest `at`, a vertex where every edge is rounded, so its patch starts `distance` along
/// each of its edges from the vertex (one distance for all of a corner's edges: SMLib keeps one
/// per corner). The rounds run whole up to their sections there, and the patch between them
/// meets each face in a curve from one round's contact line to the next. The distance must reach
/// past where the rounds would meet without it (past the radius at a square corner); a corner
/// where some edge is not rounded is refused as not supported, a setback as long as an edge at
/// its corner as too large.
pub fn fillet_setback(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "fillet_setback");
    body.require_brep("fillet")?;
    crate::blend_smlib::fillet_setback(body, edges, radius, setbacks).and_then(|b| closed(body, b))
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
    match history.check_counts((joined.face_count(), joined.edge_count()), &crate::record::counts(&[body])) {
        Ok(()) => joined.clone().with_history_counts(history, &crate::record::counts(&[body])).unwrap_or_else(|_| joined.without_history()),
        Err(_) => joined.without_history(),
    }
}

/// What [`solidcore_ops::carry_on`] or [`solidcore_ops::blend_over_holes`] made of `body`'s edge
/// `edge`, with its history over `body` alone. The union of the body and the added material says it
/// in one step; the fallback route's last step has no body operand, so there it is the steps'
/// composed.
fn carried_over_body(c: solidcore_ops::Carried<Traced>, body: &Body, edge: usize) -> Body {
    let from = if c.history { c.body.body.history().cloned() } else { c.body.from };
    over_body_alone(c.body.body, from, body, &[edge])
}

/// The least setback the corner at the vertex nearest `at` takes with rounds of `radius` on
/// every edge there: where the rounds' contact lines meet along its edges, the farthest from
/// it, as solidcore names it refusing a setback short of that. A setback must be more than
/// this, or [`fillet_setback`] and [`fillet_g2_corners`] refuse it (a longer one may still be
/// too short for the corner's fill, which their refusal names). `None` where no vertex is near
/// `at`, at a vertex with fewer than three edges, and where solidcore names none.
pub fn fillet_least_setback(body: &Body, at: Vec3, radius: f64) -> Result<Option<f64>> {
    body.require_brep("fillet")?;
    let faces = Faces::of(body)?;
    let Some(v) = corner_vertex(body, &faces, at) else { return Ok(None) };
    let Some(corner) = faces.point(v) else { return Ok(None) };
    let at_corner: Vec<usize> =
        (0..faces.rec.edges.len()).filter(|e| faces.rec.edges.get(*e).is_some_and(|x| !x.uses.is_empty() && x.vertices.contains(&v))).collect();
    if at_corner.len() < 3 {
        return Ok(None);
    }
    let mut picks = Vec::with_capacity(at_corner.len());
    for e in at_corner {
        let Some(p) = crate::curvature_comb::edge_middle(body, e)? else { return Ok(None) };
        picks.push(p);
    }
    crate::blend_smlib::least_setback(body, &picks, radius, corner)
}

/// The vertex a setback at `at` names: the nearest, within the reach the setbacks take.
fn corner_vertex(body: &Body, faces: &Faces, at: Vec3) -> Option<u32> {
    let reach = body.size() * 0.05 + 1e-3;
    (0..faces.rec.vertices.len())
        .filter_map(|v| u32::try_from(v).ok())
        .filter_map(|v| faces.point(v).map(|p| (p.dist(at), v)))
        .filter(|(d, _)| *d <= reach)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, v)| v)
}

/// [`fillet`] whose corners where three or more rounded edges meet are G2 patches
/// ([`crate::corner_g2`]): each such corner is set back, `setbacks` naming a corner by a point at
/// its vertex and the distance its patch starts along each edge there (the others take
/// [`crate::DEFAULT_SETBACK_FACTOR`] times the radius), SMLib leaves it open, and a patch that
/// meets the rounds and the faces round it to the second order fills it. The faces are sewn
/// into one solid, convex corners and concave ones alike. Without such a corner this is
/// [`fillet`]. Refused: a corner where an edge is not rounded, or whose edges are not all of one
/// convexity (SMLib sets back only corners where all are rounded, alike), a setback that does not reach past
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
/// meet are G2: each is set back as [`fillet_g2_corners`] sets it back and filled by solidcore's
/// setback corner, whose fill for these sections meets the rounds, the faces and its own parts to
/// the second order, its conditions met exactly ([`crate::blend_smlib::fillet_g2_setback`]).
/// Where solidcore builds no such fill, the hole is filled with the patch [`fillet_g2_corners`]
/// fits. [`fillet_g2`] alone chooses its own corners, G2 only where it sets one back. Without
/// such a corner this is [`fillet_g2`]. Refused as [`fillet_g2_corners`] is, except that a
/// corner of mixed convexity can build: solidcore sets one back for its order-2 fill (a saddle).
/// solidcore's result is taken only where every seam at its set-back corners is shown G2
/// (`set_back_corners_are_g2`).
pub fn fillet_g2_with_g2_corners(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    fillet_g2_with_g2_corners_removing(body, edges, radius, setbacks).map(|(b, _)| b)
}

/// [`fillet_g2_with_g2_corners`], with the picks whose edges are gone, as
/// [`fillet_g2_corners_removing`] gives them.
pub fn fillet_g2_with_g2_corners_removing(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<(Body, Vec<Vec3>)> {
    g2_corners(body, edges, radius, setbacks, true)
}

/// [`fillet_g2_corners`] (circular sections) or [`fillet_g2_with_g2_corners`] (`curvature`).
fn g2_corners(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)], curvature: bool) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet_g2_corners");
    let checked = || crate::checks::fillet_g2_corners(radius);
    body.require_brep("fillet")?;
    checked()?;
    let (picked, _) = crate::blend_smlib::picked_edges(body, edges)?;
    let rec = body.record();
    let picked: BTreeSet<usize> = picked.into_iter().collect();
    // Each vertex's edges (a closed edge's one vertex once).
    let mut at: std::collections::BTreeMap<u32, BTreeSet<usize>> = std::collections::BTreeMap::new();
    for (i, e) in rec.edges.iter().enumerate() {
        if e.uses.is_empty() {
            continue;
        }
        for v in e.vertices {
            at.entry(v).or_default().insert(i);
        }
    }
    let point = |v: u32| rec.vertices.get(v as usize).map(|x| v3(x.point));
    let mut corners: Vec<Vec3> = Vec::new();
    for (v, around) in &at {
        let rounded = around.iter().filter(|e| picked.contains(e)).count();
        if rounded < 3 {
            continue;
        }
        let p = point(*v).ok_or_else(|| KernelError::Failed("fillet: a vertex reference".into()))?;
        if rounded < around.len() {
            return Err(unsupported(&format!(
                "a G2 corner at ({:.3}, {:.3}, {:.3}) where an edge is not rounded (the corner is set back, and SMLib sets back only a corner where every edge is)",
                p.x, p.y, p.z
            )));
        }
        corners.push(p);
    }
    if corners.is_empty() {
        if curvature {
            return fillet_g2_removing(body, edges, radius);
        }
        // [`fillet`], keeping what it dropped.
        let (b, gone) = crate::blend_smlib::fillet_removing(body, edges, radius, FilletTurn::Mitre)?;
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
            })?;
        if let Some(slot) = distance.get_mut(k) {
            *slot = *d;
        }
    }
    let set_back: Vec<(Vec3, f64)> = corners.iter().copied().zip(distance).collect();
    // Curvature-continuous sections: solidcore's own setback corner fills each hole G2 to the
    // rounds, the faces and its own parts, its conditions met exactly (the setback split,
    // solidcore#2310, tangency-labs/smlib#104), where the patch fitted below meets curvature
    // only as closely as a least-squares fit comes. Where solidcore builds no such fill, the
    // fitted patch is tried as before. A cancel is passed on at once, never read as solidcore's
    // answer. Any other stop is the attempt's own call out of its fuel: each ops call fills a
    // tank of its own (`solidcore_ops::fuel`, a tank per session call), so the attempt spends
    // none of the patch's, and the patch is tried as main tries it.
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
            Err(stopped @ KernelError::Stopped(_)) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => return Err(stopped),
            Err(_) if crate::watch::cancelled() => return Err(crate::watch::cancelled_error("fillet")),
            Err(_) => {}
        }
    }
    let open = crate::blend_smlib::fillet_setback_open(body, edges, radius, &set_back, curvature)?;
    let mut patches = Vec::with_capacity(open.holes.len());
    for hole in &open.holes {
        let (patch, _) = crate::corner_g2::corner_patch(&open.sheet, hole, radius)?;
        patches.push(patch);
    }
    let mut parts: Vec<&Body> = vec![&open.sheet];
    parts.extend(patches.iter());
    let sewn = crate::stitch(&parts, 0.0)?;
    // The volume's sign by which way the sewn shell faces, not by integrating it: half the
    // time of the whole fillet ([`Body::validity_facing_out`], the same verdict).
    let open_shells = sewn.validity_facing_out();
    if !open_shells.is_empty() {
        return Err(KernelError::Failed(format!("fillet: the G2 corners do not close the body: {}", open_shells.join("; "))));
    }
    let history = corner_history(&sewn, body, &open.sheet, &patches);
    Ok((closed(body, sewn.with_checked_history(history, &crate::record::counts(&[body])))?, Vec::new()))
}

/// solidcore's setback corner for curvature sections ([`g2_corners`]), closed.
fn setback_attempt(body: &Body, edges: &[Vec3], radius: f64, set_back: &[(Vec3, f64)]) -> Result<Body> {
    let attempt = || crate::blend_smlib::fillet_g2_setback(body, edges, radius, set_back).and_then(|b| closed(body, b));
    #[cfg(test)]
    if let Some(fuel) = SETBACK_ATTEMPT_FUEL.with(std::cell::Cell::get) {
        return solidcore_ops::fuel::within(fuel, attempt);
    }
    attempt()
}

#[cfg(test)]
thread_local! {
    /// Test-only: the fuel [`setback_attempt`] alone runs with on this thread, so a test can run
    /// it out of fuel while the patch after it runs with the fuel it has outside.
    pub(crate) static SETBACK_ATTEMPT_FUEL: std::cell::Cell<Option<solidcore_ops::fuel::Fuel>> = const { std::cell::Cell::new(None) };
}

/// Whether every seam at the set-back corners of `made` is curvature-continuous: each edge both
/// of whose ends lie within reach of a corner (its setback cube's half-diagonal, `d·√3`, from
/// the vertex it replaced), sampled, jumps in curvature by at most the G2 corner's own tolerance
/// ([`crate::corner_g2::CURVATURE_SHARE`] / r) at every station. solidcore's setback fill meets its
/// neighbours to the second order exactly (jumps of about 1e-13); a corner solidcore builds some
/// other way where it was asked to set one back (it takes a setback at an N x N corner whose
/// blends it does not set back, curvature sections beside a curved face) is only tangent there,
/// jumping by about 1 / r, and is not taken. A corner with no such edge, or a seam not sampled
/// at every station, is not shown G2 and is not taken either.
fn set_back_corners_are_g2(made: &Body, radius: f64, set_back: &[(Vec3, f64)]) -> bool {
    let Ok(rec) = crate::native::brep_record(made) else { return false };
    let point = |v: u32| rec.vertices.get(v as usize).map(|x| v3(x.point));
    let tol = crate::corner_g2::CURVATURE_SHARE / radius;
    for &(corner, distance) in set_back {
        let reach = distance * 3f64.sqrt() + 1e-6 * made.size().max(1.0);
        let near: Vec<usize> = (0..rec.edges.len())
            .filter(|&e| {
                // A seam between two faces (a periodic face's own seam is no seam to measure).
                rec.edges.get(e).is_some_and(|edge| {
                    matches!(edge.uses.as_slice(), [a, b] if a.face != b.face)
                        && edge.vertices.iter().all(|&v| point(v).is_some_and(|p| p.dist(corner) <= reach))
                })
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

/// The history of the sewn G2-cornered fillet over `[body]`: the sewing's history (over the
/// sheet and the patches) carried through the sheet's (over the body); each patch face made from
/// the edges whose rounds meet at its corner, as SMLib's own corner patch is, each of its edges
/// the sheet's.
fn corner_history(sewn: &Body, body: &Body, sheet: &Body, patches: &[Body]) -> Option<crate::history::History> {
    use crate::history::{EdgeOrigin, FaceOrigin};
    let outer = sewn.history()?.clone();
    let inner = sheet.history()?;
    let mut parts = vec![inner.clone()];
    for patch in patches {
        let own = patch.history()?;
        // The patch's face comes from the rounded edges the sheet's faces beside it come from.
        let mut origins: BTreeSet<FaceOrigin> = BTreeSet::new();
        for e in &own.edges {
            for o in &e.origins {
                let EdgeOrigin::Edge { edge, .. } = o else { continue };
                for f in inner.edges.get(*edge).map(|x| x.faces.as_slice()).unwrap_or_default() {
                    let beside = inner.faces.get(*f).map(|x| x.origins.as_slice()).unwrap_or_default();
                    origins.extend(beside.iter().copied().filter(|g| matches!(g, FaceOrigin::Edge { .. })));
                }
            }
        }
        let mut h = own.clone().substituted(0, inner).ok()?;
        for f in &mut h.faces {
            *f = crate::record::generated(origins.iter().copied().collect());
        }
        parts.push(h);
    }
    let h = outer.over(&parts.iter().collect::<Vec<_>>()).ok()?;
    h.check_counts((sewn.face_count(), sewn.edge_count()), &crate::record::counts(&[body])).ok()?;
    Some(h)
}

/// The step of the radius search: three significant digits of the requested radius.
#[cfg(test)]
fn radius_step(radius: f64) -> f64 {
    solidcore_ops::fit_step(radius)
}

/// The largest radius below `radius` (to three significant digits) at which the fillet of
/// these edges works, with its result; `Ok(None)` when none does. Each candidate is a real fillet
/// of the edges, so the radius returned is one that was built, and one whose body can be measured
/// where one is found; the search runs up to 22 of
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
/// the radius is the largest whose rounds stay on
/// the faces on both sides of their edges, if one builds.
pub fn fillet_max_why(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn, hint: Option<f64>) -> Result<FitSearch> {
    let at = |picks: &[Vec3], r: f64| fillet_turning_removing(body, picks, r, turn);
    fillet_max_why_removing(body, edges, radius, hint, &Tried::new(&at, None)).map(|(search, _)| search)
}

/// Rounds the picks given at one radius: the body, and the picks whose edges a larger, overflowing
/// round removed whole.
pub type RoundAt<'a> = &'a dyn Fn(&[Vec3], f64) -> Result<(Body, Vec<Vec3>)>;

/// Rounds each edge of a reduced fillet at its own radius: the body, and the picks whose edges are
/// gone, `None` from a kernel that does not say.
pub type RoundEach<'a> = &'a dyn Fn(&[f64]) -> Result<(Body, Option<Vec<Vec3>>)>;

/// The kernel's rounds a search builds its candidates with, and how many it may still build.
struct Tried<'a> {
    at: RoundAt<'a>,
    /// `None`: each search has its own budget ([`FIT_CANDIDATES`]) and nothing else.
    left: Option<std::cell::Cell<usize>>,
}

impl<'a> Tried<'a> {
    fn new(at: RoundAt<'a>, most: Option<usize>) -> Self {
        Self { at, left: most.map(std::cell::Cell::new) }
    }

    /// `picks` rounded at `radius`, counted.
    fn round(&self, picks: &[Vec3], radius: f64) -> Result<(Body, Vec<Vec3>)> {
        self.count();
        (self.at)(picks, radius)
    }

    fn count(&self) {
        if let Some(left) = &self.left {
            left.set(left.get().saturating_sub(1));
        }
    }

    /// The most candidates the next search builds.
    fn budget(&self) -> usize {
        self.left.as_ref().map_or(FIT_CANDIDATES, |left| left.get().min(FIT_CANDIDATES))
    }

    /// [`Self::budget`], and how many of those candidates it may blend again for a size
    /// ([`FIT_ASKS`]): none where the rounds are counted. They are another kernel's then, which
    /// gives its failures no size for being asked, and each would be one more than allowed.
    fn tries(&self) -> (usize, usize) {
        (self.budget(), if self.left.is_some() { 0 } else { FIT_ASKS })
    }
}

/// [`fillet_max_why`], with the picks whose edges a larger, overflowing round removed whole at the
/// radius found, each size rounded by `rounds`.
fn fillet_max_why_removing(body: &Body, edges: &[Vec3], radius: f64, hint: Option<f64>, rounds: &Tried<'_>) -> Result<(FitSearch, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet_max");
    // The round before may have been refused because the work was stopped. With no round left to try
    // the search below would not ask, and find that no size fits.
    if crate::watch::cancelled() {
        return Err(search_cancelled());
    }
    // What each size that built removed, where it did: the search keeps the body alone.
    let removed = std::cell::RefCell::new(Vec::new());
    let widths = || widths_beside(body, edges, solidcore_ops::Blend::Round);
    let blend = |r: f64| -> Result<Body> {
        let (rounded, gone) = not_noting_cut_off_rounds(|| rounds.round(edges, r))?;
        if !gone.is_empty() {
            removed.borrow_mut().push((r, gone));
        }
        Ok(rounded)
    };
    let search = attempts::run("app.fit.fillet_max", || -> Result<FitSearch> {
        let widest = largest_that_measures_beside(body, radius, hint, widths, rounds.tries(), blend)?;
        // With no rounds left to try it is not known whether these only cut across: the second search
        // below then tries none, and this body, with its radius, is kept.
        let off = match &widest.found {
            Some((r, rounded)) => {
                leaves_a_sliver(body, rounded)?
                    && (rounds.budget() == 0 || cuts_across(body, edges, rounded, *r, solidcore_ops::fit_step(radius), blend)?)
            }
            None => false,
        };
        if !off {
            return Ok(widest);
        }
        let on_both_sides = |r: f64| {
            let rounded = blend(r)?;
            match contact(body, edges, &rounded)? {
                Some(Contact::BothSides) => Ok(rounded),
                _ => Err(too_large("the round runs off the faces beside its edge")),
            }
        };
        let beside = largest_that_measures_beside(body, radius, hint, Vec::new, rounds.tries(), on_both_sides)?;
        let tried = widest.tried + beside.tried;
        let kept = if beside.found.is_some() { beside } else { widest };
        Ok(FitSearch { tried, ..kept })
    })?;
    // the size found is one the search built, the same number
    let used = search.found.as_ref().map(|(r, _)| r.to_bits());
    let gone = removed.into_inner().into_iter().find(|(r, _): &(f64, Vec<Vec3>)| Some(r.to_bits()) == used);
    Ok((search, gone.map_or_else(Vec::new, |(_, gone)| gone)))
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
    if !crate::checks::blend_size_ok(under) {
        return Ok(false);
    }
    // built as the search builds its candidates
    let smaller = solidcore_ops::with_estimated_sizes(|| crate::validation::validating(crate::Validation::EachStep, || blend(under)).0);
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

/// Where the rounds of `edges` touch `body` in `rounded`, its fillet: read from the fillet's history
/// (a face that comes from no face of the body is a round) and solidcore's exact test of a smooth
/// edge ([`edges_within`]). A round that runs over the far edge of its face onto a face smooth with
/// it touches that one, and one that meets the round of an edge it shares no vertex with touches it
/// (two rounds as wide as half the face between them); the rounds of edges that run on into each
/// other always join smoothly, which says nothing.
///
/// The history does not say which edge a round that took both faces beside it is of (it names
/// another edge, or none): with one edge picked every round is that edge's, with more such a round
/// is on no known side. What is left undecided counts as touching. `None` where it cannot be read.
fn contact(body: &Body, edges: &[Vec3], rounded: &Body) -> Result<Option<Contact>> {
    match read_contact(body, edges, rounded) {
        Err(e) if cancelled() || matches!(e, KernelError::Stopped(_)) => Err(e),
        read => Ok(read.ok().flatten()),
    }
}

/// [`contact`]'s work.
fn read_contact(body: &Body, edges: &[Vec3], rounded: &Body) -> Result<Option<Contact>> {
    use crate::history::FaceOrigin;
    let (was, now) = (Faces::of(body)?, Faces::of(rounded)?);
    let Some(history) = rounded.history().filter(|h| h.faces.len() == now.rec.faces.len()) else { return Ok(None) };
    let picked: BTreeSet<usize> = crate::blend_smlib::picked_edges(body, edges)?.0.into_iter().collect();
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
    let ends = |e: usize| was.rec.edges.get(e).map(|x| x.vertices);
    let apart = |e: usize, f: usize| matches!((ends(e), ends(f)), (Some(a), Some(b)) if e != f && !a.iter().any(|v| b.contains(v)));
    // Each edge of the result beside a round, with the round's edges and what it would touch there.
    let mut beside: Vec<(usize, &BTreeSet<usize>, Option<FaceOrigin>)> = Vec::new();
    for e in 0..now.rec.edges.len() {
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
    let asked: Vec<usize> = beside.iter().map(|(e, ..)| *e).collect::<BTreeSet<_>>().into_iter().collect();
    let smooth: BTreeSet<usize> =
        asked.iter().zip(edges_within(rounded, &asked, TANGENT)?).filter(|(_, s)| *s != Some(false)).map(|(e, _)| *e).collect();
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
    let blend = |d| chamfer(body, edges, d);
    let widths = || widths_beside(body, edges, solidcore_ops::Blend::Chamfer);
    let search = || {
        let blend = |d| solidcore_ops::with_rim_chamfers(solidcore_ops::RimChamfers::Never, || blend(d));
        // no size named: where the faces say about where the largest lies, the search starts there (#38239)
        let near = if hint.is_none() { chamfer_estimate(body, edges) } else { None };
        attempts::run("app.fit.chamfer_max", || match near {
            Some(near) => largest_that_measures_near(body, distance, near, blend),
            None => largest_that_measures_beside(body, distance, hint, widths, (FIT_CANDIDATES, FIT_ASKS), blend),
        })
    };
    // On a post's rim the largest size is known from the rim: it is built at once, without a search
    // (#38749). The search is run only where a refusal named a larger one.
    let confirm = |search| confirmed_fit(search, distance, |d| chamfer_carrying_face(body, edges, d));
    let Some((size, round)) = largest_on_a_rim(distance, blend)? else {
        let plain = search()?;
        // The same chamfer is made at larger sizes past the walls' rims ([`filled_past_rim`]).
        let (past, tried) = largest_past_rim(body, edges, distance, distance, |carried, d| chamfer(carried, edges, d))?;
        let tried = plain.tried + tried;
        return confirm(match past {
            Some((size, made)) if plain.found.as_ref().is_none_or(|(found, _)| size > *found) => {
                FitSearch { found: Some((size, made)), smallest_refused: None, tried }
            }
            _ => FitSearch { tried, ..plain },
        });
    };
    if hint.is_none_or(|hint| hint <= size) {
        return confirm(round);
    }
    let search = search()?;
    let larger = search.found.as_ref().is_some_and(|(found, _)| *found > size);
    confirm(if larger { search } else { round })
}

/// The largest size below `size` at which the concave chamfer of `edges` that is carried on past its
/// walls' rims builds ([`filled_past_rim`]), with its result. The walls are carried on once, far
/// enough for `reach`, how far the chamfer of `size` reaches, and `blend` is searched on that body:
/// what a size adds there and what is kept of it do not depend on how far past the rims the walls go
/// on. A size whose result takes away a face the chamfer does not meet ([`keeps_faces_not_met`])
/// does not fit: it fills a hole or covers a pin beside the edges. Where the largest that builds is
/// such a size, the sizes under it are each built whole and the largest whose result keeps those
/// faces is the answer. `None` where the chamfer is not carried on so, or no size builds. With it
/// how many sizes were tried, whether or not one built.
fn largest_past_rim(
    body: &Body,
    edges: &[Vec3],
    reach: f64,
    size: f64,
    blend: impl Fn(&Body, f64) -> Result<Body>,
) -> Result<(Option<(f64, Body)>, usize)> {
    let (largest, tried) = (std::cell::Cell::new(None), std::cell::Cell::new(0));
    let made = attempts::run_opt("app.fit.filled_past_rim", || {
        filled_past_rim(body, edges, reach, |carried| {
            let search = largest_that_fits(size, None, |d| blend(carried, d))?;
            tried.set(tried.get() + search.tried);
            let (at, blended) =
                search.found.ok_or_else(|| KernelError::TooLarge("no size of the chamfer builds past the rims of its walls".into()))?;
            largest.set(Some(at));
            Ok(blended)
        })
    });
    if cancelled() {
        return Err(search_cancelled());
    }
    let found = match made {
        Ok(made) => largest.get().zip(made),
        // Deliberate: a step that fails after the chamfer built names no size.
        Err(_) => None,
    };
    let Some((at, made)) = found else { return Ok((None, tried.get())) };
    let met = faces_met(body, edges)?;
    if keeps_faces_not_met(body, &met, &made) {
        return Ok((Some((at, made)), tried.get()));
    }
    let lost = || KernelError::TooLarge("the chamfer takes away a face it does not meet: it fills a hole or covers a pin beside its edges".into());
    let search = attempts::run("app.fit.filled_past_rim_keeping_faces", || {
        largest_that_fits(size, None, |d| {
            // `at` takes a face away, and the search above refused the size after it
            if d >= at {
                return Err(lost());
            }
            let made = filled_past_rim(body, edges, reach, |carried| blend(carried, d))?.ok_or_else(lost)?;
            if keeps_faces_not_met(body, &met, &made) { Ok(made) } else { Err(lost()) }
        })
    });
    if cancelled() {
        return Err(search_cancelled());
    }
    // Deliberate: where the search itself fails, no size is named past the rims.
    let search = search.ok();
    let more = search.as_ref().map_or(0, |s| s.tried);
    Ok((search.and_then(|s| s.found), tried.get() + more))
}

/// The faces a chamfer of the edges `picks` select on `body` meets: those of the edges, and those
/// at their ends.
fn faces_met(body: &Body, picks: &[Vec3]) -> Result<BTreeSet<usize>> {
    let (picked, _) = crate::blend_smlib::picked_edges(body, picks)?;
    let rec = crate::native::shared_brep_record(body)?;
    let ends: BTreeSet<u32> = picked.iter().filter_map(|&e| rec.edges.get(e)).flat_map(|e| e.vertices).collect();
    Ok(rec.edges.iter().filter(|e| e.vertices.iter().any(|v| ends.contains(v))).flat_map(crate::history::faces_of).collect())
}

/// Whether `made`, a chamfer of `body`, keeps by its history every face of `body` but those in
/// `met`, the faces the chamfer meets ([`faces_met`]). A chamfer that takes another face away
/// whole has filled a hole or covered a pin beside its edges. Without a history nothing says a
/// face was taken away.
fn keeps_faces_not_met(body: &Body, met: &BTreeSet<usize>, made: &Body) -> bool {
    use crate::history::FaceOrigin;
    let Some(history) = made.history() else { return true };
    let kept: BTreeSet<usize> = history
        .faces
        .iter()
        .flat_map(|f| &f.origins)
        .filter_map(|o| match *o {
            FaceOrigin::Face { operand: 0, face } => Some(face),
            _ => None,
        })
        .collect();
    (0..body.face_count()).all(|f| met.contains(&f) || kept.contains(&f))
}

/// The largest size below `size` of `blend`, a chamfer of pieces of a post's rim, and what trying
/// it found: the two sizes the rim has room for ([`solidcore_ops::rim_chamfer_scales`]) are tried,
/// the larger as a chamfer that ends on the rim's ends, then the other round the whole rim. `None`
/// where the edges are no such pieces, or both sizes are refused.
fn largest_on_a_rim(size: f64, blend: impl Fn(f64) -> Result<Body>) -> Result<Option<(f64, FitSearch)>> {
    use solidcore_ops::RimChamfers;
    let Some(scales) = solidcore_ops::rim_chamfer_scales(|| blend(size)) else { return Ok(None) };
    for (tried, scale, when) in [(1, scales[0], RimChamfers::Never), (2, scales[1], RimChamfers::Only)] {
        let Some(at) = solidcore_ops::candidate_under(scale * size, size, 0.0) else { continue };
        let one = attempts::run("app.fit.rim_chamfer", || only_size(at, |d| solidcore_ops::with_rim_chamfers(when, || blend(d))))?;
        if one.found.is_some() {
            return Ok(Some((at, FitSearch { tried, ..one })));
        }
    }
    Ok(None)
}

/// `size` alone tried, as the search's candidates are.
fn only_size(size: f64, blend: impl Fn(f64) -> Result<Body>) -> Result<FitSearch> {
    solidcore_ops::with_estimated_sizes(|| {
        searched(blend, 1, |candidate, refusal| {
            let (found, smallest_refused) = match candidate(size) {
                Ok(made) => (Some((size, made)), None),
                Err(e) if refusal(&e) == solidcore_ops::FitRefusal::Stop => return Err(e),
                Err(e) => (None, Some((size, e))),
            };
            Ok(solidcore_ops::FitSearch { found, smallest_refused, tried: 1 })
        })
    })
}

/// About where the largest equal chamfer of these edges lies, where solidcore works it out from
/// their faces ([`solidcore_ops::chamfer_size_estimate`]).
fn chamfer_estimate(body: &Body, edges: &[Vec3]) -> Option<f64> {
    let (mut picked, _) = crate::blend_smlib::picked_edges(body, edges).ok()?;
    // several picks along one edge are that edge once
    picked.sort_unstable();
    picked.dedup();
    let form = body.ops_body()?;
    let (ops, order) = &*form;
    crate::watch::under_stop(|| solidcore_ops::chamfer_size_estimate(ops, order, &picked)).ok().flatten()
}

/// How wide the faces beside the picked edges are, as sizes of `kind`
/// ([`solidcore_ops::face_widths_ordered`]), for a search that looks past a size that failed.
/// None where an edge is not straight between two planes, or where they cannot be measured: the
/// search then settles where it is, which is no error. A cancel met here is met again once the
/// search ends ([`searched`]).
fn widths_beside(body: &Body, edges: &[Vec3], kind: solidcore_ops::Blend) -> Vec<[f64; 2]> {
    let Ok((picked, _)) = crate::blend_smlib::picked_edges(body, edges) else { return Vec::new() };
    let Some(form) = body.ops_body_unkept() else { return Vec::new() };
    let (ops, order) = &*form;
    crate::watch::under_stop(|| solidcore_ops::face_widths_ordered(ops, order, &picked, kind)).ok().flatten().unwrap_or_default()
}

/// The largest scale below 1 (to three significant digits) of both of a two-sided chamfer's
/// sizes at which [`chamfer_sides_carrying_face`] builds, with its result: by distance and
/// distance both scale, by angle the distance does (the angle stays). Each candidate is a real
/// chamfer of the edges, as for [`chamfer_max_why`]: where SMLib fails a chamfer too large for
/// the faces beside its edges inside the blend (status 1001) instead of refusing it as too large,
/// a candidate that builds says it was its size (#18545).
///
/// By an angle the candidates are sampled, not proved ([`solidcore_ops::session::trying_sizes`]):
/// near the largest that fits the proof takes seconds a strip, and the search builds about ten.
/// The first that is proved of the sizes 5, 10, 20 and 50% below the one found is the answer. The
/// one found itself is not tried: that near the limit its proof ran half a minute to two minutes
/// and failed. Where no size builds, or none is proved, the search ends without one.
pub fn chamfer_sides_max_why(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: impl Into<FirstFace>) -> Result<FitSearch> {
    let first = first.into();
    let _span = solidcraft_profile::span("kernel", "chamfer_sides_max");
    let a = attempts::begin("app.fit.chamfer_sides_max");
    let build = |scale: f64| {
        let side = match side {
            ChamferSide::Distance(d2) => ChamferSide::Distance(d2 * scale),
            angle => angle,
        };
        let distance = d1 * scale;
        // By an angle the note names a distance in mm, rather than the scale.
        // The final proof must build the six-decimal distance the user reads back.
        let distance =
            if matches!(side, ChamferSide::Angle(_)) && !solidcore_ops::session::tries_sizes() { shown_fit_size(distance)? } else { distance };
        if !crate::checks::blend_size_ok(distance) || matches!(side, ChamferSide::Distance(d) if !crate::checks::blend_size_ok(d)) {
            return Err(too_large("no admissible smaller chamfer at this search step"));
        }
        chamfer_sides_carrying_face(body, edges, distance, side, first)
    };
    let out = match side {
        // As the equal chamfer: on a post's rim the largest size is known (#38749).
        ChamferSide::Distance(_) => match largest_on_a_rim(1.0, build) {
            Ok(Some((_, round))) => Ok(round),
            Ok(None) => {
                largest_that_measures(body, 1.0, None, |scale| solidcore_ops::with_rim_chamfers(solidcore_ops::RimChamfers::Never, || build(scale)))
            }
            Err(e) => Err(e),
        },
        // The rim knows no largest size by an angle.
        ChamferSide::Angle(_) => largest_tried_then_proved(build, |made| measures(body, made)),
    };
    let out = match side {
        ChamferSide::Distance(_) => out.and_then(|search| confirmed_fit(search, 1.0, build)),
        ChamferSide::Angle(_) => out,
    };
    a.end(&out);
    out
}

/// Whether the chamfer of `distance` and `angle`, a distance a refusal named, builds: the kernel
/// names its estimate there, not a size it built. One held station by station is tried sampled
/// first, and 5% larger too: named closer than that to the largest that fits, it takes a minute
/// and more to prove or to fail, so it does not count as building and
/// [`chamfer_sides_max_why`] looks for one that does.
pub fn chamfer_angle_builds(body: &Body, edges: &[Vec3], distance: f64, angle: f64, first: impl Into<FirstFace>) -> bool {
    use solidcore_ops::session::{chamfers_held_stationwise, trying_sizes};
    let first = first.into();
    let builds = |d: f64| chamfer_sides_carrying_face(body, edges, d, ChamferSide::Angle(angle), first).is_ok();
    let held = chamfers_held_stationwise();
    if !trying_sizes(|| builds(distance)) {
        return false;
    }
    // any other chamfer is built in full either way
    chamfers_held_stationwise() == held || (trying_sizes(|| builds(1.05 * distance)) && builds(distance))
}

/// How far below the largest size tried the proof starts, and where it goes on when it fails. At
/// 1% and 2% below, one proof took up to ten times as long as at 5%, and then failed.
const PROVED_BELOW: [f64; 4] = [0.95, 0.9, 0.8, 0.5];

/// [`chamfer_sides_max_why`]'s search by an angle: the sizes tried, then the first of
/// [`PROVED_BELOW`] that is proved and whose body `serves` ([`measures`]): one that is proved may
/// not be measured where it runs beside a ball's pole (tangency-labs/solidcraft#38667), and the
/// next size below is then asked. Where no proved one serves, the largest that is proved is the
/// answer. Where none is proved, or the size found is so small that its first step down is less
/// than one of the search's, it names no size: the refusal stands as it was.
fn largest_tried_then_proved(build: impl Fn(f64) -> Result<Body>, serves: impl Fn(&Body) -> Result<bool>) -> Result<FitSearch> {
    let mut tried = solidcore_ops::session::trying_sizes(|| largest_that_fits(1.0, None, &build))?;
    // sampling accepts what the proof does and more: where no size passes it, none is proved
    let Some((largest, _)) = tried.found.take() else {
        return Ok(tried);
    };
    let step = solidcore_ops::fit_step(1.0);
    // the largest size proved whose body does not serve
    let mut aside = None;
    if largest * (1.0 - PROVED_BELOW[0]) >= step {
        for back in PROVED_BELOW {
            let scale = (largest * back / step * (1.0 + 1e-12)).floor() * step;
            match fit_candidate(scale, &build) {
                Ok(proved) => {
                    if serves(&proved)? {
                        return Ok(FitSearch { found: Some((scale, proved)), smallest_refused: None, tried: tried.tried });
                    }
                    aside = aside.or(Some((scale, proved)));
                }
                Err(_) if crate::watch::cancelled() => return Err(search_cancelled()),
                Err(KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. }) => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(FitSearch { found: aside, smallest_refused: None, tried: tried.tried })
}

/// One candidate of a search, checked as it is built whatever the evaluation's validation mode
/// (`crate::validation`): it fits only as a body SMLib's check accepts.
fn fit_candidate(at: f64, blend: impl Fn(f64) -> Result<Body>) -> Result<Body> {
    // The grid can reach the open lower limit (or go below it). That is a candidate
    // that does not fit, not invalid input from the user which stops the whole search.
    if crate::watch::cancelled() {
        return Err(search_cancelled());
    }
    if !crate::checks::blend_size_ok(at) {
        return Err(too_large("no admissible smaller blend at this search step"));
    }
    let mut a = attempts::begin("app.fit.candidate");
    a.note("size", &at);
    let outcome = crate::validation::validating(crate::Validation::EachStep, || blend(at)).0;
    a.end(&outcome);
    if crate::watch::cancelled() {
        return Err(search_cancelled());
    }
    outcome
}

/// Confirm the size about to be named through the command's route, outside the search's
/// estimated-size and rim scopes. Those scopes and the plain blend can accept a candidate
/// the command refuses. Try that size and at most three grid steps below it; never start
/// another search while the user waits for a refusal. Only a confirmed body is returned.
/// For chamfers, whose search only words a refusal: a fillet reduced to fit keeps the body its
/// search built ([`fillet_max_why`]), so that one is not built again another way.
fn confirmed_fit(mut search: FitSearch, size: f64, build: impl Fn(f64) -> Result<Body>) -> Result<FitSearch> {
    let Some((mut at, _)) = search.found.take() else { return Ok(search) };
    // Four candidates, none blended again for the size at which it stays on its faces: nothing here reads it.
    searched_asking(build, 4, 0, |candidate, refusal| {
        for _ in 0..4 {
            // The refusal shows six decimals: confirm the number the user will read back.
            let shown = shown_fit_size(at)?;
            search.tried += 1;
            match candidate(shown) {
                Ok(made) => return Ok(solidcore_ops::FitSearch { found: Some((shown, made)), smallest_refused: None, tried: search.tried }),
                Err(e) if refusal(&e) == solidcore_ops::FitRefusal::Stop => return Err(e),
                Err(e) => search.smallest_refused = Some((shown, e)),
            }
            // A request under 0.001 has a finer grid than the six decimals
            // shown: the next size must read smaller too, or the same one is tried again.
            let Some(smaller) = solidcore_ops::candidate_under(shown - 6e-7, size, 0.0) else { break };
            at = smaller;
        }
        Ok(solidcore_ops::FitSearch { found: None, smallest_refused: search.smallest_refused, tried: search.tried })
    })
}

/// The fitting size as it will appear in the refusal, so confirmation builds what is named.
fn shown_fit_size(size: f64) -> Result<f64> {
    trimmed_mm(size).parse().map_err(|_| KernelError::Failed("the blend's fitting size could not be read".into()))
}

fn search_cancelled() -> KernelError {
    crate::watch::cancelled_error("the search for the largest size that fits")
}

/// What `largest_that_measures` found (kernel-api's copy of [`solidcore_ops::FitSearch`]): the
/// largest size it built, with its result, or (none built) the smallest size it tried and that
/// candidate's own refusal.
pub type FitSearch = solidcraft_kernel_api::op_values::FitSearch<Body, KernelError>;

/// The largest size below `size` (to three significant digits) at which `blend` works, over at
/// most [`FIT_CANDIDATES`] blends: the kernel's search ([`solidcore_ops::largest_that_fits`]).
/// A candidate refused as too large or failing as an operation (its check refusing the result,
/// say) narrows the search, a refusal as too large leading it to the size it names
/// ([`named_fit`]; `hint` for the request's own refusal); bad input and the kernel's own faults
/// are errors. Each candidate is checked as it is built whatever the evaluation's validation
/// mode, and its refusal is read only for where to look next: solidcore's estimate, not a size it
/// builds again for each candidate. A cancelled evaluation stops the search with an error,
/// before its next candidate or as the candidate it stopped returns.
///
/// The size found is one whose body can be measured ([`crate::measure_mass`]): the largest that
/// builds may not be, where a round's contact line runs beside a ball's pole
/// (tangency-labs/solidcraft#38667), and the search then goes on under it
/// ([`solidcore_ops::largest_that_serves`]). It costs one measurement, of the body about to be
/// returned, which that body keeps for whoever measures it next; more only where that one fails.
/// Where no smaller size measures either, or `body` itself can't be measured, so that no blend of
/// it says anything of its size, the largest that builds is the one found.
fn largest_that_measures(body: &Body, size: f64, hint: Option<f64>, blend: impl Fn(f64) -> Result<Body>) -> Result<FitSearch> {
    largest_that_measures_beside(body, size, hint, Vec::new, (FIT_CANDIDATES, FIT_ASKS), blend)
}

/// [`largest_that_measures`], which looks past a size that failed as far as `widths`, those of the
/// faces beside the edges, let it ([`solidcore_ops::largest_that_serves_beside`]), with at most
/// `budget` candidates, `asks` of them blended again for a size ([`searched_asking`]).
fn largest_that_measures_beside(
    body: &Body,
    size: f64,
    hint: Option<f64>,
    widths: impl FnOnce() -> Vec<[f64; 2]>,
    (budget, asks): (usize, usize),
    blend: impl Fn(f64) -> Result<Body>,
) -> Result<FitSearch> {
    solidcore_ops::with_estimated_sizes(|| {
        searched_asking(blend, budget, asks, |candidate, refusal| {
            solidcore_ops::largest_that_serves_beside(size, hint, budget, widths, candidate, refusal, |made| measures(body, made))
        })
    })
}

/// Whether `made`, a blend of `body`, can be measured, or `body` itself can't be, so that the
/// answer says nothing of the blend's size. An error where the evaluation was cancelled while it
/// was asked: the answer then says nothing of the body.
fn measures(body: &Body, made: &Body) -> Result<bool> {
    let measures = crate::measure_mass(made).is_ok() || crate::measure_mass(body).is_err();
    if crate::watch::cancelled() { Err(crate::watch::cancelled_error("the search for the largest size that fits")) } else { Ok(measures) }
}

/// [`largest_that_measures`] without the measuring: the largest size that builds.
fn largest_that_fits(size: f64, hint: Option<f64>, blend: impl Fn(f64) -> Result<Body>) -> Result<FitSearch> {
    largest_that_fits_beside(size, hint, Vec::new, blend)
}

/// [`largest_that_fits`], which looks past a size that failed as far as `widths`, those of the
/// faces beside the edges, let it ([`solidcore_ops::largest_that_fits_beside`]).
fn largest_that_fits_beside(
    size: f64,
    hint: Option<f64>,
    widths: impl FnOnce() -> Vec<[f64; 2]>,
    blend: impl Fn(f64) -> Result<Body>,
) -> Result<FitSearch> {
    solidcore_ops::with_estimated_sizes(|| {
        searched(blend, FIT_CANDIDATES, |candidate, refusal| {
            solidcore_ops::largest_that_fits_beside(size, hint, FIT_CANDIDATES, widths, candidate, refusal)
        })
    })
}

/// [`largest_that_measures`] started at `near`, where the faces say the largest size lies about:
/// the size [`largest_that_fits_near`] finds, unless its body can't be measured. Then the whole
/// search looks for one that can.
fn largest_that_measures_near(body: &Body, size: f64, near: f64, blend: impl Fn(f64) -> Result<Body>) -> Result<FitSearch> {
    let quick = largest_that_fits_near(size, near, &blend)?;
    let Some((_, made)) = &quick.found else { return Ok(quick) };
    if measures(body, made)? {
        return Ok(quick);
    }
    let mut search = largest_that_measures(body, size, None, blend)?;
    search.tried += quick.tried;
    Ok(search)
}

/// [`solidcore_ops::largest_that_fits`] started at `near`, where the faces say the largest size lies about
/// ([`solidcore_ops::largest_that_fits_near`]).
fn largest_that_fits_near(size: f64, near: f64, blend: impl Fn(f64) -> Result<Body>) -> Result<FitSearch> {
    solidcore_ops::with_estimated_sizes(|| {
        searched(blend, FIT_CANDIDATES, |candidate, refusal| {
            solidcore_ops::largest_that_fits_near(size, Some(near), FIT_CANDIDATES, candidate, refusal)
        })
    })
}

/// The most candidates [`largest_that_measures`] builds ([`solidcore_ops::FIT_CANDIDATES`]).
const FIT_CANDIDATES: usize = solidcore_ops::FIT_CANDIDATES;

/// The most candidates a search blends again to be told where the blend stays on its faces
/// ([`searched_asking`]).
const FIT_ASKS: usize = 3;

/// [`largest_that_fits`] with a budget of `budget` candidates (blends built or refused).
#[cfg(test)]
fn largest_that_fits_within(size: f64, hint: Option<f64>, blend: impl Fn(f64) -> Result<Body>, budget: usize) -> Result<FitSearch> {
    searched(blend, budget, |candidate, refusal| solidcore_ops::largest_that_fits(size, hint, budget, candidate, refusal))
}

/// One size built and checked, as [`searched`] gives it to the kernel's search.
type Candidate<'a> = &'a dyn Fn(f64) -> Result<Body>;

/// What a candidate's failure says of its size, as [`searched`] gives it to the kernel's search.
type Refusal<'a> = &'a dyn Fn(&KernelError) -> solidcore_ops::FitRefusal;

/// What `search` finds with `blend` as its candidates, at most `budget` of them, each checked as it
/// is built, and with what their failures say of the size.
fn searched(
    blend: impl Fn(f64) -> Result<Body>,
    budget: usize,
    search: impl FnOnce(Candidate<'_>, Refusal<'_>) -> Result<solidcore_ops::FitSearch<Body, KernelError>>,
) -> Result<FitSearch> {
    searched_asking(blend, budget, FIT_ASKS, search)
}

/// [`searched`], with at most `most_asks` of its candidates blended again for a size.
fn searched_asking(
    blend: impl Fn(f64) -> Result<Body>,
    budget: usize,
    most_asks: usize,
    search: impl FnOnce(Candidate<'_>, Refusal<'_>) -> Result<solidcore_ops::FitSearch<Body, KernelError>>,
) -> Result<FitSearch> {
    // Set when a candidate returns the cancel: that stops the search, whatever its words.
    let stopped = std::cell::Cell::new(false);
    // Set when a candidate builds: the body and its edges are good input.
    let built = std::cell::Cell::new(false);
    // The size of the candidate built last, whose refusal is read next, and how many there were.
    let (last, candidates) = (std::cell::Cell::new(0.0), std::cell::Cell::new(0));
    let cancelled = || {
        stopped.set(true);
        search_cancelled()
    };
    let candidate = |at: f64| -> Result<Body> {
        // Stopped by its watch (the user or an agent cancelled the evaluation): no further
        // candidate, and no smaller size than the full search finds.
        if crate::watch::cancelled() {
            return Err(cancelled());
        }
        last.set(at);
        candidates.set(candidates.get() + 1);
        let outcome = fit_candidate(at, &blend);
        // Cancelled while the candidate ran: its failure says nothing of its size.
        if crate::watch::cancelled() {
            return Err(cancelled());
        }
        if outcome.is_ok() {
            built.set(true);
        }
        outcome
    };
    // Where the blend stays on its faces, once a candidate refused with no size has told it: the
    // candidate is blended again with its failures given that size (#10843), at most `most_asks` times in a
    // search, and not after its last candidate, which that size could lead nowhere. The candidates
    // themselves are the blends they are without it, after every way they have.
    let (stays, asks) = (std::cell::Cell::new(None::<f64>), std::cell::Cell::new(0));
    let past_its_faces = |e: &KernelError| {
        if stays.get().is_none() && asks.get() < most_asks && candidates.get() < budget {
            asks.set(asks.get() + 1);
            let code = crate::failure::code_for(e);
            let sized = || solidcore_ops::with_failures_sized(|| fit_candidate(last.get(), &blend));
            // not traced: a problem report's kernel case is a blend that was refused without it
            if let Err(KernelError::TooLarge(why)) = solidcraft_smlib::trace::scoped(None, sized) {
                stays.set(stays_on_its_faces_at(&why));
            }
            crate::failure::remember(e.clone(), code);
        }
        let stays_at = stays.get().filter(|at| *at < last.get())?;
        Some(solidcore_ops::FitRefusal::PastItsFaces { stays_at })
    };
    let refusal = |e: &KernelError| match e {
        _ if stopped.get() => solidcore_ops::FitRefusal::Stop,
        KernelError::TooLarge(why) => match (stays_on_its_faces_at(why), named_fit(why)) {
            (Some(stays_at), _) => solidcore_ops::FitRefusal::PastItsFaces { stays_at },
            (None, Some(named)) => solidcore_ops::FitRefusal::TooLarge { named: Some(named) },
            (None, None) => past_its_faces(e).unwrap_or(solidcore_ops::FitRefusal::TooLarge { named: None }),
        },
        KernelError::Failed(_) | KernelError::Wrapper { .. } => past_its_faces(e).unwrap_or(solidcore_ops::FitRefusal::Failed),
        // Refused as bad input after the same edges took another size: it failed at this size
        // alone. A strip's round at 3.605 mm "narrows to a point, so no fillet of any size fits",
        // while 3.604 and 3.606 build (#38284).
        KernelError::Invalid(_) if built.get() => solidcore_ops::FitRefusal::Failed,
        // Not a size the blend could not take: bad input, or the kernel's own fault.
        _ => solidcore_ops::FitRefusal::Stop,
    };
    let s = search(&candidate, &refusal)?;
    // Cancelled between candidates, as while the widths of the faces were measured, which then came
    // back as none: the search ended early, so its size is not the answer (#36093 review). Pinned by
    // `a_search_cancelled_while_the_widths_are_measured_is_an_error`.
    if crate::watch::cancelled() {
        return Err(cancelled());
    }
    Ok(FitSearch { found: s.found, smallest_refused: s.smallest_refused, tried: s.tried })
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
/// largest that fits costing a whole blend). Each reduced radius is one whose body can be measured
/// where one is found ([`fillet_max_why`]); as the groups share no face, their rounds are the same
/// in the blend of them all, which is not measured again here.
pub fn fillet_max_each(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn, hint: Option<f64>) -> Result<Option<(Vec<f64>, Body)>> {
    Ok(fillet_max_each_removing(body, edges, radius, turn, hint)?.map(|(radii, b, _)| (radii, b)))
}

/// [`fillet_max_each`], with the picks whose edges a larger, overflowing round removed whole at the
/// radii used: they are gone, so they are not rounded.
///
/// # Errors
/// As [`fillet_max_each`].
pub fn fillet_max_each_removing(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn, hint: Option<f64>) -> Result<Option<Reduced>> {
    let _span = solidcraft_profile::span("kernel", "fillet_max_each");
    let at = |picks: &[Vec3], r: f64| fillet_turning_removing(body, picks, r, turn);
    let each = |radii: &[f64]| fillet_each_removing(body, edges, radii, turn).map(|(b, gone)| (b, Some(gone)));
    // A search of sizes: its refusals name solidcore's estimates ([`largest_that_measures`]).
    attempts::run("app.fit.fillet_max_each", || {
        solidcore_ops::with_estimated_sizes(|| fillet_max_each_estimated(body, edges, radius, hint, &Tried::new(&at, None), &each))
    })
}

/// [`fillet_max_each_removing`] with another kernel's rounds: the same search, each size rounded by
/// `at` and the radii it ends on by `each`, with at most `most` rounds built or refused in all (one
/// of them kept for `each`). Where
/// they are spent it ends on the largest radius built so far, or finds none. A cancel ends it before
/// the next round, with the stop as its error.
///
/// # Errors
/// As [`fillet_max_each`].
pub fn fillet_max_each_by(
    body: &Body,
    edges: &[Vec3],
    radius: f64,
    hint: Option<f64>,
    most: usize,
    at: RoundAt<'_>,
    each: RoundEach<'_>,
) -> Result<Option<Reduced>> {
    let _span = solidcraft_profile::span("kernel", "fillet_max_each");
    fillet_max_each_estimated(body, edges, radius, hint, &Tried::new(at, Some(most.saturating_sub(1))), each)
}

/// A reduced fillet: the radius per edge, the body and the picks whose edges are gone.
pub type Reduced = (Vec<f64>, Body, Vec<Vec3>);

/// [`fillet_max_each_removing`], under [`solidcore_ops::with_estimated_sizes`].
fn fillet_max_each_estimated(
    body: &Body,
    edges: &[Vec3],
    radius: f64,
    hint: Option<f64>,
    rounds: &Tried<'_>,
    each: RoundEach<'_>,
) -> Result<Option<Reduced>> {
    const MAX_GROUPS: usize = 8;
    const MAX_SEARCHES: usize = 2;
    let one = || -> Result<Option<Reduced>> {
        let (search, gone) = fillet_max_why_removing(body, edges, radius, hint, rounds)?;
        Ok(search.found.map(|(r, b)| (vec![r; edges.len()], b, gone)))
    };
    let Some(groups) = interacting_groups(body, edges).filter(|g| g.len() > 1 && g.len() <= MAX_GROUPS) else { return one() };
    let mut radii = vec![radius; edges.len()];
    let mut searches = 0;
    let mut removed = Vec::new();
    for g in &groups {
        if crate::watch::cancelled() {
            return Err(search_cancelled());
        }
        if rounds.budget() == 0 {
            return one();
        }
        let pts: Vec<Vec3> = g.iter().filter_map(|i| edges.get(*i).copied()).collect();
        let r = match attempts::run("app.fit.group_probe", || rounds.round(&pts, radius)) {
            Ok((_, gone)) => {
                removed.extend(gone);
                continue;
            }
            Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) if searches < MAX_SEARCHES => {
                searches += 1;
                let named = if let KernelError::TooLarge(why) = &e { leading_fit(why) } else { None };
                let (search, gone) = fillet_max_why_removing(body, &pts, radius, named, rounds)?;
                removed.extend(gone);
                match search.found {
                    Some((r, _)) => r,
                    None => return one(),
                }
            }
            Err(KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. }) => return one(),
            Err(e) => return Err(e),
        };
        for i in g {
            if let Some(x) = radii.get_mut(*i) {
                *x = r;
            }
        }
    }
    if crate::watch::cancelled() {
        return Err(search_cancelled());
    }
    rounds.count();
    match each(&radii) {
        // The groups share no face, so each one's own rounds removed what the rounds of all do.
        Ok((b, gone)) => Ok(Some((radii, b, gone.unwrap_or(removed)))),
        // Refused by a kernel that rounds no edges at radii of their own.
        Err(KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. } | KernelError::Refused { .. }) => one(),
        Err(e) => Err(e),
    }
}

/// The fillet of each edge at its own radius (`radii` in `edges`' order), all in one SMLib
/// blend, or where that is refused and rounds take up an edge they meet exactly, that edge first
/// ([`corners_used_up_in_turn`]).
pub fn fillet_each(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Body> {
    fillet_each_removing(body, edges, radii, turn).map(|(b, _)| b)
}

/// [`fillet_each`], with the picks whose edges a larger, overflowing round removed whole.
///
/// # Errors
/// As [`fillet_each`].
pub fn fillet_each_removing(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    let _span = solidcraft_profile::span("kernel", "fillet_each");
    if radii.len() != edges.len() {
        return Err(KernelError::Invalid("one radius per edge".into()));
    }
    if let Some(r) = radii.first().filter(|r| radii.iter().all(|x| x.to_bits() == r.to_bits())) {
        body.require_brep("fillet")?;
        let out = crate::blend_smlib::fillet_removing(body, edges, *r, turn).and_then(|(b, gone)| Ok((closed(body, b)?, gone)));
        return or_corners_used_up(out, body, edges, radii, turn);
    }
    body.require_brep("fillet")?;
    let out = crate::blend_smlib::fillet_each_removing(body, edges, radii, turn).and_then(|(b, gone)| Ok((closed(body, b)?, gone)));
    or_corners_used_up(out, body, edges, radii, turn)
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
    // Read from the body's topology: no record made of a body another kernel holds.
    let topology = body.topology();
    let (picked, _) = crate::blend_smlib::picked_edges(body, pts).ok()?;
    // What each point's edge touches: its faces and its ends.
    let mut groups: Vec<(BTreeSet<u32>, BTreeSet<u32>, Vec<usize>)> = Vec::new();
    for (i, idx) in picked.into_iter().enumerate() {
        let mut ends: BTreeSet<u32> = topology.edge_vertices(idx)?.into_iter().collect();
        let mut faces: BTreeSet<u32> = topology.edge_faces(idx).into_iter().filter_map(|f| u32::try_from(f).ok()).collect();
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
    crate::blend_smlib::chamfer(body, edges, distance)
}

/// A tangent conic fillet with a setback on each adjacent face.
pub fn fillet_two_distances(body: &Body, edges: &[Vec3], distances: [f64; 2], flip: bool) -> Result<Body> {
    let checked = || crate::checks::fillet_two_distances(edges, distances);
    body.require_brep("fillet")?;
    checked()?;
    crate::blend_smlib::fillet_two_distances(body, edges, distances, flip)
}

pub use solidcraft_kernel_api::ChamferSide;
use solidcraft_kernel_api::FirstFace;

/// A chamfer with different setbacks on the two faces of each edge: `d1` along the first face
/// (the one facing up most, the other with `flip`; facing most along `first`'s own direction
/// where it gives one), the second side by distance or angle.
///
/// Where an edge's two faces face up alike, its first face is the one SMLib gives it on `body`
/// itself with the other edges, the other with `flip`, decided once on `body` and kept through
/// every turn the edges are built in, each turn on the body the one before it made, whose faces
/// may be listed in another order ([`first_directions`]). Along a direction `first` gives, or by
/// the surface it names, every edge's face is decided so.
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
    match (first_directions(body, edges, first, first.along.is_some() || first.sewn_from.is_some()), first.along) {
        (Some(firsts), _) => crate::blend_smlib::chamfer_sides_each_along(body, edges, d1, side, &firsts),
        // Never by up instead: that could be the other surface.
        (None, _) if first.sewn_from.is_some() => {
            Err(KernelError::Invalid("which surface the chamfer's first distance is along cannot be told at an edge of the seam".into()))
        }
        (None, None) => crate::blend_smlib::chamfer_sides(body, edges, d1, side, first.flip),
        (None, Some(_)) => crate::blend_smlib::chamfer_sides_along(body, edges, d1, side, looking(first)),
    }
}

/// The direction the face `first` names looks along most: up, (0, 0, 1), or the one it gives,
/// turned round with `flip`.
fn looking(first: FirstFace) -> Vec3 {
    let way = if first.flip { -1.0 } else { 1.0 };
    first.along.map_or(Vec3::new(0.0, 0.0, way), |d| Vec3::new(way * d.x, way * d.y, way * d.z))
}

/// The face of each of `once` (distinct edges, by index in `order`) that looks most along
/// `first` ([`looking`]), by index in `order`'s faces, and whether a tie set it. Along a direction
/// `first` gives, faces that lean alike but for rounding are a tie
/// ([`solidcore_ops::chamfer_first_faces_steady_ordered`]), which the surfaces set
/// ([`ties_by_surface`]); along up, only what is compared equal is taken by the faces' order, as
/// every chamfer without a direction of its own was built. By the surface `first` names, the face
/// sewn from it (the other with `flip`), and no tie. `None` where the kernel, or the stitch's
/// history, cannot tell.
fn first_faces(body: &Body, ops: &solidcore_ops::Body, order: &solidcore_ops::Order, once: &[usize], first: FirstFace) -> Option<Vec<(usize, bool)>> {
    let d = looking(first);
    let facing = [d.x, d.y, d.z];
    if let Some(surface) = first.sewn_from {
        let takes = |face: usize| sewn_from(body, face).map(|(operand, _)| (operand == surface) != first.flip);
        return once
            .iter()
            .map(|&e| {
                let [(f, _), (g, _)] = solidcore_ops::edge_faces_along_ordered(ops, order, e, facing).ok()?;
                match (takes(f)?, takes(g)?) {
                    (true, false) => Some((f, false)),
                    (false, true) => Some((g, false)),
                    _ => None,
                }
            })
            .collect();
    }
    match first.along {
        Some(_) => ties_by_surface(body, ops, order, once, solidcore_ops::chamfer_first_faces_steady_ordered(ops, order, once, facing).ok()?),
        None => solidcore_ops::chamfer_first_faces_ordered(ops, order, once, facing).ok(),
    }
}

/// The body `face` was sewn from (the stitch's operand) and its face there, by `body`'s history.
pub(crate) fn sewn_from(body: &Body, face: usize) -> Option<(usize, usize)> {
    body.history()?.faces.get(face)?.origins.iter().find_map(|o| match o {
        crate::history::FaceOrigin::Face { operand, face } => Some((*operand, *face)),
        _ => None,
    })
}

/// `firsts` ([`first_faces`] of `once`, edges of `body`, two surfaces sewn) with every tie set by
/// the surfaces: the kernel's own choice goes with the way the seam's edge runs, and so with how
/// the surfaces were drawn (#38421). The surface sewn first takes it, but where every edge of the
/// same seam that is no tie has the other, that one does, so a tie never makes a seam change
/// sides.
///
/// The surface a face is of is the operand the stitch had it as ([`sewn_from`]), also on a sewn body
/// with its seams' ends set apart ([`crate::seam_ends_set_apart`]). With no history to say it, the
/// faces' order on `body` sets a tie.
fn ties_by_surface(
    body: &Body,
    ops: &solidcore_ops::Body,
    order: &solidcore_ops::Order,
    once: &[usize],
    mut firsts: Vec<(usize, bool)>,
) -> Option<Vec<(usize, bool)>> {
    if !firsts.iter().any(|&(_, tied)| tied) {
        return Some(firsts);
    }
    let from = |face: usize| sewn_from(body, face).unwrap_or((0, face));
    // Each edge's two faces, the first surface's first.
    let mut sides = Vec::with_capacity(once.len());
    for &e in once {
        let [(f, _), (g, _)] = solidcore_ops::edge_faces_along_ordered(ops, order, e, [0.0, 0.0, 1.0]).ok()?;
        sides.push(if from(g) < from(f) { (g, f) } else { (f, g) });
    }
    for seam in crate::surfaces::joined_at_vertices(body.record(), once) {
        let mut on_seam: Vec<_> =
            once.iter().zip(&sides).zip(&mut firsts).filter(|((e, _), _)| seam.contains(e)).map(|((_, side), first)| (side, first)).collect();
        // Which surface each edge that is no tie has: whether it is the second.
        let led: BTreeSet<bool> = on_seam.iter().filter(|(_, first)| !first.1).map(|(side, first)| first.0 == side.1).collect();
        let second = led.iter().eq([&true]);
        for (side, first) in on_seam.iter_mut().filter(|(_, first)| first.1) {
            first.0 = if second { side.1 } else { side.0 };
        }
    }
    Some(firsts)
}

/// The direction each of `edges` is chamfered along by [`chamfer_sides`] on `body`, so that each
/// takes its first distance along the face it takes it along on `body` with the others, on any
/// body: one built in turns, each turn on the body the one before made, or one with faces
/// carried on, whose faces may be listed in another order.
///
/// An edge whose face an edge leaning clearly apart sets (along up, down with `flip`; or along
/// `first`'s own direction, [`looking`]) keeps up (down): SMLib finds that face again on any body.
/// An edge whose face a tie sets (the faces' order on `body`, kept across the faces tied edges
/// share: [`solidcore_ops::chamfer_first_faces_ordered`]; along `first`'s own direction the
/// surfaces: [`ties_by_surface`]) is asked along that face's own normal, which only that face
/// leans along ([`face_singled_out`]); with `flip` its other face, so `flip` swaps the two
/// distances there too. With `normals`, every edge is asked along its face's normal.
///
/// `None` where no tie sets a face and `normals` is off (up, down with `flip`, for all, as
/// SMLib takes it), and where the faces cannot be told (a mesh body, picks that do not each
/// take their own edge, a face its normal does not single out with `normals`). A tie's face its
/// normal does not single out keeps up (down) without `normals`.
fn first_directions(body: &Body, edges: &[Vec3], first: FirstFace, normals: bool) -> Option<Vec<Vec3>> {
    let up = looking(first);
    let (picked, _) = crate::blend_smlib::picked_edges(body, edges).ok()?;
    if picked.len() != edges.len() {
        return None;
    }
    // Two picks of one edge are one edge: each repeat takes its first pick's direction, as SMLib
    // takes it (`solidcraft_smlib::Brep::chamfer_sides_firsts`).
    let mut once: Vec<usize> = Vec::with_capacity(picked.len());
    for &e in &picked {
        if !once.contains(&e) {
            once.push(e);
        }
    }
    let form = body.ops_body()?;
    let (ops, order) = &*form;
    let unflipped = first_faces(body, ops, order, &once, FirstFace { flip: false, ..first })?;
    if !normals && !unflipped.iter().any(|&(_, tied)| tied) {
        return None;
    }
    let chosen = if first.flip { flipped_first_faces(body, ops, order, &once, &unflipped, first)? } else { unflipped };
    let mut firsts = Vec::with_capacity(once.len());
    for (&e, &(face, tied)) in once.iter().zip(&chosen) {
        if !(tied || normals) {
            firsts.push(up);
            continue;
        }
        match face_singled_out(ops, order, e, face) {
            Some(n) => firsts.push(n),
            None if !normals => firsts.push(up),
            None => return None,
        }
    }
    picked.iter().map(|e| once.iter().position(|g| g == e).and_then(|i| firsts.get(i).copied())).collect()
}

/// The face each of `once` (distinct edges, by index in `order`) takes a two-sided chamfer's first
/// distance along with `flip`, by index in `order`'s faces, and whether a tie set it, from
/// `unflipped` (each edge's face and tie without `flip`, [`first_faces`]): where a tie set the
/// face (the faces' order, kept across the faces tied edges share, or the surfaces), the edge's
/// other face; elsewhere the face leaning clearly more the other way, down, as SMLib takes it.
/// `None` where the kernel cannot tell.
fn flipped_first_faces(
    body: &Body,
    ops: &solidcore_ops::Body,
    order: &solidcore_ops::Order,
    once: &[usize],
    unflipped: &[(usize, bool)],
    first: FirstFace,
) -> Option<Vec<(usize, bool)>> {
    let down = first_faces(body, ops, order, once, FirstFace { flip: true, ..first })?;
    once.iter()
        .zip(unflipped)
        .zip(&down)
        .map(|((&e, &(face, tied)), &(down_face, _))| {
            if tied {
                let [(f0, _), (f1, _)] = solidcore_ops::edge_faces_along_ordered(ops, order, e, [0.0, 0.0, 1.0]).ok()?;
                Some((if face == f0 { f1 } else { f0 }, true))
            } else {
                Some((down_face, false))
            }
        })
        .collect()
}

/// For a two-sided chamfer of `seams` (each its edges, by a point on each) of a surface body
/// sewn from two (by [`crate::stitch`], whose history it carries), all chamfered together with
/// `first` as [`chamfer_sides`] builds them: the first seam across more than one face of either
/// body whose first distance would run along one body at some of its edges and along the other
/// at the rest, by its index in `seams`; `None` when each such seam keeps one. A seam between one
/// face of each body is never asked: it keeps the side each of its edges takes, as before
/// surfaces of several faces were taken, so a body of two faces (one surface each) is `None`
/// before anything else is read. The face each edge takes its first distance along is the one
/// the chamfer takes ([`first_faces`], [`flipped_first_faces`]),
/// and its body the stitch operand the history gives it. Refused, only where a seam crosses more
/// than two faces, when its points do not each take their own edge, the kernel cannot tell the
/// faces or the history does not say which body a face was sewn from.
pub fn sewn_seam_changing_chamfer_side(sewn: &Body, seams: &[Vec<Vec3>], first: impl Into<FirstFace>) -> Result<Option<usize>> {
    let first = first.into();
    sewn.require_brep("chamfer sides")?;
    // One face of each surface, as before #32028: nothing to ask, the old result kept.
    if sewn.face_count() <= 2 {
        return Ok(None);
    }
    let untold = || KernelError::Invalid("the chamfer's reference surface could not be told along a seam across several faces".into());
    let picks: Vec<Vec3> = seams.concat();
    let (picked, _) = crate::blend_smlib::picked_edges(sewn, &picks).map_err(|_| untold())?;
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
    let mut once: Vec<usize> = Vec::with_capacity(picked.len());
    for (_, these) in &asked {
        for &e in *these {
            if !once.contains(&e) {
                once.push(e);
            }
        }
    }
    let form = sewn.ops_body().ok_or_else(untold)?;
    let (ops, order) = &*form;
    let unflipped = first_faces(sewn, ops, order, &once, FirstFace { flip: false, ..first }).ok_or_else(untold)?;
    let chosen = if first.flip { flipped_first_faces(sewn, ops, order, &once, &unflipped, first).ok_or_else(untold)? } else { unflipped };
    let side = |e: &usize| {
        once.iter().position(|g| g == e).and_then(|i| chosen.get(i)).and_then(|&(face, _)| sewn_from(sewn, face)).map(|(operand, _)| operand)
    };
    for (k, these) in asked {
        let sides = these.iter().map(|e| side(e).ok_or_else(untold)).collect::<Result<Vec<usize>>>()?;
        if sides.iter().any(|s| Some(s) != sides.first()) {
            return Ok(Some(k));
        }
    }
    Ok(None)
}

/// A thread's end chamfered ([`solidcraft_kernel_api::EndChamfer`]): the cut by its cone, the
/// construction of an equal chamfer of a rim a modelled thread's groove crosses.
pub fn chamfer_end(body: &Body, end: &solidcraft_kernel_api::EndChamfer) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "chamfer_end");
    body.require_brep("chamfer")?;
    let ok = |x: f64| x.is_finite() && x > 1e-6 && x < 1e6;
    if !(ok(end.radius) && ok(end.distance) && ok(end.depth)) || !(end.centre.is_finite() && end.axis.is_finite()) || end.wall.is_nan() {
        return Err(KernelError::Invalid("a chamfered end's radius, distance and depth must be positive".into()));
    }
    crate::blend_smlib::chamfer_end(body, end)
}

/// [`chamfer`], and where SMLib refuses the equal chamfer of a single edge as too large or fails
/// it as an operation, the concave chamfer whose contact line runs off the flat face it rolls on,
/// built by carrying that face on ([`concave_overflow_round`]) as [`fillet_removing`] builds such
/// a round; where SMLib refuses several edges together, the picks whose chamfer carries a face on
/// are chamfered one at a time, after the others ([`lone_blends_in_turn`]), as the rounds are, or
/// those that fill a corner before those that cut into the wall behind it
/// ([`filling_blends_first`]);
/// where none of that applies, SMLib's error. The search for the largest chamfer that
/// fits ([`chamfer_max_why`]) explores with [`chamfer`], and past the walls' rims with
/// [`largest_past_rim`], then confirms its answer here. The two-distance and distance-and-angle
/// forms are carried on by [`chamfer_sides_carrying_face`].
pub fn chamfer_carrying_face(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    let mut op = attempts::begin("app.chamfer");
    op.note("picks", &edges.len());
    op.note("distance", &distance);
    let out = or_hole_named(body, edges, ("chamfer", distance), |b| chamfer_carrying_face_tried(b, edges, distance), |e| e);
    op.end(&out);
    out
}

/// [`chamfer_carrying_face`], each path it tries recorded ([`attempts`]).
fn chamfer_carrying_face_tried(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    match chamfer_in_one_go(body, edges, distance) {
        Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) if edges.len() > 1 => {
            let wall = breaks_through_a_wall(&e);
            or_refused(e, || {
                let built = attempts::run_opt("app.chamfer.lone_chamfers_in_turn", || {
                    lone_blends_in_turn(body, edges, distance, |out, at, stands_for| {
                        let next = chamfer_in_one_go(out, at, distance)?;
                        if let [i] = stands_for
                            && let Some(&pick) = edges.get(*i)
                        {
                            apart_from_the_others([body, &chamfer_in_one_go(body, &[pick], distance)?], [out, &next])?;
                        }
                        Ok((next, Vec::new()))
                    })
                })?;
                let built = match built {
                    Some(built) => Some(built),
                    None => attempts::run_opt("app.chamfer.filling_chamfers_first", || {
                        filling_blends_first(wall, body, edges, |out, at, _| Ok((chamfer_in_one_go(out, at, distance)?, Vec::new())))
                    })?,
                };
                Ok(built.map(|(b, _)| b))
            })
        }
        out => out,
    }
}

/// Whether a chamfer built in turn ([`lone_blends_in_turn`]) is the chamfer it is alone: it
/// changes the volume of the body the others left (`in_turn`, before and after it) by what it
/// changes that of the body picked on (`alone`, the same). Where another chamfer took part of the
/// face it runs up (a wall's foot and rim, whose legs together are longer than the wall), it is
/// cut off there, and the part would depend on which came first: refused, so that SMLib's refusal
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

/// [`chamfer_carrying_face`] in one go: SMLib's chamfers of `edges`, or where it refuses them,
/// what carries them on past their faces or cuts them off.
fn chamfer_in_one_go(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    let counted = solidcore_ops::square_wall_refusals();
    let one = |b: &Body| chamfer(b, edges, distance);
    let straight = |b: &Body| straight_over_mouths(b, one(b)?, edges, (Reaches::Within(distance), Beside::Unread), &one);
    match attempts::run("app.chamfer.smlib", || straight(body)) {
        // Just past the largest that fits, SMLib fails the chamfer as an operation (its status
        // 1001) rather than sizing it as too large; the error kinds say no more than that.
        Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) => or_refused(e, || {
            if let [pick] = edges
                && let Some(b) = attempts::run_opt("app.chamfer.concave_overflow_round", || {
                    concave_overflow_round(body, *pick, distance, PastTurn::SameSection, Beside::Unread, straight)
                })?
            {
                return Ok(Some(b));
            }
            // (#2695) a concave chamfer whose leg stands proud of the outside surface past the
            // walls' rims, clipped there
            if let Some(b) = attempts::run_opt("app.chamfer.filled_past_rim", || {
                filled_past_rim(body, edges, distance, |carried| chamfer(carried, edges, distance))
            })? {
                return Ok(Some(b));
            }
            // last, the chamfer cut off by an open run of walls square to its face
            // (solidcore#3466), as for a round ([`fillet_removing`])
            if solidcore_ops::square_wall_refusals() == counted {
                return Ok(None);
            }
            attempts::run_opt("app.chamfer.into_square_walls", || last_try(crate::blend_smlib::chamfer_into_square_walls(body, edges, distance)))
        }),
        plain => plain,
    }
}

/// [`chamfer_sides`], and where SMLib refuses the chamfer of a single edge (by two distances, or
/// by a distance and an angle) as too large or fails it as an operation, the concave chamfer
/// whose contact line runs off the flat face it rolls on, built by carrying that face on
/// ([`concave_overflow_round`]) as [`chamfer_carrying_face`] builds the equal one, and several
/// edges refused together in turn as it builds those; where that does not apply, SMLib's error.
///
/// The first distance stays along the face SMLib gives it on the body itself
/// ([`first_face_normal`]), and the angle is from that face: the body with the face carried on
/// is another body, whose edge may list its two faces the other way round, so there the chamfer
/// is asked along that face's normal, which only that face leans along.
///
/// By an angle the size is sampled first: a little past the largest that fits, the proof of one
/// held station by station ran for a minute before it failed (28 s a try, two tries), and
/// sampling refuses it as too large in 0.2 s. That refusal is the answer. One the sampling
/// builds, or refuses otherwise, is built and proved.
pub fn chamfer_sides_carrying_face(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: impl Into<FirstFace>) -> Result<Body> {
    use solidcore_ops::session::{chamfers_held_stationwise, tries_sizes, trying_sizes};
    let first = first.into();
    if matches!(side, ChamferSide::Angle(_)) && !tries_sizes() {
        let held = chamfers_held_stationwise();
        let tried = trying_sizes(|| chamfer_sides_in_full(body, edges, d1, side, first));
        // any other chamfer is built in full either way
        if chamfers_held_stationwise() == held || matches!(tried, Err(KernelError::TooLarge(_))) {
            return tried;
        }
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("chamfer"));
        }
    }
    chamfer_sides_in_full(body, edges, d1, side, first)
}

/// [`chamfer_sides_carrying_face`] without the sampling first.
fn chamfer_sides_in_full(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: FirstFace) -> Result<Body> {
    let mut op = attempts::begin("app.chamfer_sides");
    op.note("picks", &edges.len());
    op.note("d1", &d1);
    op.note("side", &format_args!("{side:?}"));
    let reach = chamfer_reach(d1, side);
    let out = or_hole_named(body, edges, ("chamfer", reach), |b| chamfer_sides_carrying_face_tried(b, edges, d1, side, first), |e| e);
    op.end(&out);
    out
}

/// How far a chamfer of `d1` and `side` reaches from its edge, for the faces it is carried on by.
///
/// The reach sizes only the slab the flat face is carried on as (four times the body's size and
/// the reach, each way from the edge). By an angle the second side's contact may lie further than
/// any multiple of the first distance: where it lies past the slab, the chamfer runs off the
/// slab's square end as it ran off the face, SMLib refuses it on the carried body too, and its
/// refusal stands.
fn chamfer_reach(d1: f64, side: ChamferSide) -> f64 {
    match side {
        ChamferSide::Distance(d2) => d1.max(d2),
        ChamferSide::Angle(_) => d1,
    }
}

/// How far a chamfer of `d1` and `side` reaches from its edge on a face, for the countersinks that
/// open there ([`straight_over_mouths`]).
fn chamfer_contact(d1: f64, side: ChamferSide) -> Reaches {
    match side {
        ChamferSide::Distance(d2) => Reaches::Within(d1.max(d2)),
        ChamferSide::Angle(angle) => Reaches::Angle(d1, angle),
    }
}

/// [`chamfer_sides_carrying_face`], each path it tries recorded ([`attempts`]).
fn chamfer_sides_carrying_face_tried(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: FirstFace) -> Result<Body> {
    match chamfer_sides_in_one_go(body, edges, d1, side, first) {
        Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) if edges.len() > 1 => or_refused(e, || {
            // Each step is on another body than the one before, so each edge keeps the first face
            // it has on `body`, by that face's normal there; where it cannot be told, SMLib's
            // refusal stands.
            let Some(firsts) = first_directions(body, edges, first, true) else { return Ok(None) };
            attempts::run_opt("app.chamfer_sides.lone_chamfers_in_turn", || {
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
            })
        }),
        out => out,
    }
}

/// A step of [`chamfer_sides_carrying_face`]'s turns: the chamfers of `edges`, `d1` along the face
/// of each that leans along its `firsts`. Where SMLib refuses them, a single one is carried on
/// past its flat face ([`concave_overflow_round`]), several are filled past the walls' rims
/// ([`filled_past_rim`]).
fn chamfer_sides_each_carrying(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, firsts: &[Vec3]) -> Result<Body> {
    let one = |on: &Body| crate::blend_smlib::chamfer_sides_each_along(on, edges, d1, side, firsts);
    let chamfered = |on: &Body| straight_over_mouths(on, one(on)?, edges, (chamfer_contact(d1, side), Beside::Unread), &one);
    match (chamfered(body), edges) {
        (Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })), [pick]) => {
            or_refused(e, || concave_overflow_round(body, *pick, chamfer_reach(d1, side), PastTurn::SameSection, Beside::Unread, chamfered))
        }
        (Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })), _) => or_refused(e, || {
            attempts::run_opt("app.chamfer_sides.filled_past_rim", || filled_past_rim(body, edges, chamfer_reach(d1, side), chamfered))
        }),
        (plain, _) => plain,
    }
}

/// [`chamfer_sides_carrying_face`] in one go: SMLib's chamfers of `edges`, or where it refuses
/// them, a single one carried on past its face, or all filled past the walls' rims.
fn chamfer_sides_in_one_go(body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: FirstFace) -> Result<Body> {
    let straight = |b: &Body, made: Body, normal: Vec3| {
        let along = |carried: &Body| crate::blend_smlib::chamfer_sides_along(carried, edges, d1, side, normal);
        straight_over_mouths(b, made, edges, (chamfer_contact(d1, side), Beside::Unread), &along)
    };
    let plain = attempts::run("app.chamfer_sides.smlib", || {
        let made = chamfer_sides(body, edges, d1, side, first)?;
        let [pick] = edges else { return Ok(made) };
        match first_face_normal(body, *pick, first) {
            Some(normal) => straight(body, made, normal),
            None => Ok(made),
        }
    });
    match plain {
        // As the equal chamfer: past its face SMLib refuses it as too large, and just past the
        // largest that fits it fails it as an operation (its status 1001).
        Err(e @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) => {
            let reach = chamfer_reach(d1, side);
            let built = or_refused(e, || {
                if let [pick] = edges {
                    // Deliberate: where the first face cannot be told, SMLib's refusal stands.
                    let Some(normal) = first_face_normal(body, *pick, first) else { return Ok(None) };
                    if let Some(b) = attempts::run_opt("app.chamfer_sides.concave_overflow_round", || {
                        concave_overflow_round(body, *pick, reach, PastTurn::SameSection, Beside::Unread, |carried| {
                            let made = crate::blend_smlib::chamfer_sides_along(carried, &[*pick], d1, side, normal)?;
                            straight(carried, made, normal)
                        })
                    })? {
                        return Ok(Some(b));
                    }
                }
                // (#2695) a concave chamfer whose leg stands proud of the outside surface past
                // the walls' rims, clipped there. The walls and the floor carried on lie on the
                // same surfaces, so each edge's first face on `body` is found there by its own
                // normal ([`first_directions`]); where it cannot be told, SMLib's refusal stands.
                let Some(firsts) = first_directions(body, edges, first, true) else { return Ok(None) };
                attempts::run_opt("app.chamfer_sides.filled_past_rim", || {
                    filled_past_rim(body, edges, reach, |carried| crate::blend_smlib::chamfer_sides_each_along(carried, edges, d1, side, &firsts))
                })
            });
            match (built, side) {
                // A search reads the refusal only for where to look next.
                (Err(KernelError::TooLarge(why)), ChamferSide::Distance(d2)) if !solidcore_ops::estimated_sizes() => {
                    // The search's own failed calls are not what this refusal tells of.
                    let code = crate::failure::code_for(&KernelError::TooLarge(why.clone()));
                    let why = with_scale_past_rim(body, edges, [d1, d2], first, why)?;
                    Err(crate::failure::remember(KernelError::TooLarge(why), code))
                }
                (built, _) => built,
            }
        }
        plain => plain,
    }
}

/// `why`, the refusal of a chamfer by the two distances `d` as too large, naming the largest scale
/// of them that builds past the walls' rims ([`largest_past_rim`]) where the scale SMLib names is
/// smaller: it knows only the chamfers that end on the walls.
fn with_scale_past_rim(body: &Body, edges: &[Vec3], d: [f64; 2], first: FirstFace, why: String) -> Result<String> {
    use solidcraft_kernel_api::fit::{BlendFit, named_blend_fit, scale_fit_note};
    let Some(BlendFit::Scale(named)) = named_blend_fit(&why) else { return Ok(why) };
    let Some(firsts) = first_directions(body, edges, first, true) else { return Ok(why) };
    let (past, _) = largest_past_rim(body, edges, d[0].max(d[1]), 1.0, |carried, scale| {
        crate::blend_smlib::chamfer_sides_each_along(carried, edges, d[0] * scale, ChamferSide::Distance(d[1] * scale), &firsts)
    })?;
    Ok(match past {
        Some((scale, _)) if scale > named => why.replace(&scale_fit_note(named), &scale_fit_note(scale)),
        _ => why,
    })
}

/// How far apart two leans (each a unit normal's component along a unit direction) must be for
/// the face that leans more to be taken as told: far above the rounding of a normal, so that the
/// same face leans more on every copy of the body.
const LEANS_APART: f64 = 1e-9;

/// Whether the second of an edge's two faces takes a two-sided chamfer's first distance, from
/// how far each leans along the chooser's direction, as SMLib decides it
/// (`solidcraft_smlib::Brep::chamfer_sides`): the second only where it leans more, so the first
/// where they lean alike. `None` where the leans differ by less than [`LEANS_APART`]: rounding
/// decides there, and SMLib's own copy of the body need not round as the copy asked here.
fn second_face_first(l0: f64, l1: f64) -> Option<bool> {
    (l0 == l1 || (l1 - l0).abs() > LEANS_APART).then_some(l1 > l0)
}

/// The outward unit normal, at the middle of the edge `pick` takes, of the face [`chamfer_sides`]
/// gives its first distance on `body` when it chamfers that edge alone. The edge's two faces and
/// how far each leans along up are the kernel's ([`solidcore_ops::edge_faces_along_ordered`]),
/// and so is the chosen face's normal there ([`solidcore_ops::Body::face_normal_at_edge`]). The
/// face leaning clearly more along up takes it (the other with `flip`), as SMLib decides it
/// ([`second_face_first`]). Where they lean exactly alike the first of them in the body's order
/// takes it, as SMLib gives it on `body` itself, and with `flip` the second: `flip` swaps the
/// two distances there too. Along a direction `first` gives, faces that lean alike but for
/// rounding are taken by their surfaces ([`ties_by_surface`]); by a surface `first` names, no lean
/// is read. The face is [`first_directions`]'s, as for edges filled past the rim.
///
/// `None` where the edge, its faces or the choice cannot be told (a mesh body, an edge not
/// between two faces, leans that rounding decides), and where its normal does not single the
/// face out ([`face_singled_out`]).
fn first_face_normal(body: &Body, pick: Vec3, first: impl Into<FirstFace>) -> Option<Vec3> {
    let first = first.into();
    let (picked, _) = crate::blend_smlib::picked_edges(body, &[pick]).ok()?;
    let [e] = picked.as_slice() else { return None };
    let form = body.ops_body()?;
    let (ops, order) = &*form;
    let [(f0, l0), (f1, l1)] = solidcore_ops::edge_faces_along_ordered(ops, order, *e, [0.0, 0.0, 1.0]).ok()?;
    if f0 == f1 {
        return None;
    }
    if first.along.is_none() && first.sewn_from.is_none() {
        second_face_first(l0, l1)?;
    }
    // the same rule as the edges filled past the rim
    match first_directions(body, &[pick], first, true)?.as_slice() {
        [n] => Some(*n),
        _ => None,
    }
}

/// The outward unit normal of `face`, one of the two faces of the edge `e` (both in `order`), at
/// the middle of the edge, where that face leans clearly more along it than the other
/// ([`LEANS_APART`]), so that a chamfer asked along it takes that face on any body; `None`
/// otherwise and where it cannot be told.
fn face_singled_out(ops: &solidcore_ops::Body, order: &solidcore_ops::Order, e: usize, face: usize) -> Option<Vec3> {
    let [x, y, z] = ops.face_normal_at_edge(order, e, face).ok()?.value;
    let n = Vec3::new(x, y, z);
    // the face by itself, not by its place
    let [(g0, a), (g1, b)] = solidcore_ops::edge_faces_along_ordered(ops, order, e, [x, y, z]).ok()?;
    let (mine, other) = if g0 == face {
        (a, b)
    } else if g1 == face {
        (b, a)
    } else {
        return None;
    };
    (mine - other > LEANS_APART).then_some(n)
}

/// The edge each pick takes, as a blend takes it (an index in the body's edge order, the order
/// of its mesh's edges): the nearest, and at a vertex where a seam or a smooth join meets a sharp
/// edge (a cylinder's seam at its rim), the sharp edge. Picks that find no edge are refused.
pub fn blend_edges(body: &Body, picks: &[Vec3]) -> Result<Vec<usize>> {
    crate::blend_smlib::picked_edges(body, picks).map(|(edges, _)| edges)
}

/// The least cosine between the direction an edge runs in and the one sought for the two to run
/// the same way ([`blend_edges_along`]): 30 degrees. An edge that crosses the one sought, as the
/// arc at the end of a round crosses the corner it rounded, is far past it. A rim moved off its
/// own hole's axis turns by less while it is moved by no more than half its radius.
const SAME_WAY: f64 = 0.866_025_403_784_438_6;

/// The same for an edge that lies beside the point sought and is the nearest one there: 60 degrees.
/// A boss that stands turned has its edge there; the edges that end at the copied one's corner
/// cross it at a right angle.
const TURNED: f64 = 0.5;

/// How far along the copied edge, as a part of the way to its farther end, an edge turned further may
/// lie. One that ends at the copied one's corner lies about the whole way off.
const BEFORE_ITS_END: f64 = 0.75;

/// How wide a chamfer may be beside the narrower of the two faces it joins ([`left_by_a_chamfer`]).
/// The sides of an octagon are as wide as each other, and none of them is a chamfer.
const NARROWER: f64 = 0.9;

/// The least cosine for the two sides of a chamfer to run alike ([`left_by_a_chamfer`]): 10 degrees,
/// as one that widens has them.
const ALONG: f64 = 0.984_807_753_012_208;

/// The edge a copied blend takes for each edge of `sought`, and the point to blend it at. That is
/// the edge [`blend_edges`] takes at the point sought, blended there, where it runs through that
/// point and the same way. Otherwise it is the edge nearest across it, its line or circle
/// continued past its ends, of the edges that are no seam and no smooth join, are within a blend's
/// reach of a pick, and either:
/// - lie beside the point and are turned from the copied edge by no more than [`TURNED`];
/// - are nearer than any of those and turned further, about the normal of a face of theirs, as on a
///   boss that stands turned, or a whole rim. Out at the copied edge's end ([`BEFORE_ITS_END`]), or
///   beside a blend that is there already ([`blended_beside`]), such an edge is not taken, and
///   neither is the next one: `None`;
/// - run the same way ([`SAME_WAY`]) and lie beside some of the copied edge, not wholly past its
///   end, where the next edge along one line begins.
///
/// An edge that lies past its end from the point and runs on smoothly into one that lies beside it is
/// left out: the round end of a short slot, near its straight side, is not another edge to choose.
///
/// Of edges along one line it is the nearer, and it is blended at its middle. `None` where there is
/// no such edge, where two are equally near (unless one runs on smoothly into the other), and where
/// the nearest one is what a chamfer left of the edge sought ([`left_by_a_chamfer`]). Picks near no
/// edge at all are refused, as [`blend_edges`] refuses them.
pub fn blend_edges_along(body: &Body, sought: &[EdgeSought]) -> Result<Vec<Option<(usize, Vec3)>>> {
    let at: Vec<Vec3> = sought.iter().map(|s| s.at).collect();
    let mut found = Vec::with_capacity(sought.len());
    for (s, e) in sought.iter().zip(blend_edges(body, &at)?) {
        found.push(if edge_runs_through(body, e, s)? { Some((e, s.at)) } else { None });
    }
    let missing: Vec<Vec3> = sought.iter().zip(&found).filter(|(_, f)| f.is_none()).map(|(s, _)| s.at).collect();
    if missing.is_empty() {
        return Ok(found);
    }
    let mut near = crate::blend_smlib::edges_near(body, &missing)?.into_iter();
    for (s, slot) in sought.iter().zip(&mut found) {
        if slot.is_none() {
            *slot = nearest_across(body, &near.next().unwrap_or_default(), s)?;
        }
    }
    Ok(found)
}

/// Whether edge `e` runs through the point sought, within the body's and that edge's tolerance and
/// the rounding of moving it there, and the way sought.
fn edge_runs_through(body: &Body, e: usize, s: &EdgeSought) -> Result<bool> {
    let allowed = body.tolerance() + body.edge_tolerance(e).unwrap_or(0.0) + 1e-12 * (1.0 + s.at.len());
    if crate::curvature_comb::edge_distance(body, e, s.at)?.is_none_or(|d| d > allowed) {
        return Ok(false);
    }
    Ok(crate::curvature_comb::edge_beside(body, e, s.at)?.is_none_or(|b| same_way(&b, s)))
}

fn same_way(b: &EdgeBeside, s: &EdgeSought) -> bool {
    within(b, s, SAME_WAY)
}

/// Whether the edge runs within the angle of cosine `least` of the way sought.
fn within(b: &EdgeBeside, s: &EdgeSought, least: f64) -> bool {
    s.along.is_none_or(|a| solidcore_ops::measure::directions_aligned(a.direction.into(), b.direction.into(), least, true))
}

/// Whether the edge has a face that looks the same way as one of the copied edge's faces: the two
/// are turned from each other about that face's normal.
fn turned_about_a_face(b: &EdgeBeside, s: &EdgeSought) -> bool {
    let (Some(own), Some(sought)) = (b.normals, s.along.and_then(|a| a.normals)) else { return false };
    own.iter().any(|n| sought.iter().any(|m| solidcore_ops::measure::directions_aligned((*n).into(), (*m).into(), ALONG, true)))
}

/// Whether edge `e` is a side of a chamfer that took the edge sought away: another edge runs along the
/// far side of one of its faces, and the faces beyond the two meet at an angle nearer the copied
/// edge's own than the faces of `e` do. Where `e` runs the way sought, the line where those two would
/// meet is also nearer to the point than `e`: over the narrow top of a ridge it is far off. Where `e`
/// is turned, the point may lie well beside the old edge, and that face is narrower than both instead.
/// A face that looks the way of one of the copied edge's own faces is no chamfer, however narrow: the
/// top of a ridge.
fn left_by_a_chamfer(body: &Body, e: usize, s: &EdgeSought) -> Result<bool> {
    let turn = |[a, b]: [Vec3; 2]| solidcore_ops::measure::cosine_between(a.into(), b.into());
    let Some(sought) = s.along.and_then(|a| a.normals) else { return Ok(false) };
    let want = turn(sought);
    let Some([one, two]) = crate::curvature_comb::edge_normals(body, e, s.at)? else { return Ok(false) };
    let Some(own) = crate::curvature_comb::edge_beside(body, e, s.at)? else { return Ok(false) };
    let Some(on) = crate::curvature_comb::edge_closest_point(body, e, s.at)? else { return Ok(false) };
    let off = (turn([one.1, two.1]) - want).abs();
    for ((chamfer, looks), (beside, normal)) in [(one, two), (two, one)] {
        if sought.iter().any(|n| turn([looks, *n]) >= ALONG) {
            continue;
        }
        for other in edges_of_face(body, chamfer) {
            if other == e {
                continue;
            }
            let Some(far) = crate::curvature_comb::edge_beside(body, other, s.at)? else { continue };
            if !solidcore_ops::measure::directions_aligned(own.direction.into(), far.direction.into(), ALONG, true) {
                continue;
            }
            let Some([a, b]) = crate::curvature_comb::edge_normals(body, other, s.at)? else { continue };
            let (beyond, far_normal) = if a.0 == chamfer { b } else { a };
            // equally near is no sign: a side of a hexagon between two others
            if (turn([normal, far_normal]) - want).abs() + 1e-6 >= off {
                continue;
            }
            let Some(foot) = crate::curvature_comb::edge_closest_point(body, other, s.at)? else { continue };
            if within(&own, s, ALONG) {
                let meeting =
                    solidcore_ops::measure::distance_to_meeting_line(s.at.into(), (on.into(), normal.into()), (foot.into(), far_normal.into()));
                if meeting.is_some_and(|d| d < own.across) {
                    return Ok(true);
                }
                continue;
            }
            let width = solidcore_ops::measure::distance_to_line(on.into(), own.direction.into(), foot.into());
            let narrower = width_from(body, beside, on, own.direction)?.min(width_from(body, beyond, foot, far.direction)?);
            if width < NARROWER * narrower {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn edges_of_face(body: &Body, face: usize) -> Vec<usize> {
    let loops = body.topology().face_edge_loops(face).unwrap_or_default();
    loops.into_iter().flatten().filter_map(|(e, _)| usize::try_from(e).ok()).collect()
}

/// How far face `face` reaches from the line through `on` along `direction`, by points of its edges.
fn width_from(body: &Body, face: usize, on: Vec3, direction: Vec3) -> Result<f64> {
    let mut most = 0.0_f64;
    for e in edges_of_face(body, face) {
        for p in crate::curvature_comb::edge_quarters(body, e)?.into_iter().flatten() {
            most = most.max(solidcore_ops::measure::distance_to_line(on.into(), direction.into(), p.into()));
        }
    }
    Ok(most)
}

/// Whether edge `e` lies out at the end of the copied edge, seen from the point sought. A closed edge
/// ends nowhere.
fn at_the_end(body: &Body, e: usize, b: &EdgeBeside, s: &EdgeSought) -> Result<bool> {
    let Some((along, end)) = s.along.and_then(|a| Some((a.direction, a.to_end?))) else { return Ok(false) };
    if b.to_end.is_none() {
        return Ok(false);
    }
    let Some(foot) = crate::curvature_comb::edge_closest_point(body, e, s.at)? else { return Ok(true) };
    Ok(solidcore_ops::measure::distance_along(s.at.into(), along.into(), foot.into()) >= BEFORE_ITS_END * end)
}

/// Whether something beside the point sought tells that the edge there is blended already, for an
/// edge `across` from it that is turned past [`TURNED`]: a smooth join nearer than that edge or
/// running the way sought, or a side of a chamfer among `fit`.
fn blended_beside(body: &Body, hidden: &[usize], fit: &[(usize, EdgeBeside)], across: f64, s: &EdgeSought) -> Result<bool> {
    let tie = (body.size() * 1e-6).max(1e-6);
    for &e in hidden {
        // (a seam has one face)
        if crate::curvature_comb::edge_normals(body, e, s.at)?.is_none() {
            continue;
        }
        let Some(b) = crate::curvature_comb::edge_beside(body, e, s.at)? else { continue };
        if b.past <= tie && (b.across <= across || same_way(&b, s)) {
            return Ok(true);
        }
    }
    for (e, _) in fit {
        if left_by_a_chamfer(body, *e, s)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether edge `e` lies on the line or circle of edge `of`, continued past its ends: three points
/// of `e` do, within `tie`. One could be where the two cross.
fn on_the_curve_of(body: &Body, of: usize, e: usize, tie: f64) -> Result<bool> {
    let Some(points) = crate::curvature_comb::edge_quarters(body, e)? else { return Ok(false) };
    for p in points {
        if crate::curvature_comb::edge_beside(body, of, p)?.is_none_or(|b| b.across > tie) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Of the edges `near`, the one [`blend_edges_along`] takes for `s`, with its middle.
fn nearest_across(body: &Body, near: &crate::blend_smlib::EdgesNear, s: &EdgeSought) -> Result<Option<(usize, Vec3)>> {
    let tie = (body.size() * 1e-6).max(1e-6);
    let mut fit: Vec<(usize, EdgeBeside)> = Vec::new();
    let mut turned: Option<(usize, EdgeBeside)> = None;
    for &e in &near.sharp {
        let Some(b) = crate::curvature_comb::edge_beside(body, e, s.at)? else { continue };
        let takes = if b.past <= tie {
            within(&b, s, TURNED)
        } else {
            same_way(&b, s) && s.along.and_then(|a| a.to_end).is_none_or(|end| b.past + tie < end)
        };
        if takes {
            fit.push((e, b));
        } else if b.past <= tie && turned_about_a_face(&b, s) && turned.is_none_or(|(_, t)| b.across < t.across) {
            turned = Some((e, b));
        }
    }
    // An edge past its end that runs on smoothly from one beside the point is that one's next piece.
    if fit.len() > 1 {
        let mut next: Vec<usize> = Vec::new();
        for &(e, _) in fit.iter().filter(|(_, b)| b.past <= tie) {
            next.extend(chain_of(body, &[e], &[])?);
        }
        fit.retain(|(e, b)| b.past <= tie || !next.contains(e));
    }
    let nearest = fit.iter().min_by(|a, b| a.1.across.total_cmp(&b.1.across)).copied();
    if let Some((e, b)) = turned.filter(|(_, t)| nearest.is_none_or(|(_, n)| t.across + tie < n.across)) {
        if at_the_end(body, e, &b, s)? || left_by_a_chamfer(body, e, s)? || blended_beside(body, &near.hidden, &fit, b.across, s)? {
            return Ok(None);
        }
        return Ok(crate::curvature_comb::edge_middle(body, e)?.map(|middle| (e, middle)));
    }
    let Some((nearest, near)) = nearest else { return Ok(None) };
    // the pieces of the nearest edge's own line or circle, and how far past each the point lies
    let mut pieces = vec![(nearest, near.past)];
    for &(e, b) in fit.iter().filter(|(e, _)| *e != nearest) {
        if on_the_curve_of(body, nearest, e, tie)? {
            pieces.push((e, b.past));
        } else if b.across <= near.across + tie {
            return Ok(None);
        }
    }
    let Some(&(taken, past)) = pieces.iter().min_by(|a, b| a.1.total_cmp(&b.1)) else { return Ok(None) };
    if pieces.iter().any(|(e, p)| *e != taken && *p <= past + tie) {
        // as near to two pieces: one blend takes both where they join smoothly, else it is a guess
        let chain = chain_of(body, &[taken], &[])?;
        if pieces.iter().any(|(e, p)| *p <= past + tie && !chain.contains(e)) {
            return Ok(None);
        }
    }
    if left_by_a_chamfer(body, taken, s)? {
        return Ok(None);
    }
    Ok(crate::curvature_comb::edge_middle(body, taken)?.map(|middle| (taken, middle)))
}

/// Whether each pick takes a smooth edge, as a blend takes it ([`blend_edges`]): its faces meet
/// tangentially all along it, so a blend of it is refused (there is nothing to round). An edge
/// solidcore's exact test leaves undecided is smooth where the blend would refuse it as smooth
/// ([`solidcore_ops::tangent::blend_finds_smooth_ordered`]).
pub fn smooth_picks(body: &Body, picks: &[Vec3]) -> Result<Vec<bool>> {
    let (edges, _) = crate::blend_smlib::picked_edges(body, picks)?;
    let proved = edges_within(body, &edges, TANGENT)?;
    let undecided: Vec<usize> = edges.iter().zip(&proved).filter(|(_, p)| p.is_none()).map(|(&e, _)| e).collect();
    let mut found = found_smooth(body, &undecided)?.into_iter();
    Ok(proved.into_iter().map(|p| p.unwrap_or_else(|| found.next() == Some(true))).collect())
}

/// Whether a blend of each of `edges` is refused as smooth, by solidcore's own test for a blend,
/// on one copy of `body` for them all; an edge it cannot test is not, so the blend is tried and
/// says why. Quick, and it answers where [`smooth_joins`], which proves its answer, leaves an edge
/// undecided; it proves nothing itself.
pub(crate) fn found_smooth(body: &Body, edges: &[usize]) -> Result<Vec<bool>> {
    if edges.is_empty() {
        return Ok(Vec::new());
    }
    let form = body.ops_body_result("smooth edges", || KernelError::Invalid("a mesh body has no smooth edges".into()))?;
    let (ops, order) = &*form;
    let test = |of: &[usize]| match solidcore_ops::tangent::blend_finds_smooth_ordered(ops, order, of) {
        Err(e) if stops(&e) => Err(crate::body::ops_failure("deciding which edges are smooth", e)),
        tested => Ok(tested.ok()),
    };
    if let Some(smooth) = test(edges)? {
        return Ok(smooth);
    }
    // One of them cannot be tested: each is asked alone, so the others keep their answers.
    edges.iter().map(|&e| Ok(test(&[e])?.is_some_and(|smooth| smooth.first() == Some(&true)))).collect()
}

/// The picked edges' tangent chains, for a blend that is to run along them: `picks` (each the
/// nearest edge of `body` to it), then a point on every other edge that continues one of them
/// tangentially (within 2°, [`solidcraft_geom::TANGENT_CHAIN`], at a shared vertex), until no more do. Each pick takes its edge as a
/// blend does (a pick at a vertex where a seam meets a rim takes the rim). An edge only one face
/// uses ends a chain, and so do a seam and a smooth edge (its two faces meet tangentially, within
/// 0.5°, all along it): they have no corner to round. A chain does not run on into an edge of the
/// other convexity (a boss's concave base running on tangentially as the convex rim of its
/// overhang): a round cannot pass from one side of the faces to the other, so it ends at that
/// vertex. Nor does it run on past a vertex where its edge's faces touch (a mitre's ellipse
/// where the two tubes are tangent): the crease closes up there.
/// Picks that find no edge are refused.
pub fn tangent_chain(body: &Body, picks: &[Vec3]) -> Result<Vec<Vec3>> {
    let (chain, picked) = picked_chain(body, picks)?;
    let mut out = picks.to_vec();
    for e in chain.into_iter().skip(picked) {
        out.push(crate::curvature_comb::edge_middle(body, e)?.ok_or_else(|| KernelError::Failed("a point on a chain edge".into()))?);
    }
    Ok(out)
}

/// The middles of the edges of `body` that a rolling offset rounds where both their faces are
/// among `moved`: convex edges for a body grown (`grown`), concave ones for a body shrunk. Smooth
/// edges (faces meeting tangentially) have no corner to round. Decided exactly from the record's
/// faces, edges and surfaces.
pub(crate) fn offset_round_edges(body: &Body, moved: &[usize], grown: bool) -> Result<Vec<Vec3>> {
    let rec = Faces::of(body)?;
    let mut is_moved = vec![false; rec.rec.faces.len()];
    for &f in moved {
        if let Some(slot) = is_moved.get_mut(f) {
            *slot = true;
        }
    }
    let between_moved: Vec<usize> = (0..rec.rec.edges.len())
        .filter(|&e| {
            let faces = rec.faces_of(e);
            faces.len() == 2 && faces.iter().all(|f| is_moved.get(*f as usize).copied().unwrap_or(false))
        })
        .collect();
    let smooth = smooth_joins(body, &between_moved)?;
    let mut out = Vec::new();
    for (&e, smooth) in between_moved.iter().zip(smooth) {
        let Some(edge) = rec.rec.edges.get(e) else { continue };
        if smooth {
            continue;
        }
        if convex_at(&rec, e, edge.vertices[0]) == Some(grown) {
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
    let (edges, _) = crate::blend_smlib::picked_edges(body, picks)?;
    edges
        .into_iter()
        .map(|e| crate::curvature_comb::edge_middle(body, e)?.ok_or_else(|| KernelError::Failed("a point on a picked edge".into())))
        .collect()
}

/// [`tangent_chain`] as the record's edge indices (the display's edge indices,
/// [`Body::edges`]): the edges `picks` take, each once, then the edges that continue them.
/// For a caller that shows the chain: it needs no point looked up on a tessellated edge.
pub fn tangent_chain_edges(body: &Body, picks: &[Vec3]) -> Result<Vec<usize>> {
    picked_chain(body, picks).map(|(chain, _)| chain)
}

/// [`tangent_chain`] of each of `groups` on its own, each point with the edge it takes: a pattern's
/// copies, every one with its picks. The picks are looked up and the body is made ready for the walk
/// once for all of them, where a [`tangent_chain`] for each does both again.
pub fn tangent_chains(body: &Body, groups: &[Vec<Vec3>]) -> Result<Vec<Vec<(usize, Vec3)>>> {
    let picks: Vec<Vec3> = groups.iter().flatten().copied().collect();
    if groups.iter().any(Vec::is_empty) || picks.is_empty() || picks.len() > MAX_BLEND_EDGES || picks.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges by finite points")));
    }
    let (edges, hidden) = crate::blend_smlib::picked_edges(body, &picks)?;
    let passed_over: Vec<usize> = hidden.iter().enumerate().filter(|(_, h)| **h).map(|(i, _)| i).collect();
    let mut taken = edges.into_iter().zip(picks);
    let picked: Vec<Vec<(usize, Vec3)>> = groups.iter().map(|group| taken.by_ref().take(group.len()).collect()).collect();
    let mut seeds: Vec<Vec<usize>> = Vec::with_capacity(picked.len());
    for group in &picked {
        let mut each: Vec<usize> = Vec::with_capacity(group.len());
        for (e, _) in group {
            if !each.contains(e) {
                each.push(*e);
            }
        }
        seeds.push(each);
    }
    let mut out = Vec::with_capacity(picked.len());
    for ((mut points, seeds), chain) in picked.into_iter().zip(&seeds).zip(chains_of(body, &seeds, &passed_over)?) {
        for e in chain.into_iter().skip(seeds.len()) {
            let middle = crate::curvature_comb::edge_middle(body, e)?.ok_or_else(|| KernelError::Failed("a point on a chain edge".into()))?;
            points.push((e, middle));
        }
        out.push(points);
    }
    Ok(out)
}

/// Whether the tangent chain of the edge at `pick` ([`tangent_chain`]) closes on itself: each
/// vertex of its edges is an end of two of them, as on a rim rounded at every corner. One radius
/// law runs along an open chain only ([`crate::fillet_variable_spline_chain`]).
pub fn tangent_chain_closes(body: &Body, pick: Vec3) -> Result<bool> {
    let (chain, _) = picked_chain(body, &[pick])?;
    let topology = body.topology();
    let mut ends: Vec<(u32, usize)> = Vec::new();
    for e in &chain {
        let vertices = topology.edge_vertices(*e).ok_or_else(|| KernelError::Failed("an edge of the chain".into()))?;
        for v in vertices {
            match ends.iter_mut().find(|(w, _)| *w == v) {
                Some((_, n)) => *n += 1,
                None => ends.push((v, 1)),
            }
        }
    }
    Ok(!ends.is_empty() && ends.iter().all(|&(_, n)| n == 2))
}

/// Points along each edge that `picks`' tangent chains run on into beyond the picked edges
/// themselves ([`tangent_chain`]): one list per such edge, in chain order, of `per_edge` points
/// spread evenly inside the edge, never at its ends (solidcore's
/// [`solidcore_ops::Body::edge_points`]; `per_edge` is held to 1 … its
/// [`solidcore_ops::EDGE_POINTS_MAX`]). For a caller that
/// checks which of those edges a blend left as they were: a blend may take part of an edge it
/// runs past the end of, so its middle alone does not tell. Picks that find no edge are
/// refused; a mesh body has no chain.
pub fn tangent_chain_beyond_points(body: &Body, picks: &[Vec3], per_edge: usize) -> Result<Vec<Vec<Vec3>>> {
    let (chain, picked) = picked_chain(body, picks)?;
    if chain.len() <= picked {
        // Nothing beyond the picks: no edge to look along, and no form of the body asked for.
        return Ok(Vec::new());
    }
    let most = usize::try_from(solidcore_ops::EDGE_POINTS_MAX).unwrap_or(1);
    let per_edge = if per_edge == 0 { 1 } else { per_edge.min(most) };
    let Some(form) = body.ops_body() else {
        return Err(KernelError::Invalid("a mesh body has no tangent chain".into()));
    };
    let (ops, order) = &*form;
    chain
        .into_iter()
        .skip(picked)
        .map(|e| {
            let points = ops.edge_points(order, e, per_edge).map_err(|err| KernelError::Failed(format!("points along a chain edge: {err}")))?;
            Ok(points.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect())
        })
        .collect()
}

/// The picked edges' tangent chain as the body's edge indices (the picked edges first, each
/// once), and how many of those the picks took.
fn picked_chain(body: &Body, picks: &[Vec3]) -> Result<(Vec<usize>, usize)> {
    if picks.is_empty() || picks.len() > MAX_BLEND_EDGES || picks.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid(format!("select 1…{MAX_BLEND_EDGES} edges by finite points")));
    }
    let (seeds, hidden) = crate::blend_smlib::picked_edges(body, picks)?;
    let mut picked: Vec<usize> = Vec::new();
    for e in seeds {
        if !picked.contains(&e) {
            picked.push(e);
        }
    }
    let chain = chain_of(body, &picked, &hidden)?;
    Ok((chain, picked.len()))
}

/// Faces meeting at an angle (radians) below this meet tangentially, a smooth edge with nothing
/// to round: the shaded view's ([`crate::smooth_edges::ANGLE`], half a degree), so an edge the
/// view draws can be rounded and one it hides is smooth. Which edges a chain continues through
/// is wider ([`solidcraft_geom::TANGENT_CHAIN`], 2°).
const TANGENT: f64 = crate::smooth_edges::ANGLE;

/// The point halfway along edge `e`.
fn edge_middle(rec: &Faces, e: usize) -> Option<Vec3> {
    let edge = rec.rec.edges.get(e)?;
    ExactCurve::read(edge.parameters()).ok().and_then(|c| c.point(0.5 * (edge.interval[0] + edge.interval[1])))
}

/// The point halfway along record edge `e` of `body`, if it has one.
pub(crate) fn edge_point(body: &Body, e: usize) -> Option<Vec3> {
    crate::curvature_comb::edge_middle(body, e).ok().flatten()
}

/// How far from a face's surface a point may lie for its normal there.
fn normal_reach(rec: &Faces) -> f64 {
    rec.rec.tolerance.max(1e-7) * 10.0
}

/// For each edge of `body`, how its faces meet, decided exactly ([`edges_within`] at
/// [`TANGENT`]): `Some(true)` tangentially all along it (smooth), `Some(false)` not (a crease a
/// round can go on), `None` where the exact test leaves it undecided. A cancel stops the work.
pub(crate) fn joins(body: &Body) -> Result<Vec<Option<bool>>> {
    let all: Vec<usize> = (0..body.record().edges.len()).collect();
    edges_within(body, &all, TANGENT)
}

/// Whether each of `edges` (record edges of `body`) has its two uses meeting tangentially (within
/// [`TANGENT`]) all along it: a smooth edge, with no corner to blend (a seam a face meets itself
/// across is one). An edge whose faces are tangent at one end only (a round running into a wall
/// it is tangent to where the wall meets its face) is a crease everywhere else, which is not
/// smooth; nor is a cusp, its faces folded back on each other (outward normals opposite), which
/// SMLib rounds like any other edge, nor an edge with other than two uses. Decided by
/// solidcore's exact test ([`solidcore_ops::tangent::edges_smooth_ordered`]); an edge it leaves
/// undecided is not smooth, as the tangent chain reads it ([`chain_of`]).
pub(crate) fn smooth_joins(body: &Body, edges: &[usize]) -> Result<Vec<bool>> {
    Ok(edges_within(body, edges, TANGENT)?.into_iter().map(|s| s == Some(true)).collect())
}

/// Whether each of `edges` (record edges of `body`) has its faces meeting within `angle`
/// radians (in `(0, π/2)`) all along it: solidcore's exact test
/// ([`solidcore_ops::tangent::edges_smooth_ordered`]), `None` for an edge it leaves undecided
/// or will not decide (a pcurve it reads as leaving its face's net): such an edge is not
/// taken as smooth, so the blend is tried rather than refused. A cancel or a spent budget
/// stops the work.
pub(crate) fn edges_within(body: &Body, edges: &[usize], angle: f64) -> Result<Vec<Option<bool>>> {
    if edges.is_empty() {
        return Ok(Vec::new());
    }
    // A body another kernel holds: its kernel's exact answer, when it gives one, so no record of
    // it is made.
    if let Some(given) = body.held_edges_within(edges, angle) {
        return Ok(given);
    }
    let form = body.ops_body_result("smooth edges", || KernelError::Invalid("a mesh body has no smooth edges".into()))?;
    let (ops, order) = &*form;
    let failed = |e| crate::body::ops_failure("deciding which edges are smooth", e);
    match solidcore_ops::tangent::edges_smooth_ordered(ops, order, edges, angle) {
        Ok(all) => Ok(all),
        Err(e) if stops(&e) => Err(failed(e)),
        Err(_) if edges.len() == 1 => Ok(vec![None]),
        // One edge the kernel will not decide: ask edge by edge, so the others keep theirs.
        Err(_) => edges
            .iter()
            .map(|&e| match solidcore_ops::tangent::edges_smooth_ordered(ops, order, &[e], angle) {
                Ok(one) => Ok(one.first().copied().flatten()),
                Err(e) if stops(&e) => Err(failed(e)),
                Err(_) => Ok(None),
            })
            .collect(),
    }
}

/// Whether solidcore's failure stops the work (a cancel, a spent budget, a bad argument), rather
/// than leaving one edge undecided.
fn stops(e: &solidcore_ops::Error) -> bool {
    matches!(
        e,
        solidcore_ops::Error::Reentered | solidcore_ops::Error::Cancelled | solidcore_ops::Error::OutOfFuel { .. } | solidcore_ops::Error::Argument
    )
}

/// [`smooth_joins`] of the one edge `e`.
#[cfg(test)]
fn smooth_join(rec: &Faces, e: usize) -> Result<bool> {
    Ok(smooth_joins(&rec.body, &[e])?.first().copied().unwrap_or(false))
}

/// `seeds` (edges in the record's order, each once), then every other edge that continues one
/// of them tangentially, as [`tangent_chain`] follows them; `hidden` marks the edges a pick
/// passes over. The walk is solidcore's ([`solidcore_ops::tangent_chain_with`]): edges continue
/// within [`solidcraft_geom::TANGENT_CHAIN`], an edge is smooth within [`TANGENT`], and a chain
/// stops where the crease of two curved faces closes.
fn chain_of(body: &Body, seeds: &[usize], hidden: &[bool]) -> Result<Vec<usize>> {
    let passed_over: Vec<usize> = hidden.iter().enumerate().filter(|(_, h)| **h).map(|(i, _)| i).collect();
    // A body another kernel holds: its kernel's walk, when it gives one, so no record of it is made.
    let asked = solidcraft_kernel_api::ChainAngles { join: solidcraft_geom::TANGENT_CHAIN, smooth: TANGENT, stop_where_creases_close: true };
    if let Some(given) = body.held_tangent_chain(seeds, &passed_over, asked) {
        return Ok(given);
    }
    chain_walk(body, seeds, &passed_over, asked)
}

/// [`chain_of`] for each of `seeds`, `passed_over` the edges a pick passed over: one walk each, on
/// one copy of the body.
fn chains_of(body: &Body, seeds: &[Vec<usize>], passed_over: &[usize]) -> Result<Vec<Vec<usize>>> {
    let asked = solidcraft_kernel_api::ChainAngles { join: solidcraft_geom::TANGENT_CHAIN, smooth: TANGENT, stop_where_creases_close: true };
    if let Some(given) = seeds.iter().map(|s| body.held_tangent_chain(s, passed_over, asked)).collect::<Option<Vec<_>>>() {
        return Ok(given);
    }
    let angles = solidcore_ops::ChainAngles { join: asked.join, smooth: asked.smooth, stop_where_creases_close: asked.stop_where_creases_close };
    let form = body.ops_body_result("tangent chain", || KernelError::Invalid("a mesh body has no tangent chain".into()))?;
    let (ops, order) = &*form;
    let chains = solidcore_ops::tangent_chains_with(ops, order, seeds, passed_over, angles)
        .map_err(|e| crate::body::ops_failure("following the tangent chain", e))?;
    Ok(chains.into_iter().map(|c| c.members).collect())
}

/// solidcore's walk of the tangent chain of `seeds` on `body` ([`chain_of`]), `passed_over` the
/// edges a pick passed over: what the loopback kernel answers for a body it holds.
pub(crate) fn chain_walk(body: &Body, seeds: &[usize], passed_over: &[usize], asked: solidcraft_kernel_api::ChainAngles) -> Result<Vec<usize>> {
    let angles = solidcore_ops::ChainAngles { join: asked.join, smooth: asked.smooth, stop_where_creases_close: asked.stop_where_creases_close };
    let form = body.ops_body_result("tangent chain", || KernelError::Invalid("a mesh body has no tangent chain".into()))?;
    let (ops, order) = &*form;
    let chain = solidcore_ops::tangent_chain_with(ops, Some(order), seeds, passed_over, angles)
        .map_err(|e| crate::body::ops_failure("following the tangent chain", e))?;
    Ok(chain.members)
}

/// Whether edges `a` and `b` lie between the same two faces.
fn same_faces(rec: &Faces, a: usize, b: usize) -> bool {
    let (fa, fb) = (rec.faces_of(a), rec.faces_of(b));
    fa.len() == 2 && fa == fb
}

/// Whether the faces of edge `e` touch at its end `v` while crossing along it: the crease closes
/// up there ([`crease_closings`]), as two tubes meeting at a mitre are tangent at the ends of its
/// ellipse's minor axis. A chain ends there: the edge past it is another to blend (there of the
/// other convexity, which [`convex_at`] cannot tell at `v`, where the faces are alike).
/// Only an edge between two curved faces is asked: a plane's crease with a curved face does not
/// close at a point.
fn closes_at(rec: &Faces, e: usize, v: u32) -> bool {
    let Some(edge) = rec.rec.edges.get(e) else { return false };
    edge.vertices.contains(&v) && between_curved(&rec.rec, e) && rec.closes(v)
}

/// Whether edge `e` of `rec` lies between two faces, neither of them a plane: where a crease can
/// turn over or close (two planes meet at one angle all along their line, and a plane with a
/// curved face does not come to touch it at a point of their edge).
fn between_curved(rec: &Brep, e: usize) -> bool {
    let Some(edge) = rec.edges.get(e) else { return false };
    let curved = |f: u32| rec.faces.get(f as usize).is_some_and(|x| !matches!(x.surface, Surface::Plane { .. } | Surface::PlaneThrough { .. }));
    let [a, b] = edge.uses.as_slice() else { return false };
    a.face != b.face && curved(a.face) && curved(b.face)
}

/// The edges of `body` (a boolean's result) whose crease can turn over, for
/// [`split_crease_flips`] to look at: each between two curved faces ([`between_curved`]), not
/// one the result has whole or in part from one operand between faces all of that operand ([`carried`]:
/// that edge and its two faces lie as they did there, and a boolean looked it over when it
/// made that operand), and not between two cylinders that touch nowhere
/// ([`cylinders_touch`]: their normals are never parallel, so the crease keeps its side all
/// along). Every edge between curved faces that the body's history does not cover.
pub(crate) fn crease_candidates(body: &Body) -> Vec<usize> {
    let rec = body.kernel_record();
    let history = body.history().filter(|h| h.edges.len() == rec.edges.len() && h.faces.len() == rec.faces.len());
    let carried = |e: usize| history.is_some_and(|h| carried(h, e));
    (0..rec.edges.len()).filter(|&e| between_curved(rec, e) && !carried(e) && cylinders_touch(rec, e) != Some(false)).collect()
}

/// Whether `history` has edge `e` from one operand's edges alone, between two faces that come
/// from that operand's faces alone: the same crease as the operand had. An edge where faces of
/// two operands meet (a mitre's ellipse after a union, even along an operand's edge) is not.
fn carried(history: &crate::history::History, e: usize) -> bool {
    use crate::history::{EdgeOrigin, FaceOrigin};
    let Some(prov) = history.edges.get(e) else { return false };
    let mut from = prov.origins.iter().map(|o| match o {
        EdgeOrigin::Edge { operand, .. } => Some(*operand),
        EdgeOrigin::Meet { .. } => None,
    });
    let Some(Some(k)) = from.next() else { return false };
    if !from.all(|o| o == Some(k)) || prov.faces.len() != 2 {
        return false;
    }
    prov.faces.iter().all(|&f| {
        history
            .faces
            .get(f)
            .is_some_and(|fp| !fp.origins.is_empty() && fp.origins.iter().all(|o| matches!(o, FaceOrigin::Face { operand, .. } if *operand == k)))
    })
}

/// For an edge of `rec` between two cylinders, whether they can touch
/// ([`solidcore_ops::measure::cylinders_touch`]): where they cannot, their normals are never
/// parallel and the crease keeps its side all along. `None` for an edge not between two
/// cylinders.
fn cylinders_touch(rec: &Brep, e: usize) -> Option<bool> {
    let [a, b] = rec.edges.get(e)?.uses.as_slice() else { return None };
    let surface = |f: u32| rec.faces.get(f as usize).map(|x| &x.surface);
    solidcore_ops::measure::cylinders_touch(surface(a.face)?, surface(b.face)?)
}

/// Outcome of [`crease_closings_read`]: distinguishes a settled answer (which
/// [`crate::topo::RunningOn`] may keep) from a transient interruption (`Reentered`, `Cancelled`,
/// `OutOfFuel`) that a later ask should retry.
pub(crate) enum CreaseClosings {
    /// Sorted record vertex indices where a crease closes (empty for a mesh or a body whose
    /// conversion is refused for good).
    Known(Vec<usize>),
    /// The kernel deterministically refused the crease query for this body's record: keep pieces
    /// apart at candidate vertices, and allow the table to be kept so later hovers do not repeat
    /// the same rebuild and refusal.
    Refused,
    /// The conversion or crease query was interrupted (`Reentered`, `Cancelled`, `OutOfFuel`):
    /// keep pieces apart for this ask and leave the table incomplete so a later ask retries.
    Interrupted,
}

/// The record vertices of `body` where a crease closes, sorted: two edges that are not seams
/// meet there, between faces that touch there but cross along the edges (the kernel's
/// [`solidcore_ops::Body::crease_closings`], within [`TANGENT`]). None for a body the kernel
/// cannot read, or where it cannot answer.
pub(crate) fn crease_closings(body: &Body) -> Vec<usize> {
    match crease_closings_read(body) {
        CreaseClosings::Known(closings) => closings,
        CreaseClosings::Refused | CreaseClosings::Interrupted => Vec::new(),
    }
}

/// [`crease_closings`], distinguishing a settled result ([`CreaseClosings::Known`] or a
/// deterministic kernel refusal [`CreaseClosings::Refused`]) from a transient interruption
/// ([`CreaseClosings::Interrupted`]) that a caller caching the table must not keep. A body with
/// no form for good (a mesh, a refused conversion) has no closings, every time.
pub(crate) fn crease_closings_read(body: &Body) -> CreaseClosings {
    if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) {
        return CreaseClosings::Interrupted;
    }
    // the form only for this look: the body keeps its record alone (#19629)
    let form = match body.ops_body_unkept_read() {
        Ok(Some(form)) => form,
        Ok(None) => return CreaseClosings::Known(Vec::new()),
        Err(()) => return CreaseClosings::Interrupted,
    };
    let (ops, order) = &*form;
    match crate::watch::under_stop(|| ops.crease_closings(order, TANGENT)) {
        Ok(closings) => CreaseClosings::Known(closings),
        Err(e @ (solidcore_ops::Error::Reentered | solidcore_ops::Error::Cancelled | solidcore_ops::Error::OutOfFuel { .. })) => {
            log::debug!("no crease closings (interrupted): {e}");
            CreaseClosings::Interrupted
        }
        Err(e) => {
            log::debug!("no crease closings: {e}");
            CreaseClosings::Refused
        }
    }
}

/// `body` with each edge cut where its crease turns over ([`solidcore_ops::Body::crease_turns`]):
/// two tubes mitred meet along an ellipse that is convex on one side of the bend and concave
/// on the other, the tubes tangent where it turns over; there it is two edges, each a blend
/// takes on its own (a round cannot pass from one side of the faces to the other), as a part
/// another CAD made has them. The history is over `body`'s own operands (`body`'s composed with
/// the cut's), the operation that made it having taken `operands`; its unchecked faces
/// ([`Body::unchecked_faces`]) stay unchecked, and nothing else of `body` is kept: the caller carries what its operands' faces stood for over afterwards. `None` where
/// no edge turns over (or the body is none the kernel holds, or the cut does not apply); `body`
/// stands then.
pub(crate) fn split_crease_flips(body: &Body, operands: &[&Body]) -> Result<Option<Body>> {
    // only the edges whose crease can turn over are looked at ([`crease_candidates`]): a drilled
    // block, a rod with pins and a boss joined to a filleted plate have none, and build no form
    let edges = crease_candidates(body);
    if edges.is_empty() {
        return Ok(None);
    }
    // the form only for this look: the result keeps its record alone until a use asks (#19629)
    let Some(form) = body.ops_body_unkept() else { return Ok(None) };
    let (ops, order) = &*form;
    // an edge the kernel cannot decide gives no cut and stays whole
    let cuts = ops
        .crease_turns(order, &edges, crate::smooth_edges::ANGLE)
        .map_err(|e| crate::body::ops_failure("finding where edges' creases turn over", e))?;
    if cuts.is_empty() {
        return Ok(None);
    }
    let Some((split, history)) = solidcore_ops::trim::split_edges_at(ops, order, &cuts)
        .map_err(|e| crate::body::ops_failure("cutting edges where their crease turns over", e))?
    else {
        return Ok(None);
    };
    let (record, _) = split.to_record().map_err(|e| crate::body::ops_failure("cutting edges where their crease turns over", e))?;
    let history = crate::record::from_ops_edit(&record, history, &BTreeSet::new());
    // each face is one of `body`'s, unchecked as it was: a cut proves nothing
    let unchecked = crate::rigor::unchecked_from(&history, &[body]);
    let cut = Body::from_record(record)?.with_unchecked_faces(unchecked).with_history_counts(history, &crate::record::counts(&[body]))?;
    let Some(over) = body.history() else { return Ok(Some(cut.without_history())) };
    let composed = cut.history().and_then(|h| h.clone().substituted(0, over).ok());
    Ok(Some(cut.with_checked_history(composed, &crate::record::counts(operands))))
}

/// The picked `edges` (the body's edge indices, as a blend resolves its picks) in groups to blend
/// one after another, each pick by its place in `edges`: two edges that end at one vertex where
/// both their creases close up ([`closes_at`]), as the halves of a mitre's ellipse do where its
/// tubes are tangent, go in different groups, as no blend corner joins two blends that each
/// narrow to nothing there. Picks that meet at a vertex where their creases do not close (the
/// pieces a seam cuts one half of the ellipse into) are one run and always go together; the
/// runs are given groups so that no two runs that meet where they close share one. `None` where
/// no two picks meet so: one blend takes them all.
pub(crate) fn closing_groups(body: &Body, edges: &[usize]) -> Result<Option<Vec<Vec<usize>>>> {
    let rec = Faces::of(body)?;
    let ends = |e: usize| rec.rec.edges.get(e).map(|x| x.vertices);
    let closes = |a: usize, b: usize, v: u32| same_faces(&rec, a, b) && closes_at(&rec, a, v) && closes_at(&rec, b, v);
    Ok(groups_apart(edges, ends, closes))
}

/// The picked `edges` (as [`closing_groups`] takes them) in groups to blend one after another
/// where two of them run on into each other past a step (a plate's edge into the edge of a
/// leaning wall that stands on it, the wall's front between their other faces), or as a concave
/// edge into a convex one that shares no face with it: solidcore says which goes first
/// ([`solidcore_ops::run_on_turns_ordered`]). `None` where no two do, where no order keeps to
/// every such vertex, or where the kernel will not say: the caller keeps its refusal. A cancel or
/// a spent budget stops the work.
pub(crate) fn run_on_groups(body: &Body, edges: &[usize]) -> Result<Option<Vec<Vec<usize>>>> {
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    match crate::watch::under_stop(|| solidcore_ops::run_on_turns_ordered(ops, order, edges)) {
        Ok(groups) => Ok(groups),
        Err(e) if stops(&e) => Err(crate::body::ops_failure("ordering rounds that run on into each other", e)),
        Err(_) => Ok(None),
    }
}

/// [`closing_groups`] over the picked `edges`, each edge's end vertices from `ends`, and
/// `closes(a, b, v)` whether the creases of edges `a` and `b` both close at their vertex `v`.
/// Picks go in different groups only where two of them meet so: where none do (most blends:
/// a hole's rims, a plate's outline), the answer is `None` without [`groups_of_runs`]' pass
/// over every pair of picks and of runs.
fn groups_apart(edges: &[usize], ends: impl Fn(usize) -> Option<[u32; 2]>, closes: impl Fn(usize, usize, u32) -> bool) -> Option<Vec<Vec<usize>>> {
    if !picks_meet_closing(edges, &ends, &closes) {
        return None;
    }
    groups_of_runs(edges, &ends, &closes)
}

/// Whether two different edges of `edges` end at one vertex where both their creases close
/// (`closes`), the only picks [`groups_of_runs`] keeps apart. Each edge is listed at its end
/// vertices, and only edges listed at the same vertex are asked.
fn picks_meet_closing(edges: &[usize], ends: &impl Fn(usize) -> Option<[u32; 2]>, closes: &impl Fn(usize, usize, u32) -> bool) -> bool {
    let mut at: Vec<(u32, usize)> = Vec::new();
    for &e in edges {
        if let Some([v, w]) = ends(e) {
            at.push((v, e));
            if w != v {
                at.push((w, e));
            }
        }
    }
    at.sort_unstable();
    at.dedup();
    at.chunk_by(|x, y| x.0 == y.0).any(|meet| meet.iter().enumerate().any(|(k, &(v, a))| meet.iter().skip(k + 1).any(|&(_, b)| closes(a, b, v))))
}

/// [`closing_groups`]' grouping, every pick asked against every other ([`groups_apart`]).
fn groups_of_runs(
    edges: &[usize],
    ends: &impl Fn(usize) -> Option<[u32; 2]>,
    closes: &impl Fn(usize, usize, u32) -> bool,
) -> Option<Vec<Vec<usize>>> {
    let shared = |a: usize, b: usize| -> Vec<u32> {
        match (ends(a), ends(b)) {
            (Some(va), Some(vb)) => va.iter().copied().filter(|v| vb.contains(v)).collect(),
            _ => Vec::new(),
        }
    };
    // each pick's run: picks the same edge as another, or meeting it where the crease is open
    let mut run: Vec<usize> = (0..edges.len()).collect();
    let find = |run: &Vec<usize>, mut i: usize| {
        for _ in 0..run.len() {
            match run.get(i) {
                Some(&p) if p != i => i = p,
                _ => break,
            }
        }
        i
    };
    for (i, &a) in edges.iter().enumerate() {
        for (j, &b) in edges.iter().enumerate().take(i) {
            if a == b || shared(a, b).into_iter().any(|v| !closes(a, b, v)) {
                let (ri, rj) = (find(&run, i), find(&run, j));
                if let Some(slot) = run.get_mut(ri) {
                    *slot = rj;
                }
            }
        }
    }
    let roots: Vec<usize> = (0..edges.len()).map(|i| find(&run, i)).collect();
    let mut runs: Vec<usize> = roots.clone();
    runs.sort_unstable();
    runs.dedup();
    // runs that meet where both creases close may not share a group
    let apart = |x: usize, y: usize| {
        edges.iter().enumerate().filter(|(i, _)| roots.get(*i) == Some(&x)).any(|(_, &a)| {
            edges.iter().enumerate().filter(|(j, _)| roots.get(*j) == Some(&y)).any(|(_, &b)| shared(a, b).into_iter().any(|v| closes(a, b, v)))
        })
    };
    let mut run_group: Vec<(usize, usize)> = Vec::with_capacity(runs.len());
    for &r in &runs {
        let taken: Vec<usize> = run_group.iter().filter(|&&(other, _)| apart(r, other)).map(|&(_, g)| g).collect();
        run_group.push((r, (0..=taken.len()).find(|g| !taken.contains(g)).unwrap_or(0)));
    }
    let group: Vec<usize> = roots.iter().map(|root| run_group.iter().find(|(r, _)| r == root).map_or(0, |&(_, g)| g)).collect();
    let count = group.iter().copied().max().map_or(0, |m| m + 1);
    if count < 2 {
        return None;
    }
    Some((0..count).map(|g| (0..edges.len()).filter(|&i| group.get(i) == Some(&g)).collect()).collect())
}

/// Whether edge `e` is convex at its end `v` (its faces meet at less than 180° inside the body):
/// the direction into its second face, square to it, points against its first face's outward
/// normal. A face lies to the left of its loop seen from its surface's natural normal. None for an
/// edge without exactly two uses, or where a normal cannot be found.
pub(crate) fn convex_at(rec: &Faces, e: usize, v: u32) -> Option<bool> {
    let accept = normal_reach(rec);
    let edge = rec.rec.edges.get(e)?;
    let [ua, ub] = edge.uses.as_slice() else { return None };
    let forward_b = match rec.rec.faces.get(ub.face as usize)?.loops.get(ub.r#loop as usize)? {
        Loop::Edges { edges } => edges.get(ub.position as usize)?.forward,
        Loop::Vertex { .. } => return None,
    };
    let p = rec.point(v)?;
    let along = rec.tangent(e, edge.vertices[0] != v)?;
    let natural_b = rec.normal_at(ub.face as usize, p, accept)? * rec.side(ub.face as usize)?;
    let into_b = natural_b.cross(if forward_b { along } else { along * -1.0 });
    Some(into_b.dot(rec.normal_at(ua.face as usize, p, accept)?) < 0.0)
}

/// After a blend of exactly `edges` (the record's edges the picks took) has FAILED: the middle
/// of the first edge one of them runs on into tangentially that is not blended with them, if
/// any (solidcore's walk, [`chain_of`]; `hidden` marks the edges a pick passes over). Asked
/// only once the blend has failed, never before it: it decides nothing, it only names why a
/// tangent chain cut short may be the cause ([`with_continuation`]). A walk that fails names
/// nothing.
fn continued_into(body: &Body, edges: &[usize], hidden: &[bool]) -> Option<Vec3> {
    let mut seeds: Vec<usize> = Vec::new();
    for &e in edges {
        if !seeds.contains(&e) {
            seeds.push(e);
        }
    }
    let next = *chain_of(body, &seeds, hidden).ok()?.get(seeds.len())?;
    crate::curvature_comb::edge_middle(body, next).ok().flatten()
}

/// A blend's failure `e` on exactly `edges` of `body` (the record's edges the picks took),
/// with the tangent-chain note where a picked edge continues tangentially into an edge left
/// out ([`continued_into`], asked only now): solidcore blends a tangent chain as one sequence
/// and could not end the blend there, so the reason and the way out are named. A failure that
/// already says so (solidcore's typed `ContinuesInto`) is left as it is.
pub(crate) fn noting_continuation(e: KernelError, body: &Body, edges: &[usize], hidden: &[bool]) -> KernelError {
    if e.to_string().contains("continues tangentially") {
        return e;
    }
    with_continuation(e, continued_into(body, edges, hidden))
}

/// A blend's failure where a picked edge continues tangentially into `next`, an edge left out
/// ([`continued_into`]): the note is appended, the failure's kind and code kept.
pub(crate) fn with_continuation(e: KernelError, next: Option<Vec3>) -> KernelError {
    let Some(p) = next else { return e };
    let why = format!(
        " (a picked edge continues tangentially into the edge at ({:.3}, {:.3}, {:.3}), which is not blended with it, and the blend \
         cannot end there: with tangent propagation on, tangent_chain: true, its tangent chain is blended as one)",
        p.x, p.y, p.z
    );
    crate::failure::and_said(e, &why)
}

/// [`noting_continuation`], then [`noting_loose_edge`]: what may be behind a blend's failure `e`
/// on exactly `edges` of `body`, `sizes` its radii or distances, asked only once it has failed.
pub(crate) fn noting_causes(e: KernelError, body: &Body, edges: &[usize], hidden: &[bool], sizes: &[f64]) -> KernelError {
    noting_loose_edge(noting_continuation(e, body, edges, hidden), body, edges, sizes)
}

/// How many times the body's tolerance an imported edge's own has to be before a failed blend of
/// any size is put down to it ([`noting_loose_edge`]). Measured on a cylinder wider than its rims
/// and a block with a bowed edge, in files accurate to 1e-7 to 1e-4 mm: chamfers began to fail at
/// a gap of 60 to 90 times that, fillets later, and the STEP reader gives an edge two to three
/// times its gap as its tolerance.
const LOOSE_IMPORTED_EDGE: f64 = 130.0;

/// The part of a blend's size an imported edge's tolerance has to pass to be behind its failure
/// though it is under [`LOOSE_IMPORTED_EDGE`]. Measured on the same parts with sizes of 0.05 to
/// 2 mm in coarser files: blends began to fail at a gap of 2.5 % of the size, two to three times
/// that as the edge's tolerance.
const LOOSE_FOR_SIZE: f64 = 0.04;

/// How many times the body's tolerance an edge's has to be to count as off its faces at all: at
/// less, the gap is about what the file says it is accurate to. For an edge the picked one meets
/// at a corner this is enough: the blend ends on it, and on the measured block rounds of 8 mm
/// began to fail beside an edge bowed 3 times the file's accuracy, rounds of 1 mm at 20 times.
const OFF_ITS_FACES: f64 = 5.0;

/// A blend's failure `e` on `edges` of `body` (the record's) with `sizes` (its radii or
/// distances), naming the loosest imported edge among them where it is loose enough to stop a
/// blend ([`LOOSE_IMPORTED_EDGE`], [`LOOSE_FOR_SIZE`]), or else among those they meet at a corner
/// ([`OFF_ITS_FACES`]; #39712), a face's own seam aside: the import takes such an edge and most
/// operations work on it, but a blend trims both faces back to it and can find them apart. A
/// closer edge is not named: the blend failed for something else. Only a failure of the operation
/// gets the note: a refusal (too large, not blendable) names its own reason. An edge counts as
/// imported where every face beside it is ([`crate::FaceSource::Imported`]); a step that keeps no
/// sources, as a blend does, leaves none to name.
pub(crate) fn noting_loose_edge(e: KernelError, body: &Body, edges: &[usize], sizes: &[f64]) -> KernelError {
    if !matches!(e, KernelError::Failed(_) | KernelError::Wrapper { .. }) || e.to_string().contains(LOOSE_EDGE) {
        return e;
    }
    match loose_imported_edge(body, edges, sizes) {
        Some((at, tolerance)) => crate::failure::and_said(e, &format!(" ({})", loose_edge_note(at, tolerance, body.tolerance()))),
        None => e,
    }
}

/// The edge [`noting_loose_edge`] names: a point on it and its tolerance (mm).
fn loose_imported_edge(body: &Body, edges: &[usize], sizes: &[f64]) -> Option<(Vec3, f64)> {
    let sources = body.face_sources()?;
    let rec = crate::native::shared_brep_record(body).ok()?;
    let over = loose_over(rec.tolerance, sizes);
    let corners: BTreeSet<u32> = edges.iter().filter_map(|&e| rec.edges.get(e)).flat_map(|e| e.vertices).collect();
    let (edge, tolerance) = loosest_imported_edge(&rec, sources, over, |i, _| edges.contains(&i)).or_else(|| {
        let seam = |e: &solidcore_record::brep::Edge| e.uses.windows(2).all(|u| matches!(u, [a, b] if a.face == b.face));
        let beside = |i: usize, e: &solidcore_record::brep::Edge| !edges.contains(&i) && !seam(e) && e.vertices.iter().any(|v| corners.contains(v));
        loosest_imported_edge(&rec, sources, OFF_ITS_FACES * rec.tolerance, beside)
    })?;
    Some((edge_point(body, edge)?, tolerance))
}

/// The tolerance (mm) a picked edge has to pass to be behind the failure of its blend with `sizes`
/// on a body of tolerance `body`.
fn loose_over(body: f64, sizes: &[f64]) -> f64 {
    let smallest = sizes.iter().copied().filter(|s| *s > 0.0).fold(f64::INFINITY, f64::min);
    (LOOSE_IMPORTED_EDGE * body).min((LOOSE_FOR_SIZE * smallest).max(OFF_ITS_FACES * body))
}

/// The loosest edge of `rec` that `wanted` takes, between imported faces only (`sources`, one per
/// face of `rec`) and with a tolerance of more than `over` mm, with that tolerance.
pub(crate) fn loosest_imported_edge(
    rec: &Brep,
    sources: &[Option<crate::FaceSource>],
    over: f64,
    wanted: impl Fn(usize, &solidcore_record::brep::Edge) -> bool,
) -> Option<(usize, f64)> {
    let imported = |face: u32| matches!(sources.get(face as usize), Some(Some(crate::FaceSource::Imported { .. })));
    rec.edges
        .iter()
        .enumerate()
        .filter(|(i, e)| e.tolerance > over && !e.uses.is_empty() && e.uses.iter().all(|u| imported(u.face)) && wanted(*i, e))
        .map(|(i, e)| (i, e.tolerance))
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// What a note on a loose edge says of it: also how a failure that already has one is told.
const LOOSE_EDGE: &str = "meets its faces only to within";

/// A failure's words on the edge through `at`, whose tolerance is `tolerance` mm in a body accurate
/// to `body` mm, and what to change. The tolerance covers the gap the import found and a margin.
pub(crate) fn loose_edge_note(at: Vec3, tolerance: f64, body: f64) -> String {
    format!(
        "the edge at ({:.3}, {:.3}, {:.3}) {LOOSE_EDGE} {} mm, in a part accurate to {} mm, which may be why: rebuild \
         the faces at that edge in the program that made the file so that they meet, then export it again",
        at.x,
        at.y,
        at.z,
        short_mm(tolerance),
        short_mm(body)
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
    use cad_geom::det::DetMath;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::f64::consts::PI;

    /// #42288: extending the low wall must not substitute a plane for the upper round.
    /// The raw volume is `26.099*30*10 + 20*30*(7.717+8.702)/2 = 12755.4` mm³.
    /// With `k = 0.985/30`, the top round removes `30*sqrt(1+k²)*r²*(1-π/4)`:
    /// its normal section is a quarter-square spandrel, swept along the inclined axis.
    /// The remaining wall is `h(y)-r*sqrt(1+k²)` high, or 1.772799 to 2.757799 mm.
    /// Thus a 1.772 mm foot still touches both planes and adds exactly
    /// `30*1.772²*(1-π/4)`. A 5.941 mm foot cannot touch that wall: its ball must touch
    /// the upper cylinder instead. Its floor toe is `sqrt(4r²-d(y)²)-r`, where
    /// `d(y) = (r*(1+sqrt(1+k²))-h(y))/sqrt(1+k²)`, rather than a constant `r`.
    /// The core refuses that requested round today; keep its refusal and verified smaller fit.
    /// Reflection and reversing the slope preserve all these volumes and support decisions.
    /// A level top at the mean height `h = 8.2095` still builds at the full radius: equal
    /// circular segment terms at the upper/foot contact cancel, leaving the section area
    /// `260.99 + (20-r)*h + h*sqrt(h*(4r-h))/2`, swept 30 mm.
    #[test]
    fn a_sloped_step_keeps_the_requested_support_or_the_core_refusal() {
        let radius = 5.941_f64;
        let small = 1.772_f64;
        let slope = 0.985_f64 / 30.0;
        let q = (1.0_f64 + slope * slope).sqrt();
        let top_volume = 12755.4 - 30.0 * q * radius * radius * (1.0 - PI / 4.0);
        let small_volume = top_volume + 30.0 * small * small * (1.0 - PI / 4.0);
        for (mirrored, reversed, level) in [(false, false, false), (true, false, false), (false, true, false), (false, false, true)] {
            let (from, to, low, high) = if mirrored { (-20.0, 0.0, -20.0, 6.099) } else { (0.0, 20.0, -6.099, 20.0) };
            let (h0, h1) = if level {
                (18.2095, 18.2095)
            } else if reversed {
                (18.702, 17.717)
            } else {
                (17.717, 18.702)
            };
            let top_volume = if level { 12755.4 - 30.0 * radius * radius * (1.0 - PI / 4.0) } else { top_volume };
            let base = crate::box_solid(Vec3::new(low, 0.0, 0.0), Vec3::new(high, 30.0, 10.0)).unwrap();
            let outline = [Vec2::new(0.0, 10.0), Vec2::new(30.0, 10.0), Vec2::new(30.0, h1), Vec2::new(0.0, h0)];
            let step = crate::extrude(&Plane::YZ, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], from, to).unwrap().pop().unwrap();
            let raw = crate::boolean(&base, &step, crate::BoolOp::Union).unwrap().unwrap();
            assert!((crate::measure(&raw).unwrap().volume - 12755.4).abs() < 1e-6);
            let top = [Vec3::new(0.0, 5.0, h0 + (h1 - h0) / 6.0)];
            let (part, _) = fillet_removing(&raw, &top, radius, FilletTurn::Auto).unwrap();
            assert!((crate::measure(&part).unwrap().volume - top_volume).abs() < 1e-4);
            let foot = [Vec3::new(0.0, 5.0, 10.0)];
            let (picked, _) = crate::blend_smlib::picked_edges(&part, &foot).unwrap();
            let [edge] = picked.as_slice() else { panic!("one foot edge") };
            let form = part.ops_body().unwrap();
            let found = solidcore_ops::carried_faces_ordered(&form.0, &form.1, *edge, radius).unwrap();
            let mut crossing = Vec::new();
            for c in &found {
                crossing.push(solidcore_ops::raised_ordered(&form.0, &form.1, c, *edge).unwrap().crosses_smooth_boundary);
            }
            assert_eq!(crossing.iter().filter(|&&c| c).count(), 1, "only the wall changes support: {crossing:?}");
            if level {
                let h = 8.2095_f64;
                let expected = 30.0 * (260.99 + (20.0 - radius) * h + h * (h * (4.0 * radius - h)).sqrt() / 2.0);
                let (neighbor, _) = fillet_removing(&part, &foot, radius, FilletTurn::Auto).unwrap();
                assert!(neighbor.validity().is_empty(), "{:?}", neighbor.validity());
                assert!((crate::measure(&neighbor).unwrap().volume - expected).abs() < 1e-4);
                continue;
            }
            let direct = crate::blend_smlib::fillet_removing(&part, &foot, radius, FilletTurn::Auto).err().unwrap();
            assert!(matches!(&direct, KernelError::TooLarge(_)), "{direct:?}");
            // Exercise the recovery itself as well as the full app route. Carrying the floor
            // on leaves the low wall in place, so it cannot repair the core's refusal either.
            let recovered =
                concave_rolling_round(&part, foot[0], radius, |b| crate::blend_smlib::fillet(b, &foot, radius, FilletTurn::Auto)).unwrap();
            assert!(recovered.is_none(), "a planar extension is not the requested rolling ball");
            let refused = fillet_removing(&part, &foot, radius, FilletTurn::Auto).err().unwrap();
            assert_eq!(refused.to_string(), direct.to_string(), "keep the core's reason and smaller fit");
            let fits = crate::named_fit(&refused.to_string()).unwrap_or_else(|| panic!("no radius named: {refused}"));
            assert!(fits > 0.0 && fits < radius, "named {fits}: {refused}");
            // The neighbor that already builds: the contact never leaves either plane.
            let found = solidcore_ops::carried_faces_ordered(&form.0, &form.1, *edge, small).unwrap();
            for c in &found {
                assert!(!solidcore_ops::raised_ordered(&form.0, &form.1, c, *edge).unwrap().crosses_smooth_boundary);
            }
            let (neighbor, _) = fillet_removing(&part, &foot, small, FilletTurn::Auto).unwrap();
            assert!(neighbor.validity().is_empty(), "{:?}", neighbor.validity());
            assert!((crate::measure(&neighbor).unwrap().volume - small_volume).abs() < 1e-4);
            assert!((crate::measure(&part).unwrap().volume - top_volume).abs() < 1e-4, "refusal leaves the input whole");
        }
    }

    /// #42288: a step whose top rises by 0.012 mm only, from 7.717 mm. Its wall ends 1.776 to 1.788 mm up,
    /// where it turns smoothly into the top's round, so a 1.8 mm foot runs past the end all along, by
    /// 0.024 mm at most, where it stands `0.024² / (2*1.8) = 1.6e-4` mm off the wall: less than the 0.0001 of
    /// the radius under which a ledge counts as none. So it builds and adds `30*1.8²*(1-π/4)`; what it
    /// lacks of touching the round is under `30*0.024*1.6e-4 = 1.2e-4` mm³. 1.85 mm stands 1.5e-3 mm off the
    /// wall and is refused.
    #[test]
    fn a_foot_round_that_passes_a_smooth_top_by_less_than_a_ledge_builds() {
        let radius = 5.941_f64;
        let base = crate::box_solid(Vec3::new(-6.099, 0.0, 0.0), Vec3::new(20.0, 30.0, 10.0)).unwrap();
        let outline = [Vec2::new(0.0, 10.0), Vec2::new(30.0, 10.0), Vec2::new(30.0, 17.729), Vec2::new(0.0, 17.717)];
        let step = crate::extrude(&Plane::YZ, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let raw = crate::boolean(&base, &step, crate::BoolOp::Union).unwrap().unwrap();
        let (part, _) = fillet_removing(&raw, &[Vec3::new(0.0, 5.0, 17.719)], radius, FilletTurn::Auto).unwrap();
        let before = crate::measure(&part).unwrap().volume;
        let foot = [Vec3::new(0.0, 5.0, 10.0)];
        let (round, _) = fillet_removing(&part, &foot, 1.8, FilletTurn::Auto).unwrap();
        assert!(round.validity().is_empty(), "{:?}", round.validity());
        let added = crate::measure(&round).unwrap().volume - before;
        assert!((added - 30.0 * 1.8 * 1.8 * (1.0 - PI / 4.0)).abs() < 1.2e-4, "{added}");
        let refused = fillet_removing(&part, &foot, 1.85, FilletTurn::Auto).err().unwrap();
        assert!(matches!(refused, KernelError::TooLarge(_)), "{refused}");
    }

    /// #39712: how loose an edge has to be before a blend's failure is put down to it. On the parts
    /// measured in a file accurate to 1e-6 mm every blend built at a gap of 3e-5 mm (an edge
    /// tolerance of 9e-5 mm at three times the gap), and chamfers failed from 7e-5 mm on (1.4e-4 mm
    /// at twice). In one accurate to 0.01 mm a 0.5 mm chamfer built at 0.01 mm (0.03 mm) and failed
    /// at 0.02 mm (0.06 mm).
    #[test]
    fn an_edge_is_loose_for_a_blend_by_the_files_accuracy_or_by_the_blends_size() {
        assert!((9e-5..1.4e-4).contains(&loose_over(1e-6, &[0.5])));
        assert!((0.03..0.06).contains(&loose_over(0.01, &[0.5])));
        // The smallest size decides, a law's zero end aside, and no edge is loose within the file's own accuracy.
        assert_eq!(loose_over(1e-3, &[2.0, 0.0, 1.0]), 0.04);
        assert_eq!(loose_over(1e-3, &[1e-3]), 5e-3);
        assert_eq!(loose_over(1e-6, &[]), 130.0 * 1e-6);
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

    /// A blend refused (code kind 6) whose fallback fails a call of its own (kind 7) on the way
    /// to building nothing keeps its own code, not the fallback's (#24567's review: a round of
    /// several seams refused as too large, tried again as a loop carried on); a fallback that
    /// builds gives its body, and one that fails gives its own error with its own code.
    #[test]
    fn a_blend_refused_after_its_fallback_failed_keeps_its_own_code() {
        use crate::failure::{clear, code_for, error_code, remember};
        use solidcore_ops::{ErrorClass, FailureCode};
        clear();
        let code = |kind: u16, operation: &'static str| error_code(FailureCode { call: "blend", kind, operation, class: ErrorClass::Refusal });
        let (refusal, fallback) = (code(6, "blend::together"), code(7, "blend::carried"));
        let refused = || remember(KernelError::TooLarge("the round is too large".into()), Some(refusal.clone()));
        let failing_on_the_way = || {
            let _ = remember(KernelError::Failed("the carried round failed".into()), Some(fallback.clone()));
            Ok(None::<u8>)
        };
        let e = or_refused(refused(), failing_on_the_way).unwrap_err();
        assert_eq!(e, KernelError::TooLarge("the round is too large".into()));
        assert_eq!(code_for(&e), Some(refusal.clone()));
        assert_eq!(or_refused(refused(), || Ok(Some(3_u8))), Ok(3));
        let own = || Err::<Option<u8>, _>(remember(KernelError::Failed("the carried round failed".into()), Some(fallback.clone())));
        let e = or_refused(refused(), own).unwrap_err();
        assert_eq!((code_for(&e), e), (Some(fallback.clone()), KernelError::Failed("the carried round failed".into())));
        let named =
            KernelError::TooLarge(format!("the fillet is larger than the faces beside its edges allow; {}", largest_fit_note("radius", 0.625)));
        // #39163: a named size over a fallback that failed without the proofs is not final
        for rigor in [crate::rigor::Rigor::Fast, crate::rigor::Rigor::Certified] {
            let retry = crate::rigor::CertifiedRetry::follows(true);
            assert_eq!(crate::rigor::with_rigor(rigor, || or_refused(named.clone(), own)), Err(named.clone()));
            assert_eq!(retry.worded_by_rigor(), rigor == crate::rigor::Rigor::Fast);
        }
        assert_eq!(or_refused(named, || Ok(Some(3_u8))), Ok(3));
        clear();
    }

    /// A pick's carried-face search that stops (#31321's review): a cancellation, a reentered
    /// call or a spent budget is passed up as an error, so `fillet_removing` returns the stop
    /// and not SMLib's refusal; any other failure only leaves the pick out of the lone ones.
    #[test]
    fn a_stopped_carried_face_search_is_passed_up_not_read_as_no_face() {
        use solidcore_ops::Error;
        assert_eq!(carries_a_face(Ok(vec![()])), Ok(true));
        assert_eq!(carries_a_face(Ok(Vec::<()>::new())), Ok(false));
        assert_eq!(carries_a_face::<()>(Err(Error::Argument)), Ok(false));
        let e = carries_a_face::<()>(Err(Error::Cancelled)).unwrap_err();
        assert!(e.to_string().contains("cancelled"), "{e}");
        let stops: [fn() -> Error; 2] = [|| Error::Reentered, || Error::OutOfFuel { op: "carried_faces", spent: 11, limit: 10 }];
        for stop in stops {
            let e = carries_a_face::<()>(Err(stop())).expect_err("a stop is not read as no face");
            assert_eq!(e, crate::body::ops_failure("rounding lone picks in turn", stop()));
        }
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
    /// corner's arc) SMLib builds it; rounded 6 and 8 the line runs past there and SMLib
    /// refuses it (solidcore#3252), and the round is built by carrying the face on: its
    /// material is the round's section between the plane and the boss (exact, by integration
    /// below) over the boss's 24 mm, less the sliver past the arc. At 5 the carried-on build
    /// gives SMLib's volume. Closed, one shell, inside the plate's box.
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
        let smlib = crate::measure(&fillet(&body, &[pick], 5.0).unwrap()).unwrap().volume;
        let (carried, _) = fillet_removing(&body, &[pick], 5.0, FilletTurn::Mitre).unwrap();
        assert!((crate::measure(&carried).unwrap().volume - smlib).abs() < 1e-6);
        assert!((smlib - before.volume - section(5.0) * 24.0).abs() < 1e-3, "{}", smlib - before.volume);
        for r in [6.0, 8.0] {
            assert!(matches!(fillet(&body, &[pick], r), Err(KernelError::TooLarge(_))), "SMLib refuses r {r}");
            let (rounded, gone) = fillet_removing(&body, &[pick], r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("r {r}: {e}"));
            assert!(gone.is_empty());
            // its history is a fillet's, over the body alone: a face made in place of the edge
            let (picked, _) = crate::blend_smlib::picked_edges(&body, &[pick]).unwrap();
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
            assert!(m.bbox.min.dist(before.bbox.min) < 1e-9 && m.bbox.max.dist(before.bbox.max) < 1e-9, "r {r}: {:?}", m.bbox);
        }
    }

    /// A D-shaped boss (R17.5, flats 16.5 from its axis, 18.5 tall) on a block 67.5 x 40.5 x 47
    /// whose face it stands on is rounded R6.5 at its edges, so the face is flat only to 17 from
    /// its middle. Its whole base rounded R4: the round's contact runs 4 mm out on the face, past
    /// the flat part along the flats and the arcs' ends, which SMLib refuses; carried on round
    /// the whole loop it builds. Bounds by hand: no more than the round on an unbounded face,
    /// A L0 + M x turning = 395.30 (A = (1 - pi/4) 16, M = 64 (5/6 - pi/4), L0 the D outline
    /// 109.5011, turning 4.9238 rad of arc and four mitres of 2 tan(0.16985)); no less than the
    /// arcs' stretches whose whole section stays on the flat face, 21.5 |sin phi| <= 17,
    /// |phi| <= 52.25 deg each side: 4 x 0.91193 x (17.5 A + M) = 230.4. One closed shell, in
    /// the block and boss's box.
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
        assert!(crate::blend_smlib::fillet(&body, &picks, 4.0, FilletTurn::Mitre).is_err(), "SMLib alone refuses it");
        let (rounded, gone) = fillet_removing(&body, &picks, 4.0, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty());
        let m = crate::measure(&rounded).unwrap();
        let added = m.volume - before.volume;
        eprintln!("D boss R4 carried on round its foot: added {added:.4} mm3");
        assert!(m.shells == 1 && (230.4..=395.31).contains(&added), "added {added}");
        assert!(m.bbox.min.dist(before.bbox.min) < 1e-6 && m.bbox.max.dist(before.bbox.max) < 1e-6, "{:?}", m.bbox);
        let valid = crate::validity(&rounded);
        assert!(valid.ok(), "{valid:?}");
        assert_faces_known("D boss", &body, &rounded, &picks, 4.0 * 2.0_f64.sqrt(), 4.04);
        // Its history: the faces of no one edge are the two flat ones that cut the round off where
        // the block's front turns into its rounds, 6.5 from either side.
        let h = rounded.history().unwrap();
        let mut ends: Vec<f64> =
            (0..rounded.face_count()).filter(|&f| h.faces[f].origins.is_empty()).map(|f| rounded.planar_face(f).unwrap().origin.z).collect();
        ends.sort_by(f64::total_cmp);
        assert!(ends.len() == 2 && (ends[0] - 6.5).abs() < 1e-9 && (ends[1] - 40.5).abs() < 1e-9, "{ends:?}");
    }

    /// The rim of a slot whose end arcs come within 1.14 mm of the plate's side (#33563): its
    /// edges close on themselves in one plane as a boss's foot does, but they are convex, so the
    /// recipe for a foot, which keeps what the round adds, does not apply. A round of 1.5 mm
    /// runs out over the plate's side and is cut off there; it used to be refused for its size,
    /// and some turned copies of this part came back unchanged as a success.
    ///
    /// By hand, with `h` = 1.25 half the slot's straight side, `q` = 2.69 its end arcs' radius,
    /// `g` = 1.14 from the rim to the plate's side and `r` = 1.5: at `x` from the rim the round
    /// takes the depth `c(x) = r - sqrt(r^2 - (r - x)^2)`.
    /// The straight side away from the plate's side loses `2h` times the integral of `c` over
    /// 0..`r`, the near one over 0..`g`, where the plate ends. The two arcs together lose the
    /// integral over the full turn `a` of that of `c(x) (q + x)` over `x`, from 0 to `r` or,
    /// where that is less, to the plate's side at `(q + g) / sin a - q`. Simpson's rule gives
    /// 11.570716655 for the sum.
    #[test]
    fn the_rim_of_a_slot_is_rounded_but_not_as_a_boss_s_foot() {
        let (half, r, y, top) = (1.25, 2.69, 26.17, 20.0);
        let mut body = crate::box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, top)).unwrap();
        let cuts = [
            crate::cylinder(Vec3::new(-half, y, 8.0), Vec3::Z, r, 13.0).unwrap(),
            crate::cylinder(Vec3::new(half, y, 8.0), Vec3::Z, r, 13.0).unwrap(),
            crate::box_solid(Vec3::new(-half, y - r, 8.0), Vec3::new(half, y + r, 21.0)).unwrap(),
        ];
        for cut in &cuts {
            body = crate::boolean(&body, cut, crate::BoolOp::Cut).unwrap().unwrap();
        }
        // every piece of the rim (the cuts split its arcs): the two lines and points along both arcs
        let mut rim = vec![Vec3::new(0.0, y - r, top), Vec3::new(0.0, y + r, top)];
        for k in -4..=4 {
            let a = (f64::from(k) * 20.0 + 5.0).to_radians();
            for side in [1.0, -1.0] {
                rim.push(Vec3::new(side * (half + r * a.det_cos()), y + r * a.det_sin(), top));
            }
        }
        let as_foot = concave_loop_round(&body, &rim, 1.5, |b| crate::blend_smlib::fillet(b, &rim, 1.5, FilletTurn::Mitre));
        assert!(matches!(as_foot, Ok(None)), "{:?}", as_foot.map(|b| b.is_some()));
        let (rounded, gone) = fillet_removing(&body, &rim, 1.5, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty());
        let valid = crate::validity(&rounded);
        assert!(valid.ok(), "{valid:?}");
        let taken = crate::measure(&body).unwrap().volume - crate::measure(&rounded).unwrap().volume;
        assert!((taken - 11.570_716_655).abs() < 1e-6, "took off {taken}");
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

    /// The pick on the boss's concave base edge of [`boss_on_rounded_plate`].
    const BOSS_EDGE: Vec3 = Vec3::new(26.796894836538296, -10.5, -12.0);

    /// The chamfer `d` of the boss's base edge on the rounded plate, each foot the straight
    /// distance `d` from the edge: `d` along the plate's front face (the plane y = -10.5) and the
    /// chord `d` round the boss's circle. Its contact on the plane `p` and on the boss's circle `q` (in xy), and the
    /// area of its section between the plane, the chamfer's line from `p` to `q` and the circle.
    fn boss_chamfer_section(d: f64) -> ((f64, f64), (f64, f64), f64) {
        boss_chamfer_sides_section(d, d)
    }

    /// [`boss_chamfer_section`] of the two-distance chamfer `plate` along the plate's front face
    /// and `boss` on the boss's circle: the foot on the plane is `plate` from the edge along it,
    /// the foot on the circle the chord `boss` from the edge, a turn of `2 asin(boss / 2 radius)`.
    fn boss_chamfer_sides_section(plate: f64, boss: f64) -> ((f64, f64), (f64, f64), f64) {
        let radius = 12.90348790056394_f64;
        boss_section_by_turn(plate, 2.0 * (boss / (2.0 * radius)).det_asin())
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
    /// the plate's front face (5.75 from the edge at x 26.797, so at x 32.547) runs past x 32.5, where the face's top edge turns into the r16 corner's arc, and SMLib refuses it.
    /// Carried on, the chamfer's contact line on the plate ends on the arc, its top edge meets
    /// the corner at x 32.5, and its material is its section over the boss's 24 mm less the
    /// sliver past the arc (under 0.01 mm³ here). One shell.
    #[test]
    fn a_concave_chamfer_runs_on_past_where_its_face_turns_into_a_round() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        assert!(matches!(chamfer(&body, &[BOSS_EDGE], 5.75), Err(KernelError::TooLarge(_))));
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

    /// Chamfered 5.69 the contact line stays on the plate's face (x 32.487 < 32.5) and SMLib builds
    /// it: carrying the face on does not run and the body is SMLib's, its material the section.
    #[test]
    fn a_concave_chamfer_that_fits_its_face_is_smlibs() {
        let body = boss_on_rounded_plate();
        let plain = chamfer(&body, &[BOSS_EDGE], 5.69).unwrap();
        let out = chamfer_carrying_face(&body, &[BOSS_EDGE], 5.69).unwrap();
        assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap());
        let (_, _, area) = boss_chamfer_section(5.69);
        let added = crate::measure(&out).unwrap().volume - crate::measure(&body).unwrap().volume;
        assert!((24.0 * area - added).abs() < 1e-3, "{added}");
    }

    /// A racetrack pocket 0.5 deep in the top of a 60 x 30 x 10 plate (straights 20 long, ends
    /// r 6), its floor's four edges chamfered 1: the chamfer's leg up each wall would pass the
    /// rim, and SMLib refuses it. Carried on past the rims and clipped at the top face, each
    /// edge's section is the chamfer's triangle less the part above the top, z + s <= 1 and
    /// z <= 0.5 (s back from the wall), area d h - h^2 / 2 = 0.375; the straights add it over
    /// their 2 x 20, the two half turns add it turned about their axes, by Pappus
    /// 2 pi (6 x 0.375 - (d^3 - (d - h)^3) / 6). One valid shell. The same by two distances,
    /// where the floor clearly takes the first.
    #[test]
    fn a_concave_chamfer_of_a_pockets_floor_past_its_rim_is_clipped_at_the_top() {
        let (d, h, r, run) = (1.0, 0.5, 6.0, 20.0);
        let plate = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 30.0, 10.0)).unwrap();
        let track = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(20.0, 9.0), b: Vec2::new(40.0, 9.0) },
                Seg2::Arc { center: Vec2::new(40.0, 15.0), radius: r, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
                Seg2::Line { a: Vec2::new(40.0, 21.0), b: Vec2::new(20.0, 21.0) },
                Seg2::Arc { center: Vec2::new(20.0, 15.0), radius: r, start: std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
            ],
        };
        let pocket = crate::build::extrude(&Plane::XY, &[Region2 { outer: track, holes: vec![] }], 10.0 - h, 11.0).unwrap().pop().unwrap();
        let body = crate::boolean(&plate, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
        let floor = 10.0 - h;
        let picks = [Vec3::new(30.0, 9.0, floor), Vec3::new(46.0, 15.0, floor), Vec3::new(30.0, 21.0, floor), Vec3::new(14.0, 15.0, floor)];
        assert!(chamfer(&body, &picks, d).is_err());
        let out = chamfer_carrying_face(&body, &picks, d).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        let section = d * h - h * h / 2.0;
        let turn = 2.0 * std::f64::consts::PI * (r * section - (d.det_powi(3) - (d - h).det_powi(3)) / 6.0);
        let want = 2.0 * run * section + turn;
        let m = crate::measure(&out).unwrap();
        let added = m.volume - crate::measure(&body).unwrap().volume;
        assert!(m.shells == 1 && (added - want).abs() < 1e-9 * want, "added {added}, want {want}");
        assert!(m.bbox.max.z <= 10.0 + 1e-9, "{:?}", m.bbox);
        // 0.8 along the floor (it faces up most) and 1 up the walls: the section is
        // s / 0.8 + z <= 1 below z = 0.5, area 0.8 (h - h^2 / 2) = 0.3, and turned about the
        // ends' axes 2 pi (6 x 0.3 - 0.8^2 / 2 (1 - (1 - h)^3) / 3).
        let a = 0.8;
        assert!(chamfer_sides(&body, &picks, a, ChamferSide::Distance(d), false).is_err());
        let out = chamfer_sides_carrying_face(&body, &picks, a, ChamferSide::Distance(d), false).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        let section = a * (h - h * h / (2.0 * d));
        let turn = 2.0 * std::f64::consts::PI * (r * section - a * a / 2.0 * d / 3.0 * (1.0 - (1.0 - h / d).det_powi(3)));
        let want = 2.0 * run * section + turn;
        let m = crate::measure(&out).unwrap();
        let added = m.volume - crate::measure(&body).unwrap().volume;
        assert!(m.shells == 1 && (added - want).abs() < 1e-9 * want, "by sides: added {added}, want {want}");
    }

    /// A round pocket r 20, 0.5 deep in the top of a 60 x 60 x 10 plate, its outline one circle
    /// starting at 45°, its floor's edge chamfered 1: carried on past the rim and clipped at the
    /// top, the section is the racetrack's, d h - h^2 / 2, turned all the way round the pocket's
    /// axis, by Pappus 2 pi (20 x 0.375 - (d^3 - (d - h)^3) / 6). The edge's quarter points
    /// are on the diagonals, 14.14 from the axis along x and y, where the edge itself reaches
    /// 20: the fill must cover the whole edge, not only those points. One valid shell, below the top.
    #[test]
    fn a_concave_chamfer_of_a_round_pockets_floor_past_its_rim_fills_the_whole_circle() {
        let (d, h, r) = (1.0, 0.5, 20.0);
        let plate = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 60.0, 10.0)).unwrap();
        let circle = Loop2 {
            segs: vec![Seg2::Arc { center: Vec2::new(30.0, 30.0), radius: r, start: std::f64::consts::FRAC_PI_4, sweep: std::f64::consts::TAU }],
        };
        let pocket = crate::build::extrude(&Plane::XY, &[Region2 { outer: circle, holes: vec![] }], 10.0 - h, 11.0).unwrap().pop().unwrap();
        let body = crate::boolean(&plate, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
        let picks = [Vec3::new(30.0 + r, 30.0, 10.0 - h)];
        assert!(chamfer(&body, &picks, d).is_err());
        let out = chamfer_carrying_face(&body, &picks, d).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        let section = d * h - h * h / 2.0;
        let want = std::f64::consts::TAU * (r * section - (d.det_powi(3) - (d - h).det_powi(3)) / 6.0);
        let m = crate::measure(&out).unwrap();
        let added = m.volume - crate::measure(&body).unwrap().volume;
        assert!(m.shells == 1 && (added - want).abs() < 1e-9 * want, "added {added}, want {want}");
        assert!(m.bbox.max.z <= 10.0 + 1e-9, "{:?}", m.bbox);
    }

    /// A slot 4 wide (|y| <= 2) cut along the whole length of a cylinder r 10, 20 long, its flat
    /// floor at x = 9.5, so its walls rise only to the cylinder at x = sqrt(96); both floor edges
    /// chamfered 0.5, which would pass the rims. Clipped at the cylinder, each edge's section is
    /// the triangle (9.5, 2), (9.5, 1.5), (10, 2) less what lies outside the circle: the
    /// triangle from the wall's top (sqrt(96), 2) to (10, 2) and to where the chamfer's line
    /// meets the circle, less the circular segment on that chord. Over the 20 of length, both
    /// edges alike. One valid shell, within the cylinder.
    #[test]
    fn a_concave_chamfer_of_a_slots_floor_past_its_rim_is_clipped_at_the_cylinder() {
        let (big, w, h, d, length) = (10.0_f64, 2.0_f64, 9.5_f64, 0.5_f64, 20.0);
        let rod = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::Z, big, length).unwrap();
        let slot = crate::box_solid(Vec3::new(h, -w, -1.0), Vec3::new(big + 1.0, w, length + 1.0)).unwrap();
        let body = crate::boolean(&rod, &slot, crate::BoolOp::Cut).unwrap().unwrap();
        let picks = [Vec3::new(h, -w, length / 2.0), Vec3::new(h, w, length / 2.0)];
        assert!(chamfer(&body, &picks, d).is_err());
        let out = chamfer_carrying_face(&body, &picks, d).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        // the chamfer's line (h + t, w - d + t) meets the circle at t
        let b = h + w - d;
        let t = (-b + (b * b - 2.0 * (h * h + (w - d).det_powi(2) - big * big)).sqrt()) / 2.0;
        let (top, apex, q) = ((big * big - w * w).sqrt(), (h + d, w), (h + t, w - d + t));
        let outside = 0.5 * ((apex.0 - top) * (q.1 - w) - (q.0 - top) * (apex.1 - w)).abs();
        let phi = w.det_atan2(top) - q.1.det_atan2(q.0);
        let segment = 0.5 * big * big * (phi - phi.det_sin());
        let want = 2.0 * length * (d * d / 2.0 - outside + segment);
        let m = crate::measure(&out).unwrap();
        let added = m.volume - crate::measure(&body).unwrap().volume;
        assert!(m.shells == 1 && (added - want).abs() < 1e-9 * want, "added {added}, want {want}");
        assert!(m.bbox.max.x <= big + 1e-9, "{:?}", m.bbox);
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

    /// [`a_concave_chamfer_of_a_slots_floor_past_its_rim_is_clipped_at_the_cylinder`]'s slot, and
    /// the same slot cut into the other side of the rod (its floor facing −x), their floor edges
    /// chamfered by two distances, each edge alone and both together. The floor and the walls run
    /// along the rod's axis, so along up they lean exactly alike (0 each): the first distance is
    /// along the face SMLib gives it on the body itself, as the chamfer by 0.1 and 0.2 without
    /// `flip` takes it. The same picks put it on the same face by 0.2 and 0.1, and by 0.3 and 0.5
    /// or 0.5 and 0.3 (past the rims, carried on and clipped at the rod), and with `flip` on the
    /// other face. Which face took it is read off the floor: a point 0.15 (fitting) or 0.4 (past
    /// the rims) out along it, just above it, is filled only where the floor took the larger
    /// distance. The edge picked twice takes it as the edge picked once.
    #[test]
    fn a_two_distance_chamfer_of_a_slots_floor_keeps_its_tied_face_past_the_rim_and_flip_swaps_it() {
        let (big, w, h, length) = (10.0_f64, 2.0_f64, 9.5_f64, 20.0);
        let rod = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::Z, big, length).unwrap();
        for sx in [1.0, -1.0] {
            let (x0, x1) = if sx > 0.0 { (h, big + 1.0) } else { (-big - 1.0, -h) };
            let slot = crate::box_solid(Vec3::new(x0, -w, -1.0), Vec3::new(x1, w, length + 1.0)).unwrap();
            let body = crate::boolean(&rod, &slot, crate::BoolOp::Cut).unwrap().unwrap();
            let picks = [Vec3::new(sx * h, -w, length / 2.0), Vec3::new(sx * h, w, length / 2.0)];
            let floor_long = |b: &Body, sy: f64, along: f64| {
                let (x, y) = (sx * (h + 0.01), sy * (w - along));
                let cell = crate::box_solid(Vec3::new(x - 0.004, y - 0.002, 9.9), Vec3::new(x + 0.004, y + 0.002, 10.1)).unwrap();
                crate::boolean(b, &cell, crate::BoolOp::Intersect).unwrap().is_some_and(|c| crate::measure(&c).unwrap().volume > 1e-7)
            };
            // one edge picked twice is that edge once
            let twice = [Vec3::new(sx * h, -w, 5.0), Vec3::new(sx * h, -w, 15.0)];
            let mut alone = None;
            for (picked, sides) in [(&picks[..1], &[-1.0][..]), (&picks[1..], &[1.0][..]), (&picks[..], &[-1.0, 1.0][..]), (&twice[..], &[-1.0][..])]
            {
                // the face each edge gives the first distance with these picks, on the body itself
                let fitting = chamfer_sides(&body, picked, 0.1, ChamferSide::Distance(0.2), false).unwrap();
                let floor_first: Vec<bool> = sides.iter().map(|&sy| !floor_long(&fitting, sy, 0.15)).collect();
                if picked.len() == 1 && sides == [-1.0] {
                    alone = Some(floor_first.clone());
                } else if picked == twice {
                    assert_eq!(alone.as_ref(), Some(&floor_first), "slot facing {sx}: the edge picked twice");
                }
                for flip in [false, true] {
                    for (d1, d2, at) in [(0.1, 0.2, 0.15), (0.2, 0.1, 0.15), (0.3, 0.5, 0.4), (0.5, 0.3, 0.4)] {
                        let side = ChamferSide::Distance(d2);
                        let out = if d2 < 0.3 {
                            chamfer_sides(&body, picked, d1, side, flip)
                        } else {
                            chamfer_sides_carrying_face(&body, picked, d1, side, flip)
                        };
                        let out = out.unwrap_or_else(|e| panic!("slot facing {sx} flip {flip}, {d1} and {d2} at {picked:?}: {e}"));
                        assert!(out.validity().is_empty(), "{:?}", out.validity());
                        for (&sy, &floor) in sides.iter().zip(&floor_first) {
                            let floor_takes = if floor_long(&out, sy, at) { d1.max(d2) } else { d1.min(d2) };
                            assert_eq!(
                                floor_takes == d1,
                                floor != flip,
                                "slot facing {sx} flip {flip}, {d1} and {d2} at {picked:?}: the floor takes {floor_takes} at y = {}",
                                sy * w
                            );
                        }
                    }
                }
            }
        }
    }

    /// A groove like [`a_concave_chamfer_of_a_slots_floor_past_its_rim_is_clipped_at_the_cylinder`]'s
    /// slot but with its floor on a cylinder r 9.8 about the rod's axis, so the floor and the
    /// outside are both curved and its walls rise 0.2 or more; both floor edges chamfered 0.3. It
    /// builds one valid shell that adds material, within the cylinder, and less than the
    /// chamfer's whole triangle (0.045) over both edges' 20.
    #[test]
    fn a_concave_chamfer_of_a_grooves_curved_floor_past_its_rim_builds() {
        let (big, w, d, length) = (10.0_f64, 2.0_f64, 0.3_f64, 20.0);
        let rod = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::Z, big, length).unwrap();
        let reach = crate::box_solid(Vec3::new(0.0, -w, -1.0), Vec3::new(big + 1.0, w, length + 1.0)).unwrap();
        let core = crate::cylinder(Vec3::new(0.0, 0.0, -2.0), Vec3::Z, 9.8, length + 4.0).unwrap();
        let groove = crate::boolean(&reach, &core, crate::BoolOp::Cut).unwrap().unwrap();
        let body = crate::boolean(&rod, &groove, crate::BoolOp::Cut).unwrap().unwrap();
        let on_floor = (9.8_f64 * 9.8 - w * w).sqrt();
        let picks = [Vec3::new(on_floor, -w, length / 2.0), Vec3::new(on_floor, w, length / 2.0)];
        assert!(chamfer(&body, &picks, d).is_err());
        let out = chamfer_carrying_face(&body, &picks, d).unwrap();
        assert!(out.validity().is_empty(), "{:?}", out.validity());
        let m = crate::measure(&out).unwrap();
        let added = m.volume - crate::measure(&body).unwrap().volume;
        assert!(m.shells == 1 && added > 0.0 && added < 2.0 * length * d * d / 2.0, "added {added}");
        assert!(m.bbox.max.x <= big + 1e-9, "{:?}", m.bbox);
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
        let (picked, _) = crate::blend_smlib::picked_edges(body, picks).unwrap();
        let mut blended = BTreeSet::new();
        for (i, f) in h.faces.iter().enumerate() {
            for o in &f.origins {
                match *o {
                    FaceOrigin::Edge { operand: 0, edge } => {
                        blended.insert(edge);
                        assert!(f.origins.iter().all(|o| matches!(o, FaceOrigin::Edge { .. })), "{case}: face {i} {f:?}");
                    }
                    FaceOrigin::Face { operand: 0, face } => {
                        let (now, was) = (&out.record().faces[i].surface, &body.record().faces[face].surface);
                        if let (Surface::Plane { .. }, Surface::Plane { .. }) = (now, was) {
                            let (now, was) = (out.planar_face(i).unwrap(), body.planar_face(face).unwrap());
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
    #[test]
    fn a_chamfer_wider_than_the_face_beside_it_keeps_where_every_face_came_from() {
        use crate::history::FaceOrigin;
        let (body, pick) = notched_block(2.0);
        let before = crate::measure(&body).unwrap().volume;
        assert!((before - (72_000.0 - 450.0)).abs() < 1e-6, "{before}");
        let section = |d: f64, e: f64| d * e / 2.0 * (1.0 - ((e - 2.0).max(0.0) / e).det_powi(2));
        let mut cases = vec![(1.5, 1.5, chamfer_carrying_face(&body, &[pick], 1.5).unwrap())];
        for d in [2.5, 4.0] {
            assert!(chamfer(&body, &[pick], d).is_err(), "{d} fits");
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
            assert!(chamfer(body, picks, *d).is_err(), "{case} fits");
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
    /// SMLib's own.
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
                let crossed: Vec<usize> = (0..whole.face_count()).filter(|&f| crate::splitface::split_faces(&whole, &[f], &across).is_ok()).collect();
                let body = crate::splitface::split_faces(&whole, &crossed, &across).unwrap();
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
                concave_overflow_round(&body, BOSS_EDGE, 8.0, PastTurn::SameSection, Beside::Read, |carried| {
                    seen.set(Some(crate::validation::step()));
                    chamfer(carried, &[BOSS_EDGE], 8.0)
                })
            });
            assert!(matches!(out, Ok(Some(_))), "{mode:?}");
            assert_eq!(seen.get(), Some(crate::validation::Step::Check), "{mode:?}");
            assert!(!deferred, "{mode:?}: no step's check is left for the feature");
        }
    }

    /// Just past the largest chamfer that fits (5.70, the plate's face ending 5.7031 from the edge), SMLib fails it as an operation instead of
    /// sizing it; carried on it builds, and the chamfer grows with its distance through there.
    #[test]
    fn a_concave_chamfer_just_past_its_face_builds() {
        let body = boss_on_rounded_plate();
        assert!(matches!(chamfer(&body, &[BOSS_EDGE], 5.72), Err(KernelError::Wrapper { .. })));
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

    /// tangency-labs/solidcraft#42206: a block 12 high whose upright edge at `e` lies in an inside
    /// corner of 138.53° between a wall 20.224 long, from `w`, and a side 1.5 long, to `c`, where
    /// the next side, to the origin, turns from it by 5° towards the material. A chamfer wider
    /// than the side is the flat through its points along the wall and along the side carried on
    /// past `c`, run on until it meets the next side, which bends into the material. It adds the
    /// quadrilateral of `e`, its point on the wall, the flat's point on the next side and `c`, over
    /// the height: 16.0639 at 2 (0.74.0, rolled over the crease as a round is, added 12.1153) and
    /// 25.5159 at 2.5. The kernel builds it so, and SolidCraft's chamfer is the kernel's. The same
    /// by two distances and by a distance and an angle from the wall, which `flip` makes the first
    /// face.
    #[test]
    fn an_inside_corner_chamfer_wider_than_a_short_side_runs_on_to_the_next_side() {
        let (w, e, c) =
            ((-21.954130908190976, 5.139016158339634), (-1.9541309081909755, 2.1390161583396337), (-0.9899494936611664, 0.9899494936611666));
        let outline = [(0.0, 0.0), (20.0, 0.0), (20.0, 30.0), (w.0, 30.0), w, e, c];
        let segs = (0..outline.len())
            .map(|i| {
                let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
                Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }
            })
            .collect();
        let body = crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 12.0).unwrap().pop().unwrap();
        let before = crate::measure(&body).unwrap().volume;
        let pick = Vec3::new(e.0, e.1, 6.0);
        let unit = |to: (f64, f64)| {
            let (x, y) = (to.0 - e.0, to.1 - e.1);
            let l = (x * x + y * y).sqrt();
            (x / l, y / l)
        };
        let (wall, side) = (unit(w), unit(c));
        // `a` along the wall and `b` along the side carried on: the flat p + t (q - p) meets the
        // next side, the line from `c` to the origin (the points `c` times 1 - u), at `t`
        let added = |a: f64, b: f64| {
            let p = (e.0 + wall.0 * a, e.1 + wall.1 * a);
            let q = (e.0 + side.0 * b, e.1 + side.1 * b);
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let den = dx * -c.1 + dy * c.0;
            let t = ((c.0 - p.0) * -c.1 + (c.1 - p.1) * c.0) / den;
            let m = (p.0 + dx * t, p.1 + dy * t);
            let quad = [e, p, m, c];
            let twice: f64 = (0..4)
                .map(|i| {
                    let (u, v) = (quad[i], quad[(i + 1) % 4]);
                    u.0 * v.1 - v.0 * u.1
                })
                .sum();
            6.0 * twice.abs()
        };
        assert!((added(2.0, 2.0) - 16.063_905_45).abs() < 1e-6, "{}", added(2.0, 2.0));
        assert!((added(2.5, 2.5) - 25.515_880_92).abs() < 1e-6, "{}", added(2.5, 2.5));
        for d in [2.0, 2.5] {
            let plain = chamfer(&body, &[pick], d).unwrap_or_else(|err| panic!("{d}: SMLib: {err}"));
            let out = chamfer_carrying_face(&body, &[pick], d).unwrap_or_else(|err| panic!("{d}: {err}"));
            assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap(), "{d}");
            let got = crate::measure(&out).unwrap().volume - before;
            assert!((got - added(d, d)).abs() < 1e-6, "{d}: {got} against {}", added(d, d));
        }
        // with `flip` the first face is the wall: its normal is square to the wall's direction
        let first = first_face_normal(&body, pick, true).expect("the first face");
        assert!((first.x * wall.0 + first.y * wall.1).abs() < 1e-9 && first.z.abs() < 1e-9, "{first:?}");
        let twenty = 20_f64.to_radians();
        let corner = (wall.0 * side.0 + wall.1 * side.1).det_acos();
        // by the triangle's sines, the angle's point on the side is 2 sin 20 / sin(138.53 + 20) along
        for (second, b) in [(ChamferSide::Distance(2.5), 2.5), (ChamferSide::Angle(twenty), 2.0 * twenty.det_sin() / (corner + twenty).det_sin())] {
            let out = chamfer_sides_carrying_face(&body, &[pick], 2.0, second, true).unwrap_or_else(|err| panic!("{second:?}: {err}"));
            let got = crate::measure(&out).unwrap().volume - before;
            assert!((got - added(2.0, b)).abs() < 1e-6, "{second:?}: {got} against {}", added(2.0, b));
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
            let b = crate::ops::boolean(&b, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
            crate::ops::boolean(&b, &slot, crate::BoolOp::Cut).unwrap().unwrap()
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
        let cut = |b: &Body, tool: &Body| crate::ops::boolean(b, tool, crate::BoolOp::Cut).unwrap().unwrap();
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
                        if !matches!(out, Err(KernelError::TooLarge(_))) {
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
            let b = crate::ops::boolean(&b, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
            crate::ops::boolean(&b, &slot, crate::BoolOp::Cut).unwrap().unwrap()
        };
        let [foot, rim] = [Vec3::new(20.0, 8.0, 6.0), Vec3::new(20.0, 8.0, 10.0)];
        for at in [[foot, rim], [rim, foot]] {
            let apart = chamfer_carrying_face(&block(1.0), &at, 1.5).unwrap();
            let got = crate::measure(&apart).unwrap().volume;
            assert!((got - 9437.5).abs() < 1e-6, "{at:?}: {got}");
            for d in [2.5, 3.5] {
                let equal = chamfer_carrying_face(&block(4.0), &at, d);
                assert!(matches!(equal, Err(KernelError::TooLarge(_))), "{at:?}, {d}: {:?}", equal.as_ref().err());
                let two = chamfer_sides_carrying_face(&block(4.0), &at, 1.5, ChamferSide::Distance(d), false);
                assert!(matches!(two, Err(KernelError::TooLarge(_))), "{at:?}, 1.5 by {d}: {:?}", two.as_ref().err());
            }
        }
    }

    /// A round likewise: rounded 5.29 its contact on the plate's front face stays short of x 32.5
    /// (at 32.4970) and the body is SMLib's; just past there SMLib fails the round as an
    /// operation instead of sizing it, and carried on it builds and grows with its radius. Its
    /// contact reaches under 0.05 past x 32.5, where the round stands under 2e-4 off the plate
    /// and the corner's arc drops under 1e-4: what it leaves out past the arc is far under the
    /// tolerance, and its material is its section over the boss's 24 mm.
    #[test]
    fn a_concave_round_just_past_its_face_builds() {
        let body = boss_on_rounded_plate();
        assert!(matches!(fillet(&body, &[BOSS_EDGE], 5.32), Err(KernelError::Wrapper { .. })));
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
            assert!(m.bbox.min.dist(before.bbox.min) < 1e-9 && m.bbox.max.dist(before.bbox.max) < 1e-9, "r {r}: {:?}", m.bbox);
            assert_eq!(faces_from_edge(&out, &body, BOSS_EDGE), 1, "r {r}");
            last = m.volume;
        }
    }

    /// An L-shaped prism 40 tall, its notch's faces at x = 8 and y = 8, whose arm ends at x = -22
    /// in a face rounded 18 along its bottom and top edges: the arm's face in the notch (y = 8,
    /// 30 wide) turns into those rounds' arcs 12 from the notch's concave edge, at both caps.
    /// Rounded 22, the edge's contact line on that face (at x = -14) runs past both arcs, SMLib
    /// refuses it, and the round is built by carrying the face on. Its material is its section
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
        assert!(fillet(&body, &[pick], r).is_err(), "SMLib refuses the round");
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
        assert!(m.bbox.min.dist(before.bbox.min) < 1e-9 && m.bbox.max.dist(before.bbox.max) < 1e-9, "{:?}", m.bbox);
        assert_eq!(faces_from_edge(&rounded, &body, pick), 1);
        // the contact lines: on the notch's other face from cap to cap, on the arm's face between the arcs
        let on_arc = corner - (corner * corner - reach * reach).sqrt();
        for v in [Vec3::new(8.0, -14.0, 0.0), Vec3::new(8.0, -14.0, 40.0), Vec3::new(-14.0, 8.0, on_arc), Vec3::new(-14.0, 8.0, 40.0 - on_arc)] {
            assert!(has_vertex(&rounded, v, 1e-6), "no vertex at {v:?}");
        }
    }

    /// solidcraft#41797: a 20 x 40 x 30 plate whose top edge at y = 0 is rounded 2, and a 2 mm tab
    /// from its side at x = 20, the top 2 mm of it, that starts `off` past where the round ends.
    /// With a point of the inside corner between the two.
    fn tab_past_a_rounds_end(off: f64) -> (Body, Vec3) {
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 40.0, 30.0)).unwrap();
        let plate = fillet(&plate, &[Vec3::new(10.0, 0.0, 30.0)], 2.0).unwrap();
        let tab = crate::box_solid(Vec3::new(20.0, 2.0 + off, 28.0), Vec3::new(25.0, 14.0, 30.0)).unwrap();
        (crate::ops::boolean(&plate, &tab, crate::BoolOp::Union).unwrap().unwrap(), Vec3::new(20.0, 2.0 + off, 29.0))
    }

    /// The volume of [`tab_past_a_rounds_end`] with its corner rounded `r` (2 at most): `u` past its
    /// contact line on the plate the round stands r - sqrt(r^2 - u^2) off the side, and it is as
    /// high there as the side, sqrt(4 - (2 - y)^2) under the older round (y under 2) and 2 past it.
    /// By Simpson's rule in the angle round the new round, on each side of y = 2.
    fn tab_past_a_rounds_end_volume(off: f64, r: f64) -> f64 {
        let at = |t: f64| {
            let u = r * t.det_sin();
            let y = 2.0 + off - r + u;
            let high = if y < 2.0 { (4.0 - (2.0 - y).det_powi(2)).max(0.0).sqrt() } else { 2.0 };
            r * (1.0 - t.det_cos()) * high * r * t.det_cos()
        };
        let n = 20_000;
        let h = std::f64::consts::FRAC_PI_2 / f64::from(n);
        let round = h / 3.0
            * (at(0.0) + at(h * f64::from(n)) + (1..n).map(|i| f64::from(if i % 2 == 1 { 4 } else { 2 }) * at(h * f64::from(i))).sum::<f64>());
        24_000.0 - (4.0 - std::f64::consts::PI) * 20.0 + 5.0 * (12.0 - off) * 2.0 + round
    }

    /// [`tab_past_a_rounds_end`] with a round of 3.35 and a tab as thick, whose side leans back `lean`
    /// degrees from square to the plate, so that the corner is that much wider (less than 0: it hangs
    /// over).
    fn leaning_tab_past_a_rounds_end(off: f64, lean: f64) -> (Body, Vec3) {
        let (high, start) = (3.35, 3.35 + off);
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 40.0, 30.0)).unwrap();
        let plate = fillet(&plate, &[Vec3::new(10.0, 0.0, 30.0)], high).unwrap();
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let slope = lean.to_radians().det_tan();
        let outline = [(20.0, start), (25.0, start + 5.0 * slope), (25.0, 30.0), (20.0, 30.0)].map(|(x, y)| Vec2::new(x, y));
        let tab = crate::build::extrude(&plane, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 30.0 - high, 30.0).unwrap();
        let tab = tab.into_iter().next().unwrap();
        (crate::ops::boolean(&plate, &tab, crate::BoolOp::Union).unwrap().unwrap(), Vec3::new(20.0, start, 28.5))
    }

    /// What a round of `r` adds in the corner of [`leaning_tab_past_a_rounds_end`]. Seen from above
    /// it touches the plate `l = r / tan((90 + lean) / 2)` before the corner and the tab `l` along
    /// its side. At `y` it reaches from the plate or the tab's side to its arc, and is as high as
    /// the older round leaves the plate there: `sqrt(3.35^2 - (3.35 - y)^2)`, and 3.35 past it. By the
    /// midpoint rule in an angle on each side of the corner, of the older round's end, of the
    /// tab's contact line and of the arc's top, so that the arcs' steep ends don't matter.
    fn leaning_tab_round(off: f64, lean: f64, r: f64) -> f64 {
        let (high, corner) = (3.35, 3.35 + off);
        let slope = lean.to_radians().det_tan();
        let l = r / ((90.0 + lean) / 2.0).to_radians().det_tan();
        let (centre, contact) = (corner - l, corner + l * lean.to_radians().det_sin());
        let at = |y: f64| {
            let half = (r * r - (y - centre).det_powi(2)).max(0.0).sqrt();
            let arc = r - half;
            // the tab's side at `y`; where it hangs over, the arc turns back down to it
            let side = (y - corner) / slope;
            let wide = match (y < corner, side > 0.0 && y > contact) {
                (true, true) => side - 2.0 * half,
                (true, false) => arc,
                (false, _) => arc - side,
            };
            let up = if y < high { (high * high - (high - y).det_powi(2)).max(0.0).sqrt() } else { high };
            wide * up
        };
        let mut cuts = [centre, high, corner, contact, (centre + r).min(corner.max(contact))];
        cuts.sort_by(f64::total_cmp);
        let n = 20_000;
        let step = std::f64::consts::PI / f64::from(n);
        let part = |from: f64, to: f64| {
            let half = (to - from) / 2.0;
            (0..n).map(|i| (f64::from(i) + 0.5) * step).map(|a| at(from + half * (1.0 - a.det_cos())) * half * a.det_sin() * step).sum::<f64>()
        };
        cuts.windows(2).map(|w| part(w[0], w[1])).sum()
    }

    /// The corner's round rolls on past the plate's side, over the older round. It builds wherever the
    /// tab starts, also where that is some millionths of a millimetre from the older round's
    /// end, whose corner and the tab's are then one within the kernel's tolerance: those starts were
    /// refused, at one or another of the steps with the side carried on.
    #[test]
    fn a_round_beside_a_tab_a_hair_past_an_older_rounds_end_builds() {
        for off in [0.0, 1e-6, 1.5e-6, 3e-6, 5e-6, 7e-6, 1e-5, 2e-5, 7e-5, 1e-3, -1e-6, -5e-6, -5e-5, -1e-4] {
            let (body, pick) = tab_past_a_rounds_end(off);
            let sizes: &[f64] = if off.abs() == 5e-6 { &[2.0, 1.9] } else { &[2.0] };
            for &r in sizes {
                let out = fillet(&body, &[pick], r).or_else(|_| fillet_removing(&body, &[pick], r, FilletTurn::Mitre).map(|x| x.0));
                let out = out.unwrap_or_else(|e| panic!("{off} past, radius {r}: {e}"));
                crate::validation::check_kept(&out).unwrap_or_else(|e| panic!("{off} past, radius {r}: {e}"));
                let (m, want) = (crate::measure(&out).unwrap(), tab_past_a_rounds_end_volume(off, r));
                // the kernel's length tolerance of 1e-5 on the corner's place, over the tab's side
                assert!(m.shells == 1 && (m.volume - want).abs() < 2e-4, "{off} past, radius {r}: {} not {want}", m.volume);
            }
        }
        // the tab's side leaning back 5.1 degrees, and hanging over by as much
        for (off, lean) in [(3.794e-5, 5.1), (2e-5, 5.1), (3.794e-5, -5.1)] {
            let (body, pick) = leaning_tab_past_a_rounds_end(off, lean);
            let before = crate::measure(&body).unwrap().volume;
            let out = fillet_removing(&body, &[pick], 3.042, FilletTurn::Mitre).unwrap_or_else(|e| panic!("{off} past, leaning {lean}: {e}")).0;
            crate::validation::check_kept(&out).unwrap_or_else(|e| panic!("{off} past, leaning {lean}: {e}"));
            let (m, want) = (crate::measure(&out).unwrap(), leaning_tab_round(off, lean, 3.042));
            assert!(m.shells == 1 && (m.volume - before - want).abs() < 2e-4, "{off} past, leaning {lean}: {} not {want}", m.volume - before);
        }
    }

    /// The L-shaped prism above with the top of its arm cut off by a plane that rises 1 in 2 from
    /// z = 24 at the arm's end (x = -22) to the top at x = 10, and the arm's end rounded 11 along
    /// its bottom edge and along its edge with that plane. The notch's concave edge now ends on
    /// the sloped plane, at z = 39, which is not square to it. Rounded 22, its contact line on the
    /// arm's face (at x = -14) runs past where that face turns into the bottom round's arc
    /// (x = -11), so SMLib refuses the round, and it is built by carrying the face on between the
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
        assert!(fillet(&body, &[pick], r).is_err(), "SMLib refuses the round");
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
        assert!(m.bbox.min.dist(before.bbox.min) < 1e-9 && m.bbox.max.dist(before.bbox.max) < 1e-9, "{:?}", m.bbox);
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

    /// A 10 wide tower on a block, its foot chamfered on one side or on both, `c` (#2269): the edge
    /// of its front foot runs out over the chamfers and ends `c` past the tower's corners, on their
    /// slopes, which lean in over the tower's front. A blend of that edge wider than `c` was refused
    /// as larger than its faces, naming a hair under `c`.
    ///
    /// It has its whole section along the tower's front, and at each chamfer it ends as that front
    /// does: on the chamfer's slope up to `c` over the block, then flush with the tower's side. `u`
    /// over the block its section is `w` wide (a round's `r - sqrt(r^2 - (r - u)^2)`, a chamfer's
    /// `r - u`), and there it reaches `c - u` past the tower's corner: beside the 10 along the front
    /// it adds the integral of `(c - u) w(u)`, for u from 0 to the smaller of `c` and `r`. The sides
    /// it ends on are those of the chamfers and of the tower, so its own face is the only new one.
    #[test]
    fn a_foot_s_blend_runs_on_past_a_smaller_chamfer_of_the_next_foot() {
        let plain = crate::boolean(
            &crate::build::box_solid(Vec3::ZERO, Vec3::new(30.0, 30.0, 15.0)).unwrap(),
            &crate::build::box_solid(Vec3::new(10.0, 15.0, 10.0), Vec3::new(20.0, 30.0, 40.0)).unwrap(),
            crate::BoolOp::Union,
        )
        .unwrap()
        .unwrap();
        let feet = [Vec3::new(10.0, 22.5, 15.0), Vec3::new(20.0, 22.5, 15.0)];
        let pick = Vec3::new(15.0, 15.0, 15.0);
        for (c, r) in [(1.0, 2.0), (1.0, 5.0), (0.3, 2.0), (1.9, 2.0), (3.0, 2.0)] {
            for sides in 1..=2 {
                let body = chamfer(&plain, &feet[..sides], c).unwrap();
                let before = crate::measure(&body).unwrap();
                for round in [true, false] {
                    let what = format!("round {round} {r} beside {sides} chamfered {c}");
                    let made = if round {
                        fillet_removing(&body, &[pick], r, FilletTurn::Mitre).map(|b| b.0)
                    } else {
                        chamfer_carrying_face(&body, &[pick], r)
                    };
                    let made = made.unwrap_or_else(|e| panic!("{what}: {e}"));
                    let width = |u: f64| if round { r - (r * r - (r - u).det_powi(2)).max(0.0).sqrt() } else { r - u };
                    // over t with u = far * t^2: the round's width has a square root at u = 0
                    let far = c.min(r);
                    let past = |t: f64| (c - far * t * t) * width(far * t * t) * 2.0 * far * t;
                    let n = 2000;
                    let h = 1.0 / f64::from(n);
                    let inner: f64 = (1..n).map(|i| f64::from(if i % 2 == 1 { 4 } else { 2 }) * past(h * f64::from(i))).sum();
                    let past = h / 3.0 * (past(0.0) + inner + past(1.0));
                    let section = if round { r * r * (1.0 - std::f64::consts::FRAC_PI_4) } else { r * r / 2.0 };
                    let expected = 10.0 * section + f64::from(u8::try_from(sides).unwrap()) * past;
                    let m = crate::measure(&made).unwrap();
                    let added = m.volume - before.volume;
                    assert!(m.shells == 1 && (added - expected).abs() < 1e-6, "{what}: added {added}, expected {expected}");
                    assert_eq!(m.faces, before.faces + 1, "{what}");
                    assert!(made.validity().is_empty(), "{what}: {:?}", made.validity());
                }
            }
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
            match fillet(&body, &picks, r) {
                Err(KernelError::TooLarge(why)) => {
                    assert!(why.contains("the round passes over the face it ends on"), "{r}: {why}");
                    let fits = named_fit(&why).unwrap_or_else(|| panic!("{r}: no radius named: {why}"));
                    assert!(fits < 0.5 && fits > 0.45, "{r}: {why}");
                }
                other => panic!("{r}: not refused as too large: {:?}", other.map(|b| crate::measure(&b).map(|m| m.volume))),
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
        let (picked, _) = crate::blend_smlib::picked_edges(body, &[pick]).unwrap();
        let from = [crate::history::FaceOrigin::Edge { operand: 0, edge: picked[0] }];
        out.history().expect("a history").faces.iter().filter(|f| f.origins == from).count()
    }

    /// The boss curves away behind the line of its base edge: its circle is back at the edge's x
    /// (26.797) 7.08 in front of the plate, the chord 7.08 from the edge. A chamfer whose contact
    /// on the boss lies past there (equal distances from 7.08 on) stands over the boss there, not
    /// over the plate's face, and is whole there all the same: chamfered 13, 14 and 14.5 its
    /// material is its section over the boss's 24 mm less the part past the corner's arc, its
    /// contact line on the boss runs the boss's height, and it is one face. (From 14.91 on, the
    /// line from the foot on the plate to the foot on the boss meets the boss before its foot, and
    /// the section is no longer the triangle less the boss's segment.)
    #[test]
    fn a_concave_chamfer_is_whole_where_it_stands_over_the_boss() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        for d in [13.0, 14.0, 14.5] {
            assert!(matches!(chamfer(&body, &[BOSS_EDGE], d), Err(KernelError::TooLarge(_))), "SMLib refuses {d}");
            let out = chamfer_carrying_face(&body, &[BOSS_EDGE], d).unwrap_or_else(|e| panic!("{d}: {e}"));
            let (p, q, area) = boss_chamfer_section(d);
            assert!(q.0 < BOSS_EDGE.x, "{d}: the contact on the boss is behind the edge's line");
            let m = crate::measure(&out).unwrap();
            let (added, full) = (m.volume - before, 24.0 * area - past_corner_arc(p, q));
            assert!(m.shells == 1 && (full - added).abs() < 5e-4, "{d}: added {added} of {full}");
            for z in [0.0, -24.0] {
                assert!(has_vertex(&out, Vec3::new(q.0, q.1, z), 1e-6), "{d}: no vertex on the boss at z {z}");
            }
            assert_eq!(faces_from_edge(&out, &body, BOSS_EDGE), 1, "{d}");
        }
    }

    /// A box of 104 x 64 x 42 open below, its walls 1.5 thick, with one long side cut away past
    /// x 20 (#14977). Chamfered or rounded 8, the outside edge of that side goes through the wall
    /// into the hollow behind it, so in one go it is refused with the inside edge behind it too. The
    /// inside one is filled first, and both build: what the outside one takes off is its section
    /// over 72, and the inside one adds the same over 70.5. The section is `8 * 8 / 2` for a
    /// chamfer and `(1 - PI / 4) * 8 * 8` for a round. In either order of the picks.
    #[test]
    fn blends_on_both_sides_of_a_wall_fill_its_corner_first() {
        let block = |min: [f64; 3], max: [f64; 3]| crate::box_solid(Vec3::from(min), Vec3::from(max)).unwrap();
        let cut = |body: &Body, min, max| crate::boolean(body, &block(min, max), crate::BoolOp::Cut).unwrap().unwrap();
        let body = cut(&block([-52.0, -32.0, 0.0], [52.0, 32.0, 42.0]), [-50.5, -30.5, -1.0], [50.5, 30.5, 40.5]);
        let body = cut(&body, [20.0, 16.0, 10.0], [60.0, 40.0, 50.0]);
        let before = crate::measure(&body).unwrap().volume;
        let (inside, outside) = (Vec3::new(-15.0, 30.5, 40.5), Vec3::new(-15.0, 32.0, 42.0));
        for refused in [crate::chamfer(&body, &[inside, outside], 8.0), crate::fillet(&body, &[inside, outside], 8.0)] {
            assert!(refused.is_err_and(|e| breaks_through_a_wall(&e)));
        }
        for picks in [[inside, outside], [outside, inside]] {
            let round = |b: &Body, d| fillet_removing(b, &picks, d, FilletTurn::default()).map(|(b, _)| b);
            for (what, section, out) in [
                ("chamfer", 32.0, chamfer_carrying_face(&body, &picks, 8.0)),
                ("round", (1.0 - std::f64::consts::FRAC_PI_4) * 64.0, round(&body, 8.0)),
            ] {
                let out = out.unwrap_or_else(|e| panic!("{what}: {e}"));
                let m = crate::measure(&out).unwrap();
                assert!(m.shells == 1 && (m.volume - before - section * (70.5 - 72.0)).abs() < 1e-6, "{what}: {} from {before}", m.volume);
                assert_eq!((faces_from_edge(&out, &body, inside), faces_from_edge(&out, &body, outside)), (1, 1), "{what}");
            }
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
    /// mm³ at 10.5, 0.06 against 1.5 at 14). The section's closed form is SMLib's at radius 5.
    #[test]
    fn a_concave_round_is_whole_where_it_stands_over_the_boss() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        let fits = crate::measure(&fillet(&body, &[BOSS_EDGE], 5.0).unwrap()).unwrap().volume - before;
        assert!((fits - 24.0 * boss_round_section(5.0).2).abs() < 1e-3, "{fits}");
        for r in [10.5, 12.0, 14.0] {
            assert!(matches!(fillet(&body, &[BOSS_EDGE], r), Err(KernelError::TooLarge(_))), "SMLib refuses r {r}");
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
    /// x 30. It is SMLib's at every size: past 10 the chamfer is wider than the top, which it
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
            let plain = chamfer(&body, &[WALL_EDGE], d);
            let out = chamfer_carrying_face(&body, &[WALL_EDGE], d).unwrap_or_else(|e| panic!("{wedge}°, {d}: {e}"));
            match plain {
                Ok(plain) => assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap(), "{wedge}°, {d}"),
                other => panic!("{wedge}°, {d}: SMLib gave {:?}", other.map(|_| ())),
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
        for c in [10.0001, 10.01, 10.02, 10.1, 12.0] {
            let r = c * half.det_tan();
            // the ball reaches the top's sharp end and rolls on it (#24374: at 12 its direction
            // from that end is 15.5°, 9.6° and 5.7° off the top's normal in the 60°, 90° and 120°
            // wedges; #41435: within the kernel's angle tolerance of that normal, 0.5°, as well)
            let plain = fillet(&body, &[WALL_EDGE], r).unwrap_or_else(|e| panic!("{wedge}°, r {r}: SMLib gave {e}"));
            let (out, gone) = fillet_removing(&body, &[WALL_EDGE], r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("{wedge}°, r {r}: {e}"));
            assert!(gone.is_empty());
            assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap(), "{wedge}°, r {r}");
            let full = 20.0 * wall_round_on_the_tops_end(wedge, r);
            let m = crate::measure(&out).unwrap();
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

    /// A round of 10 at the foot of a wall on a floor, both a hair lower than the round, has to rest
    /// on both their outer edges. It is refused, or built so: never with one of the two carried on,
    /// where the ball rests on the other's edge alone and leaves a ledge beside the first (0.099 mm³
    /// too much at 9.99 and 9.9, less than 0.25 degrees past the wall). A wall just as high as the
    /// round still takes it on a floor a hair too narrow, by hand.
    #[test]
    fn a_round_a_hair_too_large_for_its_wall_and_its_floor_leaves_no_ledge() {
        let step = |high: f64, wide: f64| {
            let outline = [(0.0, 0.0), (10.0 + wide, 0.0), (10.0 + wide, 10.0), (10.0, 10.0), (10.0, 10.0 + high), (0.0, 10.0 + high)];
            let outline: Vec<Vec2> = outline.iter().map(|p| Vec2::new(p.0, p.1)).collect();
            crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
        };
        let foot = Vec3::new(10.0, 10.0, 10.0);
        for (high, wide) in [(9.99, 9.99), (9.99, 9.9), (9.9, 9.99), (9.9, 9.9), (9.9991, 9.9), (9.9, 9.9991)] {
            let body = step(high, wide);
            match fillet_removing(&body, &[foot], 10.0, FilletTurn::Mitre) {
                Ok((out, _)) => {
                    // the triangle of the corner and the two edges, less the ball's segment over it
                    let half = ((high * high + wide * wide).sqrt() / 20.0).det_asin();
                    let full = 20.0 * (0.5 * high * wide - 50.0 * (2.0 * half - 2.0 * half.det_sin() * half.det_cos()));
                    let added = crate::measure(&out).unwrap().volume - crate::measure(&body).unwrap().volume;
                    assert!((added - full).abs() < 1e-4, "wall {high}, floor {wide}: added {added} of {full}");
                }
                // refused for its size, not for anything else
                Err(e) => assert!(matches!(e, KernelError::TooLarge(_)), "wall {high}, floor {wide}: {e:?}"),
            }
        }
        let r = 10.0_f64;
        for (high, wide) in [(10.0, 9.99), (9.99, 10.0), (10.0, 9.9), (9.9, 10.0), (10.0, 10.0)] {
            let body = step(high, wide);
            let (out, _) = fillet_removing(&body, &[foot], r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("wall {high}, floor {wide}: {e}"));
            // the ball touches one face and the other's end, `low` from the corner
            let low = high.min(wide);
            let (rise, reach) = (r - low, (r * r - (r - low) * (r - low)).sqrt());
            let sector = 0.5 * r * r * (std::f64::consts::FRAC_PI_2 - (rise / r).det_asin());
            let full = 20.0 * (0.5 * reach * (r + low) - sector);
            let added = crate::measure(&out).unwrap().volume - crate::measure(&body).unwrap().volume;
            assert!((added - full).abs() < 1e-5, "wall {high}, floor {wide}: added {added} of {full}");
        }
        // the wall leans back by 0.05 degrees from a hair under the round's height on: the ball rests
        // on that bend, not on an end of the wall, and the round is built as before
        let lean = 0.05_f64.to_radians();
        let bend = 20.0 - 5.0 * lean;
        let outline = [(0.0, 0.0), (19.9, 0.0), (19.9, 10.0), (10.0, 10.0), (10.0, bend), (10.0 - 10.0 * lean, bend + 10.0), (0.0, bend + 10.0)];
        let outline: Vec<Vec2> = outline.iter().map(|p| Vec2::new(p.0, p.1)).collect();
        let body =
            crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let (out, _) = fillet_removing(&body, &[foot], r, FilletTurn::Mitre).unwrap();
        let added = crate::measure(&out).unwrap().volume - crate::measure(&body).unwrap().volume;
        assert!((added - 429.1042).abs() < 1e-3, "a bend of 0.05 degrees: added {added}");
    }

    /// A wall that leans 2 over the floor, 3.5 high, and ends in a wedge of 8 degrees (#41855). The largest
    /// ball that fits on it touches it at its top edge, `|(2, 3.5)|` from the foot, so its radius is that
    /// times the tangent of half the angle the faces open by, 2.339. Just under it the round is the
    /// kernel's own to the byte. A ball of 5 on the top edge touches the floor 6.77 from the foot: on a
    /// floor 6 wide it has to rest on the ends of both. That is refused, or built so: never with the wall
    /// carried on.
    #[test]
    fn a_round_just_under_a_leaning_walls_limit_stays_as_it_was() {
        let part = |floor: f64| {
            let open = 3.5_f64.det_atan2(2.0);
            let back = 3.5 - 12.0 * (open - 8.0_f64.to_radians()).det_tan();
            let outline = [(-10.0, -30.0), (floor, -30.0), (floor, 0.0), (0.0, 0.0), (2.0, 3.5), (-10.0, back)];
            let outline: Vec<Vec2> = outline.iter().map(|p| Vec2::new(p.0, p.1)).collect();
            crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
        };
        let foot = Vec3::new(0.0, 0.0, 10.0);
        let limit = 2.0_f64.det_hypot(3.5) * (3.5_f64.det_atan2(2.0) / 2.0).det_tan();
        let body = part(12.0);
        for r in [limit - 1e-3, limit - 1e-2, 2.0] {
            let plain = fillet(&body, &[foot], r).unwrap_or_else(|e| panic!("{r}: {e}"));
            let (out, _) = fillet_removing(&body, &[foot], r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("{r}: {e}"));
            assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap(), "{r}");
        }
        let short = part(6.0);
        match fillet_removing(&short, &[foot], 5.0, FilletTurn::Mitre) {
            Ok((out, _)) => {
                // the triangle of the foot and the two ends, less the ball's segment over their chord
                let turned = 2.0 * (4.0_f64.det_hypot(3.5) / 10.0).det_asin();
                let full = 20.0 * (0.5 * 6.0 * 3.5 - 12.5 * (turned - turned.det_sin()));
                let added = crate::measure(&out).unwrap().volume - crate::measure(&short).unwrap().volume;
                assert!((added - full).abs() < 1e-4, "added {added} of {full}");
            }
            Err(e) => assert!(matches!(e, KernelError::TooLarge(_)), "{e}"),
        }
    }

    /// A round that can't be joined leaves the blend's own refusal, and work that was stopped is passed on.
    #[test]
    fn only_stopped_work_ends_the_tries_for_a_round() {
        assert_eq!(only_stopped(KernelError::Failed("no".into())), Ok(()));
        let stop = || KernelError::Stopped("out of fuel".into());
        assert_eq!(only_stopped(stop()), Err(stop()));
        let step = |cause| solidcore_ops::StepFailure { what: "joining the round on the face's end", cause };
        assert_eq!(only_stopped(step_error(step(solidcore_ops::StepCause::Failed(stop())))), Err(stop()));
        assert_eq!(only_stopped(step_error(step(solidcore_ops::StepCause::Nothing))), Ok(()));
    }

    /// Beside #43591: walls and floors both short of the round by so little that the round with the less
    /// short of the two carried on is the one that rests on both ends. The first four were refused there;
    /// the next five came out up to 0.59 mm³ too large, with the shorter one carried on. The next was too
    /// large by 0.0014 mm³ before, for the block on its end. The last three are short by enough for a ledge
    /// whichever is carried on, and are refused.
    #[test]
    fn a_round_a_hair_too_large_for_both_faces_carries_on_the_less_short_one() {
        // radius, wall, floor, length, whether a block stands on the far end
        let built = [
            (2.0, 1.999_972_7, 1.998_298_2, 10.396, false),
            (2.0, 1.999_606_2, 1.999_954_5, 3.321, false),
            (2.0, 1.999_972_8, 1.999_363_3, 6.677, false),
            (2.4469, 2.442_680_8, 2.446_869_9, 10.726, true),
            (25.0, 24.999_813_3, 24.909_003_5, 143.616, false),
            (25.0, 24.999_805, 24.946_823_4, 132.196, false),
            (25.0, 24.999_799_5, 24.942_017_8, 64.205, false),
            (5.0, 4.999_933, 4.981_27, 19.546, true),
            (2.0, 1.999_982_4, 1.993_912_8, 6.143, false),
            (3.9462, 3.930_711_6, 3.945_889_1, 11.309, true),
        ];
        let refused = [(10.0, 9.99, 9.9, 20.0, false), (10.0, 9.9, 9.99, 20.0, false), (25.0, 24.95, 24.95, 60.0, false)];
        for (fits, (r, high, wide, long, block)) in built.map(|p| (true, p)).into_iter().chain(refused.map(|p| (false, p))) {
            let b = 1.5 * r;
            let outline = [(0.0, 0.0), (b + wide, 0.0), (b + wide, b), (b, b), (b, b + high), (0.0, b + high)];
            let outline: Vec<Vec2> = outline.iter().map(|p| Vec2::new(p.0, p.1)).collect();
            let mut body =
                crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, long).unwrap().pop().unwrap();
            if block {
                let top = crate::box_solid(Vec3::new(0.0, 0.0, long), Vec3::new(b, b, long + r)).unwrap();
                body = crate::boolean(&body, &top, crate::BoolOp::Union).unwrap().unwrap();
            }
            let case = format!("radius {r}, wall {high}, floor {wide}, length {long}");
            match fillet_removing(&body, &[Vec3::new(b, b, 0.5 * long)], r, FilletTurn::Mitre) {
                Ok((out, _)) => {
                    assert!(fits, "{case}: built");
                    // the triangle of the corner and the two ends, less the ball's segment over it
                    let half = ((high * high + wide * wide).sqrt() / (2.0 * r)).det_asin();
                    let full = long * (0.5 * high * wide - r * r * (half - half.det_sin() * half.det_cos()));
                    let added = crate::measure(&out).unwrap().volume - crate::measure(&body).unwrap().volume;
                    assert!((added - full).abs() < 1e-5, "{case}: added {added} of {full}");
                }
                Err(e) => assert!(!fits && matches!(e, KernelError::TooLarge(_)), "{case}: {e:?}"),
            }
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
    /// foot, behind the line of the edge, and is whole there: where it runs past the top's end
    /// it, a chamfer continues the one SMLib builds below it, and a round rolls on the top's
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
    /// SMLib gives the first distance to the first of the edge's two faces, here the plate's,
    /// and with `flip` the boss's, so `flip` swaps the two distances. Where the chamfer fits the
    /// plate's face, carrying the face on does not run and the body is SMLib's, its material the
    /// section with the first distance along the plate. The face found to be first is the one
    /// SMLib takes: the chamfer asked along its normal is that same body (with the other face's
    /// normal it would be the other chamfer).
    #[test]
    fn a_two_sided_chamfer_that_fits_its_face_is_smlibs() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        let bytes = |b: &Body| crate::encode_native_body(b).unwrap();
        let plate = Vec3::new(0.0, -1.0, 0.0);
        for (d1, side) in [(3.0, ChamferSide::Distance(5.0)), (5.0, ChamferSide::Distance(3.0)), (5.0, ChamferSide::Angle(30f64.to_radians()))] {
            for flip in [false, true] {
                let plain = chamfer_sides(&body, &[BOSS_EDGE], d1, side, flip).unwrap();
                let out = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], d1, side, flip).unwrap();
                assert_eq!(bytes(&out), bytes(&plain), "{d1} {side:?} flip {flip}");
                let first = first_face_normal(&body, BOSS_EDGE, flip).expect("the first face");
                assert_eq!(first == plate, !flip, "the plate's front face, the boss's with flip: {first:?}");
                let along = crate::blend_smlib::chamfer_sides_along(&body, &[BOSS_EDGE], d1, side, first).unwrap();
                assert_eq!(bytes(&along), bytes(&plain), "{d1} {side:?} flip {flip}: along the first face's normal");
                if flip {
                    if let ChamferSide::Distance(d2) = side {
                        flipped_swaps_the_distances(
                            &format!("{d1} and {d2}"),
                            |a, b, flip| chamfer_sides(&body, &[BOSS_EDGE], a, ChamferSide::Distance(b), flip),
                            d1,
                            d2,
                        );
                    }
                    continue;
                }
                if let ChamferSide::Distance(d2) = side {
                    let (p, q, area) = boss_chamfer_sides_section(d1, d2);
                    let added = crate::measure(&plain).unwrap().volume - before;
                    assert!((24.0 * area - added).abs() < 1e-4, "{d1} and {d2}: {added}");
                    for v in [Vec3::new(p.0, -10.5, 0.0), Vec3::new(q.0, q.1, 0.0)] {
                        assert!(has_vertex(&plain, v, 1e-6), "{d1} and {d2}: no vertex at {v:?}");
                    }
                }
            }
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
    /// into the r16 corner's arc (to x 33.32, 34.91 and 34.40), and SMLib refuses each as too
    /// large. Carried on, each is its own chamfer and not the one with the distances the other
    /// way round: its contact line on the plate ends on the arc, its top edge meets the corner
    /// at x 32.5, its contact on the boss is where the second distance puts it, and its material
    /// is its section over the boss's 24 mm less the part past the arc. One shell, within the
    /// body's box. With `flip` the first distance is along the boss: the chamfer of the two
    /// distances the other way round.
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
                assert!(matches!(chamfer_sides(&body, &[BOSS_EDGE], d1, side, flip), Err(KernelError::TooLarge(_))), "SMLib refuses {d1} and {d2}");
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
    #[test]
    fn a_carried_on_two_distance_chamfer_has_its_first_distance_along_the_normal_asked() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap().volume;
        let (cy, big, yp): (f64, f64, f64) = (-14.038301415494109, 12.90348790056394, -10.5);
        let boss = Vec3::new((big * big - (yp - cy).det_powi(2)).sqrt() / big, (yp - cy) / big, 0.0);
        for (first, plate, along_boss) in [(Vec3::new(0.0, -1.0, 0.0), 9.0, 10.0), (boss, 10.0, 9.0)] {
            let out = concave_overflow_round(&body, BOSS_EDGE, 10.0, PastTurn::SameSection, Beside::Read, |carried| {
                crate::blend_smlib::chamfer_sides_along(carried, &[BOSS_EDGE], 9.0, ChamferSide::Distance(10.0), first)
            })
            .expect("carried on")
            .expect("it applies");
            let (p, q, area) = boss_chamfer_sides_section(plate, along_boss);
            let (added, full) = (crate::measure(&out).unwrap().volume - before, 24.0 * area - past_corner_arc(p, q));
            assert!((full - added).abs() < 1e-4, "along {first:?}: added {added} of {full}");
        }
    }

    /// A box's four upright edges, each between two upright faces that lean alike along up and
    /// down: on each, for either `flip`, the face found to be first is the one SMLib gives the
    /// first distance (the chamfer asked along its normal is SMLib's body), and round the box it
    /// is a face across x on some edges and a face across y on others.
    #[test]
    fn the_first_face_of_an_upright_edge_is_the_one_smlib_takes() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let bytes = |b: &Body| crate::encode_native_body(b).unwrap();
        let mut across_x = 0;
        for edge in [Vec3::new(0.0, 0.0, 15.0), Vec3::new(10.0, 0.0, 15.0), Vec3::new(10.0, 20.0, 15.0), Vec3::new(0.0, 20.0, 15.0)] {
            for flip in [false, true] {
                let plain = chamfer_sides(&body, &[edge], 2.0, ChamferSide::Distance(3.0), flip).unwrap();
                let first = first_face_normal(&body, edge, flip).expect("the first face");
                let along = crate::blend_smlib::chamfer_sides_along(&body, &[edge], 2.0, ChamferSide::Distance(3.0), first).unwrap();
                assert_eq!(bytes(&along), bytes(&plain), "{edge:?} flip {flip}");
                across_x += usize::from(first.x != 0.0);
            }
        }
        assert_eq!(across_x, 4, "two of the four edges, for either flip");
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
    /// (its contact at x 32.497, the face ending 5.7031 from the edge) and is SMLib's body; 5.72
    /// SMLib fails as an operation and 5.75 it refuses as too large. Carried on they build, and the chamfer grows with its first distance
    /// through there, its material the section less the part past the arc.
    #[test]
    fn a_two_distance_chamfer_just_past_its_face_builds() {
        let body = boss_on_rounded_plate();
        let side = ChamferSide::Distance(5.0);
        let plain = |d: f64| chamfer_sides(&body, &[BOSS_EDGE], d, side, false);
        assert!(matches!(plain(5.72), Err(KernelError::Wrapper { .. })));
        assert!(matches!(plain(5.75), Err(KernelError::TooLarge(_))));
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
    /// is one face. 5.5 and 12 fits the plate's face and stands over the boss too: SMLib builds
    /// it, as whole, and 10 and 12 is more.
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
            assert_eq!(faces_from_edge(&out, &body, BOSS_EDGE), 1, "{d1} and {d2}");
            added
        };
        assert!(chamfer_sides(&body, &[BOSS_EDGE], 5.5, ChamferSide::Distance(12.0), false).is_ok(), "SMLib builds 5.5 and 12");
        let fits = added(5.5, 12.0);
        // 6 and 12 SMLib refuses as too large (its foot on the plate is past the face's 5.7031).
        // Carried on it builds, and its line from the foot on the plate to the chord 12 round the
        // boss meets the boss first at t = 0.883 of the way: what it adds is the triangle of the
        // edge, the foot on the plate and that meeting, less the boss's segment up to it (the boss
        // is kept whole), over the 24 mm less the part past the corner's arc. 5.5 and 12, whose
        // line also meets the boss first, SMLib builds to its feet instead, taking off the sliver
        // of the boss past the chamfer's face (`fits` above). 5 and 16 is the two-sided chamfer
        // that still fails inside the blend
        // (`a_two_sided_chamfer_that_is_not_carried_on_keeps_smlibs_error`).
        assert!(matches!(chamfer_sides(&body, &[BOSS_EDGE], 6.0, ChamferSide::Distance(12.0), false), Err(KernelError::TooLarge(_))), "6 and 12");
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
            let (_, _, area) = boss_section_by_turn(6.0, turn);
            let want = 24.0 * area - past_corner_arc(p, meet);
            let m = crate::measure(&out).unwrap();
            assert!(t < 1.0 && m.shells == 1 && out.validity().is_empty(), "6 and 12 carried on: t {t}");
            assert!((m.volume - before - want).abs() < 1e-4, "6 and 12 carried on: added {} of {want}", m.volume - before);
        }
        for (d1, d2) in [(10.0, 12.0), (11.0, 13.0), (12.0, 14.0)] {
            assert!(
                matches!(chamfer_sides(&body, &[BOSS_EDGE], d1, ChamferSide::Distance(d2), false), Err(KernelError::TooLarge(_))),
                "{d1} and {d2}"
            );
            assert!(added(d1, d2) > fits, "{d1} and {d2}");
        }
    }

    /// By a wall the first distance is along the wall's side, and with `flip` along the plate's
    /// top: the wall and the top both stand upright, so they lean alike along up and `flip`
    /// swaps the two distances. 5 along the wall and
    /// 15 along the plate's top runs 5 past the top's end at x 30: wider than the top, it fills
    /// the top up to the top's end continued, and SMLib builds it (the same body carrying the top
    /// on builds). It is the triangle of its two sides less its tip past x 30, 5 long and as high
    /// as its line stands off the top there, also where the wall leans back and the chamfer
    /// stands over its foot (a wedge of 120°). One face, one shell.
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
                let plain = chamfer_sides(&body, &[WALL_EDGE], 5.0, side, flip).unwrap_or_else(|e| panic!("{wedge}° flip {flip}: SMLib: {e}"));
                let out = chamfer_sides_carrying_face(&body, &[WALL_EDGE], 5.0, side, flip).unwrap_or_else(|e| panic!("{wedge}° flip {flip}: {e}"));
                assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap(), "{wedge}° flip {flip}");
                let m = crate::measure(&out).unwrap();
                assert!(m.shells == 1 && (full - (m.volume - before)).abs() < 1e-6, "{wedge}° flip {flip}: added {} of {full}", m.volume - before);
                assert_eq!(faces_from_edge(&out, &body, WALL_EDGE), 1, "{wedge}° flip {flip}");
            }
        }
    }

    /// By a wall the distance is along the wall's side and the angle is from it (with `flip`
    /// along the top and from it: the wall and the top lean alike along up, and `flip` swaps
    /// the faces): the chamfer's contact on the plate's top is `d sin(angle) / sin(wedge + angle)`
    /// from the edge. 8 at 60° and 5 at 80° by an upright wall (13.86 and 28.36 along the top),
    /// and 8 at 45° by a wall leaning back 30° (21.86, the chamfer standing over the wall's
    /// foot), run past the top's end at x 30: wider than the top, each fills the top up to the
    /// top's end continued, and SMLib builds it (the same body carrying the top on builds). Each is
    /// the triangle of its two sides less its tip past x 30, its contact line on the wall is the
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
            // flipped, `d` along the top and its contact on the wall as far up it, where that is
            // on the wall (20 long)
            let up_wall = d * angle.det_sin() / (wedge.to_radians() + angle).det_sin();
            if up_wall < 20.0 {
                let what = format!("{wedge}°, {d} at {degrees}°, flipped");
                let out =
                    chamfer_sides_carrying_face(&body, &[WALL_EDGE], d, ChamferSide::Angle(angle), true).unwrap_or_else(|e| panic!("{what}: {e}"));
                for z in [0.0, 20.0] {
                    for v in [Vec3::new(20.0 + d, 10.0, z), Vec3::new(20.0 + up_wall * cos, 10.0 + up_wall * sin, z)] {
                        assert!(has_vertex(&out, v, 1e-6), "{what}: no vertex at {v:?}");
                    }
                }
            }
            {
                let flip = false;
                let what = format!("{wedge}°, {d} at {degrees}°, flip {flip}");
                let side = ChamferSide::Angle(angle);
                let plain = chamfer_sides(&body, &[WALL_EDGE], d, side, flip).unwrap_or_else(|e| panic!("{what}: SMLib: {e}"));
                let out = chamfer_sides_carrying_face(&body, &[WALL_EDGE], d, side, flip).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap(), "{what}");
                let m = crate::measure(&out).unwrap();
                assert!(m.shells == 1 && (full - (m.volume - before)).abs() < 1e-6, "{what}: added {} of {full}", m.volume - before);
                for z in [0.0, 20.0] {
                    for v in [Vec3::new(20.0 + d * cos, 10.0 + d * sin, z), Vec3::new(30.0, 10.0 + tip, z)] {
                        assert!(has_vertex(&out, v, 1e-6), "{what}: no vertex at {v:?}");
                    }
                }
                assert_eq!(faces_from_edge(&out, &body, WALL_EDGE), 1, "{what}");
            }
        }
    }

    /// The top would be carried on as a slab that reaches four times the body's size and the
    /// distance from the edge. By an upright wall, 5 at 88.6° reaches 204.59 along the top, short of
    /// the slab's end (207.62), and 5 at 88.7° 220.33, past it. Both are wider than the top, which
    /// each fills up to the top's end continued, and SMLib builds both: carrying the top on does
    /// not run, so the slab's reach does not bound them. Each is the triangle of its two sides less
    /// its tip past x 30, one face, one shell.
    #[test]
    fn a_distance_and_angle_chamfer_reaching_past_the_carried_on_slab_is_smlibs() {
        let body = walled_plate(90.0);
        let before = crate::measure(&body).unwrap().volume;
        let slab = 4.0 * (body.size() + 5.0);
        let (short, past) = (88.6_f64.to_radians(), 88.7_f64.to_radians());
        assert!(5.0 * short.det_tan() < slab && slab < 5.0 * past.det_tan(), "the slab reaches {slab}");
        for angle in [short, past] {
            let side = ChamferSide::Angle(angle);
            let plain = chamfer_sides(&body, &[WALL_EDGE], 5.0, side, false).unwrap_or_else(|e| panic!("{angle}: SMLib: {e}"));
            let out = chamfer_sides_carrying_face(&body, &[WALL_EDGE], 5.0, side, false).unwrap();
            assert_eq!(crate::encode_native_body(&out).unwrap(), crate::encode_native_body(&plain).unwrap(), "{angle}");
            let along_top = 5.0 * angle.det_tan();
            let full = 20.0 * 0.5 * (5.0 * along_top - (along_top - 10.0).det_powi(2) * 5.0 / along_top);
            let m = crate::measure(&out).unwrap();
            assert!(m.shells == 1 && (full - (m.volume - before)).abs() < 1e-6, "{angle}: added {} of {full}", m.volume - before);
            assert_eq!(faces_from_edge(&out, &body, WALL_EDGE), 1, "{angle}");
        }
    }

    /// On the boss's base edge the distance is along the plate and the angle is from it:
    /// the chamfer's line leaves the plate's foot at the angle to the plate and meets the boss's
    /// circle where [`boss_chamfer_angle_section`] says (a line steeper than the circle's
    /// tangent from the foot, as 60° at 5, never meets it and is refused); 5 at 30°, which fits, is
    /// SMLib's body and that section.
    /// At 45°, 5.70 is the largest that fits the plate's face (the face ends 5.7031 from the edge)
    /// and is SMLib's; 5.72 SMLib fails as an operation, and from 5.75 it refuses as too large, naming
    /// the part of the sizes that fits. Carried on they build, the chamfer growing with its
    /// distance through there, each its section over the boss's 24 mm less the part past the
    /// corner's arc; 8 at 45° has its contact line on the plate ending on the arc, its top edge
    /// meeting the corner at x 32.5, and its contact on the boss. 15 at 30° has its contact on the boss behind the edge's line and is whole there. One face,
    /// one shell.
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
            assert_eq!(faces_from_edge(&out, &body, BOSS_EDGE), 1, "{d}");
            (out, added)
        };
        let steep = 30f64.to_radians();
        let fits = crate::measure(&plain(5.0, steep).unwrap()).unwrap().volume - before;
        assert!((24.0 * section(5.0, steep).2 - fits).abs() < 1e-4, "{fits}");

        let angle = 45f64.to_radians();
        assert!(matches!(plain(5.72, angle), Err(KernelError::Wrapper { .. })));
        assert!(matches!(plain(8.0, angle), Err(KernelError::TooLarge(why)) if why.contains("the largest distance that fits is")));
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

        assert!(matches!(plain(15.0, steep), Err(KernelError::TooLarge(_))));
        let (out, _) = carried(15.0, steep);
        let (_, q, _) = section(15.0, steep);
        assert!(q.0 < BOSS_EDGE.x, "the contact on the boss is behind the edge's line");
        for z in [0.0, -24.0] {
            assert!(has_vertex(&out, Vec3::new(q.0, q.1, z), 1e-6), "no vertex on the boss at z {z}");
        }
    }

    /// What carrying the face on does not build keeps SMLib's own error: 5 along the plate with
    /// 16 round the boss, whose contact on the plate fits its face (x 31.797). SMLib fails it for
    /// the boss's side, which carrying the plate's face on does not change.
    #[test]
    fn a_two_sided_chamfer_that_is_not_carried_on_keeps_smlibs_error() {
        let body = boss_on_rounded_plate();
        let side = ChamferSide::Distance(16.0);
        let plain = chamfer_sides(&body, &[BOSS_EDGE], 5.0, side, false).unwrap_err();
        assert!(matches!(&plain, KernelError::Wrapper { .. }) && plain.to_string().contains("reach past the rails"), "{plain}");
        let kept = chamfer_sides_carrying_face(&body, &[BOSS_EDGE], 5.0, side, false).unwrap_err();
        assert_eq!(kept.to_string(), plain.to_string());
        assert_eq!(std::mem::discriminant(&kept), std::mem::discriminant(&plain));
    }

    /// One error of each kind the solidcore wrapper gives ([`solidcraft_smlib::Error`]), the
    /// statuses its words name among them, and the blend failure SMLib gives the two-sided chamfer
    /// of [`a_two_sided_chamfer_that_is_not_carried_on_keeps_smlibs_error`] (its status 1001).
    #[allow(deprecated)] // solidcore-ops' bare status is one of the wrapper errors
    fn wrapper_errors() -> Vec<solidcraft_smlib::Error> {
        use solidcore_ops::Error as Ops;
        use solidcraft_smlib::Error as E;
        let body = boss_on_rounded_plate();
        let (sb, _) = crate::native::smlib_body_ordered(&body).unwrap();
        let tol = body.size() * 0.05 + 1e-3;
        let pick = [BOSS_EDGE.x, BOSS_EDGE.y, BOSS_EDGE.z];
        let blend_failed = sb.chamfer_sides(&[pick], tol, 5.0, solidcraft_smlib::ChamferSecond::Distance(16.0), [0.0, 0.0, 1.0]).unwrap_err();
        let E::Refused(refusal) = &blend_failed else { panic!("{blend_failed:?}") };
        let at = [1.0, 2.0, 3.0];
        vec![
            E::RefusedWithDiagnostic { refusal: refusal.clone(), diagnostic: "the kernel's statement".into() },
            blend_failed,
            E::Status(1001),
            E::Status(1007),
            E::Status(1025),
            E::Argument,
            E::Empty,
            E::NotSolid,
            E::ResultRefused(Ops::NotSolid),
            E::NoMatch { point: 0 },
            E::Ambiguous { point: 1 },
            E::NoRoom,
            E::WallLeavesNoRoom { wall: 2.0, needs: 2.00005, deepest: Some(1.5), unproved: false },
            E::WallsTouch,
            E::OutlineTouches { at, detail: "the kernel's failure".into() },
            E::TooLarge { size: 0.5, kind: solidcraft_smlib::FitKind::Scale, at: Some(at), face: Some(at), why: None, builds: false, below: None },
            E::SetbackTooShort { least: 1.5, at: Some(at), builds: true, rails_cross: None },
            E::WallFolds { largest: Some(0.25), at: None },
            E::Unsupported,
            E::DraftCutsThrough { at, depth: 0.5 },
            E::BlendsNotFollowed { exact: true, why: "a surface that cannot be continued".into() },
            E::CornerUnsupported { why: Some("four edges".into()), at: Some(at) },
            E::FaceClosesToPoint { at: Some(at), walls_gap: None },
            E::FaceClosesToPoint { at: Some(at), walls_gap: Some(0.15) },
            E::TurnRefused { room: false, why: "a curved side edge".into(), at: Some(at) },
            E::CornerRefused { corner: 2 },
            E::NoEffect,
            E::ToolStopsShort,
            E::NotExact,
            E::Corner { why: solidcraft_smlib::sweeps::CornerRefusal::Apart, at, closing: None },
            E::Exception,
            E::Record(solidcraft_smlib::import::Unsupported::NotYet("a part")),
            E::Solidcore("smlib_chamfer_sides: the kernel's failure".into()),
            E::Refused(Ops::Status(1001)),
            // a generic failure ops names: it stands for 1001, and its words say so (#34272)
            E::Refused(Ops::NoSectorForNewEdgeuse),
            E::Refused(Ops::NoRoom),
            E::Refused(Ops::NoRoomBecause {
                kind: solidcore_ops::FitKind::Radius,
                why: solidcore_ops::RoomReason::RailLeavesFace,
                said: Some("the rail leaves its face".into()),
                at: Some(solidcore_ops::RefusedAt::Point(at)),
                face: None,
            }),
            // a call made inside another is no user's stop: it stays the call's failure
            E::Refused(Ops::Reentered),
            E::RefusedWithDiagnostic { refusal: Ops::NotSolid, diagnostic: "the shell is open".into() },
            E::Rejected { operation: "blend::chamfer", reason: "the distance is not positive" },
            E::Internal("smlib_chamfer_sides: index out of bounds".into()),
            E::NotOneFoot { found: 2 },
            E::Unported("a corner of this kind"),
            E::Cancelled("smlib_chamfer_sides"),
            E::Refused(Ops::OutOfFuel { op: "chamfer", spent: 11, limit: 10 }),
        ]
    }

    /// A failed call of the solidcore wrapper reads as the operation's failure, the call, then the
    /// wrapper's error in its own words (a panic the wrapper caught as the kernel's internal
    /// error), and a blend's tangent chain it cannot end at is said after them as after any other
    /// failure: for every kind of error, the same words as a failure built from the text (#25053).
    #[test]
    fn a_failed_wrapper_call_reads_as_the_call_then_the_wrappers_words() {
        const CALL: &str = "SMLib chamfer: operation";
        let next = Some(Vec3::new(1.0, 2.0, 3.0));
        let errors = wrapper_errors();
        assert!(errors[1].to_string().starts_with("the blend failed (status 1001): "), "{}", errors[1]);
        for e in errors {
            let made = crate::smlib_error(CALL, e.clone());
            let text = match &e {
                solidcraft_smlib::Error::Internal(m) => KernelError::Internal(format!("{CALL}: {m}")),
                e => KernelError::Failed(format!("{CALL}: {e}")),
            };
            assert_eq!(made.to_string(), text.to_string(), "{e:?}");
            assert_eq!(with_continuation(made, next).to_string(), with_continuation(text, next).to_string(), "{e:?}");
        }
    }

    /// A failed call of the solidcore wrapper keeps the wrapper's error whole, next to the call,
    /// also with a tangent chain said after it, and whether the operation failed is read from that
    /// error's cause: true of exactly the errors whose words name status 1001, so the chamfer's
    /// scale search starts where its match on the words started. Words alone say nothing of the
    /// cause, also the wrapper's free text: a call that is not a blend words a solidcore-ops
    /// status in it where the kernel gives no statement (#25053).
    #[test]
    fn a_failed_wrapper_call_keeps_its_error_and_its_cause_by_type() {
        const CALL: &str = "SMLib chamfer: operation";
        let text = crate::smlib_error(CALL, solidcraft_smlib::Error::Solidcore("smlib_copy: solidcore failed (status 1001)".into()));
        assert!(!text.wrapper_operation_failed());
        for e in wrapper_errors() {
            let made = crate::smlib_error(CALL, e.clone());
            if let solidcraft_smlib::Error::Internal(_) = e {
                assert!(matches!(made, KernelError::Internal(_)), "{made:?}");
                continue;
            }
            // stopped work is passed on as a stop, in the same words
            if crate::smlib_stopped(&e) {
                assert_eq!(made, KernelError::Stopped(format!("{CALL}: {e}")));
                continue;
            }
            assert!(
                matches!(&made, KernelError::Wrapper { call, error, note } if call == CALL && *error == crate::call_error(&e) && note.is_empty()),
                "{made:?}"
            );
            // The words stay the wrapper's error's own, byte for byte (KernelError into kernel-api, A3).
            assert_eq!(made.to_string(), format!("the operation failed: {CALL}: {e}"));
            let continued = with_continuation(made.clone(), Some(Vec3::new(1.0, 2.0, 3.0)));
            assert!(
                matches!(&continued, KernelError::Wrapper { error, note, .. } if *error == crate::call_error(&e) && !note.is_empty()),
                "{continued:?}"
            );
            for err in [&made, &continued] {
                assert_eq!(err.wrapper_operation_failed(), err.to_string().contains("(status 1001)"), "{err:?}");
                assert_eq!(err.failed_words().map(|w| format!("the operation failed: {w}")), Some(err.to_string()));
            }
        }
        assert!(!KernelError::Failed("SMLib chamfer: operation: the blend failed (status 1001): x".into()).wrapper_operation_failed());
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
    #[test]
    fn a_rim_s_blend_past_the_plate_s_side_builds_after_step_on_either_side() {
        let r = 5.0_f64;
        let plate = crate::box_solid(Vec3::new(-20.0, -15.0, 0.0), Vec3::new(20.0, 15.0, 10.0)).unwrap();
        for side in [1.0, -1.0] {
            // the pocket: its centre's y, the chamfer or round
            for (y, size) in [(9.0, 2.0), (9.0, 1.0), (9.0, 1.1), (9.0, 3.0), (8.0, 2.0), (8.1, 2.0), (8.5, 2.0), (9.9, 2.0)] {
                let gap = 15.0 - y;
                let ball = crate::sphere(Vec3::new(0.0, side * y, 10.0), r).unwrap();
                let in_ball = |z: f64| PI * (r * r - z * z);
                // the chamfer's cone, from `r + size` on the face to `size` along the ball
                let turn = 2.0 * (size / (2.0 * r)).det_asin();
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
                    assert_rim_blend(&format!("chamfer, {case}"), &body, pick, cone, |b, e| chamfer(b, e, size));
                    assert_rim_blend(&format!("round, {case}"), &body, pick, ring, |b, e| fillet(b, e, size));
                }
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

    /// A blend carried on past its flat face that fails at a step with a failed call of the
    /// solidcore wrapper keeps that call's error, and its cause, after the step: the same words
    /// as before it was kept. A step whose words lost their fit note, or that failed otherwise,
    /// fails in words (#25053).
    #[test]
    fn a_carried_on_blend_failing_at_a_step_keeps_the_steps_wrapper_error() {
        const WHAT: &str = "joining the slab to the body";
        let said = |why: &str| {
            format!(
                "the operation failed: the blend runs off the flat face beside its edge, and building it with that face carried on failed {WHAT}: {why}"
            )
        };
        let step = crate::smlib_error("SMLib boolean: union", solidcraft_smlib::Error::Status(1001));
        let why = step.failed_words().unwrap();
        let failed = carried_on_failure((WHAT, why.clone(), Some(step)));
        assert_eq!(failed.to_string(), said(&why));
        assert!(failed.wrapper_operation_failed());
        let noted = with_continuation(crate::smlib_error("SMLib boolean: union", solidcraft_smlib::Error::Status(1001)), Some(Vec3::ZERO));
        let why = noted.failed_words().unwrap();
        let failed = carried_on_failure((WHAT, why.clone(), Some(noted)));
        assert_eq!((failed.to_string(), failed.wrapper_operation_failed()), (said(&why), true));
        let fit = solidcraft_smlib::Error::Solidcore("blend: the round is too large; the largest radius that fits is 2 mm".into());
        let step = crate::smlib_error("SMLib fillet: operation", fit);
        let why = without_fit_note(&step.failed_words().unwrap());
        assert!(!why.contains("2 mm"), "{why}");
        let failed = carried_on_failure((WHAT, why.clone(), Some(step)));
        assert!(matches!(&failed, KernelError::Failed(_)) && failed.to_string() == said(&why), "{failed:?}");
        let failed = carried_on_failure((WHAT, "it gave no body".into(), None));
        assert_eq!(failed, KernelError::Failed(said("it gave no body").trim_start_matches("the operation failed: ").to_owned()));
    }

    /// The first face is the second of the pair only where it leans more, the first where they
    /// lean alike, and neither where rounding would decide.
    #[test]
    fn the_first_face_is_chosen_as_smlib_chooses_it_or_not_at_all() {
        assert_eq!(second_face_first(0.0, 0.0), Some(false));
        assert_eq!(second_face_first(-0.0, 0.0), Some(false));
        assert_eq!(second_face_first(0.0, 0.5), Some(true));
        assert_eq!(second_face_first(0.5, 0.0), Some(false));
        assert_eq!(second_face_first(0.0, 1e-12), None);
        assert_eq!(second_face_first(1e-12, 0.0), None);
        assert_eq!(second_face_first(f64::NAN, 0.0), None);
    }

    /// The chord round and the G2 round of the boss's base edge are carried on as the constant
    /// round is. Where SMLib builds them on the face as it is (chord 7, G2 5) the carried-on
    /// build gives its volume. Past the face (chord 8 and 10, G2 7, 8 and 8.5) SMLib refuses them
    /// and they are built: one shell, inside the body's box, growing with the size, and each G2
    /// round a valid solid. (G2 8 was refused while a boolean of the build failed on its face,
    /// #15417; it builds since the curved-strip drop reads a curve's end on the edge it leaves.
    /// G2 6, 7.5 and 9 are the next test's.)
    #[test]
    fn concave_chord_and_g2_rounds_run_on_past_where_their_face_turns_into_a_round() {
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap();
        let added = |b: &Body| crate::measure(b).unwrap().volume - before.volume;
        // one shell, inside the body's box, adding more than `least`
        let grown = |b: &Body, least: f64, what: &str| {
            let m = crate::measure(b).unwrap();
            assert!(m.shells == 1 && added(b) > least, "{what}: added {}", added(b));
            assert!(m.bbox.min.dist(before.bbox.min) < 1e-9 && m.bbox.max.dist(before.bbox.max) < 1e-9, "{what}: {:?}", m.bbox);
        };
        let smlib = added(&crate::fillet_chord(&body, &[BOSS_EDGE], 7.0).unwrap());
        let carried = concave_overflow_round(&body, BOSS_EDGE, 7.0, PastTurn::OtherSection, Beside::Read, |c| {
            crate::blend_smlib::fillet_chord(c, &[BOSS_EDGE], 7.0)
        })
        .unwrap()
        .unwrap();
        assert!((added(&carried) - smlib).abs() < 1e-6, "chord: carried on {}, SMLib {smlib}", added(&carried));
        let mut last = smlib;
        for c in [8.0, 10.0] {
            assert!(matches!(crate::blend_smlib::fillet_chord(&body, &[BOSS_EDGE], c), Err(KernelError::TooLarge(_))), "SMLib refuses chord {c}");
            let round = crate::fillet_chord(&body, &[BOSS_EDGE], c).unwrap_or_else(|e| panic!("chord {c}: {e}"));
            grown(&round, last, &format!("chord {c}"));
            last = added(&round);
        }
        let smlib = added(&fillet_g2(&body, &[BOSS_EDGE], 5.0).unwrap());
        let carried = concave_overflow_round(&body, BOSS_EDGE, 5.0, PastTurn::OtherSection, Beside::Read, |c| {
            crate::blend_smlib::fillet_g2(c, &[BOSS_EDGE], 5.0)
        })
        .unwrap()
        .unwrap();
        assert!((added(&carried) - smlib).abs() < 1e-6, "G2: carried on {}, SMLib {smlib}", added(&carried));
        // 7, 8 and 8.5 build carried on, on Linux and Windows alike (9 too, since the boolean drops
        // the crossing of the G2 face and the boss traced inside their contact band, #15417: the
        // next test's)
        let mut last = smlib;
        for r in [7.0, 8.0, 8.5] {
            assert!(matches!(crate::blend_smlib::fillet_g2(&body, &[BOSS_EDGE], r), Err(KernelError::TooLarge(_))), "SMLib refuses G2 {r}");
            let round = fillet_g2(&body, &[BOSS_EDGE], r).unwrap_or_else(|e| panic!("G2 {r}: {e}"));
            grown(&round, last, &format!("G2 {r}"));
            let valid = crate::validity(&round);
            assert!(valid.ok(), "G2 {r}: {valid:?}");
            last = added(&round);
        }
    }

    /// #15417: the G2 round of the boss's base edge, whose contact line on the plate's front face
    /// runs past x 32.5 where the face's top edge turns into the r16 corner's arc, builds at each
    /// half millimetre from 5 to 9: one shell, the body's 13 faces and the round's, inside the
    /// body's box, a valid solid with its face history, its material growing with the radius.
    /// On Linux x64 joining the material the carried-on build adds to the body failed at G2 6,
    /// 7.5 and 9, and those radii were refused: the round's face leaves the boss's cylinder at
    /// third order, the union traced a crossing of the two inside the band where they lie within
    /// the tolerance of each other, and kept a sliver between it and the contact edge (edges of
    /// three faces). The boolean now drops that crossing
    /// (`solidcore-kernel`'s `topology_intersector::curved_strip`), and the join builds.
    /// At G2 5.5 and 6 the step before it, cutting the added material at the face's outline,
    /// failed too (at 5.5 on main as well, which then cut the blended body back instead and kept
    /// no history). The material's top face ends in a cusp between its outline and the round's
    /// contact arc: the relation of an edge to the other body read a curve its own split had
    /// trimmed, and the cusp's two edges, within the tolerance of each other for 0.085 mm, were
    /// given a second meeting point. Both are fixed in the boolean (`topology_intersector`'s
    /// `iir_edge_brep_into`, `curve_class::shared_vertex_run`).
    ///
    /// Each body's volume is the one measured for it before, to 1e-6 of it: at 5 by SMLib's own
    /// build on the face as it is (a build independent of the recipe), at 7, 8 and 8.5 by the
    /// join, and at 5.5, 6, 6.5, 7.5 and 9 by the recipe's route that cuts the blended body back
    /// to the face's outline instead of joining (which never meets the contact line; it gave the
    /// same volume to 1e-6 as the join and SMLib where both built, at 5, 7, 8 and 8.5).
    #[test]
    fn a_g2_round_at_the_boss_foot_builds_at_each_half_millimetre_from_5_to_9() {
        // (the radius, and the body's volume with the round, MEASURED on Linux x64)
        const BUILT: [(f64, f64); 9] = [
            (5.0, 47684.964368),
            (5.5, 47710.021241),
            (6.0, 47736.097267),
            (6.5, 47763.074630),
            (7.0, 47790.849515),
            (7.5, 47819.329982),
            (8.0, 47848.434240),
            (8.5, 47878.089258),
            (9.0, 47908.229616),
        ];
        let body = boss_on_rounded_plate();
        let before = crate::measure(&body).unwrap();
        let mut volumes = Vec::new();
        let mut without_history = Vec::new();
        for (r, want) in BUILT {
            let round = fillet_g2(&body, &[BOSS_EDGE], r).unwrap_or_else(|e| panic!("G2 {r}: {e}"));
            let m = crate::measure(&round).unwrap();
            assert_eq!((m.shells, m.faces), (1, before.faces + 1), "G2 {r}");
            assert!(m.bbox.min.dist(before.bbox.min) < 1e-9 && m.bbox.max.dist(before.bbox.max) < 1e-9, "G2 {r}: {:?}", m.bbox);
            let valid = crate::validity(&round);
            assert!(valid.ok(), "G2 {r}: {valid:?}");
            assert!((m.volume - want).abs() <= 1e-6 * want, "G2 {r}: {}, measured before {want}", m.volume);
            if round.history().is_none() {
                without_history.push(r);
            }
            volumes.push(m.volume);
        }
        assert!(without_history.is_empty(), "no face history at G2 {without_history:?}");
        assert!(volumes.windows(2).all(|w| matches!(w, [a, b] if b > a)), "{volumes:?}");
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

    /// A search where every candidate is refused as too large keeps the smallest size it tried
    /// and that candidate's own refusal, and builds nothing: the caller can describe the
    /// smallest candidate's failure instead of repeating the first refusal's estimate.
    #[test]
    fn a_search_that_builds_nothing_keeps_its_smallest_refusal() {
        let search = largest_that_fits(0.3, None, |d| Err(KernelError::TooLarge(format!("refused at {d}")))).unwrap();
        assert!(search.found.is_none());
        let (at, e) = search.smallest_refused.expect("a refusal");
        assert_eq!(at, radius_step(0.3), "the search reaches the smallest grid size");
        assert_eq!(e.to_string(), KernelError::TooLarge(format!("refused at {at}")).to_string());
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
                        Err(KernelError::TooLarge(format!("too large; {}", largest_fit_note("radius", estimate))))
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
                if r == 0.001 { Ok(body.clone()) } else { Err(KernelError::TooLarge(format!("too large; {}", largest_fit_note("radius", r * 0.5)))) }
            })
            .unwrap();
            assert_eq!(search.found.map(|f| f.0), Some(0.001), "hint {hint:?}");
            assert!(search.tried <= 22, "{} blends", search.tried);
        }
    }

    /// #42547: the open lower bound is 10^-6 mm. At a request of 0.0017 mm
    /// the grid is also 10^-6 mm, so its last point is forbidden. Smaller requests
    /// have finer grids with several forbidden points. None may reach the builder.
    #[test]
    fn fitting_sizes_at_or_below_the_limit_are_refusals_not_invalid_input() {
        let build = |at| {
            assert!(crate::checks::blend_size_ok(at), "built {at}");
            Err(KernelError::Failed("does not build".into()))
        };
        for size in [0.0017, 0.00176, 0.0001, 0.0000011] {
            for search in [largest_that_fits(size, None, build), largest_that_fits_near(size, 1e-6, build)] {
                let search = search.unwrap();
                assert!(search.found.is_none());
                assert!(!matches!(search.smallest_refused, Some((_, KernelError::Invalid(_)))));
            }
        }
        for at in [1e-6, 0.5e-6] {
            let one = only_size(at, |_| panic!("a forbidden size reached the command")).unwrap();
            assert!(one.found.is_none());
            assert!(matches!(one.smallest_refused, Some((_, KernelError::TooLarge(_)))));
        }
    }

    /// #42547: scales are not lengths. With d1 just above 10^-6, every grid
    /// scale below 1 (at most 0.999) takes it below the open lower bound. With
    /// two distances the same applies independently to d2. No trial is invalid input.
    #[test]
    fn fitting_chamfer_scales_check_both_scaled_distances() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let edges = [Vec3::new(10.0, 5.0, 10.0)];
        for (d1, side) in [
            (1.000_001e-6, ChamferSide::Distance(1.0)),
            (1.0, ChamferSide::Distance(1.000_001e-6)),
            (1.000_001e-6, ChamferSide::Angle(std::f64::consts::FRAC_PI_4)),
        ] {
            let search = chamfer_sides_max_why(&body, &edges, d1, side, false).unwrap();
            assert!(search.found.is_none());
            assert!(matches!(search.smallest_refused, Some((_, KernelError::TooLarge(_)))));
        }
    }

    /// #42547: confirmation tries the size found, then three adjacent smaller
    /// grid points at most. For a request of 1 the step is 0.001, so 0.3 is
    /// followed by 0.299, 0.298 and 0.297. Only the command's successes count.
    #[test]
    fn a_fitting_size_is_confirmed_by_the_command_with_a_fixed_budget() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        for works in [true, false] {
            let called = std::cell::RefCell::new(Vec::new());
            let search = FitSearch { found: Some((0.3, body.clone())), smallest_refused: None, tried: 1 };
            let search = confirmed_fit(search, 1.0, |at| {
                called.borrow_mut().push(at);
                if works && at <= 0.298 { Ok(body.clone()) } else { Err(KernelError::Failed("command refused".into())) }
            })
            .unwrap();
            let want: &[f64] = if works { &[0.3, 0.299, 0.298] } else { &[0.3, 0.299, 0.298, 0.297] };
            assert_eq!(called.borrow().as_slice(), want);
            assert_eq!(search.tried, 1 + want.len());
            assert_eq!(search.found.map(|(at, _)| at), works.then_some(0.298));
            assert_eq!(search.smallest_refused.is_some(), !works);
        }
        // A request of 0.0005 has a grid of 1e-7, finer than the refusal shows: each try reads smaller.
        let called = std::cell::RefCell::new(Vec::new());
        let search = FitSearch { found: Some((0.000_487_1, body.clone())), smallest_refused: None, tried: 1 };
        let refused = confirmed_fit(search, 0.0005, |at| {
            called.borrow_mut().push(at);
            Err(KernelError::Failed("command refused".into()))
        });
        assert!(refused.unwrap().found.is_none());
        assert_eq!(called.into_inner(), [0.000_487, 0.000_486, 0.000_485, 0.000_484]);
        // An already correct choice remains exactly that choice, including its words.
        let search = FitSearch { found: Some((0.3, body.clone())), smallest_refused: None, tried: 1 };
        let search = confirmed_fit(search, 1.0, |_| Ok(body.clone())).unwrap();
        assert_eq!(largest_fit_note("distance", search.found.unwrap().0), "the largest distance that fits is 0.3 mm");
    }

    /// A cancelled confirmation must not try a smaller point or keep the search's
    /// unconfirmed answer, even if the builder returns a body after the cancel.
    #[test]
    fn confirming_a_fitting_size_passes_cancellation_through() {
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
        let search = FitSearch { found: Some((0.3, body.clone())), smallest_refused: None, tried: 1 };
        let out = crate::watch::watching(flag.clone(), || {
            confirmed_fit(search, 1.0, |_| {
                calls.set(calls.get() + 1);
                flag.0.store(true, std::sync::atomic::Ordering::Relaxed);
                Ok(body.clone())
            })
        });
        assert_eq!(calls.get(), 1);
        assert!(out.err().unwrap().to_string().contains("cancelled"));
    }

    /// The search by an angle proves no size twice and no more than four, the first 5% below the
    /// largest that passed the sampling. Where none is proved, or that one is within a step or two
    /// of nothing, no size is named and no refusal is given for one: the caller's own stands.
    #[test]
    fn a_search_by_an_angle_proves_a_few_sizes_below_the_one_it_found() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let run = |sampled: f64, proved: f64| {
            let proofs = std::cell::RefCell::new(Vec::new());
            let search = largest_tried_then_proved(
                |scale| {
                    let trying = solidcore_ops::session::tries_sizes();
                    if !trying {
                        proofs.borrow_mut().push((scale * 1000.0).round());
                    }
                    if scale <= (if trying { sampled } else { proved }) + 1e-9 {
                        Ok(body.clone())
                    } else {
                        Err(KernelError::Failed("not proved".into()))
                    }
                },
                |_| Ok(true),
            )
            .unwrap();
            (search.found.map(|(scale, _)| (scale * 1000.0).round()), search.smallest_refused.is_some(), proofs.into_inner())
        };
        assert_eq!(run(0.3, 0.3), (Some(285.0), false, vec![285.0]));
        assert_eq!(run(0.3, 0.25), (Some(240.0), false, vec![285.0, 270.0, 240.0]));
        assert_eq!(run(0.3, 0.0), (None, false, vec![285.0, 270.0, 240.0, 150.0]));
        assert_eq!(run(0.003, 0.0), (None, false, vec![]));
        assert_eq!(run(0.0, 0.0), (None, true, vec![]), "none builds even sampled: the smallest tried is given");
    }

    /// What the search by an angle finds where every size up to 0.3 builds and is proved, and the
    /// answers of the check whether a proved body serves are `says`, one for each size proved: the
    /// size it names, in thousandths, and the sizes proved.
    fn found_by_an_angle(says: &[Result<bool>]) -> (Result<Option<f64>>, Vec<f64>) {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let proofs = std::cell::RefCell::new(Vec::new());
        let asked = std::cell::Cell::new(0);
        let search = largest_tried_then_proved(
            |scale| {
                if !solidcore_ops::session::tries_sizes() {
                    proofs.borrow_mut().push((scale * 1000.0).round());
                }
                if scale <= 0.3 + 1e-9 { Ok(body.clone()) } else { Err(KernelError::Failed("too large".into())) }
            },
            |_| {
                let n = asked.replace(asked.get() + 1);
                says.get(n).cloned().expect("asked once for each size proved")
            },
        );
        (search.map(|s| s.found.map(|(scale, _)| (scale * 1000.0).round())), proofs.into_inner())
    }

    /// A size by an angle that is proved but whose body can't be measured is passed over for the
    /// next one below that can (#38667). A cancel while that is asked is an error, no answer.
    #[test]
    fn a_search_by_an_angle_goes_on_below_a_proved_size_that_cannot_be_measured() {
        let (found, proofs) = found_by_an_angle(&[Ok(false), Ok(false), Ok(true)]);
        assert_eq!((found.unwrap(), proofs), (Some(240.0), vec![285.0, 270.0, 240.0]));
        let (stopped, proofs) = found_by_an_angle(&[Ok(false), Err(search_cancelled())]);
        assert!(stopped.unwrap_err().to_string().contains("cancelled"));
        assert_eq!(proofs, vec![285.0, 270.0]);
    }

    /// Where no proved size can be measured, the largest proved is the answer, as before the
    /// question was asked: never a refusal where a size is proved.
    #[test]
    fn a_search_by_an_angle_keeps_the_largest_proved_size_where_none_can_be_measured() {
        let (found, proofs) = found_by_an_angle(&[Ok(false), Ok(false), Ok(false), Ok(false)]);
        assert_eq!((found.unwrap(), proofs), (Some(285.0), vec![285.0, 270.0, 240.0, 150.0]));
    }

    /// A rounded rectangle's prism (19.01 x 12.47, corners 0.5) leaning 2 degrees, cut square at
    /// the heights 0 and 10, its rim at the top chamfered by a distance and 30 degrees. 0.8 is a little past the largest that fits: the proof of it ran 28 s
    /// on two cores before it failed, twice. It is refused by the sampling alone, for no more than
    /// the work the sampling takes; 0.7, which fits, is proved.
    #[test]
    fn a_distance_angle_chamfer_a_little_too_large_is_refused_without_the_proof() {
        use solidcore_ops::{fuel, session::trying_sizes};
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
        let (sampled, sampling) = fuel::counting(|| trying_sizes(|| chamfer(0.8)));
        let (refused, work) = fuel::counting(|| chamfer(0.8));
        assert!(matches!(sampled, Err(KernelError::TooLarge(_))), "{:?}", sampled.map(|_| ()));
        assert!(matches!(refused, Err(KernelError::TooLarge(_))), "{:?}", refused.map(|_| ()));
        assert!(work <= sampling + sampling / 10, "{work} against the sampling's {sampling}");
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
                    if builds { Ok(body.clone()) } else { Err(KernelError::TooLarge(format!("refused at {r}"))) }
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
                if r < 0.01235 { Ok(body.clone()) } else { Err(KernelError::TooLarge(format!("refused at {r}"))) }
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

    /// #36093 review: a cancel while the widths of the faces are measured ends the search with an
    /// error too. Sizes up to 0.1 build and larger ones fail, so the search asks for the widths to
    /// look past the failure; they end at 0.1, and it built nothing more. It returned 0.1 as the
    /// largest size that fits.
    #[test]
    fn a_search_cancelled_while_the_widths_are_measured_is_an_error() {
        struct Flag(std::sync::atomic::AtomicBool);
        impl crate::watch::Watch for Flag {
            fn cancelled(&self) -> bool {
                self.0.load(std::sync::atomic::Ordering::Relaxed)
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        for cancel in [false, true] {
            let flag = std::sync::Arc::new(Flag(std::sync::atomic::AtomicBool::new(false)));
            let asked = std::cell::Cell::new(false);
            let found = crate::watch::watching(flag.clone(), || {
                let widths = || {
                    asked.set(true);
                    flag.0.store(cancel, std::sync::atomic::Ordering::Relaxed);
                    vec![[0.1, 0.1]]
                };
                largest_that_fits_beside(0.3, None, widths, |at| {
                    if at <= 0.1 + 1e-9 { Ok(body.clone()) } else { Err(KernelError::Failed("blend".into())) }
                })
            });
            assert!(asked.get(), "the search looked past the failure");
            match found {
                Ok(s) => assert!(!cancel && s.found.is_some_and(|(at, _)| (at - 0.1).abs() < 1e-3), "not cancelled: 0.1 fits"),
                Err(e) => assert!(cancel && e.to_string().contains("the search for the largest size that fits cancelled"), "{e}"),
            }
        }
    }

    /// #36093 review: a Stop pressed while the faces beside the edges are measured, for their
    /// widths or for a chamfer's estimate, ends the measuring at the kernel's next check. The limit
    /// is the least the steps before the measuring need, so only the measuring can meet it. Both
    /// calls ran on without the stop token before and gave their answer.
    #[test]
    fn a_stop_ends_the_measuring_of_the_faces_beside_the_edges() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let edges = [Vec3::new(5.0, 0.0, 10.0)];
        let widths = || widths_beside(&body, &edges, solidcore_ops::Blend::Chamfer);
        assert!(!widths().is_empty(), "a box's edge is straight between two planes");
        let picks = || crate::blend_smlib::picked_edges(&body, &edges).is_ok();
        let unkept = || picks() && body.ops_body_unkept().is_some();
        let kept = || picks() && body.ops_body().is_some();
        let least = |ready: &dyn Fn() -> bool| {
            let enough = |polls: &u64| solidcraft_smlib::stop::within_polls(*polls, ready) == (true, false);
            (1..10_000).find(enough).expect("the steps before the measuring end")
        };
        let (measured, stopped) = solidcraft_smlib::stop::within_polls(least(&unkept), widths);
        assert!(stopped && measured.is_empty(), "the widths: {measured:?}");
        let (_, stopped) = solidcraft_smlib::stop::within_polls(least(&kept), || chamfer_estimate(&body, &edges));
        assert!(stopped, "the chamfer's estimate");
    }

    /// #36093: the search for the size a refusal names ends after a count of the kernel's checks
    /// ([`SIZE_CHECKS`]). Stopped by it, the refusal keeps its words and names no size, and the round
    /// after it builds as ever. The slab ends in a wider drum, whose front top edge has a strip 3 mm
    /// wide to round on.
    #[test]
    fn the_search_for_a_size_ends_at_its_checks() {
        let body = slab_ending_in_a_drum();
        let edge = [Vec3::new(10.0, 0.0, 10.0)];
        let refused = |checks: Option<u64>| {
            SIZE_CHECKS_HERE.with(|c| c.set(checks));
            let said = fillet_removing(&body, &edge, 5.5, FilletTurn::Mitre).map(drop).unwrap_err().to_string();
            SIZE_CHECKS_HERE.with(|c| c.set(None));
            said
        };
        let named = refused(None);
        assert!(named.contains("it builds at a radius of 2.9"), "{named}");
        let stopped = refused(Some(10));
        assert!(!stopped.contains("builds at") && named.starts_with(&stopped), "{stopped} / {named}");
        assert!(fillet(&body, &edge, 2.9).is_ok());
        assert_eq!(refused(None), named);
    }

    /// The search takes the same number of the kernel's checks each time, whatever the session built
    /// before it ([`solidcore_ops::session::with_memos_of_its_own`]): near the limit that decides
    /// whether a size is named. A body already rounded keeps what was read of it, which saves its
    /// search a few checks of some hundred thousand.
    #[test]
    fn the_search_for_a_size_takes_the_same_checks_whatever_ran_before() {
        let edge = [Vec3::new(10.0, 0.0, 10.0)];
        let checks = |body: &Body| {
            SEARCHES.with(std::cell::RefCell::take);
            assert!(fillet_removing(body, &edge, 5.5, FilletTurn::Mitre).is_err());
            let searches = SEARCHES.with(std::cell::RefCell::take);
            assert_eq!(searches.len(), 1, "{searches:?}");
            searches[0]
        };
        let rounded = slab_ending_in_a_drum();
        let first = checks(&slab_ending_in_a_drum());
        assert!(first > 0 && first < SIZE_CHECKS, "{first}");
        let mut again = Vec::new();
        for r in [1.0, 2.5, 2.991] {
            assert!(fillet_removing(&rounded, &edge, r, FilletTurn::Mitre).is_ok(), "{r}");
            assert_eq!(checks(&slab_ending_in_a_drum()), first, "a new body after {r}");
            again.push(checks(&rounded));
        }
        assert!(again.iter().all(|n| *n == again[0] && n.abs_diff(first) < 100), "{again:?}, {first}");
    }

    /// A slab 40 x 3 x 10 ending in a drum of radius 4, wider than it.
    fn slab_ending_in_a_drum() -> Body {
        let slab = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 3.0, 10.0)).unwrap();
        let drum = crate::build::cylinder(Vec3::new(40.0, 1.5, 0.0), Vec3::Z, 4.0, 10.0).unwrap();
        crate::ops::boolean(&slab, &drum, crate::BoolOp::Union).unwrap().unwrap()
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
        assert!(matches!(why, KernelError::TooLarge(_)), "{why}");
        let hint = named_fit(&why.to_string());
        let search = largest_that_fits(2.5, hint, |r| fillet_turning(&body, &picks, r, FilletTurn::Mitre)).unwrap();
        let (radius, rounded) = search.found.expect("a working radius between the failures");
        assert!(radius > 0.0 && radius < 2.5, "{radius}");
        assert!(rounded.validity().is_empty(), "{:?}", rounded.validity());
        assert!(search.tried <= 22, "{} blends", search.tried);
    }

    /// The two scripts of #38284, step by step as the CLI runs them: a strip that ends in a taller
    /// round boss as wide as it, one long top edge rounded with `fit: reduce`. As reported, a few
    /// sizes failed by themselves between sizes that build: 5.20 mm on the first strip (its check
    /// refused the solid), where the search settled at 5.19 mm, and 3.605 mm on the second (refused
    /// as bad input), which refused that strip whole. The steps past such a size have their own
    /// tests beside the search (`sizes_that_fail_between_sizes_that_build_do_not_end_the_search`).
    /// The sizes are those that build next under the strip's width, as 0.70.0 found them.
    ///
    /// The volume is worked out by hand: at `y` in from the side the round goes down to
    /// `r - sqrt(r^2 - (r - y)^2)`, at most the strip's height, over the strip's length up to the
    /// boss's circle there (midpoint rule in `y = r u^2`).
    #[test]
    fn a_strip_ending_in_a_taller_boss_is_rounded_as_large_as_its_width_lets_it() {
        for ([length, width, height], at, asked, largest) in
            [([19.233, 6.548, 5.18], 2.885023234342813, 16.8737, 6.51), ([36.248, 3.621, 8.035], 16.311440933229996, 4.3456, 3.608)]
        {
            let boss = width / 2.0;
            let strip = crate::build::box_solid(Vec3::ZERO, Vec3::new(length, width, height)).unwrap();
            let drum = crate::build::cylinder(Vec3::new(length, boss, 0.0), Vec3::Z, boss, height + 5.0).unwrap();
            let body = crate::boolean(&strip, &drum, crate::BoolOp::Union).unwrap().unwrap();
            let edge = [Vec3::new(at, 0.0, height)];
            let refused = fillet(&body, &edge, asked).unwrap_err();
            assert!(matches!(refused, KernelError::TooLarge(_)), "{asked}: {refused}");
            let hint = named_fit(&refused.to_string());
            let (radii, rounded) = fillet_max_each(&body, &edge, asked, FilletTurn::Mitre, hint).unwrap().expect("a size that builds");
            assert!(matches!(radii[..], [r] if (r - largest).abs() < 1e-9), "{asked}: {radii:?}, not {largest}");
            assert!(rounded.validity().is_empty(), "{asked}: {:?}", rounded.validity());
            let (n, r) = (20_000, largest);
            let removed: f64 = (0..n)
                .map(|i| {
                    let u = (f64::from(i) + 0.5) / f64::from(n);
                    let y = r * u * u;
                    let depth = (r - (r * r - (r - y).det_powi(2)).max(0.0).sqrt()).min(height);
                    let end = length - (boss * boss - (y - boss).det_powi(2)).max(0.0).sqrt();
                    depth * end * 2.0 * r * u / f64::from(n)
                })
                .sum();
            let whole = length * width * height + PI * boss * boss * (height + 5.0) - PI * boss * boss / 2.0 * height;
            let left = crate::measure(&rounded).unwrap().volume;
            assert!((left - (whole - removed)).abs() < 1e-8 * whole, "{asked}: {left}, by hand {}", whole - removed);
        }
    }

    /// Fillets `picks` as `fit: reduce` does, asked at `asked`: the radius, the same for every
    /// edge, and the volume left.
    fn reduced_round(body: &Body, picks: &[Vec3], asked: f64) -> (f64, f64) {
        let refused = fillet(body, picks, asked).unwrap_err();
        let hint = leading_fit(&refused.to_string());
        let (radii, rounded) = fillet_max_each(body, picks, asked, FilletTurn::Mitre, hint).unwrap().expect("a size that builds");
        assert!(rounded.validity().is_empty(), "{asked}: {:?}", rounded.validity());
        let r = radii.first().copied().unwrap();
        assert!(radii.iter().all(|x| (x - r).abs() < 1e-12), "{asked}: {radii:?}");
        (r, crate::measure(&rounded).unwrap().volume)
    }

    /// Two parts of the #36093 review, as `fit: reduce` rounds them. A block with a pocket
    /// beside the edge, asked at 45.1394 mm: 3.53 fails where the round meets the pocket, and the
    /// search went on past it to 44.95 mm, which leaves 0.000045 mm^3 of the block. It ends at the
    /// face the round rolls on, 9.946 wide. A strip 17.7 wide with a drum at its end, both long top
    /// edges asked at 52.045 mm: it settled at 5.89 mm, where 8.85, a full round over the top,
    /// builds.
    ///
    /// The volumes are worked out by hand. The block: over `y` in from the side the round goes down
    /// to `h - r + sqrt(r^2 - (r - y)^2)`, over the whole length, or beside the pocket no lower than
    /// its floor (midpoint rule). The strip: its section less two quarter-round corners, and the
    /// half drum past its end.
    #[test]
    fn a_reduced_round_neither_uses_up_the_part_nor_misses_a_full_round() {
        let (length, width, height) = (39.149, 9.946, 16.752);
        let (at, long) = (Vec3::new(11.7447, 3.523, 8.376), 15.6596);
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(length, width, height)).unwrap();
        let tool = crate::build::box_solid(at, at + Vec3::new(long, width, height)).unwrap();
        let block = crate::boolean(&block, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let (r, left) = reduced_round(&block, &[Vec3::new(11.533, 0.0, height)], 45.1394);
        assert!(r > 3.52 && r <= width, "{r}");
        let n = 200_000;
        let by_hand: f64 = (0..n)
            .map(|i| {
                let y = (f64::from(i) + 0.5) / f64::from(n) * width;
                let top = height - (r - (r * r - (r - y).max(0.0).det_powi(2)).sqrt());
                let pocket = if y > at.y { long * (top - at.z).max(0.0) } else { 0.0 };
                (length * top - pocket) * width / f64::from(n)
            })
            .sum();
        assert!((left - by_hand).abs() < 1e-5 * by_hand, "{r}: {left}, by hand {by_hand}");

        let (length, width, height, drum) = (26.104, 17.7, 19.634, 13.7438);
        let boss = width / 2.0;
        let strip = crate::build::box_solid(Vec3::ZERO, Vec3::new(length, width, height)).unwrap();
        let end = crate::build::cylinder(Vec3::new(length, boss, 0.0), Vec3::Z, boss, drum).unwrap();
        let strip = crate::boolean(&strip, &end, crate::BoolOp::Union).unwrap().unwrap();
        let (r, left) = reduced_round(&strip, &[Vec3::new(9.267, 0.0, height), Vec3::new(9.267, width, height)], 52.045);
        assert!((r - 8.85).abs() < 1e-9, "{r}");
        let by_hand = length * (width * height - (2.0 - PI / 2.0) * r * r) + PI * boss * boss / 2.0 * drum;
        assert!((left - by_hand).abs() < 1e-8 * by_hand, "{left}, by hand {by_hand}");
    }

    /// The third part of the #36093 review: a strip 6.81 wide and 5.34 high with a ball cut out of
    /// its end, its top edge asked at 61.56 mm. 5.34 builds and 5.35 fails where the round meets the
    /// ball, and the search goes on past it to 20.67 mm, which leaves 0.0004 mm^3 of the strip. So
    /// the round is the largest that stays on the faces on both sides of its edge (#38866): 5.33,
    /// one step under the strip's height, at which it would run out on the bottom edge and off the
    /// side. The volume left is worked out by hand: over the width, the strip under the round less
    /// the ball's slice there, both by the midpoint rule.
    #[test]
    fn a_reduced_round_of_a_strip_with_a_ball_cut_out_of_its_end_stays_on_the_strip() {
        let (length, width, height) = (32.1, 6.81, 5.34);
        let (centre, ball) = (Vec3::new(length, 2.07, 4.59), 6.6);
        let strip = crate::build::box_solid(Vec3::ZERO, Vec3::new(length, width, height)).unwrap();
        let tool = crate::build::sphere(centre, ball).unwrap();
        let strip = crate::boolean(&strip, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let (r, left) = reduced_round(&strip, &[Vec3::new(7.98, 0.0, height)], 61.56);
        assert!((r - 5.33).abs() < 1e-9, "{r}");
        let (slices, rows) = (1500, 400);
        let by_hand: f64 = (0..slices)
            .map(|i| {
                let y = (f64::from(i) + 0.5) / f64::from(slices) * width;
                let top = height - r + (r * r - (r - y).max(0.0).det_powi(2)).sqrt();
                let slice = ball * ball - (y - centre.y).det_powi(2);
                let cut: f64 = (0..rows)
                    .map(|j| (f64::from(j) + 0.5) / f64::from(rows) * top - centre.z)
                    .map(|z| (slice - z * z).max(0.0).sqrt() * top / f64::from(rows))
                    .sum();
                (length * top - cut) * width / f64::from(slices)
            })
            .sum();
        assert!((left - by_hand).abs() < 1e-5 * by_hand, "{r}: {left}, by hand {by_hand}");
    }

    /// #36093 review: a refusal that names the size at which the round stays on its faces does not
    /// lead `fit: reduce` to it from larger ones that build. The end of a block 28 x 7.5 x 23.5 is cut
    /// by a leaning cylinder whose own flat end lies in the block, 22 degrees off its top, so the top
    /// edge ends on that flat. Up to 0.475 mm the round's front line stays on the front face; from
    /// about 1.5 to 5.13 mm it runs past it, down the flat carried on, and builds; between and past
    /// those it is refused naming 0.475. (At 5.13 mm the front line reaches the block's other end.)
    /// Asked at 7 mm the request's own refusal named that size, at 14 the first one of the search, and
    /// at 40 the request fails as an operation: each time 0.475 was kept, or no round at all. The
    /// volume taken off is worked out by hand: over the round's section, the edge's length up to the
    /// flat carried on (midpoint rule).
    #[test]
    fn a_reduced_round_is_not_led_to_the_size_that_stays_on_its_faces() {
        let (length, width, height) = (28.0, 7.5, 23.5);
        let (base, axis, tall) = (Vec3::new(29.0, 1.5, -1.5), Vec3::new(-0.4, -0.2, 1.0).normalized().unwrap(), 29.0);
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(length, width, height)).unwrap();
        let tool = crate::build::cylinder(base, axis, 8.0, tall).unwrap();
        let block = crate::boolean(&block, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let whole = crate::measure(&block).unwrap().volume;
        for asked in [7.0, 14.0, 40.0] {
            let (r, left) = reduced_round(&block, &[Vec3::new(8.0, 0.0, height)], asked);
            assert!(r > 5.1 && r < 5.14, "{asked}: {r}");
            let (rows, layers) = (2000, 200);
            let removed: f64 = (0..rows)
                .map(|i| {
                    let y = (f64::from(i) + 0.5) / f64::from(rows) * r;
                    let deep = r - (r * r - (r - y).det_powi(2)).sqrt();
                    let along: f64 = (0..layers)
                        .map(|j| {
                            let z = height - (f64::from(j) + 0.5) / f64::from(layers) * deep;
                            // where the flat carried on is at this height
                            base.x + (tall - (y - base.y) * axis.y - (z - base.z) * axis.z) / axis.x
                        })
                        .map(|x| x.max(0.0) * deep / f64::from(layers))
                        .sum();
                    along * r / f64::from(rows)
                })
                .sum();
            assert!((left - (whole - removed)).abs() < 1e-5 * whole, "{asked}: {r}: {left}, by hand {}", whole - removed);
        }
    }

    /// A candidate refused as bad input ends the search as an error only while nothing has built
    /// of the same edges: after that it is a size that fails by itself, and the search goes on past
    /// it. Up to 3.608 builds, 3.605 is refused so (#38284's second strip).
    #[test]
    fn a_size_refused_as_bad_input_between_sizes_that_build_does_not_end_the_search() {
        let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let bad = || KernelError::Invalid("a face beside its edge narrows to a point".into());
        let search = largest_that_fits_beside(
            4.3456,
            None,
            || vec![[3.621, 8.035]],
            |r| match r {
                r if (r - 3.605).abs() < 1e-9 => Err(bad()),
                r if r < 3.6085 => Ok(body.clone()),
                _ => Err(KernelError::TooLarge(format!("too large; {}", largest_fit_note("radius", 3.611)))),
            },
        )
        .unwrap();
        assert_eq!(search.found.map(|f| f.0), Some(3608.0 * 0.001));
        let calls = std::cell::Cell::new(0);
        let refused = largest_that_fits(4.3456, None, |_| {
            calls.set(calls.get() + 1);
            Err(bad())
        });
        assert!(matches!(refused, Err(KernelError::Invalid(_))));
        assert_eq!(calls.get(), 1, "bad input for the first size is bad input for all");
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
            if r <= 1.9045 { Ok(body.clone()) } else { Err(KernelError::TooLarge(format!("too large; {}", largest_fit_note("radius", 1.904762)))) }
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
                    Err(KernelError::TooLarge(format!("too large; {}", largest_fit_note("radius", names))))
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
    /// narrowest, and the chamfer's estimate a quarter of that, 4.89898.
    /// Sizes go by whole thousandths, and the last one under that is 4.898: the search names it, in
    /// a few chamfers where halving from 5 takes 12.
    #[test]
    fn the_largest_chamfer_of_a_bored_ball_s_rims_is_found_in_a_few_chamfers() {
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
        let estimate = chamfer_estimate(&body, &rims).expect("a rim between a ball and a bore");
        assert!((estimate - 0.5 * 96.0_f64.sqrt()).abs() < 1e-6, "{estimate}");
        let search = chamfer_max_why(&body, &rims, 5.0, None).unwrap();
        assert_eq!(search.found.map(|f| f.0), Some(4898.0 * 0.001));
        assert!(search.tried <= 5, "{} chamfers", search.tried);
        // no estimate for an edge between other faces
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        assert_eq!(chamfer_estimate(&block, &[Vec3::new(0.5, 0.0, 1.0)]), None);
    }

    /// #2695: a 32 x 22 pocket 16 deep in a block 20 high, one long edge of its floor chamfered. Past
    /// 16 mm the chamfer runs over the pocket's rim and is cut off at the block's top, up to 22 mm,
    /// where it meets the wall across. Too large, it is refused naming 22, not the 16 that end on the
    /// wall. In a 52 x 52 pocket the largest is 52, by two distances of which the second is 1.25
    /// times the first, 0.866 of 60 and 75 with the first along the floor and 0.693 up the wall.
    #[test]
    fn the_largest_chamfer_that_fits_runs_past_a_pocket_s_rim() {
        let pocketed = |x: f64, y: f64| {
            let block = crate::box_solid(Vec3::ZERO, Vec3::new(x + 8.0, y + 8.0, 20.0)).unwrap();
            let pocket = crate::box_solid(Vec3::new(4.0, 4.0, 4.0), Vec3::new(x + 4.0, y + 4.0, 21.0)).unwrap();
            crate::boolean(&block, &pocket, crate::BoolOp::Cut).unwrap().unwrap()
        };
        // what the chamfer adds: a triangle of its size cut off 16 above the floor, times the edge
        for (x, y, asked, largest, adds) in [(32.0, 22.0, 35.0, 22.0, 7168.0), (32.0, 22.0, 22.5, 22.0, 7168.0), (52.0, 52.0, 60.0, 52.0, 36608.0)] {
            let body = pocketed(x, y);
            let edge = [Vec3::new(4.0 + x / 2.0, 4.0, 4.0)];
            assert!(matches!(chamfer_carrying_face(&body, &edge, asked), Err(KernelError::TooLarge(_))), "{asked} in {y}");
            for hint in [None, Some(16.0)] {
                let search = chamfer_max_why(&body, &edge, asked, hint).unwrap();
                // the sizes tried past the rim count too: one alone would not have found it
                assert!(search.tried > 2, "{asked} in {y}: {} tried", search.tried);
                let (size, made) = search.found.unwrap();
                assert!((size - largest).abs() < 1e-9, "{asked} in {y}: {size}");
                crate::validation::check_kept(&made).unwrap();
                let added = crate::measure(&made).unwrap().volume - crate::measure(&body).unwrap().volume;
                assert!((added - adds).abs() < 1e-6, "{asked} in {y}: added {added}, not {adds}");
            }
            chamfer_carrying_face(&body, &edge, largest).unwrap();
        }
        let (body, edge) = (pocketed(52.0, 52.0), [Vec3::new(30.0, 4.0, 4.0)]);
        // the first distance along the floor or up the wall
        for (first, scale) in [(Vec3::Z, "0.866"), (Vec3::Y, "0.693")] {
            let first = FirstFace { along: Some(first), flip: false, sewn_from: None };
            let refused = chamfer_sides_carrying_face(&body, &edge, 60.0, ChamferSide::Distance(75.0), first).unwrap_err();
            // the refusal keeps the code of the call it tells of, though it names another scale
            assert!(crate::failure::code_for(&refused).is_some(), "{refused}");
            let refused = refused.to_string();
            assert!(refused.ends_with(&format!("the largest that fits is {scale} times the distances given")), "{refused}");
        }
    }

    /// #45198: the 32 x 22 pocket above with a blind hole in its floor, of radius 1 and 3 deep, its
    /// middle 19 from the chamfered wall. A chamfer of d past the rim meets the floor d from the
    /// wall. Under 20, the hole's far rim, the hole stays open and runs on up through the chamfer;
    /// from 20 on the chamfer covers its mouth whole and fills it, as 22, the largest without the
    /// hole, does. So asked 22.5 the largest named is 19.99, the last of the search's steps of 0.01
    /// under 20. It adds the triangle of 19.99 cut off 16 above the floor, less the hole's column
    /// under the chamfer: the chamfer stands d - u over the floor u from the wall, so with u = 19 + t
    /// and a = d - 19 the column is the integral of (a - t) 2 sqrt(1 - t^2) from -1 to a,
    /// a (a sqrt(1 - a^2) + asin a + pi / 2) + 2/3 (1 - a^2)^(3/2). By two distances, 24 along the
    /// floor and 30 up the wall, the largest scale is 0.833 (19.992 along the floor), not the 0.916
    /// that reaches 21.984 of the floor's 22.
    #[test]
    fn the_largest_chamfer_past_a_pocket_s_rim_keeps_a_hole_in_its_floor() {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let pocket = crate::box_solid(Vec3::new(4.0, 4.0, 4.0), Vec3::new(36.0, 26.0, 21.0)).unwrap();
        let hole = crate::cylinder(Vec3::new(20.0, 23.0, 1.0), Vec3::Z, 1.0, 4.0).unwrap();
        let body = crate::boolean(&block, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
        let body = crate::boolean(&body, &hole, crate::BoolOp::Cut).unwrap().unwrap();
        let edge = [Vec3::new(20.0, 4.0, 4.0)];
        let before = crate::measure(&body).unwrap().volume;
        assert!((before - (40.0 * 30.0 * 20.0 - 32.0 * 22.0 * 16.0 - 3.0 * PI)).abs() < 1e-6, "{before}");
        assert!(matches!(chamfer_carrying_face(&body, &edge, 22.5), Err(KernelError::TooLarge(_))));
        let added = |size: f64| {
            let a = size - 19.0;
            let column = a * (a * (1.0 - a * a).sqrt() + a.det_asin() + PI / 2.0) + 2.0 / 3.0 * (1.0 - a * a) * (1.0 - a * a).sqrt();
            32.0 * (size * size - (size - 16.0) * (size - 16.0)) / 2.0 - column
        };
        for hint in [None, Some(16.0)] {
            let (size, made) = chamfer_max_why(&body, &edge, 22.5, hint).unwrap().found.unwrap();
            assert!((size - 19.99).abs() < 1e-9, "{hint:?}: {size}");
            crate::validation::check_kept(&made).unwrap();
            let got = crate::measure(&made).unwrap().volume - before;
            assert!((got - added(size)).abs() < 1e-6, "{hint:?}: added {got}, not {}", added(size));
        }
        let made = chamfer_carrying_face(&body, &edge, 19.99).unwrap();
        let got = crate::measure(&made).unwrap().volume - before;
        assert!((got - added(19.99)).abs() < 1e-6, "added {got}, not {}", added(19.99));
        let first = FirstFace { along: Some(Vec3::Z), flip: false, sewn_from: None };
        let refused = chamfer_sides_carrying_face(&body, &edge, 24.0, ChamferSide::Distance(30.0), first).unwrap_err().to_string();
        assert!(refused.ends_with("the largest that fits is 0.833 times the distances given"), "{refused}");
    }

    /// #38749: a post of radius 2.06 whose top slants 45 degrees, a flat top cutting the slant's rim
    /// short, the rim chamfered 0.882. The chamfer measures from `2.06 / tan(67.5 deg)` = 0.85328 at
    /// most. One that ends on the rim's ends is tried at 0.995 of that and refused; 0.95 of it, 0.81061,
    /// is made round the whole rim: 0.8106 in the search's steps of 0.0001. That takes two probes
    /// and one command confirmation, where the search took 20, most next to the bound and minutes in all.
    #[test]
    fn the_largest_chamfer_round_a_slanted_post_s_rim_is_found_in_two_chamfers() {
        let (at, slant) = (Vec3::new(4.7944, 25.591, 0.0), 22.117 - 6.29);
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(44.064, 44.642, 22.117)).unwrap();
        let block = super::chamfer(&block, &[Vec3::new(0.0, 22.321, 22.117)], 6.29).unwrap();
        let post = crate::cylinder(at - Vec3::Z * 39.0, Vec3::Z, 2.06, 120.0).unwrap();
        let body = crate::boolean(&block, &post, crate::BoolOp::Intersect).unwrap().unwrap();
        let (x, y) = (2.876477, 24.83922);
        let rim = [Vec3::new(x, y, slant + x)];
        let bound = 2.06 * (2.0_f64.sqrt() - 1.0);
        let scales = solidcore_ops::rim_chamfer_scales(|| super::chamfer(&body, &rim, 0.882)).expect("a slanted rim on a post");
        for (scale, share) in scales.into_iter().zip([0.995, 0.95]) {
            assert!((scale * 0.882 - share * bound).abs() < 1e-6, "{scales:?}");
        }
        let search = chamfer_max_why(&body, &rim, 0.882, None).unwrap();
        let (size, made) = search.found.unwrap();
        assert!((size - 0.8106).abs() < 1e-9, "{size}");
        assert_eq!(search.tried, 3, "two rim candidates and one command confirmation");
        crate::validation::check_kept(&made).unwrap();
        // two distances, 1 along the slant and 0.8 down the wall: they reach the axis at the scale
        // `2.06 cos 45 / (1 + 0.8 sin 45)` = 0.93035, and 0.95 of that, 0.88384, is 0.883 in the
        // search's steps of 0.001 below 1
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let bound = 2.06 * half / (1.0 + 0.8 * half);
        let slanted = FirstFace { along: Some(Vec3::new(-half, 0.0, half)), flip: false, sewn_from: None };
        let search = chamfer_sides_max_why(&body, &rim, 1.0, ChamferSide::Distance(0.8), slanted).unwrap();
        let (scale, made) = search.found.unwrap();
        assert!((0.95 * bound - 0.88384).abs() < 1e-5 && (scale - 0.883).abs() < 1e-9, "{scale}");
        assert_eq!(search.tried, 3, "two rim candidates and one command confirmation");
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
        crate::native::brep_record(b).unwrap().vertices.iter().any(|v| v3(v.point).dist(p) < tol)
    }

    /// #43194: a low rib's top edge and its foot on the other side in one fillet, with a radius wider
    /// than the rib. The kernel refuses them together, and one after the other the top round ends
    /// on the rib's far top edge, where the foot's round starts. In 0.76.0 the rib came out too low
    /// (3.0085 instead of 3.1058 mm² for the second), at some lengths and places and not at others.
    #[test]
    fn a_low_rib_s_top_and_foot_rounded_together_meet_at_its_far_edge() {
        // as a new Fillet asks; with none held a round rolls past the far edge
        let _overflow = fillet_overflow_scope(FilletOverflow::KeepEdges);
        // radius, width, height, and the section over the plate by hand
        for (r, w, h, section) in [(3.0, 2.5, 3.0, 7.611_874), (2.0, 1.5, 2.0, 3.105_779)] {
            for (x, length) in [(1.5, 8.0), (1.5, 18.0), (1.5, 20.0), (1.5, 21.0), (1.5, 30.0), (3.0, 20.0), (3.0, 19.0)] {
                let plate = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 8.0)).unwrap();
                let rib = crate::build::box_solid(Vec3::new(x, 4.0, 8.0), Vec3::new(x + length, 4.0 + w, 8.0 + h)).unwrap();
                let part = crate::boolean(&plate, &rib, crate::BoolOp::Union).unwrap().unwrap();
                let mid = x + 0.5 * length;
                let picks = [Vec3::new(mid, 4.0, 8.0 + h), Vec3::new(mid, 4.0 + w, 8.0)];
                let (out, _) = fillet_removing(&part, &picks, r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("r {r}, x {x}, {length} long: {e}"));
                let got = (crate::measure(&out).unwrap().volume - 9600.0) / length;
                assert!((got - section).abs() < 1e-5, "r {r}, x {x}, {length} long: section {got}, want {section}");
            }
        }
    }

    /// #43194: two such ribs apart from each other, all four edges in one fillet. Only a round alone
    /// in its fillet keeps the rib's far edge. These two roll past it, as in a fillet of the two top
    /// edges, and the rounds at the feet start on the lower edges they leave.
    #[test]
    fn two_low_ribs_in_one_fillet_are_rounded_past_their_far_edges() {
        let _overflow = fillet_overflow_scope(FilletOverflow::KeepEdges);
        let (r, w, h) = (3.0, 2.5, 3.0);
        // the section of one rib over the plate by hand, with its foot and without; with the edge
        // kept they are 7.611874 and 5.680457 mm²
        for (feet, section) in [(false, 5.575_557), (true, 7.506_102)] {
            let mut part = crate::build::box_solid(Vec3::ZERO, Vec3::new(60.0, 60.0, 8.0)).unwrap();
            let mut picks = Vec::new();
            for y in [4.0, 30.0] {
                let rib = crate::build::box_solid(Vec3::new(1.5, y, 8.0), Vec3::new(21.5, y + w, 8.0 + h)).unwrap();
                part = crate::boolean(&part, &rib, crate::BoolOp::Union).unwrap().unwrap();
                picks.push(Vec3::new(11.5, y, 8.0 + h));
                if feet {
                    picks.push(Vec3::new(11.5, y + w, 8.0));
                }
            }
            let (out, _) = fillet_removing(&part, &picks, r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("feet {feet}: {e}"));
            let got = (crate::measure(&out).unwrap().volume - 28_800.0) / 40.0;
            assert!((got - section).abs() < 1e-5, "feet {feet}: section {got}, want {section}");
        }
    }

    /// The ladder's 08-chamfers/008: a boss on a block, rounded where it meets the block, picked
    /// at the top of its seam. The pick takes the top rim, and the chain keeps to it: it never
    /// runs down the seam into the round's own seam, which continues it tangentially.
    #[test]
    fn a_chain_picked_where_a_seam_meets_a_rim_keeps_to_the_rim() {
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let boss = crate::build::cylinder(Vec3::new(15.0, 15.0, 20.0), Vec3::Z, 8.0, 10.0).unwrap();
        let joined = crate::boolean(&block, &boss, crate::BoolOp::Union).unwrap().unwrap();
        let rec = joined.record();
        // The seam: the edge both of whose uses lie on the boss's side.
        let seam = rec.edges.iter().find(|e| e.uses.len() == 2 && e.uses[0].face == e.uses[1].face).unwrap();
        let ends = seam.vertices.map(|v| v3(rec.vertices[v as usize].point));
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
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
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
            for v in rec.rec.edges[e].vertices {
                let Some(d) = leaving(&rec.rec, e, v) else { continue };
                for (f, other) in rec.rec.edges.iter().enumerate() {
                    if hidden.get(f).copied().unwrap_or(false)
                        || chain.contains(&f)
                        || other.uses.len() < 2
                        || !other.vertices.contains(&v)
                        || smooth_join(rec, f).unwrap()
                    {
                        continue;
                    }
                    let turns_over = matches!((convex_at(rec, e, v), convex_at(rec, f, v)), (Some(a), Some(b)) if a != b);
                    if !turns_over && leaving(&rec.rec, f, v).is_some_and(|g| d.dot(g) < -cos) {
                        chain.push(f);
                    }
                }
            }
        }
        chain
    }

    /// Keeping chain membership in an array changes neither which edges a tangent chain holds nor
    /// their order (#19245). On a 240-gon prism's top outline (one pick, and two picks on
    /// opposite sides), a box with its vertical edges rounded (a top edge, and a top and a bottom
    /// edge together), a box with one vertical edge rounded and the rounded plate with its boss,
    /// the chain is the one the scanning walk gives, edge for edge. Where the number of edges is
    /// known it is checked too (0: not checked). On a flat pyramid, where two edges run on from
    /// one vertex, it is checked from every lateral edge and every pair of them.
    /// A box's top front edge rounded curvature-continuous r 3, then the top side edge: at the
    /// corner it runs on tangentially into the round's end curve on the side face, between the
    /// G2 round and the side face standing square to it. solidcore's walk decides that edge (the
    /// round's definition is not one the certificate encloses, so the face is read by its net)
    /// and runs on into it, as the fillet rig's
    /// every-fillet-after-fillet-curvature-front-then-side-r3-partial-chain needs.
    #[test]
    fn a_chain_runs_on_into_a_curvature_rounds_end_curve() {
        let block = crate::build::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let rounded = fillet_g2(&block, &[Vec3::new(20.0, 0.0, 20.0)], 3.0).unwrap();
        let (chain, picked) = picked_chain(&rounded, &[Vec3::new(40.0, 15.0, 20.0)]).unwrap();
        assert_eq!(picked, 1);
        assert!(chain.len() >= 2, "the side edge runs on into the round's end curve: {chain:?}");
        let form = rounded.ops_body().unwrap();
        let (ops, order) = &*form;
        let angles = solidcore_ops::ChainAngles { join: solidcraft_geom::TANGENT_CHAIN, smooth: TANGENT, stop_where_creases_close: true };
        let walked = solidcore_ops::tangent_chain_with(ops, Some(order), &chain[..1], &[], angles).unwrap();
        assert!(walked.undecided.is_empty(), "undecided: {:?}", walked.undecided);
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
        for (picks, turns) in [([below, above], [vec![0], vec![1]]), ([above, below], [vec![1], vec![0]])] {
            let (edges, _) = crate::blend_smlib::picked_edges(&body, &picks).unwrap();
            assert_eq!(run_on_groups(&body, &edges).unwrap(), Some(turns.to_vec()));
            for size in [1.0, 2.0, 3.0] {
                for (what, built, section) in [("round", fillet(&body, &picks, size), round), ("chamfer", chamfer(&body, &picks, size), bevel)] {
                    let out = built.unwrap();
                    assert!(out.validity().is_empty(), "{what} {size}: {:?}", out.validity());
                    let (volume, want) = (crate::measure(&out).unwrap().volume, whole - 10.0 * size * size * section);
                    assert!((volume - want).abs() < 1e-6, "{what} {size}: {volume}, not {want}");
                }
            }
        }
        // one edge alone is no such pair
        let (edges, _) = crate::blend_smlib::picked_edges(&body, &[below]).unwrap();
        assert_eq!(run_on_groups(&body, &edges).unwrap(), None);
    }

    /// A 20 mm cube notched along two edges in one line at y = 5, z = 15 (#12254): up to the plane
    /// x = 15 + lean (y - 5) only the quarter y < 5, z > 15 is cut away, past it only the quarter
    /// y > 5, z < 15 is left. The line is a concave edge before the plane and a convex one past it,
    /// and the two share no face. Refused together, each blend ends on the plane as it does alone.
    ///
    /// A blend of section S fills S over 15 and takes S off over 5. Where the plane leans, what the
    /// one gains in length at a distance from the line the other gains at the same distance across
    /// it, so the two together add 10 S at every lean. S is r^2 (1 - pi/4) of a round and d^2 / 2 of
    /// a chamfer.
    #[test]
    fn a_concave_edge_that_runs_on_as_a_convex_one_is_blended_with_it() {
        let round = 1.0 - std::f64::consts::PI / 4.0;
        let (concave, convex) = (Vec3::new(7.5, 5.0, 15.0), Vec3::new(17.5, 5.0, 15.0));
        for lean in [0.0, 0.25, -0.4] {
            // the part of the quarter over y0..y1, z0..z1 before the plane, or past it
            let quarter = |y: [f64; 2], z: [f64; 2], past: bool| {
                let at = |y: f64| 15.0 + lean * (y - 5.0);
                let far = if past { 20.0 } else { 0.0 };
                let mut outline = vec![Vec2::new(far, y[0]), Vec2::new(at(y[0]), y[0]), Vec2::new(at(y[1]), y[1]), Vec2::new(far, y[1])];
                if past {
                    outline.reverse();
                }
                crate::build::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], z[0], z[1]).unwrap().pop().unwrap()
            };
            let mut body = quarter([5.0, 8.0], [0.0, 15.0], true);
            for part in [quarter([5.0, 8.0], [0.0, 20.0], false), quarter([2.0, 5.0], [0.0, 15.0], false)] {
                body = crate::boolean(&body, &part, crate::BoolOp::Union).unwrap().unwrap();
            }
            let volume = |b: &Body| crate::measure(b).unwrap().volume;
            let whole = volume(&body);
            for (picks, turns) in [([concave, convex], [vec![0], vec![1]]), ([convex, concave], [vec![1], vec![0]])] {
                let (edges, _) = crate::blend_smlib::picked_edges(&body, &picks).unwrap();
                assert_eq!(run_on_groups(&body, &edges).unwrap(), Some(turns.to_vec()), "lean {lean}");
                for size in [0.01, 1.0, 1.9] {
                    for (what, built, section) in [("round", fillet(&body, &picks, size), round), ("chamfer", chamfer(&body, &picks, size), 0.5)] {
                        let out = built.unwrap_or_else(|e| panic!("lean {lean}, {what} {size}: {e}"));
                        assert!(out.validity().is_empty(), "lean {lean}, {what} {size}: {:?}", out.validity());
                        let want = whole + 10.0 * size * size * section;
                        assert!((volume(&out) - want).abs() < 1e-6, "lean {lean}, {what} {size}: {}, not {want}", volume(&out));
                    }
                }
            }
            // the convex edge's corner at its far end stays one blend with it, in the later turn
            let upright = Vec3::new(20.0, 5.0, 7.5);
            let picks = [upright, concave, convex];
            let (edges, _) = crate::blend_smlib::picked_edges(&body, &picks).unwrap();
            assert_eq!(run_on_groups(&body, &edges).unwrap(), Some(vec![vec![1], vec![0, 2]]), "lean {lean}");
            let alone = |picks: &[Vec3]| volume(&fillet(&body, picks, 1.0).unwrap()) - whole;
            let together = volume(&fillet(&body, &picks, 1.0).unwrap()) - whole;
            assert!((together - alone(&[concave]) - alone(&[upright, convex])).abs() < 1e-6, "lean {lean}: {together}");
        }
    }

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
            let (chain, _) = picked_chain(body, &picks).unwrap();
            let rec = Faces::of(body).unwrap();
            let (seeds, hidden) = crate::blend_smlib::picked_edges(body, &picks).unwrap();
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
        let apex = (0..rec.rec.vertices.len() as u32).find(|&v| rec.point(v).is_some_and(|p| p.z > 0.1)).unwrap();
        let lateral: Vec<usize> = (0..rec.rec.edges.len()).filter(|&e| rec.rec.edges[e].vertices.contains(&apex)).collect();
        assert_eq!(lateral.len(), 8);
        let none = vec![false; rec.rec.edges.len()];
        let mut most_at_apex = 0;
        let mut seed_sets: Vec<Vec<usize>> = lateral.iter().map(|&e| vec![e]).collect();
        for &a in &lateral {
            seed_sets.extend(lateral.iter().filter(|&&b| b != a).map(|&b| vec![a, b]));
        }
        for seeds in seed_sets {
            let chain = chain_of(&pyramid, &seeds, &none).unwrap();
            assert_eq!(chain, chain_by_scan(&rec, &seeds, &none), "pyramid from {seeds:?}: the chain changed");
            let at_apex = chain.iter().skip(seeds.len()).take_while(|&&e| rec.rec.edges[e].vertices.contains(&apex)).count();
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
    /// Its faces: the 4 faces, the 6 rounds, one patch for the apex's ball (its normals are
    /// 101.6° apart, one patch as before) and three for each base corner's: 20.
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
        assert_eq!(m.faces, 20);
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

    /// A sheared L-block's caps are planes parametrised skew: solidcore-ops' record import reads
    /// them as their bilinear splines, so the body has its solidcore-ops form.
    #[test]
    fn a_sheared_body_has_its_solidcore_ops_form() {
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
        let body = crate::transform_matrix(&body, [[1.0, 0.0, 0.3, 0.0], [0.0, 1.0, 0.4, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]).unwrap();
        body.ops_body_result("test", || KernelError::Invalid("mesh".into())).unwrap();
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

    #[test]
    fn a_blend_runs_into_a_cylinder_at_its_end() {
        let body = box_and_boss();
        let v0 = vol(&body);
        // The edge (40, 0..8, 0) ends in the cylinder wall at y = 8.
        let len = 20.0 - (144.0f64 - 0.0).sqrt();
        for (round, size, area) in [(true, 0.5, (1.0 - std::f64::consts::PI / 4.0) * 0.25), (false, 0.5, 0.125)] {
            let out = blend(&body, &[Vec3::new(40.0, 4.0, 0.0)], size, round).unwrap();
            assert!(out.validity().is_empty(), "{:?}", out.validity());
            let removed = v0 - vol(&out);
            // The section runs on a little past y = 8 under the cylinder wall.
            assert!(removed > area * len * 0.99 && removed < area * (len + 0.02), "{removed} vs {}", area * len);
            assert_eq!(out.face_count(), body.face_count() + 1);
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
        let rec = crate::native::brep_record(&body).unwrap();
        let seam_twice = rec.faces.iter().flat_map(|f| f.loops.iter()).any(|l| match l {
            Loop::Edges { edges } => edges.iter().enumerate().any(|(k, x)| edges.iter().skip(k + 1).any(|y| y.edge == x.edge)),
            Loop::Vertex { .. } => false,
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
    /// radius that rounds. solidcore decides it (its `round_too_small`) at the tolerance its own
    /// form of the block holds the edge to, its zone tolerance of 1e-5 mm (the record says 2e-5,
    /// SMLib's intersection tolerance for a part this size). At 1° the smallest is
    /// 1e-5 / (sec 0.5° − 1) = 0.26262 mm, named rounded up: R0.2 lies 0.0076 µm in and is
    /// refused; R0.4 lies 0.015 µm in, over it, and builds, removing 20 · r²(tan(δ/2) − δ/2) =
    /// 7.09e-7 mm³. At 3° the R2 round is 0.685 µm in and builds: one face more, the top that
    /// much lower, removing 4.786e-4 mm³.
    #[test]
    fn a_round_too_small_to_change_the_part_is_refused_naming_the_smallest_that_rounds() {
        let (gentle, crease) = roof(0.5);
        let rec = Faces::of(&gentle).unwrap().rec;
        assert!(rec.tolerance == 2e-5 && rec.edges.iter().all(|e| e.tolerance == 2e-5), "{}", rec.tolerance);
        let turn = 1f64.to_radians();
        let smallest = 1e-5 / (1.0 / (0.5 * turn).det_cos() - 1.0);
        assert!((smallest - 0.26262).abs() < 1e-5, "{smallest}");
        let e = fillet(&gentle, &[crease], 0.2).unwrap_err().to_string();
        assert!(
            e.contains("is too small") && e.contains("turn only 1.00°") && e.contains("the smallest radius that rounds this edge is 0.263 mm"),
            "{e}"
        );
        let r = 0.4;
        let rounded = fillet(&gentle, &[crease], r).unwrap();
        assert!(rounded.validity().is_empty(), "{:?}", rounded.validity());
        assert_eq!(rounded.face_count(), gentle.face_count() + 1);
        let removed = 20.0 * r * r * ((0.5 * turn).det_tan() - 0.5 * turn);
        let gone = crate::measure(&gentle).unwrap().volume - crate::measure(&rounded).unwrap().volume;
        assert!((gone - removed).abs() < 1e-8, "{gone} vs {removed}");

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

    /// At 1° the crease rounds from 0.263 mm: R2 lies 0.076 µm in and R20 0.76 µm, and each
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
        assert!(matches!(e, KernelError::TooLarge(_)), "{e}");
        let e = e.to_string();
        // solidcore's own refusal (the adapter's copy of this check is gone): the wall it breaks
        // through, and a radius it built, its estimate 6.818444 just under the 4 + 2 sqrt2 the
        // wall opens at (less its fit margin); that radius builds.
        assert!(e.contains("the blend would break through a wall into the hollow behind it"), "{e}");
        assert!(e.contains("at the edge at (0.000, 32.000, 42.000)"), "{e}");
        let named = named_fit(&e).unwrap();
        assert!(e.contains("it builds at a radius of "), "{e}");
        assert!((named - 6.818444).abs() <= 5e-7 && named < 4.0 + 2.0 * std::f64::consts::SQRT_2, "{e}");
        fillet(&case, &[top], named).unwrap_or_else(|e| panic!("{named}: {e}"));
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
        let e = fillet_each(&case, &[top, inside], &[13.9, 7.0], FilletTurn::Mitre).unwrap_err().to_string();
        assert!(e.contains("into the hollow behind it"), "{e}");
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

    /// A pin turned about the x axis: radius 2 for x in [-6, 2 + sqrt 5], then a spherical
    /// end of radius 3 about (2, 0, 0) to x = 5. The cylinder and the sphere meet in a circle at
    /// x = 2 + sqrt 5, 131.81 degrees inside the material.
    fn sphere_ended_pin() -> Body {
        use solidcore_record::Seg2;
        let end = 2.0 + 5.0_f64.sqrt();
        let c = Vec2::new(2.0, 0.0);
        let start = 2.0_f64.det_atan2(5.0_f64.sqrt());
        let segs = vec![
            Seg2::Line { a: Vec2::new(5.0, 0.0), b: Vec2::new(-6.0, 0.0) },
            Seg2::Line { a: Vec2::new(-6.0, 0.0), b: Vec2::new(-6.0, 2.0) },
            Seg2::Line { a: Vec2::new(-6.0, 2.0), b: Vec2::new(end, 2.0) },
            Seg2::Arc { center: c, radius: 3.0, start, sweep: -start },
        ];
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        crate::revolve_whole(&Plane::XZ, &[region], Vec2::ZERO, Vec2::new(1.0, 0.0), std::f64::consts::TAU).unwrap().pop().unwrap()
    }

    const PIN_EDGE: Vec3 = Vec3::new(2.0 + 2.23606797749979, 0.0, 2.0);

    /// What a chamfer takes off the pin: `2 pi` times the integral of the radius over the
    /// section between the cylinder, the sphere and the chamfer's line, by Green's theorem
    /// (`-pi` times the integral of `r^2 dx` round the section, counter-clockwise), with the
    /// arc in 200 000 steps. The feet are `(x, r)` on the cylinder (r = 2) and on the sphere.
    fn pin_removed(on_cylinder: [f64; 2], on_sphere: [f64; 2]) -> f64 {
        let end = 2.0 + 5.0_f64.sqrt();
        let straight = |a: [f64; 2], b: [f64; 2]| (a[1] * a[1] + a[1] * b[1] + b[1] * b[1]) / 3.0 * (b[0] - a[0]);
        // the sphere's arc from its foot back up to the edge
        let angle_of = |p: [f64; 2]| p[1].det_atan2(p[0] - 2.0);
        let (from, to) = (angle_of(on_sphere), angle_of([end, 2.0]));
        let n = 200_000;
        let mut arc = 0.0;
        for i in 0..n {
            let (a0, a1) = (from + (to - from) * i as f64 / n as f64, from + (to - from) * (i + 1) as f64 / n as f64);
            let am = 0.5 * (a0 + a1);
            let r2 = |a: f64| 9.0 * a.det_sin() * a.det_sin();
            let dx = |a: f64| 2.0 + 3.0 * a.det_cos();
            arc += (r2(a0) + 4.0 * r2(am) + r2(a1)) / 6.0 * (dx(a1) - dx(a0));
        }
        // chord, sphere arc to the edge, the cylinder back to the chamfer's foot
        let loop_integral = straight(on_cylinder, on_sphere) + arc + straight([end, 2.0], on_cylinder);
        (std::f64::consts::PI * loop_integral).abs()
    }

    /// The point where the sphere is first met by the line from `(x0, 2)` that falls with slope
    /// `-tan(angle)` towards the sphere.
    fn sphere_foot_of_slope(x0: f64, angle: f64) -> [f64; 2] {
        let t = angle.det_tan();
        // (x - 2)^2 + (2 - t (x - x0))^2 = 9
        let a = 1.0 + t * t;
        let b = -4.0 - 2.0 * t * (2.0 + t * x0);
        let c = 4.0 + (2.0 + t * x0) * (2.0 + t * x0) - 9.0;
        let x = (-b + (b * b - 4.0 * a * c).sqrt()) / (2.0 * a);
        [x, 2.0 - t * (x - x0)]
    }

    fn pin_taken(out: &Body) -> f64 {
        crate::measure(&sphere_ended_pin()).unwrap().volume - crate::measure(out).unwrap().volume
    }

    /// Equal distances on a cylinder meeting a sphere are measured on each face's own curve, as
    /// the straight line from the edge to the foot: 0.3 along the cylinder and the chord 0.3 on
    /// the sphere (a turn of 2 asin(0.3 / 6) about its centre), 0.4315941 off the pin (the closed
    /// form), where the planar offsets took 0.5731503. 0.1 takes 0.0472672.
    #[test]
    fn an_equal_chamfer_of_a_cylinder_meeting_a_sphere_is_measured_along_both_faces() {
        let pin = sphere_ended_pin();
        let end = 2.0 + 5.0_f64.sqrt();
        for d in [0.3, 0.1] {
            let foot = |on_sphere: f64| {
                let a = 2.0_f64.det_atan2(5.0_f64.sqrt()) - 2.0 * (on_sphere / 6.0).det_asin();
                [2.0 + 3.0 * a.det_cos(), 3.0 * a.det_sin()]
            };
            let want = pin_removed([end - d, 2.0], foot(d));
            let out = chamfer(&pin, &[PIN_EDGE], d).unwrap();
            let got = pin_taken(&out);
            assert!((got - want).abs() < 1e-6, "{d}: took {got} of {want}");
            assert!(out.validity().is_empty(), "{:?}", out.validity());
        }
        let want = pin_removed([end - 0.3, 2.0], {
            let a = 2.0_f64.det_atan2(5.0_f64.sqrt()) - 2.0 * 0.05_f64.det_asin();
            [2.0 + 3.0 * a.det_cos(), 3.0 * a.det_sin()]
        });
        assert!((want - 0.4315941).abs() < 1e-6, "{want}");
    }

    /// A distance and an angle with the distance along the cylinder (0.3, line at 30 degrees to
    /// it, which meets the sphere at x = 4.4824) takes 0.5839245 off the pin, whichever way the
    /// sides are flipped to put the distance there; the distance on the sphere (the chord 0.3
    /// from the edge) with the angle to the sphere's tangent there takes what its own section does.
    #[test]
    fn a_distance_and_angle_chamfer_of_a_cylinder_meeting_a_sphere_is_measured_on_the_faces() {
        let pin = sphere_ended_pin();
        let end = 2.0 + 5.0_f64.sqrt();
        let angle = 30.0_f64.to_radians();
        let on_cylinder = pin_removed([end - 0.3, 2.0], sphere_foot_of_slope(end - 0.3, angle));
        assert!((on_cylinder - 0.5839245).abs() < 1e-6, "{on_cylinder}");
        // distance on the sphere: the foot is the chord 0.3 from the edge, a turn of
        // 2 asin(0.3 / 6); the line leaves its tangent there at 30 degrees, back towards the
        // cylinder's r = 2
        let a = 2.0_f64.det_atan2(5.0_f64.sqrt()) - 2.0 * 0.05_f64.det_asin();
        let foot = [2.0 + 3.0 * a.det_cos(), 3.0 * a.det_sin()];
        // its line leaves the tangent back towards the edge, turned in by the angle: direction
        // (-sin(a + angle), cos(a + angle)) from the foot, up to the cylinder's r = 2
        let run = (2.0 - foot[1]) / (a + angle).det_cos();
        let x = foot[0] - run * (a + angle).det_sin();
        let on_sphere = pin_removed([x, 2.0], foot);
        let mut seen = Vec::new();
        for flip in [false, true] {
            let out = chamfer_sides(&pin, &[PIN_EDGE], 0.3, ChamferSide::Angle(angle), flip).unwrap();
            seen.push(pin_taken(&out));
        }
        for (flip, got) in seen.iter().enumerate() {
            let near = |want: f64| (got - want).abs() < 1e-6;
            assert!(near(on_cylinder) || near(on_sphere), "flip {}: took {got}, wants {on_cylinder} or {on_sphere}", flip == 1);
        }
        assert!(
            (seen[0] - on_cylinder).abs() < 1e-6 && (seen[1] - on_sphere).abs() < 1e-6
                || (seen[1] - on_cylinder).abs() < 1e-6 && (seen[0] - on_sphere).abs() < 1e-6,
            "the two flips put the distance on the two faces: {seen:?}"
        );
    }

    /// A distance on the sphere with a shallow angle to it (0.3 at 5 degrees, 1 at 5 and at 15
    /// degrees) that the kernel can't build is refused with one that it can, which then has its
    /// size. These used to build by the straight section, at another size without a word: 0.3 at 5
    /// degrees took 0.0994 off the pin where 0.0298 is right, 1 at 15 degrees 6.67 where 0.82 is.
    ///
    /// From the foot on the sphere, `a` about its centre, the chamfer's line leaves the sphere's
    /// tangent by the angle into the material and runs to the cylinder (r = 2).
    #[test]
    fn a_shallow_angle_on_the_sphere_that_folds_on_its_curve_names_a_distance_that_builds() {
        let pin = sphere_ended_pin();
        let start = 2.0_f64.det_atan2(5.0_f64.sqrt());
        for (d, angle) in [(0.3, 5.0_f64), (1.0, 5.0), (1.0, 15.0)] {
            let side = ChamferSide::Angle(angle.to_radians());
            let why = chamfer_sides(&pin, &[PIN_EDGE], d, side, true).unwrap_err();
            let Some(named) = why.largest_fit() else { panic!("{d} at {angle} degrees: {why}") };
            assert!(named > 0.25 && named < d, "{d} at {angle} degrees: {why}");
            let out = chamfer_sides(&pin, &[PIN_EDGE], named, side, true).unwrap_or_else(|e| panic!("{named} at {angle} degrees: {e}"));
            assert!(out.validity().is_empty(), "{named} at {angle} degrees: {:?}", out.validity());
            let a = start - 2.0 * (named / 6.0).det_asin();
            let foot = [2.0 + 3.0 * a.det_cos(), 3.0 * a.det_sin()];
            let along = a + angle.to_radians();
            let on_cylinder = [foot[0] - (2.0 - foot[1]) / along.det_cos() * along.det_sin(), 2.0];
            let (took, want) = (pin_taken(&out), pin_removed(on_cylinder, foot));
            assert!((took - want).abs() < 1e-6, "{named} at {angle} degrees: {took}, not {want}");
        }
    }

    /// The same two distances asked of the two faces unequal (0.3 on the cylinder, 0.2 on the
    /// sphere, each the straight line from the edge to its foot), both ways round.
    #[test]
    fn a_two_distance_chamfer_of_a_cylinder_meeting_a_sphere_is_measured_on_the_faces() {
        let pin = sphere_ended_pin();
        let end = 2.0 + 5.0_f64.sqrt();
        let foot = |on_sphere: f64| {
            let a = 2.0_f64.det_atan2(5.0_f64.sqrt()) - 2.0 * (on_sphere / 6.0).det_asin();
            [2.0 + 3.0 * a.det_cos(), 3.0 * a.det_sin()]
        };
        let want = pin_removed([end - 0.3, 2.0], foot(0.2));
        let other = pin_removed([end - 0.2, 2.0], foot(0.3));
        let mut seen = Vec::new();
        for flip in [false, true] {
            let out = chamfer_sides(&pin, &[PIN_EDGE], 0.3, ChamferSide::Distance(0.2), flip).unwrap();
            seen.push(pin_taken(&out));
        }
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(
            near(seen[0], want) && near(seen[1], other) || near(seen[1], want) && near(seen[0], other),
            "{seen:?} against {want} (0.3 on the cylinder) and {other} (0.3 on the sphere)"
        );
    }

    /// A sphere of radius 3 cut flat at z = 2 (revolved about z), the rim of the flat on the
    /// sphere chamfered by equal distances: 0.3 along the plane and the chord 0.3 on the sphere
    /// (a turn of 2 asin(0.3 / 6) about its centre). The section is the plane's foot, the sphere's foot and the arc between
    /// the sphere's foot and the rim, `pi` times the integral of `r^2 dz` round it.
    #[test]
    fn an_equal_chamfer_of_a_plane_meeting_a_sphere_is_measured_along_both_faces() {
        use solidcore_record::Seg2;
        let rim = 5.0_f64.sqrt();
        let top = 2.0_f64.det_atan2(rim);
        let segs = vec![
            Seg2::Line { a: Vec2::new(0.0, 2.0), b: Vec2::new(rim, 2.0) },
            Seg2::Arc { center: Vec2::ZERO, radius: 3.0, start: top, sweep: -(top + std::f64::consts::FRAC_PI_2) },
            Seg2::Line { a: Vec2::new(0.0, -3.0), b: Vec2::new(0.0, 2.0) },
        ];
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let body = crate::revolve_whole(&Plane::XZ, &[region], Vec2::ZERO, Vec2::new(0.0, 1.0), std::f64::consts::TAU).unwrap().pop().unwrap();
        for d in [0.3, 0.1] {
            let turn = 2.0 * (d / 6.0_f64).det_asin();
            let a = top - turn;
            let foot = [3.0 * a.det_cos(), 3.0 * a.det_sin()];
            let chord = (rim - d, 2.0);
            let straight = (chord.0 * chord.0 + chord.0 * foot[0] + foot[0] * foot[0]) / 3.0 * (foot[1] - 2.0);
            let n = 200_000;
            let mut arc = 0.0;
            for i in 0..n {
                let (a0, a1) = (a + turn * i as f64 / n as f64, a + turn * (i + 1) as f64 / n as f64);
                let am = 0.5 * (a0 + a1);
                let r2 = |q: f64| 9.0 * q.det_cos() * q.det_cos();
                let z = |q: f64| 3.0 * q.det_sin();
                arc += (r2(a0) + 4.0 * r2(am) + r2(a1)) / 6.0 * (z(a1) - z(a0));
            }
            let want = (std::f64::consts::PI * (straight + arc)).abs();
            let out = chamfer(&body, &[Vec3::new(rim * 0.5_f64.sqrt(), rim * 0.5_f64.sqrt(), -2.0)], d).unwrap();
            let got = crate::measure(&body).unwrap().volume - crate::measure(&out).unwrap().volume;
            assert!((got - want).abs() < 1e-6, "{d}: took {got} of {want}");
        }
    }

    /// The lens where two balls overlap (radius 3 about the origin, radius 2.5 about (4, 0, 0),
    /// turned about the x axis), its rim chamfered by equal distances on both spheres, each the
    /// chord `d` from the rim. The section is the rim `E`, the arc on each sphere to its foot
    /// (angles `phi - 2 asin(d / 2R)` and `phi + 2 asin(d / 2R)` about the centres), and the
    /// chord between the feet:
    /// `pi` times the integral of `r^2 dx` round it is what the chamfer takes off.
    #[test]
    fn an_equal_chamfer_of_a_sphere_meeting_a_sphere_is_measured_along_both_faces() {
        use solidcore_record::Seg2;
        let (r1, r2, gap) = (3.0_f64, 2.5_f64, 4.0_f64);
        let rim_x = (r1 * r1 - r2 * r2 + gap * gap) / (2.0 * gap);
        let rim_r = (r1 * r1 - rim_x * rim_x).sqrt();
        let phi1 = rim_r.det_atan2(rim_x);
        let phi2 = rim_r.det_atan2(rim_x - gap);
        let segs = vec![
            Seg2::Arc { center: Vec2::new(gap, 0.0), radius: r2, start: std::f64::consts::PI, sweep: phi2 - std::f64::consts::PI },
            Seg2::Arc { center: Vec2::ZERO, radius: r1, start: phi1, sweep: -phi1 },
            Seg2::Line { a: Vec2::new(r1, 0.0), b: Vec2::new(gap - r2, 0.0) },
        ];
        let lens = crate::revolve_whole(
            &Plane::XZ,
            &[Region2 { outer: Loop2 { segs }, holes: vec![] }],
            Vec2::ZERO,
            Vec2::new(1.0, 0.0),
            std::f64::consts::TAU,
        )
        .unwrap()
        .pop()
        .unwrap();
        // pi times the integral of r^2 dx along an arc of the circle (radius R) between two angles
        let arc = |r: f64, a0: f64, a1: f64| {
            let n = 100_000;
            let mut sum = 0.0;
            for i in 0..n {
                let (p, q) = (a0 + (a1 - a0) * i as f64 / n as f64, a0 + (a1 - a0) * (i + 1) as f64 / n as f64);
                let m = 0.5 * (p + q);
                let f = |a: f64| r * r * a.det_sin() * a.det_sin();
                sum += (f(p) + 4.0 * f(m) + f(q)) / 6.0 * r * (q.det_cos() - p.det_cos());
            }
            sum
        };
        for d in [0.3, 0.1] {
            let (a1, a2) = (phi1 - 2.0 * (d / (2.0 * r1)).det_asin(), phi2 + 2.0 * (d / (2.0 * r2)).det_asin());
            let f1 = [r1 * a1.det_cos(), r1 * a1.det_sin()];
            let f2 = [gap + r2 * a2.det_cos(), r2 * a2.det_sin()];
            let chord = (f1[1] * f1[1] + f1[1] * f2[1] + f2[1] * f2[1]) / 3.0 * (f2[0] - f1[0]);
            let want = (std::f64::consts::PI * (arc(r1, phi1, a1) + chord + arc(r2, a2, phi2))).abs();
            let out = chamfer(&lens, &[Vec3::new(rim_x, 0.0, rim_r)], d).unwrap();
            let got = crate::measure(&lens).unwrap().volume - crate::measure(&out).unwrap().volume;
            assert!((got - want).abs() < 1e-6, "{d}: took {got} of {want}");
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

    /// A blind hole that breaks out through a plate's side, saved as STEP and read back: the round
    /// of its rim goes all the way round (#32169). The file's two walls were joined with their
    /// seam in the middle of the rim, not in the gap at the plate's side, and a round as large as
    /// the hole is deep stopped there with no message; a smaller one was refused. `removed` is the
    /// volume between the ball's surface and the hole's wall, cut off at the side: the integral
    /// over the depth z of the discs of radius r + f - sqrt(z (2 f - z)) less those of r.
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

    /// Chamfering both rims of a through-hole cut in a 3 mm bent plate far from the origin must
    /// not depend on the hole's `(x, y)` coordinates or fail `SmFace::Test #36` ("Face Near
    /// missing Seam") when straight seam edges are canonical unbounded lines over finite edge
    /// intervals.
    #[test]
    fn off_origin_through_hole_rim_chamfers_succeed_across_positions() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};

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
            let vb = crate::validity(&bot_done);
            assert!(matches!(vb.smlib, Some(crate::SmlibCheck::Valid)), "bottom at ({cx}, {cy}): {:?}", vb.smlib);

            let both_done =
                chamfer(&bot_done, &[Vec3::new(cx + r, cy, 163.0)], d).unwrap_or_else(|e| panic!("top chamfer at ({cx}, {cy}) failed: {e}"));
            assert!(both_done.validity().is_empty(), "both at ({cx}, {cy}): {:?}", both_done.validity());
            let vt = crate::validity(&both_done);
            assert!(matches!(vt.smlib, Some(crate::SmlibCheck::Valid)), "both at ({cx}, {cy}): {:?}", vt.smlib);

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
        // Refused naming a distance solidcore built the chamfer at, which builds.
        let too_large = crate::chamfer(&body, &pick, 85.0).map(|_| ()).unwrap_err().to_string();
        assert!(too_large.contains("it builds at a distance of "), "{too_large}");
        let named = crate::named_fit(&too_large).unwrap_or_else(|| panic!("{too_large}"));
        assert!(named < 85.0, "{too_large}");
        crate::chamfer(&body, &pick, named).unwrap_or_else(|e| panic!("{named}: {e}"));
    }

    /// An L-bracket with 35 mm inside legs rounded at r = 36 (past both inside faces) must stay
    /// refused with SMLib's largest fitting radius (34.9), rather than carrying one face on and
    /// rolling onto the other's sharp top edge; at r = 35 it fits both faces exactly.
    #[test]
    fn an_l_bracket_inside_bend_past_both_faces_is_refused() {
        let foot = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 5.0)).unwrap();
        let wall = crate::box_solid(Vec3::ZERO, Vec3::new(5.0, 20.0, 40.0)).unwrap();
        let bracket = crate::boolean(&foot, &wall, crate::BoolOp::Union).unwrap().unwrap();
        let pick = [Vec3::new(5.0, 10.0, 5.0)];
        let (fit, _) = fillet_removing(&bracket, &pick, 35.0, FilletTurn::Mitre).unwrap();
        let want = 7500.0 + 20.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 35.0 * 35.0;
        assert!((crate::measure(&fit).unwrap().volume - want).abs() < 1e-6);
        let err = fillet_removing(&bracket, &pick, 36.0, FilletTurn::Mitre).unwrap_err();
        match err {
            KernelError::TooLarge(why) => assert!(why.contains("34.9"), "{why}"),
            other => panic!("expected TooLarge naming 34.9, got {other:?}"),
        }
    }

    /// Part of #31631: rounding the foot of the larger of two overlapping `solid.cylinder` bosses
    /// (with `cylinder`'s own default seam) builds across the 0.7–1.0 mm window and matches the
    /// exact slice-integrated volume.
    #[test]
    fn issue_31631_overlapping_bosses_default_cylinder_seam() {
        let disc_union_area = |r1: f64, r2: f64, d: f64| -> f64 {
            let pi = std::f64::consts::PI;
            let a1 = cad_geom::det::acos(((d * d + r1 * r1 - r2 * r2) / (2.0 * d * r1)).clamp(-1.0, 1.0));
            let a2 = cad_geom::det::acos(((d * d + r2 * r2 - r1 * r1) / (2.0 * d * r2)).clamp(-1.0, 1.0));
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
                let c = cad_geom::det::cos(theta);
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
            assert!(matches!(v.smlib, Some(crate::SmlibCheck::Valid)), "r={r}: {:?}", v.smlib);
            let added = crate::measure(&rounded).unwrap().volume - base_vol;
            let expected = expected_added_volume(9.0, 4.5, 13.0, r);
            assert!((added - expected).abs() < 1e-3, "r={r}: added {added:.6} != expected {expected:.6}");
        }
    }

    /// solidcraft#39498: a wall lower than the round at its foot, with a countersunk hole in it that
    /// leans half a degree, so that part of its rim is the hole's and part the countersink's: no lid
    /// closes it, and the round is refused. A fillet that is refused is run more than once, and the
    /// lid's boolean takes seconds to give up, so the next run takes the failure from the first. Not
    /// a round of another radius, whose lids are as thick as it makes them.
    #[test]
    fn a_hole_no_lid_closes_is_tried_once_for_a_round() {
        let plate = crate::box_solid(Vec3::new(0.0, -13.476, -10.0), Vec3::new(105.447, 3.64, 0.0)).unwrap();
        let wall = crate::box_solid(Vec3::ZERO, Vec3::new(105.447, 3.64, 3.399)).unwrap();
        let axis = Vec3::new(0.0, -0.99995396, -0.009595673);
        let hole = crate::cylinder(Vec3::new(73.165, 58.771294073, 2.146776083), axis, 0.5786, 117.548).unwrap();
        let sunk = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(0.5786, 0.0), Vec2::new(0.7369, 0.1583), Vec2::new(0.0, 0.1583)]),
            holes: vec![],
        };
        let half = Plane { origin: Vec3::new(73.165, 0.158292712, 1.584318995), x: Vec3::X, y: axis };
        let sunk = crate::revolve(&half, &[sunk], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();
        let part = crate::boolean(&plate, &wall, crate::BoolOp::Union).unwrap().unwrap();
        let part = crate::boolean(&part, &hole, crate::BoolOp::Cut).unwrap().unwrap();
        let part = crate::boolean(&part, &sunk, crate::BoolOp::Cut).unwrap().unwrap();
        let run = |r: f64| {
            let before = crate::smlib_boolean::tries();
            let refused = fillet_removing(&part, &[Vec3::new(8.43576, 0.0, 0.0)], r, FilletTurn::Mitre).unwrap_err().to_string();
            (refused, crate::smlib_boolean::tries() - before, part.known.lock().unwrap().unclosed.len())
        };
        let (first, again) = (run(4.492), run(4.492));
        assert!(first.0.contains("closing the holes in the flat faces"), "{}", first.0);
        assert_eq!((first.2, again.2), (1, 1), "the lid's failure is kept once");
        assert_eq!(again.0, first.0);
        assert!(again.1 < first.1, "{} booleans, then {}", first.1, again.1);
        assert_eq!(run(4.6).2, 2, "another radius tries its own lids");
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

    /// tangency-labs/solidcraft#43654: a rib stands on a block beside a slot or a narrow strip of
    /// plate. When the slot is higher than the rib (10.01 mm), SMLib rests the round on the slot's
    /// edge (6.0220 mm³) with no cut-off note. When the slot ends lower than the rib (9.99, 9.0,
    /// 5.0 mm) or on a plain plate with a narrower strip (5 mm for 85 mm, 3 mm for 15 mm, R4),
    /// carrying the face on still builds the valid solid as on main, and records that the round
    /// was cut off at that edge together with the largest size that fits. A round that fits the
    /// strip and a chamfer clipped flat at the slot wall build without a cut-off note.
    #[test]
    fn a_foot_round_beside_a_lower_slot_or_narrow_strip_builds_and_notes_cutoff() {
        let make = |slot_top: f64| {
            let block = crate::box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 0.0, 20.0)).unwrap();
            let slot = crate::box_solid(Vec3::new(4.0, -5.0, -1.0), Vec3::new(8.0, 1.0, slot_top)).unwrap();
            let block = crate::ops::boolean(&block, &slot, crate::BoolOp::Cut).unwrap().unwrap();
            let rib = crate::box_solid(Vec3::new(-3.0, -1.0, 0.0), Vec3::new(3.0, 5.0, 10.0)).unwrap();
            crate::ops::boolean(&block, &rib, crate::BoolOp::Union).unwrap().unwrap()
        };
        let pick = Vec3::new(3.0, 0.0, 5.0);

        // Slot higher than the rib: rests on the slot's edge (exact volume 6.0220 mm³), no cut-off note.
        let higher = make(10.01);
        let v0 = crate::measure(&higher).unwrap().volume;
        let _ = take_cut_off_round();
        let (built, gone) = fillet_removing(&higher, &[pick], 2.5, FilletTurn::Mitre).unwrap();
        assert_eq!(take_cut_off_round(), None, "slot_top=10.01 rests on slot edge without cut-off");
        assert!(gone.is_empty());
        let added = crate::measure(&built).unwrap().volume - v0;
        assert!((added - 6.022025).abs() < 1e-4, "slot_top=10.01 added {added}");

        // Slot ending almost flush with the rib (9.99 mm, inside main's straight-ledge band):
        // main already refuses this cleanly with TooLarge naming 0.999 mm.
        {
            let almost_flush = make(9.99);
            let err = fillet_removing(&almost_flush, &[pick], 2.5, FilletTurn::Mitre)
                .expect_err("slot_top=9.99: main refuses straight full-length slot ledge");
            assert!(matches!(err, KernelError::TooLarge(_)), "slot_top=9.99: expected TooLarge, got {err:?}");
        }

        // Slot lower than the rib (9.0, 5.0 mm): still builds a valid solid as on main, and notes
        // the cut-off with the ~1 mm largest radius that fits (for circular and curvature rounds).
        for slot_top in [9.0, 5.0] {
            let body = make(slot_top);
            let _ = take_cut_off_round();
            let (built, gone) = fillet_removing(&body, &[pick], 2.5, FilletTurn::Mitre).unwrap();
            assert!(gone.is_empty());
            assert!(built.validity().is_empty(), "slot_top={slot_top}: circular round invalid");
            let [largest, asked] = take_cut_off_round().unwrap_or_else(|| panic!("slot_top={slot_top}: expected cut-off note"));
            assert!((asked - 2.5).abs() < 1e-9 && largest > 0.9 && largest <= 1.0 + 1e-6, "slot_top={slot_top}: [{largest}, {asked}]");
            let _ = take_cut_off_round();
            let (at_named, _) = fillet_removing(&body, &[pick], largest, FilletTurn::Mitre).unwrap();
            assert!(at_named.validity().is_empty(), "slot_top={slot_top}: round at named {largest} invalid");
            assert_eq!(take_cut_off_round(), None, "slot_top={slot_top}: round at named {largest} must not warn");

            // Curvature (G2) round also builds and notes the cut-off, and the named size builds without warning.
            let _ = take_cut_off_round();
            let g2 = fillet_g2(&body, &[pick], 2.5).unwrap();
            assert!(g2.validity().is_empty(), "slot_top={slot_top}: G2 round invalid");
            let [largest_g2, asked_g2] = take_cut_off_round().unwrap_or_else(|| panic!("slot_top={slot_top}: expected G2 cut-off note"));
            assert!(
                (asked_g2 - 2.5).abs() < 1e-9 && largest_g2 > 0.9 && largest_g2 <= 1.0 + 1e-6,
                "slot_top={slot_top}: G2 [{largest_g2}, {asked_g2}]"
            );
            let _ = take_cut_off_round();
            let g2_at_named = fillet_g2(&body, &[pick], largest_g2).unwrap();
            assert!(g2_at_named.validity().is_empty(), "slot_top={slot_top}: G2 at named {largest_g2} invalid");
            assert_eq!(take_cut_off_round(), None, "slot_top={slot_top}: G2 at named {largest_g2} must not warn");

            // A round that fits the 1 mm strip builds cleanly with no cut-off note.
            let _ = take_cut_off_round();
            let (fits, _) = fillet_removing(&body, &[pick], 0.9, FilletTurn::Mitre).unwrap();
            assert!(fits.validity().is_empty(), "slot_top={slot_top}: r=0.9 invalid");
            assert_eq!(take_cut_off_round(), None, "slot_top={slot_top}: r=0.9 fits cleanly");

            // A chamfer clipped flat at the slot wall builds cleanly with no round cut-off note.
            let _ = take_cut_off_round();
            let ch = chamfer_carrying_face(&body, &[pick], 2.5).unwrap();
            assert!(ch.validity().is_empty(), "slot_top={slot_top}: chamfer invalid");
            assert_eq!(take_cut_off_round(), None, "slot_top={slot_top}: chamfer should not set round cut-off");
        }

        // #43896 review: slot 11.796 mm from the rib, its end 0.4 mm lower than the rib's,
        // R22.056 (both circular round and G2 curvature). The named size must not overshoot by
        // 1.4% (contact[1] vs contact[0]) and must build cleanly with no cut-off note.
        {
            let block = crate::box_solid(Vec3::new(-40.0, -30.0, 0.0), Vec3::new(60.0, 0.0, 40.0)).unwrap();
            let slot = crate::box_solid(Vec3::new(11.796, -15.0, -1.0), Vec3::new(35.0, 1.0, 19.6)).unwrap();
            let block = crate::ops::boolean(&block, &slot, crate::BoolOp::Cut).unwrap().unwrap();
            let rib = crate::box_solid(Vec3::new(-10.0, -1.0, 0.0), Vec3::new(0.0, 35.0, 20.0)).unwrap();
            let body = crate::ops::boolean(&block, &rib, crate::BoolOp::Union).unwrap().unwrap();
            let p = Vec3::new(0.0, 0.0, 10.0);

            let _ = take_cut_off_round();
            let (built, _) = fillet_removing(&body, &[p], 22.056, FilletTurn::Mitre).unwrap();
            assert!(built.validity().is_empty(), "lower-slot R22.056 circular invalid");
            let [largest, asked] = take_cut_off_round().expect("lower-slot R22.056 circular must note cut-off");
            assert!(
                (asked - 22.056).abs() < 1e-9 && (largest - 11.796).abs() < 0.05 && largest <= 11.796 + 1e-6,
                "lower-slot R22.056 circular: [{largest}, {asked}]"
            );
            let _ = take_cut_off_round();
            let (at_named, _) = fillet_removing(&body, &[p], largest, FilletTurn::Mitre).unwrap();
            assert!(at_named.validity().is_empty(), "lower-slot circular at named {largest} invalid");
            assert_eq!(take_cut_off_round(), None, "lower-slot circular at named {largest} must not warn");

            let _ = take_cut_off_round();
            let g2 = fillet_g2(&body, &[p], 22.056).unwrap();
            assert!(g2.validity().is_empty(), "lower-slot R22.056 G2 invalid");
            let [largest_g2, asked_g2] = take_cut_off_round().expect("lower-slot R22.056 G2 must note cut-off");
            assert!(
                (asked_g2 - 22.056).abs() < 1e-9 && (largest_g2 - 11.796).abs() < 0.1 && largest_g2 <= 11.796 + 1e-6,
                "lower-slot R22.056 G2: [{largest_g2}, {asked_g2}]"
            );
            let _ = take_cut_off_round();
            let g2_at_named = fillet_g2(&body, &[p], largest_g2).unwrap();
            assert!(g2_at_named.validity().is_empty(), "lower-slot G2 at named {largest_g2} invalid");
            assert_eq!(take_cut_off_round(), None, "lower-slot G2 at named {largest_g2} must not warn");
        }

        // Plain plate with no slot: 100 mm rib on a plate whose strip beside the foot is 5 mm wide
        // for 85 mm and 3 mm wide for the last 15 mm. R4 builds cut off along the narrow part
        // (height 4 - sqrt(4² - 1²) = 0.1270 mm) and notes the ~3 mm largest radius that fits.
        let wide_plate = crate::box_solid(Vec3::new(-10.0, -5.0, 0.0), Vec3::new(5.0, 0.0, 85.0)).unwrap();
        let narrow_plate = crate::box_solid(Vec3::new(-10.0, -5.0, 85.0), Vec3::new(3.0, 0.0, 100.0)).unwrap();
        let plate = crate::ops::boolean(&wide_plate, &narrow_plate, crate::BoolOp::Union).unwrap().unwrap();
        let rib = crate::box_solid(Vec3::new(-4.0, -1.0, 0.0), Vec3::new(0.0, 10.0, 100.0)).unwrap();
        let stepped = crate::ops::boolean(&plate, &rib, crate::BoolOp::Union).unwrap().unwrap();
        let stepped_pick = Vec3::new(0.0, 0.0, 50.0);
        let _ = take_cut_off_round();
        let (built, gone) = fillet_removing(&stepped, &[stepped_pick], 4.0, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty());
        assert!(built.validity().is_empty(), "stepped plate R4 invalid");
        let [largest, asked] = take_cut_off_round().expect("stepped plate R4 must note cut-off");
        assert!((asked - 4.0).abs() < 1e-9 && largest > 2.9 && largest <= 3.0 + 1e-6, "stepped plate R4: [{largest}, {asked}]");
        let _ = take_cut_off_round();
        let (at_named, _) = fillet_removing(&stepped, &[stepped_pick], largest, FilletTurn::Mitre).unwrap();
        assert!(at_named.validity().is_empty(), "stepped plate round at named {largest} invalid");
        assert_eq!(take_cut_off_round(), None, "stepped plate round at named {largest} must not warn");

        // #43896 review: chord fillet beside a step 4.939 mm away. On a 90° corner the largest
        // chord width that fits is 4.939 * sqrt(2) ≈ 6.985 mm, and building at the named width
        // must succeed with no cut-off note.
        {
            let wide = crate::box_solid(Vec3::new(-20.0, -10.0, 0.0), Vec3::new(12.0, 0.0, 80.0)).unwrap();
            let narrow = crate::box_solid(Vec3::new(-20.0, -10.0, 80.0), Vec3::new(4.939, 0.0, 100.0)).unwrap();
            let plate = crate::ops::boolean(&wide, &narrow, crate::BoolOp::Union).unwrap().unwrap();
            let rib = crate::box_solid(Vec3::new(-6.0, -1.0, 0.0), Vec3::new(0.0, 15.0, 100.0)).unwrap();
            let body = crate::ops::boolean(&plate, &rib, crate::BoolOp::Union).unwrap().unwrap();
            let p = Vec3::new(0.0, 0.0, 50.0);
            let exact_max_chord = 4.939 * std::f64::consts::SQRT_2;

            let _ = take_cut_off_round();
            let built = crate::fillet_chord(&body, &[p], 10.0).unwrap();
            assert!(built.validity().is_empty(), "stepped plate chord 10 invalid");
            let [largest_c, asked_c] = take_cut_off_round().expect("stepped plate chord 10 must note cut-off");
            assert!(
                (asked_c - 10.0).abs() < 1e-9 && (largest_c - exact_max_chord).abs() < 0.02 && largest_c <= exact_max_chord + 1e-6,
                "stepped plate chord 10: [{largest_c}, {asked_c}] (expected ~{exact_max_chord:.6})"
            );
            let _ = take_cut_off_round();
            let at_named = crate::fillet_chord(&body, &[p], largest_c).unwrap();
            assert!(at_named.validity().is_empty(), "stepped plate chord at named {largest_c} invalid");
            assert_eq!(take_cut_off_round(), None, "stepped plate chord at named {largest_c} must not warn");
        }

        // Larger radii beside the 10.01 mm slot rest on its edge too, and leave no ridge or cut-off note. By hand:
        // the arc of radius r touches the rib and passes the slot's edge 1 mm away, so it meets the
        // rib h = sqrt(2r - 1) up, and the area under it is h less the integral of
        // sqrt(r² - (r - x)²) for x from 0 to 1; times the rib's 10 mm.
        for (r, exact) in [(2.8, 6.545565), (3.0, 6.873269)] {
            let _ = take_cut_off_round();
            let (built, gone) = fillet_removing(&higher, &[pick], r, FilletTurn::Mitre).unwrap();
            assert_eq!(take_cut_off_round(), None, "slot_top=10.01 r={r}");
            assert!(gone.is_empty(), "slot_top=10.01 r={r}");
            let added = crate::measure(&built).unwrap().volume - v0;
            assert!((added - exact).abs() < 1e-4, "slot_top=10.01 r={r} added {added}");
        }
    }

    /// A plate with a recess `depth` deep over a floor 2 thick, its corner at the origin of the plan
    /// and `phi` wide between two rims `rims` long, which each end square on an open side of the
    /// plate. Turned by `turned` in the plan, and mirrored where `mirrored`. With the points halfway
    /// along the first rim, the second and the upright edge at the corner.
    ///
    /// Each open side is square to its rim at the rim's end. It cuts the other rim off only where
    /// that one's end lies past it: `rims` must have `L1 cos phi < L2` and `L2 cos phi < L1`.
    fn recess_corner(phi: f64, depth: f64, rims: [f64; 2], turned: f64, mirrored: bool) -> (Body, [Vec3; 3]) {
        let [l1, l2] = rims;
        let (c, s) = (phi.det_cos(), phi.det_sin());
        assert!(l1 * c < l2 && l2 * c < l1, "an open side cuts a rim off: {rims:?} at {phi}");
        let top = depth + 2.0;
        let place = |x: f64, y: f64| {
            let y = if mirrored { -y } else { y };
            Vec2::new(x * turned.det_cos() - y * turned.det_sin(), x * turned.det_sin() + y * turned.det_cos())
        };
        let outline = |points: [[f64; 2]; 4]| {
            let mut points = points.map(|[x, y]| place(x, y));
            if mirrored {
                points.reverse();
            }
            Region2 { outer: Loop2::polygon(&points), holes: vec![] }
        };
        // the plate runs 12 past each rim; its open sides x = l1 and x c + y s = l2 meet between the rims
        let past = 12.0;
        let back = -past * (1.0 + c) / s;
        let plate = outline([[l1, -past], [l1, (l2 - l1 * c) / s], [l2 * c - past * s, l2 * s + past * c], [back * c - past * s, -past]]);
        let far = 200.0;
        let recess = outline([[0.0, 0.0], [far, 0.0], [far * (1.0 + c), far * s], [far * c, far * s]]);
        let plate = crate::extrude(&Plane::XY, &[plate], 0.0, top).unwrap().pop().unwrap();
        let recess = crate::extrude(&Plane::XY, &[recess], 2.0, top + 5.0).unwrap().pop().unwrap();
        let body = crate::boolean(&plate, &recess, crate::BoolOp::Cut).unwrap().unwrap();
        let at = |x: f64, y: f64, z: f64| {
            let p = place(x, y);
            Vec3::new(p.x, p.y, z)
        };
        (body, [at(l1 / 2.0, 0.0, top), at(l2 * c / 2.0, l2 * s / 2.0, top), at(0.0, 0.0, 2.0 + depth / 2.0)])
    }

    /// What rounds of `r` on the three edges of [`recess_corner`] change its volume by, `r` at most
    /// its depth.
    ///
    /// The upright round fills, over the whole depth, the kite between its two tangents, each
    /// `t = r cot(phi / 2)` long, less its arc's sector of `pi - phi`:
    /// `depth (r t - (pi - phi) r^2 / 2)`. Each rim is left `t` shorter and loses `(1 - pi/4) r^2` along
    /// that. Between them the round runs along the arc, on which the material starts at `r` from the
    /// arc's centre. In the plane through that axis it takes the square from `r` to `2 r` out and `r`
    /// down, less the quarter disc about the square's far lower corner. About the axis the square
    /// has the moment `r^2 (3 r / 2)`, and the quarter disc, its centroid `4 r / (3 pi)` nearer than its centre at
    /// `2 r`, `(pi r^2 / 4)(2 r) - r^3 / 3`. Turned through `pi - phi` (Pappus) the difference is
    /// `(pi - phi) r^3 (3/2 - pi/2 + 1/3)`.
    fn recess_corner_change(phi: f64, depth: f64, rims: [f64; 2], r: f64) -> f64 {
        let t = r / (phi / 2.0).det_tan();
        let filled = depth * (r * t - (PI - phi) * r * r / 2.0);
        let along_rims = (1.0 - PI / 4.0) * r * r * (rims[0] + rims[1] - 2.0 * t);
        let along_arc = (PI - phi) * r * r * r * (1.5 - PI / 2.0 + 1.0 / 3.0);
        filled - along_rims - along_arc
    }

    /// What is wrong with `made`, the fillet of `picks` on `body`, if anything: it is one valid solid,
    /// its volume `want` more than the body's within a few 1e-6 of the whole (a measure's accuracy on
    /// curved faces), and each picked edge has a round that comes from it, in its history over `body`.
    fn wrongly_rounded(body: &Body, picks: &[Vec3], made: Result<(Body, Vec<Vec3>)>, want: f64) -> Option<String> {
        use crate::history::{Change, FaceOrigin};
        let (made, gone) = match made {
            Ok(made) => made,
            Err(e) => return Some(format!("refused: {e}")),
        };
        if !gone.is_empty() || made.is_surface() || made.material_region_count() != 1 || !made.validity().is_empty() {
            return Some(format!("gone {gone:?}, {} solids, {:?}", made.material_region_count(), made.validity()));
        }
        let before = crate::measure(body).unwrap().volume;
        let got = crate::measure(&made).unwrap().volume - before;
        if (got - want).abs() > 5e-6 * before {
            return Some(format!("changed by {got}, not {want}"));
        }
        let Some(history) = made.history() else { return Some("no history".into()) };
        let (edges, _) = crate::blend_smlib::picked_edges(body, picks).unwrap();
        let bare: Vec<usize> = edges
            .into_iter()
            .filter(|&edge| {
                let of = FaceOrigin::Edge { operand: 0, edge };
                !history.faces.iter().any(|f| f.change == Change::Generated && f.origins.contains(&of))
            })
            .collect();
        (!bare.is_empty()).then(|| format!("no round comes from edges {bare:?}"))
    }

    /// #42385: the two rims and the upright edge at a recess's corner, rounded in one Fillet at
    /// exactly the recess's depth, where the upright edge's own round is used up, and a hair under
    /// it. A thousandth over it the answer is the one the blend in one go gives; at a square corner
    /// that is a refusal, word for word.
    #[test]
    fn a_recess_corner_is_rounded_at_exactly_its_depth() {
        let rims = [30.0, 28.0];
        let mut wrong = Vec::new();
        for degrees in [30.0_f64, 55.0, 60.0, 75.0, 90.0, 120.0] {
            let phi = degrees.to_radians();
            for depth in [3.0, 1.7] {
                for (turned, mirrored) in [(0.0, false), (PI / 6.0, false), (PI / 6.0, true)] {
                    let what = format!("{degrees} degrees, {depth} deep, turned {turned:.3}, mirrored {mirrored}");
                    let (body, picks) = recess_corner(phi, depth, rims, turned, mirrored);
                    for r in [depth, depth - 1e-6] {
                        let made = fillet_removing(&body, &picks, r, FilletTurn::Mitre);
                        if let Some(why) = wrongly_rounded(&body, &picks, made, recess_corner_change(phi, depth, rims, r)) {
                            wrong.push(format!("{what}, R{r}: {why}"));
                        }
                    }
                    let over = depth + 1e-3;
                    let said = |out: Result<Body>| out.map(|_| "built".to_owned()).unwrap_or_else(|e| e.to_string());
                    let plain = said(fillet(&body, &picks, over));
                    let now = said(fillet_removing(&body, &picks, over, FilletTurn::Mitre).map(|(b, _)| b));
                    if now != plain || (degrees == 90.0 && now == "built") {
                        wrong.push(format!("{what}, R{over}: {now}, in one go {plain}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// At a corner of 45 degrees and radius 3 the upright round takes `3 cot(22.5 deg)` = 7.243 off
    /// each rim, so the middle of a rim 9 long, where it was picked, is on no edge of the second step.
    #[test]
    fn a_short_rim_whose_middle_the_upright_round_takes_is_still_rounded() {
        let (phi, depth, rims) = (PI / 4.0, 3.0, [9.0, 12.0]);
        let t = depth / (phi / 2.0).det_tan();
        assert!(t > rims[0] / 2.0 && t > rims[1] / 2.0 && t < rims[0], "{t}");
        let mut wrong = Vec::new();
        for mirrored in [false, true] {
            let (body, picks) = recess_corner(phi, depth, rims, 0.0, mirrored);
            let made = fillet_removing(&body, &picks, depth, FilletTurn::Mitre);
            wrong.extend(wrongly_rounded(&body, &picks, made, recess_corner_change(phi, depth, rims, depth)));
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// A 26 x 18 x 2 plate's corner edge at 3 and one or both of the top edges there at 2, the
    /// plate's thickness, in one Fillet with a radius per edge.
    ///
    /// The corner edge loses `(1 - pi/4) R^2 h`, and a top edge `(1 - pi/4) r^2` along what the
    /// corner's round leaves of it. Both picked, the round between them runs a quarter turn about the
    /// corner round's axis and takes the square from `R - r` to `R` out and `r` down, less the quarter
    /// disc about its inner lower corner: moments `r^2 (R - r/2)` and `(pi r^2 / 4)(R - r) + r^3 / 3`.
    ///
    /// One picked, its round runs straight on past the corner round's tangent line until it leaves the
    /// plate: `s` out from its inner line it takes `r - sqrt(r^2 - s^2)` off the top, over the
    /// `sqrt(R^2 - (R - r + s)^2)` there is of the plate. With `s = r (1 - u^2)` the integral over
    /// `s` from 0 to `r` is that of the smooth `2 r u^2 (r - r u sqrt(2 - u^2)) sqrt(r (2 R - r u^2))`
    /// over `u` from 0 to 1, summed here by Simpson's rule.
    #[test]
    fn a_plates_corner_with_a_radius_per_edge_takes_top_rounds_as_deep_as_the_plate() {
        let (length, width, h, big, r) = (26.0, 18.0, 2.0, 3.0, 2.0);
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(length, width, h)).unwrap();
        let (upright, along_x, along_y) = (Vec3::new(length, width, h / 2.0), Vec3::new(length / 2.0, width, h), Vec3::new(length, width / 2.0, h));
        let quarter = 1.0 - PI / 4.0;
        let corner = quarter * big * big * h;
        let round = |edge: f64| quarter * r * r * (edge - big);
        let turned = PI / 2.0 * (r * r * (big - r / 2.0) - PI * r * r / 4.0 * (big - r) - r * r * r / 3.0);
        let past = |u: f64| 2.0 * r * u * u * (r - r * u * (2.0 - u * u).sqrt()) * (r * (2.0 * big - r * u * u)).sqrt();
        let n = 400;
        let weight = |k: i32| if k == 0 || k == n { 1.0 } else { f64::from(2 + 2 * (k % 2)) };
        let run_out: f64 = (0..=n).map(|k| weight(k) * past(f64::from(k) / f64::from(n))).sum::<f64>() / f64::from(3 * n);
        let mut wrong = Vec::new();
        for (what, picks, radii, taken) in [
            ("along x", vec![upright, along_x], vec![big, r], corner + round(length) + run_out),
            ("along y", vec![along_y, upright], vec![r, big], corner + round(width) + run_out),
            ("both", vec![along_x, upright, along_y], vec![r, big, r], corner + round(length) + round(width) + turned),
        ] {
            let made = fillet_each_removing(&body, &picks, &radii, FilletTurn::Mitre);
            wrong.extend(wrongly_rounded(&body, &picks, made, -taken).map(|why| format!("{what}: {why}")));
        }
        // a corner round smaller than the top ones, whose arc has no room for theirs: the refusal of
        // the blend in one go stands
        let (picks, radii) = ([upright, along_x, along_y], [1.5, r, r]);
        let plain = crate::blend_smlib::fillet_each_removing(&body, &picks, &radii, FilletTurn::Mitre).map(|_| ()).map_err(|e| e.to_string());
        let now = fillet_each_removing(&body, &picks, &radii, FilletTurn::Mitre).map(|_| ()).map_err(|e| e.to_string());
        if now.is_ok() || now != plain {
            wrong.push(format!("the corner at 1.5: {now:?}, in one go {plain:?}"));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The rim of a 30 x 22 pocket in a 50 x 42 x 6 plate and its four upright edges, all rounded at
    /// the pocket's depth: each rim edge lies between two of the corners. The uprights fill
    /// `(1 - pi/4) r^2` each over the depth, the rim edges lose as much along what the uprights leave
    /// of them, and the four quarter turns between them take what [`recess_corner_change`] derives.
    #[test]
    fn every_corner_of_a_pocket_is_rounded_at_exactly_its_depth() {
        let (length, width, r) = (30.0, 22.0, 2.5);
        let top = 6.0;
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(length + 20.0, width + 20.0, top)).unwrap();
        let tool = crate::box_solid(Vec3::new(10.0, 10.0, top - r), Vec3::new(10.0 + length, 10.0 + width, top + 1.0)).unwrap();
        let body = crate::boolean(&plate, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let ([x0, x1], [y0, y1]) = ([10.0, 10.0 + length], [10.0, 10.0 + width]);
        let (xm, ym, zm) = (10.0 + length / 2.0, 10.0 + width / 2.0, top - r / 2.0);
        let mut picks = vec![Vec3::new(xm, y0, top), Vec3::new(x1, ym, top), Vec3::new(xm, y1, top), Vec3::new(x0, ym, top)];
        picks.extend([(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Vec3::new(x, y, zm)));
        let quarter = 1.0 - PI / 4.0;
        let along_rims = quarter * r * r * (2.0 * (length + width) - 8.0 * r);
        let want = 4.0 * quarter * r * r * r - along_rims - 2.0 * PI * r * r * r * (1.5 - PI / 2.0 + 1.0 / 3.0);
        let made = fillet_removing(&body, &picks, r, FilletTurn::Mitre);
        assert_eq!(wrongly_rounded(&body, &picks, made, want), None);
    }

    /// One rim of a recess's corner with the upright edge, at exactly the depth: the refusal of the
    /// blend in one go stands, word for word. Rounded after the upright edge, the rim's round would stop
    /// where that one's arc begins, and a thousandth under the depth one go runs it on past there, some
    /// mm³ further. That one builds.
    #[test]
    fn one_rim_with_the_upright_edge_stays_refused_at_exactly_the_depth() {
        let mut wrong = Vec::new();
        for degrees in [60.0_f64, 90.0, 120.0] {
            let depth = 3.0;
            let (body, [first, second, upright]) = recess_corner(degrees.to_radians(), depth, [30.0, 28.0], 0.0, false);
            for (what, rim) in [("first", first), ("second", second)] {
                let picks = [rim, upright];
                let at = fillet_removing(&body, &picks, depth, FilletTurn::Mitre).map(|_| ()).map_err(|e| e.to_string());
                let plain = crate::blend_smlib::fillet_removing(&body, &picks, depth, FilletTurn::Mitre).map(|_| ()).map_err(|e| e.to_string());
                let under = fillet_removing(&body, &picks, depth - 1e-3, FilletTurn::Mitre).map(|_| ());
                if at.is_ok() || at != plain || under.is_err() {
                    wrong.push(format!("{degrees} degrees, {what} rim: {at:?}, in one go {plain:?}, just under {under:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The three edges at a plate's corner all at its thickness: the arc the first round leaves has the
    /// top rounds' own radius, so what lies between them is an eighth of a ball. Its cube loses
    /// `r^3 (1 - pi/6)`, and each top edge `(1 - pi/4) r^2` along the rest of it. One go builds it, and
    /// nothing of the upright edge's own round is left to come from it.
    #[test]
    fn a_plates_corner_at_one_radius_is_a_ball() {
        let (length, width, r) = (24.0, 16.0, 2.0);
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(length, width, r)).unwrap();
        let picks = [Vec3::new(length, width, r / 2.0), Vec3::new(length / 2.0, width, r), Vec3::new(length, width / 2.0, r)];
        let taken = r * r * r * (1.0 - PI / 6.0) + (1.0 - PI / 4.0) * r * r * (length + width - 2.0 * r);
        let one_radius = fillet_removing(&body, &picks, r, FilletTurn::Mitre);
        let each = fillet_each_removing(&body, &picks, &[r; 3], FilletTurn::Mitre);
        for made in [one_radius, each] {
            let (made, gone) = made.unwrap();
            assert!(gone.is_empty() && !made.is_surface() && made.validity().is_empty(), "{gone:?}, {:?}", made.validity());
            let changed = crate::measure(&made).unwrap().volume - length * width * r;
            assert!((changed + taken).abs() < 1e-6 * length * width * r, "changed by {changed}, not {}", -taken);
        }
    }

    /// What the new faces at a recess's corner come from, over the body the Fillet was given: each rim's
    /// round from that rim alone, and the round between them from the corner's three edges, as the patch
    /// of a blend in one go does. Nothing says it comes from an edge of the body between the steps.
    #[test]
    fn a_recess_corners_rounds_come_from_the_edges_picked() {
        use crate::history::{Change, FaceOrigin};
        let (body, picks) = recess_corner(PI / 2.0, 3.0, [30.0, 28.0], 0.0, false);
        let (edges, _) = crate::blend_smlib::picked_edges(&body, &picks).unwrap();
        let (made, _) = fillet_removing(&body, &picks, 3.0, FilletTurn::Mitre).unwrap();
        let from = |edges: &[usize]| {
            let mut from: Vec<FaceOrigin> = edges.iter().map(|&edge| FaceOrigin::Edge { operand: 0, edge }).collect();
            from.sort_unstable();
            from
        };
        let mut got: Vec<Vec<FaceOrigin>> =
            made.history().unwrap().faces.iter().filter(|f| f.change == Change::Generated).map(|f| f.origins.clone()).collect();
        got.sort_unstable();
        let mut want = vec![from(&edges[..1]), from(&edges[1..2]), from(&edges)];
        want.sort_unstable();
        assert_eq!(got, want);
        assert!(made.rounds().is_none(), "no one blend made it");
    }

    /// Which edges are taken up exactly, read from the body alone: the upright edge at a recess's
    /// corner by the two rounds of its length there, the one at a box's corner by one of them, and by
    /// nothing else.
    #[test]
    fn only_an_edge_as_long_as_the_rounds_beside_it_is_taken_up() {
        let (body, picks) = recess_corner(PI / 2.0, 3.0, [30.0, 28.0], 0.0, false);
        let rec = Faces::of(&body).unwrap();
        let (edges, _) = crate::blend_smlib::picked_edges(&body, &picks).unwrap();
        let [first, second, upright] = edges[..] else { panic!("{edges:?}") };
        let found = |picks: &[(usize, f64)]| -> Vec<(usize, usize, bool)> {
            edges_used_up(&rec, picks, 2e-6).iter().map(|u| (u.edge, u.beside.len(), u.top.is_some())).collect()
        };
        assert_eq!(found(&[(first, 3.0), (second, 3.0), (upright, 3.0)]), [(upright, 2, true)]);
        for none in [
            // (one rim alone: an inside edge is only taken up by both)
            vec![(second, 3.0), (upright, 1.0)],
            vec![(second, 3.0), (upright, 3.0)],
            vec![(first, 3.0), (second, 3.0)],
            vec![(upright, 3.0)],
            vec![(first, 3.001), (second, 3.001), (upright, 3.001)],
            vec![(first, 2.999), (second, 2.999), (upright, 2.999)],
            vec![(first, 3.0), (second, 2.0), (upright, 3.0)],
        ] {
            let taken = found(&none);
            assert!(taken.is_empty(), "{none:?}: {taken:?}");
        }

        // a box 30 x 28 x 3: the round of one top edge takes up the outside edge below its end
        let outline = [Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 28.0), Vec2::new(0.0, 28.0)];
        let region = Region2 { outer: Loop2::polygon(&outline), holes: vec![] };
        let block = crate::extrude(&Plane::XY, &[region], 0.0, 3.0).unwrap().pop().unwrap();
        let rec = Faces::of(&block).unwrap();
        let picks = [Vec3::new(15.0, 0.0, 3.0), Vec3::new(0.0, 0.0, 1.5)];
        let (edges, _) = crate::blend_smlib::picked_edges(&block, &picks).unwrap();
        let [top, upright] = edges[..] else { panic!("{edges:?}") };
        let found = |radius: f64| -> Vec<(usize, usize, bool)> {
            let used = edges_used_up(&rec, &[(top, radius), (upright, 1.0)], 2e-6);
            used.iter().map(|u| (u.edge, u.beside.len(), u.top.is_some())).collect()
        };
        assert_eq!(found(3.0), [(upright, 1, false)]);
        assert!(found(2.999).is_empty() && found(3.001).is_empty());
    }

    /// Two meeting edges of a block, one radius the other edge's length and the second a hair off the
    /// first edge's (#45862): cut together, with the right volume. Both rounds roll on the
    /// face the two edges bound, so at the depth `t` under it a round of radius `r` has taken
    /// `r - √(r² - (r - t)²)` off its side, and the volume is the integral of what is left of both sides.
    #[test]
    fn a_corner_edge_whose_own_round_leaves_a_hair_is_cut_with_the_one_beside_it() {
        let taken = |r: f64, t: f64| if t < r { r - (r * r - (r - t) * (r - t)).max(0.0).sqrt() } else { 0.0 };
        // over the angle of the longer round, where the integrand is smooth, in pieces that end with a round
        let kept = |[a, b, h]: [f64; 3], [along_a, along_b]: [f64; 2]| -> f64 {
            let mut cuts = [0.0, along_a.min(h), along_b.min(h), h];
            cuts.sort_by(f64::total_cmp);
            let steps = 20_000;
            cuts.windows(2)
                .map(|cut| {
                    let half = (cut[1] - cut[0]) / 2.0;
                    let at = |i: i32| {
                        let turn = PI * (f64::from(i) + 0.5) / f64::from(steps);
                        let t = cut[0] + half * (1.0 - turn.det_cos());
                        (a - taken(along_b, t)).max(0.0) * (b - taken(along_a, t)).max(0.0) * half * turn.det_sin()
                    };
                    (0..steps).map(at).sum::<f64>() * PI / f64::from(steps)
                })
                .sum()
        };
        let mut cases = Vec::new();
        for [a, b, h] in [[2.0, 2.5, 4.0], [7.0, 8.0, 10.0], [40.0, 25.0, 60.0], [400.0, 300.0, 500.0]] {
            for off in [1e-4, 1e-3, 3e-3, 0.01, 0.02, 0.03, 0.07, 1e-5, 1e-6, -1e-4, -1e-3, -0.01] {
                cases.extend([[b - off, a], [b, a - off]].map(|radii| ([a, b, h], radii)));
            }
        }
        // each as long as the other edge, to the last digits
        cases.extend([
            ([7.0, 7.0, 8.82], [7.000_000_01, 7.0]),
            ([60.0, 60.0, 75.6], [60.0, 59.999_999_9]),
            ([230.4, 230.4, 290.3], [230.400_01, 230.400_01]),
        ]);
        let mut wrong = Vec::new();
        for ([a, b, h], radii) in cases {
            let body = crate::box_solid(Vec3::ZERO, Vec3::new(a, b, h)).unwrap();
            let picks = [Vec3::new(a / 2.0, 0.0, 0.0), Vec3::new(0.0, b / 2.0, 0.0)];
            let want = kept([a, b, h], radii);
            for rigor in [crate::rigor::Rigor::Fast, crate::rigor::Rigor::Certified] {
                match crate::rigor::with_rigor(rigor, || fillet_each_removing(&body, &picks, &radii, FilletTurn::Mitre)) {
                    Ok((made, _)) => {
                        let volume = crate::measure(&made).unwrap().volume;
                        if (volume - want).abs() > 1e-4 * a * b * h {
                            wrong.push(format!("{a} x {b} x {h} at {radii:?}, {rigor:?}: {volume}, not {want}"));
                        }
                    }
                    Err(e) => wrong.push(format!("{a} x {b} x {h} at {radii:?}, {rigor:?}: {e}")),
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A plate's corner whose upright edge is rounded at a hair less than its shorter top edge is long:
    /// the smooth corner of [`a_plates_corner_with_a_radius_per_edge_takes_top_rounds_as_deep_as_the_plate`]
    /// where 0.000085 mm or more is left of that top edge. Where less is, no smooth corner is built
    /// yet and the fillet is refused, not built with a crease round the upright's arc. The smooth
    /// corner's volume is the same formula with the upright's radius put in.
    #[test]
    fn a_plates_corner_keeps_its_smooth_round_down_to_a_hair_of_its_top_edge() {
        let (length, width, h) = (26.0, 18.0, 2.0);
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(length, width, h)).unwrap();
        let picks = [Vec3::new(length, width, h / 2.0), Vec3::new(length / 2.0, width, h), Vec3::new(length, width / 2.0, h)];
        let volume = |big: f64| {
            let (made, gone) = fillet_each_removing(&body, &picks, &[big, h, h], FilletTurn::Mitre).unwrap();
            assert!(gone.is_empty() && made.validity().is_empty(), "{big}: {gone:?} {:?}", made.validity());
            crate::measure(&made).unwrap().volume
        };
        for off in [9e-5, 1e-4, 1e-3, 0.01, 0.1] {
            let big = width - off;
            let turned = PI / 2.0 * (h * h * (big - h / 2.0) - PI * h * h / 4.0 * (big - h) - h * h * h / 3.0);
            let taken = (1.0 - PI / 4.0) * (big * big * h + h * h * (length + width - 2.0 * big)) + turned;
            let (got, want) = (volume(big), length * width * h - taken);
            assert!((got - want).abs() < 1e-5 * length * width * h, "{off} left: {got}, not {want}");
        }
        for off in [0.0, 1e-6, 1e-5] {
            let made = fillet_each_removing(&body, &picks, &[width - off, h, h], FilletTurn::Mitre);
            let built = made.map(|(made, _)| crate::measure(&made).unwrap().volume);
            assert!(built.is_err(), "{off} left: {built:?}");
        }
    }

    /// Two meeting edges of a block, one radius the other edge's length and the second a hair off the
    /// first edge's (#45862): the right part or a refusal, never another volume. Both rounds roll on the
    /// face the two edges bound, so at the depth `t` under it a round of radius `r` has taken
    /// `r - √(r² - (r - t)²)` off its side, and the volume is the integral of what is left of both sides.
    #[test]
    fn a_corner_edge_whose_own_round_leaves_a_hair_is_right_or_refused() {
        let taken = |r: f64, t: f64| if t < r { r - (r * r - (r - t) * (r - t)).max(0.0).sqrt() } else { 0.0 };
        // over the angle of the longer round, where the integrand is smooth, in pieces that end with a round
        let kept = |[a, b, h]: [f64; 3], [along_a, along_b]: [f64; 2]| -> f64 {
            let mut cuts = [0.0, along_a.min(h), along_b.min(h), h];
            cuts.sort_by(f64::total_cmp);
            let steps = 20_000;
            cuts.windows(2)
                .map(|cut| {
                    let half = (cut[1] - cut[0]) / 2.0;
                    let at = |i: i32| {
                        let turn = PI * (f64::from(i) + 0.5) / f64::from(steps);
                        let t = cut[0] + half * (1.0 - turn.det_cos());
                        (a - taken(along_b, t)).max(0.0) * (b - taken(along_a, t)).max(0.0) * half * turn.det_sin()
                    };
                    (0..steps).map(at).sum::<f64>() * PI / f64::from(steps)
                })
                .sum()
        };
        let mut wrong = Vec::new();
        for [a, b, h] in [[2.0, 2.5, 4.0], [7.0, 8.0, 10.0], [40.0, 25.0, 60.0], [400.0, 300.0, 500.0]] {
            let body = crate::box_solid(Vec3::ZERO, Vec3::new(a, b, h)).unwrap();
            let picks = [Vec3::new(a / 2.0, 0.0, 0.0), Vec3::new(0.0, b / 2.0, 0.0)];
            for off in [1e-4, 1e-3, 3e-3, 0.01, 0.02, 0.03, 0.07, 0.15, -1e-4, -1e-3, -0.01] {
                for radii in [[b - off, a], [b, a - off]] {
                    for rigor in [crate::rigor::Rigor::Fast, crate::rigor::Rigor::Certified] {
                        let made = crate::rigor::with_rigor(rigor, || fillet_each_removing(&body, &picks, &radii, FilletTurn::Mitre));
                        let Ok((made, _)) = made else {
                            // a tenth past the hair at these sizes: two steps give the right part
                            assert!(off < 0.1, "{a} x {b} x {h} at {radii:?}, {rigor:?} is refused");
                            continue;
                        };
                        let (volume, want) = (crate::measure(&made).unwrap().volume, kept([a, b, h], radii));
                        if (volume - want).abs() > 1e-4 * a * b * h {
                            wrong.push(format!("{a} x {b} x {h} at {radii:?}, {rigor:?}: {volume}, not {want}"));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The same corner with a round wall beside the edge that goes first (#45862): the right part or a
    /// refusal. The block's side is a cylinder of radius `big` through the edges at the heights 0 and `h`.
    /// The ball of the first round touches the flat face at `reach` from the edge and the wall from
    /// inside; at the depth `t` its outline is its own circle down to where it touches the wall.
    #[test]
    fn a_hair_beside_a_round_wall_is_right_or_refused() {
        let taken = |r: f64, t: f64| if t < r { r - (r * r - (r - t) * (r - t)).max(0.0).sqrt() } else { 0.0 };
        let mut wrong = Vec::new();
        for [a, b, h, big] in [[7.0_f64, 8.0, 10.0, 60.0], [20.0, 30.0, 40.0, 300.0]] {
            let half = h / 2.0;
            let out = (big * big - half * half).sqrt();
            let wall = |t: f64| out - (big * big - (t - half) * (t - half)).sqrt();
            let slab = crate::box_solid(Vec3::new(0.0, out - big - 1.0, 0.0), Vec3::new(a, b, h)).unwrap();
            let round = crate::cylinder(Vec3::new(-1.0, out, half), Vec3::X, big, a + 2.0).unwrap();
            let body = crate::boolean(&slab, &round, crate::BoolOp::Intersect).unwrap().unwrap();
            let picks = [Vec3::new(a / 2.0, 0.0, 0.0), Vec3::new(0.0, b / 2.0, 0.0)];
            for off in [1e-4, 1e-3, 3e-3, 0.01, 0.1] {
                let reach = b - off;
                let (mut low, mut high) = (0.0, 2.0 * b);
                for _ in 0..100 {
                    let mid = (low + high) / 2.0;
                    let apart = ((reach - out) * (reach - out) + (mid - half) * (mid - half)).sqrt();
                    if apart + mid < big { low = mid } else { high = mid }
                }
                let radius: f64 = low;
                let touch = half + big * (radius - half) / (big - radius);
                let start = |t: f64| if t < touch { reach - radius + taken(radius, t) } else { wall(t) };
                let mut cuts = [0.0, touch.clamp(0.0, h), a.min(h), h];
                cuts.sort_by(f64::total_cmp);
                let steps = 20_000;
                let want: f64 = cuts
                    .windows(2)
                    .map(|cut| {
                        let middle = (cut[1] - cut[0]) / 2.0;
                        let at = |i: i32| {
                            let turn = PI * (f64::from(i) + 0.5) / f64::from(steps);
                            let t = cut[0] + middle * (1.0 - turn.det_cos());
                            (a - taken(a, t)).max(0.0) * (b - start(t)).max(0.0) * middle * turn.det_sin()
                        };
                        (0..steps).map(at).sum::<f64>() * PI / f64::from(steps)
                    })
                    .sum();
                for rigor in [crate::rigor::Rigor::Fast, crate::rigor::Rigor::Certified] {
                    let made = crate::rigor::with_rigor(rigor, || fillet_each_removing(&body, &picks, &[radius, a], FilletTurn::Mitre));
                    let Ok((made, _)) = made else {
                        assert!(off < 0.1, "{a} x {b} x {h} at {radius}, {rigor:?} is refused");
                        continue;
                    };
                    let volume = crate::measure(&made).unwrap().volume;
                    if (volume - want).abs() > 1e-4 * a * b * h {
                        wrong.push(format!("{a} x {b} x {h}, {off} short, {rigor:?}: {volume}, not {want}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A round too large for the chain at a corner of a box rounded before, with no wall standing
    /// on its faces: no refusal on the way is counted as one an open run of square walls answers
    /// ([`solidcore_ops::square_wall_refusals`]), so the whole fillet is not run a second time. The
    /// count is the process's, and a test on another thread can add to it: unchanged once is enough.
    #[test]
    fn a_refused_corner_round_with_no_wall_is_not_tried_again() {
        let part = crate::box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 20.0)).unwrap();
        let part = fillet(&part, &[Vec3::new(30.0, 40.0, 20.0)], 5.0).unwrap();
        let part = fillet(&part, &[Vec3::new(60.0, 20.0, 20.0)], 3.0).unwrap();
        let picks = tangent_chain(&part, &[Vec3::new(60.0, 40.0, 8.0)]).unwrap();
        assert!(picks.len() > 1, "the corner's edge runs on");
        let unchanged = (0..3).any(|_| {
            let counted = solidcore_ops::square_wall_refusals();
            assert!(matches!(fillet_removing(&part, &picks, 7.0, FilletTurn::Mitre), Err(KernelError::TooLarge(_))));
            solidcore_ops::square_wall_refusals() == counted
        });
        assert!(unchanged, "a refusal is counted");
    }
}

#[cfg(test)]
#[path = "curvecorner_tests.rs"]
mod corner_tests;

#[cfg(test)]
mod closing_group_tests {
    use super::{groups_apart, groups_of_runs};
    use std::cell::Cell;

    /// A small pseudo-random generator, the same numbers on every run.
    struct Lcg(u64);
    impl Lcg {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    /// Picks of edges with random ends (some closed, some unknown), creases that close at random
    /// vertices and edges between the same faces at random: the quick answer is the full
    /// pass's, and both ways part picks into groups often enough to tell.
    #[test]
    fn grouping_without_the_pass_over_pairs_gives_the_same_groups() {
        let mut rng = Lcg(7);
        let (mut parted, mut quick) = (0, 0);
        for _ in 0..20_000 {
            let (n_edges, n_vertices) = (2 + rng.below(9) as usize, 1 + rng.below(6) as u32);
            let ends: Vec<Option<[u32; 2]>> = (0..n_edges)
                .map(|_| (rng.below(8) != 0).then(|| [rng.below(n_vertices.into()) as u32, rng.below(n_vertices.into()) as u32]))
                .collect();
            let closing: Vec<Vec<bool>> = (0..n_edges).map(|_| (0..n_vertices).map(|_| rng.below(2) == 0).collect()).collect();
            let same: Vec<Vec<bool>> = (0..n_edges).map(|_| (0..n_edges).map(|_| rng.below(3) != 0).collect()).collect();
            let edges: Vec<usize> = (0..1 + rng.below(8)).map(|_| rng.below(n_edges as u64) as usize).collect();
            let end = |e: usize| ends.get(e).copied().flatten();
            let at = |e: usize, v: u32| closing.get(e).and_then(|c| c.get(v as usize)).copied().unwrap_or(false);
            // between the same faces both ways round, as `same_faces` is
            let between = |a: usize, b: usize| same.get(a.min(b)).and_then(|s| s.get(a.max(b))).copied().unwrap_or(false);
            let closes = |a: usize, b: usize, v: u32| between(a, b) && at(a, v) && at(b, v);
            let full = groups_of_runs(&edges, &end, &closes);
            let fast = groups_apart(&edges, end, closes);
            assert_eq!(fast, full, "edges {edges:?}, ends {ends:?}, closing {closing:?}");
            parted += usize::from(full.is_some());
            quick += usize::from(fast.is_none());
        }
        assert!(parted > 1000 && quick > 1000, "{parted} parted, {quick} in one group");
    }

    /// Two halves of a mitre's ellipse, ending at both vertices where their creases close: two
    /// groups either way.
    #[test]
    fn halves_meeting_where_their_creases_close_stay_apart() {
        let ends = |e: usize| [Some([0, 1]), Some([1, 0])].get(e).copied().flatten();
        let closes = |_: usize, _: usize, _: u32| true;
        assert_eq!(groups_apart(&[0, 1], ends, closes), Some(vec![vec![0], vec![1]]));
        assert_eq!(groups_of_runs(&[0, 1], &ends, &closes), Some(vec![vec![0], vec![1]]));
    }

    /// 300 picks that meet nowhere (a plate's hole rims): no group, the edges' ends read once
    /// each and no crease asked, where the full pass reads them for every pair of picks.
    #[test]
    fn picks_that_meet_nowhere_skip_the_pass_over_pairs() {
        let n = 300;
        let edges: Vec<usize> = (0..n).collect();
        let (reads, asks) = (Cell::new(0usize), Cell::new(0usize));
        let ends = |e: usize| {
            reads.set(reads.get() + 1);
            let v = u32::try_from(e).ok()? * 2;
            Some([v, v + 1])
        };
        let closes = |_: usize, _: usize, _: u32| {
            asks.set(asks.get() + 1);
            true
        };
        assert_eq!(groups_apart(&edges, ends, closes), None);
        assert_eq!((reads.get(), asks.get()), (n, 0));
        reads.set(0);
        assert_eq!(groups_of_runs(&edges, &ends, &closes), None);
        assert!(reads.get() >= n * (n - 1), "{} reads", reads.get());
    }
}
