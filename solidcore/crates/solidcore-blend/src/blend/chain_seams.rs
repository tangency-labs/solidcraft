//! (not upstream) The seams of the closed faces beside a blend's chain turned into the widest
//! gap the chain leaves on them before the blend, and put back after it.
//!
//! Upstream: none (solidcore#3459). A seam is the surface's parameterisation, not a feature of
//! the body (#2864): the same face, the same point set, its seam on another ruling. The session
//! traces a closed face on its parameter domain continued past the seam, and gives back a rail
//! that crosses the seam in that continued chart: insertion then finds no vertex sector for the
//! piece one period off (status 1006), and a closed round's end row misses its start at the Join
//! ("Corner Edge Computation Failure"). Where no edge of a face beside the chain but the
//! chain's meets the chain, the face has a seam and the chain leaves it a gap, the seam is
//! turned into the middle of the widest gap ([`seam_turns_off_chain`], [`turn_seams`]): there it
//! is as far from the chain's edges as a ruling can be, out of the band the blend covers (the
//! face's other loops are not counted: the seam may cross them, as it may anywhere).
//! [`seams_back`] puts it back after the blend. A single open round can also use
//! the adjacent loop to close the end. [`seam_turns_for_open_round`] allows that
//! loop to meet the chain while requiring the seam itself to stay clear of the
//! selected edge and its vertices; solidcore-ops tries it only when the round is refused
//! with the seam where it is.
//!
//! Cylinders, and spheres. On a true cone the turn builds an invalid blend where the untouched
//! twin builds a valid one (solidcore#3459): [`turn_seam`] makes the face's UV trim curves
//! again, and the blend's rails then carry coincident control points where the chain crosses
//! the surface's u knot lines. Those faces keep the refusal they have without the turn.
//!
//! A sphere, only for a round that ends on it across its seam (solidcraft#25576,
//! [`sphere_seam_turns_off_chain`]): a cut sphere's rim rounded on to a notch whose side lies
//! beside the sphere's seam ends the notch's round on the sphere across the seam, where the
//! round's end curve on the sphere (the fillet surface's intersection with it) has no one piece
//! through both its ends ("failure to calculate intersection of fillet surface with side
//! face"). The seam meets no edge of the chain there; the edge of the sphere that meets the
//! chain is the notch wall's, at the round's end. So a sphere is taken where its seam meets no
//! chain edge or vertex, though its other edges may, and turned about its axis into the widest
//! gap the chain's arcs leave (the notch's). The blend's caller makes that turn only after that
//! failure, and keeps the pass only where its result is as sound as its input: a closed chain
//! round a hole through a sphere, turned so, builds an invalid blend (the cone's case above), and
//! keeps its refusal. Its seam is not put back after the blend ([`seams_back`] puts back
//! cylinders): back at the old ruling it would cross the round's end again, as
//! [`crate::blend::seam_pieces`] leaves its turns.
//!
//! | Rust                      | What                                                       |
//! |---------------------------|------------------------------------------------------------|
//! | [`TurnedSeam`]            | a face's surface before and after its seam was turned     |
//! | [`seam_turns_off_chain`]  | the turns the faces beside a chain take: which faces, to which surfaces |
//! | [`sphere_seam_turns_off_corners`] | a sphere whose seam ends at a corner of the chain, turned about its axis so the seam leaves it (T-7759) |
//! | [`sphere_seam_turns_onto_pole_edges`] | a sphere with a seam at a pole the chain reaches, turned so its seam runs along an edge of the chain there |
//! | [`seam_turns_off_contacts`] | a face beyond the chain's own whose seam the ball's contacts cross, turned about its axis so the seam leaves them (solidcraft#41240) |
//! | [`seam_turns_off_rolled_joins`] | a face of the chain whose seam splits it where the ball has rolled off the chain's faces, turned so that the pieces meet where it has not (solidcraft#41240) |
//! | [`seam_turns_off_chain_ends`] | a cylinder the chain lies or ends on, turned so its seam is as far from the chain's ends as it goes (solidcraft#41231) |
//! | [`seam_turns_out_of_band`] | a cylinder standing on a face beside a blend whose seam ends at the edge of the blend's band there (within the angular tolerance), turned so its seam is as far from its vertices as it goes (solidcraft#41015) |
//! | [`turn_seams`]            | those turns made ([`turn_seam`])                           |
//! | [`turn_seams_for_good`]   | those turns made on a body that keeps them                 |
//! | [`seam_ends_at_a_corner`] | whether a cylinder's seam ends at a corner of the chain (solidcraft#14549) |
//! | [`seams_back`]            | the turned seams put back once the blend has built         |
//! | [`analytic_seam_in_gap`]  | a cylinder, cone, sphere, torus or other surface of revolution turned so its seam lies in the middle of the widest gap the chain's edges leave ([`seam_into_widest_gap`]) |
//! | [`spline_seam_in_gap`]    | a closed B-spline's or extrusion's, by the chain's trim curves' certified boxes ([`spline_seam_at`]); for `seam_pieces` |
//!
//! The Roll-over's second pass (`blend_corner::rollover::chain_off_seams`, #19505) and the
//! short seam pieces of a blend's chain (`blend::seam_pieces`, #19691, #23648) take a chain off a
//! seam that meets it, joining the chain's pieces the seam split; they use the gaps and the turns
//! here. The turn here takes no chain edge off: the seam does not meet the chain, so the chain's
//! edges and vertices keep their identities (their trim curves on the face are made again).
//!
//! A band that wraps the whole turn (a groove round a pin) leaves no gap: the face is left as
//! it is.
//!
//! The turn is made wherever the seam is not already within the angular tolerance of the gap's
//! middle, not only where it lies in the band: the band's width on the face is the session's to
//! find (a round's contact runs off the edge by its radius over the tangent of half the faces'
//! angle, which varies along the chain), so no test before the session tells which seams it
//! reaches. So the blend runs first with the seams where they are, and the turns are made only
//! when it fails as a rail across a seam fails (status 1006, or the closed round's "Corner Edge
//! Computation Failure"), for one more pass: a blend that never reaches a seam is built on the
//! body's own parameterisation and pays nothing for the turn (solidcore-ops `blend::pass`). A
//! blend beside a turned seam that built before builds the same solid, its seam put
//! back on the input's ruling; the seam edge and the vertices it ends at are made again. The
//! turn splits and joins only edges of the turned face off the chain and keeps the identities
//! of the chain's edges and vertices (their trim curves on the face are made again). No face is
//! turned onto a surface another face already lies on, so [`seams_back`] finds only the turned faces.
//!
//! The turns of [`seam_turns_out_of_band`] wait for no failure: the blend beside a wall built from
//! the part without it leaves the wall's foot where the band's edge crosses it, so a seam that ends
//! there, within the kernel's angular tolerance about the wall's axis, is turned before the first
//! step: the piece of the foot between the two is a sliver. A seam that ends anywhere else in the
//! band stays: at a touch its end is the vertex the foot shares with the picked edge, which the
//! plan of that blend reads the touch from, and between the touch and the band's edge it ends on
//! the round the blend puts under the foot, a piece of the foot on either side of it, where the
//! part builds as it is and the seam put back after a turn gave no valid solid.
//!
//! The gap's window reads an ellipse's (a circle's) arc from its vertices, and any other chain
//! edge by its own interval on its curve: an edge across the start of a closed curve that is
//! not periodic is read where it lies.
//!
//! The turned seam may pass close to another loop of the face (a hole's opening off the chain):
//! the gap is the chain's alone, and the seam may cross or graze other loops as it may anywhere.
//!
//! Deviations: none (not a port). No recursion.

use crate::blend::contact_crossings::RolledFace;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::step_edge::{edge_interval, EdgeVertices};
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, PI};
use crate::query::api_queries::edge_closest_point;
use crate::surface::spline_seam::spline_seam_at;
use crate::surface::step_seam::seam_into_widest_gap;
use crate::surface::step_window::{has_exact_nurb, BoundaryEdge};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p3;
use crate::topology::brep::seam_turn::{
    angle_about, cone_seam_in_vertex_gap, turn_seam, turned_by, widest_gap,
};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::chain_seams";

/// A face whose seam was turned: the surface it had and the one it was given.
#[derive(Debug, Clone)]
pub struct TurnedSeam {
    /// Its surface before.
    pub was: Surface,
    /// Its surface turned about its axis.
    pub turned: Surface,
}

/// The faces beside the chain `chain` whose seam [`turn_seams`] turns, each with its surface
/// before and after: each face of a chain edge, once, in the chain's order, that has a seam edge
/// (both its sides on the face, [`edge::is_seam`]), none of whose edges but the chain's shares
/// a vertex with the chain, and on which the chain's edges leave a gap ([`analytic_seam_in_gap`]),
/// a cylinder's ([`crate::surface::cone::Cone::is_cylinder`]) only: see the module's note on
/// cones and spheres. A face is turned only where every chain edge on it has a curve the gap's
/// window reads exactly ([`window_tolerance`]); the window measures them with their own
/// tolerance where it is larger than the body's. A face whose seam already lies within the
/// kernel's angular tolerance of the gap's middle takes no turn: the two rulings are one
/// direction, and a turn by less would split the edges the seam crosses into slivers beside the
/// vertices it leaves.
///
/// # Errors
/// Those of the topology walks, the seam tests and the placements.
pub fn seam_turns_off_chain(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    chain_seam_turns(k, b, chain, false, false)
}

/// (solidcraft#25576) The turns the spheres beside the chain `edges` take for a round that ends
/// on one across its seam: each sphere whose seam meets no chain edge or vertex (its other edges
/// may: the round ends on it), turned about its axis into the widest gap the chain's arcs on it
/// leave (module docs). For a caller that has had that round fail, and keeps the pass only where
/// its result is sound.
///
/// # Errors
/// As [`seam_turns_off_chain`].
pub fn sphere_seam_turns_off_chain(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    chain_seam_turns(k, b, chain, false, true)
}

/// (T-7759) The turns the spheres beside the chain `chain` take where the sphere's seam ends at
/// a corner of the chain: a vertex of three or more edges besides the seam, one of them the
/// chain's (a box set into a sphere with a corner on the seam's meridian). The seam is one more
/// edge at that corner, so the corner is built as one where an unrounded edge comes in: lopsided
/// against the corners off the seam, though the sphere is the same point set there. Each such
/// sphere is turned about its own axis ([`turned_by`]) so that its seam lies in the middle of
/// the widest gap the face's vertices leave round the axis: there it crosses the face's edges
/// between their vertices, as a seam that meets a round's edge in its middle (a tangent seam,
/// which the session builds). The turn splits the edges it crosses ([`turn_seams`]); the caller
/// adds the chain's pieces to the chain. A sphere takes no turn where three or more of the chain's
/// edges meet on its axis (a pole, tangency-labs/solidcraft#36573): a seam ends there at every
/// angle, so one that stopped short of it at another corner would be turned onto it, into the
/// corner patch those rounds share. Where fewer meet there is no patch, and the turn stands.
/// Nor where that gap is under twice
/// [`SEAM_CLEARANCE_DEG`], or another face lies on the turned sphere already. A seam through
/// a vertex of two edges besides it (a round's edge split at the seam) is not a corner and
/// takes no turn here ([`seams_back`] leaves spheres turned).
///
/// # Errors
/// Those of the topology walks, the seam tests, the edges' evaluations and the placement.
pub fn sphere_seam_turns_off_corners(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    let mut faces: Vec<FaceId> = Vec::new();
    for &e in chain {
        for f in edge::faces(b, e, None)? {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }
    let mut chain_vertices = Vec::new();
    for &e in chain {
        let (s, z) = edge::start_end_vertices(b, e)?;
        chain_vertices.extend([s, z].into_iter().flatten());
    }
    let mut turns: Vec<(FaceId, TurnedSeam)> = Vec::new();
    for f in faces {
        let Some(was) = b.face(f)?.surface.clone() else {
            continue;
        };
        if was.procedural_definition().is_some() {
            continue;
        }
        let SurfaceKind::Sphere(sphere) = was.kind() else {
            continue;
        };
        let position = *sphere.base().position();
        let edges = face4::edges(b, f, None, false, None)?;
        let mut seam_at = None;
        let mut seam_at_corner = false;
        let mut patch_on_axis = false;
        let mut windows: Vec<(f64, f64)> = Vec::new();
        for &e in &edges {
            let (start, end) = edge::start_end_vertices(b, e)?;
            for v in [start, end].into_iter().flatten() {
                match angle_about(&position, vertex::point(b, v)?) {
                    Some(a) => windows.push((a, 0.0)),
                    // a vertex is listed once for each of the chain's edges that ends there
                    None => {
                        patch_on_axis |= chain_vertices.iter().filter(|&&c| c == v).count() >= 3;
                    }
                }
            }
            if chain.contains(&e)
                || edge::faces(b, e, None)?.as_slice() != [f]
                || !edge::is_seam(k, b, e)?
            {
                continue;
            }
            if seam_at.is_none() {
                if let Some(curve) = edge::curve(b, e)? {
                    let on = b.edge(e)?.interval;
                    seam_at = angle_about(&position, curve.evaluate_point(k, on.evaluate(0.5))?);
                }
            }
            for v in [start, end].into_iter().flatten() {
                seam_at_corner |=
                    chain_vertices.contains(&v) && vertex::edges(b, v, None)?.len() >= 4;
            }
        }
        if !seam_at_corner || patch_on_axis {
            continue;
        }
        let (Some(seam_at), Some((gap, width))) = (seam_at, widest_gap(&mut windows)) else {
            continue;
        };
        if width.to_degrees() < 2.0 * SEAM_CLEARANCE_DEG {
            continue;
        }
        let turned = turned_by(k, &was, &position, gap + 0.5 * width - seam_at)?;
        if placement_taken(b, f, &turned, &turns)? {
            continue;
        }
        turns.push((f, TurnedSeam { was, turned }));
    }
    Ok(turns)
}

/// (solidcraft#36945, #36944) The turns the spheres beside the chain `chain` take at a pole that
/// is a vertex of the chain. Every seam ends at both poles whichever way the sphere is turned.
/// Where no edge there lies along it, it is one more edge in the corner: the two arcs of a box
/// corner on the pole are rounded wrongly and the box's three edges are refused. Where it runs
/// along an edge there off the chain (one arc of that corner rounded, the seam along the other),
/// the round is not a closed solid. Which of these a box meets depends only on its direction
/// about the axis. Each such sphere is turned so that its seam runs along one of the face's
/// meridian edges at that pole (an edge whose points all lie at one angle about the axis): the
/// one that ends the widest gap between them, the face's side of the corner, where the chain has
/// it, so the same edge is taken however the corner is turned; otherwise a meridian the chain
/// has. A seam already along that edge takes no turn, nor does a seam that neither ends at the
/// pole nor lies along a meridian there, a pole with no meridian edge, or a sphere another face
/// already lies on once turned.
///
/// # Errors
/// Those of the topology walks, the seam tests, the edges' evaluations and the placement.
pub fn sphere_seam_turns_onto_pole_edges(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    let mut faces: Vec<FaceId> = Vec::new();
    let mut chain_vertices = Vec::new();
    for &e in chain {
        for f in edge::faces(b, e, None)? {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
        let (s, z) = edge::start_end_vertices(b, e)?;
        chain_vertices.extend([s, z].into_iter().flatten());
    }
    let mut turns: Vec<(FaceId, TurnedSeam)> = Vec::new();
    for f in faces {
        let Some(was) = b.face(f)?.surface.clone() else {
            continue;
        };
        if was.procedural_definition().is_some() {
            continue;
        }
        let SurfaceKind::Sphere(sphere) = was.kind() else {
            continue;
        };
        let position = *sphere.base().position();
        let edges = face4::edges(b, f, None, false, None)?;
        // the pole of the chain on the face, the seam's angle, and whether it ends at the pole
        let mut pole = None;
        for &e in &edges {
            let (start, end) = edge::start_end_vertices(b, e)?;
            for v in [start, end].into_iter().flatten() {
                if chain_vertices.contains(&v)
                    && angle_about(&position, vertex::point(b, v)?).is_none()
                {
                    pole = Some(v);
                }
            }
        }
        let Some(pole) = pole else {
            continue;
        };
        let mut seam = None;
        let mut ends_at_pole = false;
        for &e in &edges {
            if chain.contains(&e)
                || edge::faces(b, e, None)?.as_slice() != [f]
                || !edge::is_seam(k, b, e)?
            {
                continue;
            }
            let (start, end) = edge::start_end_vertices(b, e)?;
            let here = start == Some(pole) || end == Some(pole);
            if here || seam.is_none() {
                if let Some(angle) = meridian_angle(k, b, &position, e)? {
                    seam = Some(angle);
                    ends_at_pole |= here;
                }
            }
        }
        let Some(seam_at) = seam else {
            continue;
        };
        // each meridian's angle, and whether the chain has its edge
        let mut meridians: Vec<(f64, bool)> = Vec::new();
        for &e in &edges {
            let (start, end) = edge::start_end_vertices(b, e)?;
            if (start != Some(pole) && end != Some(pole))
                || edge::faces(b, e, None)?.as_slice() == [f]
            {
                continue;
            }
            if let Some(angle) = meridian_angle(k, b, &position, e)? {
                meridians.push((angle, chain.contains(&e)));
            }
        }
        let mut windows: Vec<(f64, f64)> = meridians.iter().map(|&(a, _)| (a, 0.0)).collect();
        // one meridian leaves the whole turn as its gap, ending where it starts
        let Some((gap, width)) = widest_gap(&mut windows) else {
            continue;
        };
        let within = k.tolerances.ang_tol_deg.to_radians();
        let end = gap + width;
        // the meridian at the gap's end, to the bit as its edge gives it
        let Some(mut onto) = meridians
            .iter()
            .copied()
            .find(|&(a, _)| same_angle(a, end, 1.0e-9))
        else {
            continue;
        };
        if !onto.1 {
            onto = meridians
                .iter()
                .copied()
                .find(|&(_, chained)| chained)
                .unwrap_or(onto);
        }
        let onto = onto.0;
        // a seam short of the pole counts only along an edge there; one along `onto` stays
        let along = meridians
            .iter()
            .any(|&(a, _)| same_angle(a, seam_at, within));
        if !(ends_at_pole || along) || same_angle(onto, seam_at, within) {
            continue;
        }
        let turned = turned_by(k, &was, &position, onto - seam_at)?;
        if placement_taken(b, f, &turned, &turns)? {
            continue;
        }
        turns.push((f, TurnedSeam { was, turned }));
    }
    Ok(turns)
}

/// (solidcraft#41240) The turns that the faces beyond a chain's own take where a round's ball
/// rolls on across a smooth edge and on over the face's seam: each cylinder, cone, sphere, torus or
/// other surface of revolution of `rolled` whose seam meridian lies within the ball's reach of the
/// contacts on it, turned about its axis so that its seam lies in the middle of the widest gap the
/// contacts leave there. The roll-over reads a contact in the chart continued past the seam, where
/// it classifies one period off the face, so the round is not rolled over and is refused as leaving
/// its face. A face with an edge of the chain `chain`, or whose seam ends on it, takes no turn (the
/// chain's own faces' seams are [`crate::blend::seam_pieces`]'s, [`seam_turns_off_chain`]'s and
/// [`seam_turns_off_rolled_joins`]'s).
///
/// # Errors
/// Those of the topology walks, the seam tests, the edges' evaluations and the placement.
pub fn seam_turns_off_contacts(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
    rolled: &[RolledFace],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    let mut turns = Vec::new();
    for on in rolled {
        let edges = face4::edges(b, on.face, None, false, None)?;
        if edges.iter().any(|e| chain.contains(e)) {
            continue;
        }
        let Some(seam) = revolved_seam(k, b, on.face)? else {
            continue;
        };
        let mut on_chain = false;
        for &v in &seam.ends {
            on_chain |= vertex::edges(b, v, None)?.iter().any(|e| chain.contains(e));
        }
        if on_chain {
            continue;
        }
        let Some(turned) = seam_off_contacts(k, &seam, &on.contacts, on.reach, on.reach)? else {
            continue;
        };
        if !placement_taken(b, on.face, &turned, &turns)? {
            let was = seam.surface;
            turns.push((on.face, TurnedSeam { was, turned }));
        }
    }
    Ok(turns)
}

/// (solidcraft#41240) The turns that the chain's own faces take whose seam ends on the chain at a
/// section where the ball has rolled off the chain's faces: each cylinder, cone or other surface of
/// revolution of `beside` whose seam lies in the stretches there or within the ball's reach of
/// them, turned about its axis so that its
/// seam lies in the middle of the widest gap they leave: there both the ball's contacts lie on the
/// chain's own faces, or the seam is off the chain. Two pieces that meet at a contact on a face
/// neither of them has are not joined, so the round was refused. The turn joins the two pieces at
/// the old seam and splits the edges it crosses, so a seam that ends at another edge's vertex on
/// the chain is left.
///
/// # Errors
/// As [`seam_turns_off_contacts`].
pub fn seam_turns_off_rolled_joins(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
    beside: &[RolledFace],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    let mut turns = Vec::new();
    for on in beside {
        let Some(seam) = revolved_seam(k, b, on.face)? else {
            continue;
        };
        // the seam's ends: on the chain, two of its pieces (or the two ends of one) and the seam
        // alone, or off it
        let mut joins = false;
        let mut mixed = false;
        for &v in &seam.ends {
            let at = vertex::edges(b, v, None)?;
            let others: Vec<EdgeId> = at.into_iter().filter(|e| !seam.edges.contains(e)).collect();
            let picked = others.iter().filter(|e| chain.contains(e)).count();
            joins |= picked > 0;
            let two = match others.as_slice() {
                [_, _] => true,
                [e] => edge::is_closed(b, *e)?,
                _ => false,
            };
            mixed |= picked > 0 && (picked != others.len() || !two);
        }
        if !joins || mixed {
            continue;
        }
        let Some(turned) = seam_off_contacts(k, &seam, &on.contacts, on.reach, 0.0)? else {
            continue;
        };
        if !placement_taken(b, on.face, &turned, &turns)? {
            let was = seam.surface;
            turns.push((on.face, TurnedSeam { was, turned }));
        }
    }
    Ok(turns)
}

/// The seam of a face on a surface of revolution.
struct RevolvedSeam {
    surface: Surface,
    position: Axis2Placement,
    /// The seam's angle about the axis.
    at: f64,
    edges: Vec<EdgeId>,
    ends: Vec<VertexId>,
}

/// The seam of face `f`, `None` where it is no cylinder, cone, sphere, torus or other surface of
/// revolution, or has no seam edge along a meridian.
///
/// # Errors
/// Those of the topology walk, the seam test and the edges' evaluations.
fn revolved_seam(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<RevolvedSeam>> {
    let Some(surface) = b.face(f)?.surface.clone() else {
        return Ok(None);
    };
    let position = match surface.kind() {
        SurfaceKind::Cone(c) => *c.rev().position(),
        SurfaceKind::Sphere(s) => *s.base().position(),
        SurfaceKind::Torus(t) => *t.base().position(),
        SurfaceKind::SurfOfRevolution(r) => *r.position(),
        _ => return Ok(None),
    };
    let mut at = None;
    let mut edges = Vec::new();
    let mut ends = Vec::new();
    for e in face4::edges(b, f, None, false, None)? {
        if edge::faces(b, e, None)?.as_slice() != [f] || !edge::is_seam(k, b, e)? {
            continue;
        }
        let Some(angle) = meridian_angle(k, b, &position, e)? else {
            continue;
        };
        at = Some(angle);
        edges.push(e);
        let (s, z) = edge::start_end_vertices(b, e)?;
        ends.extend([s, z].into_iter().flatten());
    }
    Ok(at.map(|at| RevolvedSeam {
        surface,
        position,
        at,
        edges,
        ends,
    }))
}

/// The surface of `seam` turned about its axis so that its seam lies in the middle of the widest
/// gap that the arcs between each two contacts of `contacts` leave, each arc wider by `clear` at
/// both ends. `None` where the seam lies nowhere within `reach` of an arc, or they leave no gap.
///
/// # Errors
/// Those of the placement.
fn seam_off_contacts(
    k: &Kernel,
    seam: &RevolvedSeam,
    contacts: &[[Point3; 2]],
    reach: f64,
    clear: f64,
) -> Result<Option<Surface>> {
    let turn = core::f64::consts::TAU;
    let within = k.tolerances.ang_tol_deg.to_radians();
    let position = &seam.position;
    let off = |p: Point3| {
        let d = p - position.origin();
        det::hypot(d.dot(position.x_axis()), d.dot(position.y_axis()))
    };
    let mut windows = Vec::new();
    let mut near = false;
    for &[p, q] in contacts {
        let (Some(a), Some(z)) = (angle_about(position, p), angle_about(position, q)) else {
            continue;
        };
        let ahead = (z - a).rem_euclid(turn);
        let (start, width) = if ahead <= core::f64::consts::PI {
            (a, ahead)
        } else {
            (z, turn - ahead)
        };
        let least = off(p).min(off(q));
        // the seam may lie at an arc's very end, where two pieces of the chain meet
        let by = det::atan2(reach, least) + within;
        near |= (seam.at - start + by).rem_euclid(turn) <= width + 2.0 * by;
        let by = det::atan2(clear, least);
        windows.push(((start - by).rem_euclid(turn), width + 2.0 * by));
    }
    if !near {
        return Ok(None);
    }
    let Some((gap, width)) = widest_gap(&mut windows) else {
        return Ok(None);
    };
    turned_by(k, &seam.surface, position, gap + 0.5 * width - seam.at).map(Some)
}

/// The angle about `position`'s axis that edge `e` lies at, where it is a meridian: its points a
/// quarter, half and three quarters along it all at one angle, within the angular tolerance.
fn meridian_angle(
    k: &Kernel,
    b: &Brep,
    position: &Axis2Placement,
    e: EdgeId,
) -> Result<Option<f64>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let on = b.edge(e)?.interval;
    let Some(middle) = angle_about(position, curve.evaluate_point(k, on.evaluate(0.5))?) else {
        return Ok(None);
    };
    let within = k.tolerances.ang_tol_deg.to_radians();
    for t in [0.25, 0.75] {
        let Some(a) = angle_about(position, curve.evaluate_point(k, on.evaluate(t))?) else {
            return Ok(None);
        };
        if !same_angle(a, middle, within) {
            return Ok(None);
        }
    }
    Ok(Some(middle))
}

/// Whether the angles `a` and `z`, in radians, are one direction: their points on the unit circle
/// within `within` of each other.
fn same_angle(a: f64, z: f64, within: f64) -> bool {
    let ((sa, ca), (sz, cz)) = (det::sin_cos(a), det::sin_cos(z));
    det::hypot(sa - sz, ca - cz) <= within
}

/// The cylinders whose seam is turned as far from the ends of the chain `chain` as it goes
/// (solidcraft#41231), each with its surface before and after: a face with a seam that a chain
/// edge lies on, or that the chain only ends on (a bore a round runs into). The ball reaches past
/// a vertex of the chain on such a face, to the ruling its last contact lies on; a seam in that
/// stretch puts a vertex on the edge the contact line ends at, which is then not one edge.
/// Where the stretch ends only the blend can tell, so the seam goes to the middle of the widest
/// gap those vertices leave round the axis, the ruling farthest from all of them, on an edge of the
/// chain perhaps, which it splits. A vertex that only a seam makes, between two pieces of one
/// edge, is none of them: the turn joins the pieces.
///
/// A chain that closes round the cylinder has no ends on it. The ball may still roll past its face
/// somewhere, on to a pipe beside this one, and a seam that splits the chain there is in the way
/// as before. Nothing but the refusal says so, and the ruling farthest from where the seam is
/// serves: half a turn on.
///
/// A face takes no turn where its seam is there already, where another face lies on the turned
/// surface, or where an edge off the chain lies between the same two faces as one of the
/// chain's on it: the pieces of the two could not be told apart after the turn.
///
/// # Errors
/// Those of the topology walks and the placements.
pub fn seam_turns_off_chain_ends(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    let mut ends = Vec::new();
    for &e in chain {
        let (s, z) = edge::start_end_vertices(b, e)?;
        for v in [s, z].into_iter().flatten() {
            if !ends.contains(&v) {
                ends.push(v);
            }
        }
    }
    let mut faces = Vec::new();
    for &v in &ends {
        for e in vertex::edges(b, v, None)? {
            for f in edge::faces(b, e, None)? {
                if !faces.contains(&f) {
                    faces.push(f);
                }
            }
        }
    }
    let mut turns: Vec<(FaceId, TurnedSeam)> = Vec::new();
    for f in faces {
        let Some(was) = b.face(f)?.surface.clone() else {
            continue;
        };
        let SurfaceKind::Cone(cylinder) = was.kind() else {
            continue;
        };
        if !cylinder.is_cylinder() {
            continue;
        }
        let edges = face4::edges(b, f, None, false, None)?;
        let mut seams = Vec::new();
        for &e in &edges {
            if edge::faces(b, e, None)?.as_slice() == [f] && edge::is_seam(k, b, e)? {
                seams.push(e);
            }
        }
        if seams.is_empty() || shares_its_faces(b, chain, &edges)? {
            continue;
        }
        let position = cylinder.rev().position();
        let (mut stops, mut split) = (Vec::new(), false);
        for &v in &ends {
            if !on_an_edge_of(b, v, &edges)? {
                continue;
            }
            if only_a_seam_makes(k, b, v)? {
                split |= on_an_edge_of(b, v, &seams)?;
                continue;
            }
            stops.extend(angle_about(position, b.vertex(v)?.point).map(|a| (a, 0.0)));
        }
        let by = match widest_gap(&mut stops) {
            Some((start, width)) => start + width / 2.0,
            None if split => PI,
            None => continue,
        };
        if same_angle(by, 0.0, k.tolerances.ang_tol_deg.to_radians()) {
            continue;
        }
        let turned = turned_by(k, &was, position, by)?;
        // no two faces on one turned surface, as in [`chain_seam_turns`]
        let key = turned_placed(&turned);
        let mut taken = turns.iter().any(|(_, t)| turned_placed(&t.turned) == key);
        for &g in b.face_list() {
            taken |= g != f && b.face(g)?.surface.as_ref().and_then(turned_placed) == key;
        }
        if !taken {
            turns.push((f, TurnedSeam { was, turned }));
        }
    }
    Ok(turns)
}

/// Whether an edge of `edges` off the chain `chain` lies between the same faces as one of `edges`
/// that is on it.
///
/// # Errors
/// Those of the topology walks.
fn shares_its_faces(b: &Brep, chain: &[EdgeId], edges: &[EdgeId]) -> Result<bool> {
    let mut on = Vec::new();
    let mut off = Vec::new();
    for &e in edges {
        let mut faces = edge::faces(b, e, None)?;
        faces.sort();
        if chain.contains(&e) {
            on.push(faces);
        } else {
            off.push(faces);
        }
    }
    Ok(off.iter().any(|faces| on.contains(faces)))
}

/// Whether an edge of `edges` ends at `v`.
///
/// # Errors
/// Those of the topology walk.
fn on_an_edge_of(b: &Brep, v: VertexId, edges: &[EdgeId]) -> Result<bool> {
    Ok(vertex::edges(b, v, None)?.iter().any(|e| edges.contains(e)))
}

/// Whether a cylinder's seam ends at a vertex of the chain `chain` where more than the pieces of one
/// edge meet ([`only_a_seam_makes`]): the seam is then one more edge the corner there has to take
/// (solidcraft#14549, the ear of a mug whose seam lies on the line where the two touch).
///
/// # Errors
/// Those of the topology walks and the seam test.
pub fn seam_ends_at_a_corner(k: &Kernel, b: &mut Brep, chain: &[EdgeId]) -> Result<bool> {
    let mut seen = Vec::new();
    for &e in chain {
        let (s, z) = edge::start_end_vertices(b, e)?;
        for v in [s, z].into_iter().flatten() {
            if seen.contains(&v) {
                continue;
            }
            seen.push(v);
            for e in vertex::edges(b, v, None)? {
                let faces = edge::faces(b, e, None)?;
                let &[f] = faces.as_slice() else {
                    continue;
                };
                let cylinder = matches!(
                    b.face(f)?.surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Cone(c)) if c.is_cylinder()
                );
                if cylinder && edge::is_seam(k, b, e)? && !only_a_seam_makes(k, b, v)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether a seam ends at `v` and all else that does is two edges between the same faces, or one
/// closed edge: the pieces of one edge there, or the ends of one.
///
/// # Errors
/// Those of the topology walks and the seam test.
fn only_a_seam_makes(k: &Kernel, b: &mut Brep, v: VertexId) -> Result<bool> {
    let edges = vertex::edges(b, v, None)?;
    let mut others = Vec::new();
    for &e in &edges {
        let mut faces = edge::faces(b, e, None)?;
        if faces.len() == 1 && edge::is_seam(k, b, e)? {
            continue;
        }
        faces.sort();
        others.push(faces);
    }
    let one = match others.as_slice() {
        [_] => true,
        [a, z] => a == z,
        _ => false,
    };
    Ok(one && others.len() < edges.len())
}

/// The least angle, in degrees, a sphere's turned seam keeps from the face's vertices round its
/// axis ([`sphere_seam_turns_off_corners`]); a turn that keeps less is not made.
pub const SEAM_CLEARANCE_DEG: f64 = 10.0;

/// The same turns for a single open round, allowing unselected boundaries to
/// meet its ends. End closure can extend its contact curves past the input
/// boundaries, so move the chart cut into the widest gap before constructing
/// the round. The turn leaves the selected edge and vertices intact.
///
/// # Errors
/// As [`seam_turns_off_chain`].
pub fn seam_turns_for_open_round(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    chain_seam_turns(k, b, chain, true, false)
}

fn chain_seam_turns(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
    include_end_boundaries: bool,
    spheres: bool,
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    let mut faces: Vec<FaceId> = Vec::new();
    for &e in chain {
        for f in edge::faces(b, e, None)? {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }
    let mut chain_vertices = Vec::new();
    for &e in chain {
        let (s, z) = edge::start_end_vertices(b, e)?;
        chain_vertices.extend([s, z].into_iter().flatten());
    }
    let mut turns: Vec<(FaceId, TurnedSeam)> = Vec::new();
    for f in faces {
        let Some(was) = b.face(f)?.surface.clone() else {
            continue;
        };
        // the cylinders, or (for a round ending on one) the spheres
        let sphere = matches!(was.kind(), SurfaceKind::Sphere(_));
        let cylinder = matches!(was.kind(), SurfaceKind::Cone(c) if c.is_cylinder());
        if !(if spheres { sphere } else { cylinder }) {
            continue;
        }
        let mut seamed = false;
        let mut meets = false;
        let mut seam_meets = false;
        for e in face4::edges(b, f, None, false, None)? {
            let selected = chain.contains(&e);
            if selected && !include_end_boundaries {
                continue;
            }
            let (start, end) = edge::start_end_vertices(b, e)?;
            let touches_chain = selected
                || [start, end]
                    .into_iter()
                    .flatten()
                    .any(|vertex| chain_vertices.contains(&vertex));
            let seam = edge::faces(b, e, None)?.as_slice() == [f] && edge::is_seam(k, b, e)?;
            seamed |= seam;
            seam_meets |= seam && touches_chain;
            meets |= !selected && touches_chain;
        }
        // (#25576) a round may end on a sphere beside its seam: an edge of the sphere off the
        // chain meets the chain there, the seam itself does not
        if !seamed || seam_meets || (meets && !include_end_boundaries && !sphere) {
            continue;
        }
        let mut on: Vec<EdgeId> = Vec::new();
        for &e in chain {
            if edge::faces(b, e, None)?.contains(&f) {
                on.push(e);
            }
        }
        let Some(tol) = window_tolerance(b, &on)? else {
            continue;
        };
        let Some((turned, _, _)) =
            seam_in_gap(k, b, f, &on, tol, stored_arc)?.filter(|&(_, by, width)| {
                by.min(360.0 - by) > k.tolerances.ang_tol_deg && is_wide_gap(k, width)
            })
        else {
            continue;
        };
        // [`seams_back`] finds the turned faces by their turned surface: no other face, before
        // or turned, may already lie on it
        if placement_taken(b, f, &turned, &turns)? {
            continue;
        }
        turns.push((f, TurnedSeam { was, turned }));
    }
    Ok(turns)
}

/// (solidcraft#41015) The turns of the cylinders standing on a face beside the convex edges
/// `picked` (their foot there concave: a hole's wall is not turned) whose seam ends on that face
/// at the edge of the band a blend of `size` takes, where the foot leaves the face for the blend,
/// within the kernel's angular tolerance about the cylinder's axis
/// ([`SeamNear::at_band_edge`]): each seam to the middle of the widest gap between its cylinder's
/// vertices ([`cone_seam_in_vertex_gap`]). For the blend
/// beside a wall that solidcore-ops builds from the part without the wall, which puts the seams
/// back on what it builds ([`turn_seams`], [`seams_back`]). None where one of `picked` is concave.
///
/// # Errors
/// Those of the topology walks, the seam tests, the closest points and the placements.
pub fn seam_turns_out_of_band(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    size: f64,
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    for &e in picked {
        if is_concave_edge(k, b, e)? {
            return Ok(Vec::new());
        }
    }
    let mut walls: Vec<FaceId> = Vec::new();
    for near in seams_near(k, b, picked, size)? {
        if !walls.contains(&near.wall)
            && near.at_band_edge(size)
            && edge::is_seam(k, b, near.seam)?
            && is_concave_edge(k, b, near.foot)?
        {
            walls.push(near.wall);
        }
    }
    let mut turns: Vec<(FaceId, TurnedSeam)> = Vec::new();
    for w in walls {
        let Some(was) = b.face(w)?.surface.clone() else {
            continue;
        };
        let Some(turned) = cone_seam_in_vertex_gap(k, b, &[w], &was)? else {
            continue;
        };
        // [`seams_back`] finds the turned faces by their turned surface: no other face, before
        // or turned, may already lie on it
        if !placement_taken(b, w, &turned, &turns)? {
            turns.push((w, TurnedSeam { was, turned }));
        }
    }
    Ok(turns)
}

/// Whether [`seam_turns_out_of_band`] may have a seam to turn, told without opening the body to
/// change: `false` only where it has none.
///
/// # Errors
/// Those of the topology walks and the closest points.
pub fn seam_may_end_in_band(k: &Kernel, b: &Brep, picked: &[EdgeId], size: f64) -> Result<bool> {
    Ok(seams_near(k, b, picked, size)?
        .iter()
        .any(|near| near.at_band_edge(size)))
}

/// Whether the seam of one of `walls`, the faces [`seam_turns_out_of_band`] has turned, ends in
/// the band, anywhere across it: asked after the turns, it says whether one of them left its seam
/// there, as on a post narrower than the band.
///
/// # Errors
/// Those of the topology walks, the seam tests and the closest points.
pub fn seam_ends_in_band(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    size: f64,
    walls: &[FaceId],
) -> Result<bool> {
    for near in seams_near(k, b, picked, size)? {
        if walls.contains(&near.wall)
            && edge::is_seam(k, b, near.seam)?
            && is_concave_edge(k, b, near.foot)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// An edge with both its sides on a cylinder, ending in a blend's band ([`seams_near`]).
struct SeamNear {
    /// The cylinder's face.
    wall: FaceId,
    /// The edge it shares with a face beside the blend, at whose end `seam` ends.
    foot: EdgeId,
    /// The edge with both its sides on `wall`.
    seam: EdgeId,
    /// How far from the nearest picked edge its end lies once turned about the cylinder's axis
    /// by the kernel's angular tolerance, the farther of the two ways.
    turned_off: f64,
}

impl SeamNear {
    /// Whether the seam ends at the edge of the band of a blend of `size`, where the wall's foot
    /// leaves the face for the blend: its end is in the band, and, turned about the wall's axis
    /// by the kernel's angular tolerance, it is out of it. The band's edge then crosses the foot
    /// less than that angle from the seam, which to the kernel is the seam's own ruling, and the
    /// piece of the foot between the two is the sliver the boolean fails on (solidcraft#41015).
    ///
    /// Not so anywhere else in the band, at a touch or short of one: there the seam ends on the
    /// round that the blend puts under the foot, a piece of the foot on either side of it, and the
    /// part is built with the seam where it is. Turned and put back there, the seam is put across
    /// the foot's edge on the round, and a post touching the picked edge, its seam 35 degrees
    /// from the touch and 0.79 of the band from the edge, came back no valid solid.
    fn at_band_edge(&self, size: f64) -> bool {
        self.turned_off >= size
    }
}

/// How far from the nearest of `picked` the point `at` lies once turned about the axis of
/// `position` by the kernel's angular tolerance, the farther of the two ways
/// ([`SeamNear::turned_off`]).
///
/// # Errors
/// Those of the closest points.
fn turned_off(
    k: &Kernel,
    b: &Brep,
    picked: &[EdgeId],
    position: &Axis2Placement,
    at: Point3,
) -> Result<f64> {
    let axis = position.z_axis();
    let from_axis = at - position.origin();
    let along = axis * from_axis.dot(axis);
    let out = from_axis - along;
    let across = axis.cross(out);
    let (sin, cos) = det::sin_cos(k.tolerances.ang_tol_deg.to_radians());
    let mut farthest = 0.0_f64;
    for side in [sin, -sin] {
        let turned = position.origin() + along + out * cos + across * side;
        farthest = farthest.max(distance(k, b, picked, turned)?);
    }
    Ok(farthest)
}

/// The edges with both their sides on a cylinder that meets a face beside `picked`, ending on that
/// face within `size` of one of `picked`.
///
/// # Errors
/// Those of the topology walks and the closest points.
fn seams_near(k: &Kernel, b: &Brep, picked: &[EdgeId], size: f64) -> Result<Vec<SeamNear>> {
    let mut beside: Vec<FaceId> = Vec::new();
    for &e in picked {
        for f in edge::faces(b, e, None)? {
            if !beside.contains(&f) {
                beside.push(f);
            }
        }
    }
    let near = size + vertex::corner::xsect_tol_3d_of_brep(k, b);
    let mut out: Vec<SeamNear> = Vec::new();
    for &f in &beside {
        for foot in face4::edges(b, f, None, false, None)? {
            for wall in edge::faces(b, foot, None)? {
                let cylinder = b.face(wall)?.surface.as_ref().and_then(cylinder_placed);
                let Some((position, _)) = cylinder.filter(|_| !beside.contains(&wall)) else {
                    continue;
                };
                let (start, end) = edge::start_end_vertices(b, foot)?;
                for v in [start, end].into_iter().flatten() {
                    for seam in vertex::edges(b, v, None)? {
                        if edge::faces(b, seam, None)?.as_slice() != [wall] {
                            continue;
                        }
                        let at = vertex::point(b, v)?;
                        if distance(k, b, picked, at)? <= near {
                            out.push(SeamNear {
                                wall,
                                foot,
                                seam,
                                turned_off: turned_off(k, b, picked, &position, at)?,
                            });
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

/// How far `p` lies from the nearest of `edges`: infinitely far from none.
///
/// # Errors
/// Those of the closest points.
fn distance(k: &Kernel, b: &Brep, edges: &[EdgeId], p: Point3) -> Result<f64> {
    let mut least = f64::INFINITY;
    for &e in edges {
        least = least.min(edge_closest_point(k, b, e, p)?.closest.distance);
    }
    Ok(least)
}

/// The tolerance the gap's window measures the chain's edges `on` with (the largest of the
/// body's and theirs), or `None` where one of them has no curve with an exact NURB, which the
/// window reads each edge by ([`has_exact_nurb`]): that face is not turned.
///
/// # Errors
/// Those of reading the edges and their NURBs.
fn window_tolerance(b: &Brep, on: &[EdgeId]) -> Result<Option<f64>> {
    let mut tol = b.tolerance();
    for &e in on {
        match edge::curve(b, e)? {
            Some(curve) if has_exact_nurb(curve)? => {}
            _ => return Ok(None),
        }
        let t = edge::tolerance(b, e)?;
        if t.is_finite() && t > tol {
            tol = t;
        }
    }
    Ok(Some(tol))
}

/// `arc`'s curve and its STEP interval on it for the pre-turn's window: an ellipse's (periodic)
/// from its vertices ([`step_arc`]), any other curve's the edge's own interval on it, wherever
/// its vertices are on the curve (read from them, an edge across a closed curve's start would
/// have to restart the curve, which [`edge_interval`] refuses).
fn stored_arc(k: &Kernel, b: &Brep, arc: EdgeId, tol: f64) -> Result<(Curve, Extent1d)> {
    let nul = || SolidError::invalid_input(OP, "a chain edge without curve");
    let curve = edge::curve(b, arc)?.ok_or_else(nul)?.clone();
    if matches!(curve.kind(), CurveKind::Ellipse(_)) {
        return step_arc(k, b, arc, tol);
    }
    let on = b.edge(arc)?.interval;
    let lo = curve.convert_t_from_nurbs_to_step(k, on.min())?;
    let hi = curve.convert_t_from_nurbs_to_step(k, on.max())?;
    Ok((curve, Extent1d::from_min_max(lo, hi)))
}

/// The turns `turns` ([`seam_turns_off_chain`]) made on `b`: each face given its turned surface
/// ([`turn_seam`]). The turns made, for [`seams_back`].
///
/// # Errors
/// Those of [`turn_seam`]. After an error `b` may have a seam turned: the caller gives it up.
pub fn turn_seams(
    k: &mut Kernel,
    b: &mut Brep,
    turns: Vec<(FaceId, TurnedSeam)>,
) -> Result<Vec<TurnedSeam>> {
    let mut made = Vec::new();
    for (f, t) in turns {
        turn_seam(k, b, f, t.turned.clone())?;
        made.push(t);
    }
    Ok(made)
}

/// [`turn_seams`] for a body whose seams stay turned. A part that only touches a turned cylinder
/// along its old seam's ruling shares an edge with it there; with the seam gone, that edge is a loop
/// of the cylinder's face that bounds nothing. It is taken off the face, as a boolean takes it off
/// where the seam lies elsewhere ([`p3::remove_slit_loops_where_solids_touch`]); it stays the other
/// part's edge (the lower end of the ear of solidcraft#14549).
///
/// # Errors
/// Those of [`turn_seams`] and of taking such a loop off.
pub fn turn_seams_for_good(
    k: &mut Kernel,
    b: &mut Brep,
    turns: Vec<(FaceId, TurnedSeam)>,
) -> Result<()> {
    turn_seams(k, b, turns)?;
    p3::edit_brep(k, b, |k, b, scope| {
        p3::remove_slit_loops_where_solids_touch(k, b, scope.env).map(|_| ())
    })
}

/// The seams `turned` put back once the blend has built: every face of `b` on a turned
/// cylinder (the same placement and radius, to the bit: the face the turn was made on, or a
/// piece of it) is given the surface it has now turned back by the turn it took
/// ([`turn_seam`]), so the seam's ruling is the input's and the edges the turned seam split are
/// whole again. A turn of another surface is left as it is.
///
/// The surface that goes back is the face's own, as the blend left it, under the rigid motion
/// that takes the turned placement onto the one before the turn
/// ([`Axis2Placement::from_to`]): the same point set, the seam on the input's ruling, and
/// everything else the blend's. Two things the blend changes are kept that way.
///
/// - Its extent along the axis. A round under the foot of a post that touches the picked rim
///   takes the post's wall down past the plane its foot stood on, and the blend extends the
///   wall's cylinder that far. The surface kept from before the blend ends at the foot: on it
///   the seam's ruling stops short of the wall's new lower edge, in the middle of the face,
///   and is tied to the nearest vertex instead of to the point where it crosses that edge,
///   and the lower edge's curve on the surface is cut off at the surface's end. A post of
///   radius 42.516 whose wall a round of 10 took 10 down, its seam 0.0627 round the post from
///   the vertex where the foot leaves the face, came back with the seam's end on that vertex
///   and the wall's lower edge 11.43 off its surface: no valid solid.
/// - The way it faces (solidcraft#40888): the blend's stitch reverses the face of a bore, whose
///   surface then has U and V exchanged against the one kept from before the blend. Given
///   that one as it was, the face would be read inside out, and its seam be made across the
///   hole the blend opened in it, not on the face either side of it.
///
/// # Errors
/// Those of the face walk, of moving the surface and of [`turn_seam`].
pub fn seams_back(k: &mut Kernel, b: &mut Brep, turned: &[TurnedSeam]) -> Result<()> {
    for t in turned {
        let (Some(placed), Some((before, _))) =
            (cylinder_placed(&t.turned), cylinder_placed(&t.was))
        else {
            continue;
        };
        let back = Axis2Placement::from_to(&placed.0, &before);
        let mut on = Vec::new();
        for &f in b.face_list() {
            let Some(now) = b.face(f)?.surface.as_ref() else {
                continue;
            };
            if cylinder_placed(now) == Some(placed) {
                let mut was = now.clone();
                was.transform(k, &back, None)?;
                on.push((f, was));
            }
        }
        for (f, was) in on {
            turn_seam(k, b, f, was)?;
        }
    }
    Ok(())
}

/// Whether the U and V of a surface of revolution are exchanged, which reverses its normal;
/// `None` for any other surface.
pub(super) fn uv_exchanged(s: &Surface) -> Option<bool> {
    match s.kind() {
        SurfaceKind::Cone(c) => Some(c.rev().swap_uv()),
        SurfaceKind::Torus(t) => Some(t.base().swap_uv()),
        SurfaceKind::Sphere(s) => Some(s.base().swap_uv()),
        SurfaceKind::SurfOfRevolution(r) => Some(r.swap_uv()),
        _ => None,
    }
}

/// A turned surface's placement and radius, a cylinder's ([`cylinder_placed`]) or a sphere's: no
/// other face may already lie on a surface a face is turned onto.
fn turned_placed(s: &Surface) -> Option<(Axis2Placement, u64)> {
    match s.kind() {
        SurfaceKind::Sphere(sphere) => Some((*sphere.base().position(), sphere.radius().to_bits())),
        _ => cylinder_placed(s),
    }
}

/// Whether another face of `b`, or a face of `turns` once turned, lies on the surface `turned`
/// that face `f` would be given ([`turned_placed`]).
fn placement_taken(
    b: &Brep,
    f: FaceId,
    turned: &Surface,
    turns: &[(FaceId, TurnedSeam)],
) -> Result<bool> {
    let Some(key) = turned_placed(turned) else {
        return Ok(false);
    };
    let mut taken = turns
        .iter()
        .any(|(_, t)| turned_placed(&t.turned) == Some(key));
    for &g in b.face_list() {
        taken |= g != f && b.face(g)?.surface.as_ref().and_then(turned_placed) == Some(key);
    }
    Ok(taken)
}

/// A cylinder's placement and radius, the key [`seams_back`] finds a turned cylinder's faces by.
fn cylinder_placed(s: &Surface) -> Option<(Axis2Placement, u64)> {
    match s.kind() {
        SurfaceKind::Cone(c) if c.is_cylinder() => {
            Some((*c.rev().position(), c.radius(0.0).to_bits()))
        }
        _ => None,
    }
}

/// Whether a gap `width` degrees wide ([`analytic_seam_in_gap`]) is one to put a seam in.
///
/// A gap no wider than twice the kernel's angular tolerance is none, as for the gaps between
/// vertices ([`crate::topology::brep::seam_turn::cone_seam_in_vertex_gap`]): two arcs that meet
/// at a vertex have their ends' angles computed apart, and what rounding leaves between them
/// would put the seam on that vertex. A post as wide as the bar it stands on, all of its foot
/// blended with the bar's rims, had its seam put on the point where a rim runs tangentially
/// into the foot, five edges meeting there, and the round was refused (solidcraft#36264).
#[must_use]
pub fn is_wide_gap(k: &Kernel, width: f64) -> bool {
    width > 2.0 * k.tolerances.ang_tol_deg
}

/// The surface of face `f` (a cylinder, cone, sphere, torus or other surface of revolution
/// closed about its axis) turned about its axis so that its seam lies in the middle of the
/// widest gap that the edges `arcs` on it leave ([`seam_into_widest_gap`], each arc there and
/// back a closed boundary whose window is the arc's own, its points within `tol` of the
/// surface), with the turn in degrees, in `[0, 360)` from the input's seam, and the gap's width
/// in degrees. `None` where they leave no gap, or `f` has no surface.
///
/// A gap can be one of rounding alone ([`is_wide_gap`]).
///
/// # Errors
/// Those of reading the arcs and of [`seam_into_widest_gap`].
pub fn analytic_seam_in_gap(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    arcs: &[EdgeId],
    tol: f64,
) -> Result<Option<(Surface, f64, f64)>> {
    seam_in_gap(k, b, f, arcs, tol, step_arc)
}

/// A chain edge's curve and STEP interval, read with a tolerance ([`step_arc`], [`stored_arc`]).
type ArcReader = fn(&Kernel, &Brep, EdgeId, f64) -> Result<(Curve, Extent1d)>;

/// [`analytic_seam_in_gap`] with each arc read by `read`.
fn seam_in_gap(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    arcs: &[EdgeId],
    tol: f64,
    read: ArcReader,
) -> Result<Option<(Surface, f64, f64)>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let mut curves = Vec::new();
    for &arc in arcs {
        curves.push(read(k, b, arc, tol)?);
    }
    let loops: Vec<Vec<BoundaryEdge<'_>>> = curves
        .iter()
        .map(|(curve, interval)| {
            [true, false]
                .into_iter()
                .map(|forward| BoundaryEdge {
                    curve,
                    interval: *interval,
                    forward,
                })
                .collect()
        })
        .collect();
    let placed = seam_into_widest_gap(k, surface, &loops, &[], None, tol)?;
    let width = placed.u.gap.map_or(0.0, |gap| gap.length());
    Ok(placed.u.angle.map(|by| (placed.surface, by, width)))
}

/// The surface of face `f` (a closed B-spline or extrusion) with its seam on the u isoline in
/// the middle of the widest gap that the edges `edges` on it leave in u, each edge's u enclosed
/// by its trim curve's certified box ([`spline_seam_at`]); only the gaps inside the domain count
/// (the gaps at its ends are one gap across the seam, where the seam already is). `None` where
/// an edge on `f` has no trim curve or no certified box, no gap is left, or the surface is not
/// one [`spline_seam_at`] takes.
///
/// # Errors
/// Those of the trim curves' boxes and of [`spline_seam_at`].
pub fn spline_seam_in_gap(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
) -> Result<Option<Surface>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(u) = widest_gap_middle(k, b, f, edges)? else {
        return Ok(None);
    };
    spline_seam_at(k, surface, u, b.tolerance())
}

/// The middle of the widest gap, in `f`'s u domain, that the edges `edges` on `f` leave in u
/// ([`spline_seam_in_gap`]).
fn widest_gap_middle(k: &Kernel, b: &Brep, f: FaceId, edges: &[EdgeId]) -> Result<Option<f64>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let (u0, u1) = (domain.u_min(), domain.u_max());
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for &e in edges {
        if !edge::faces(b, e, None)?.contains(&f) {
            continue;
        }
        let Some(eu) = edge::edgeuse_of_face(b, e, Some(f))? else {
            return Ok(None);
        };
        let Some(pcurve) = eu1::uv_trim_curve(b, eu)?.0 else {
            return Ok(None);
        };
        let Some(bounds) = pcurve_u(k, pcurve)? else {
            return Ok(None);
        };
        spans.push(bounds);
    }
    Ok(widest_free_span_middle(spans, u0, u1))
}

/// The middle of the widest gap that the u spans `spans` leave in the domain `[u0, u1]`
/// ([`widest_gap_middle`]). The gaps at the domain's ends are one gap across the seam. Where
/// the spans reach neither end, the seam already lies in that gap: an inside gap is taken only
/// when it is wider than the gap across the seam, both its parts together. Where they reach
/// one end only, the seam lies on a span, and the open gap at the other end is a gap like any
/// other (#35658). Where they reach both ends, only the inside gaps count. `None` where no gap
/// is left, or the seam stays where it is.
fn widest_free_span_middle(mut spans: Vec<(f64, f64)>, u0: f64, u1: f64) -> Option<f64> {
    spans.sort_by(|a, z| a.0.total_cmp(&z.0));
    let first = spans.first()?.0;
    let mut best: Option<(f64, f64)> = None;
    let mut wider = |a: f64, z: f64| {
        if z > a && best.is_none_or(|(ba, bz)| z - a > bz - ba) {
            best = Some((a, z));
        }
    };
    let mut reached = f64::NEG_INFINITY;
    for &(lo, hi) in &spans {
        // only a gap between two spans is inside: the first span's start is the end gap's
        if reached > u0 && lo < u1 {
            wider(reached, lo);
        }
        reached = reached.max(hi);
    }
    let (at_start, at_end) = (first <= u0, reached >= u1);
    match (at_start, at_end) {
        (false, true) => wider(u0, first),
        (true, false) => wider(reached, u1),
        (false, false) => {
            let across = (first - u0) + (u1 - reached);
            if best.is_none_or(|(a, z)| z - a <= across) {
                return None;
            }
        }
        (true, true) => {}
    }
    best.map(|(a, z)| a + (z - a) / 2.0)
}

/// The u extent of a trim curve, from its certified box over its whole interval.
fn pcurve_u(k: &Kernel, pcurve: &Curve) -> Result<Option<(f64, f64)>> {
    let Some(bounds) = pcurve.certified_bounding_box(k, &pcurve.natural_interval())? else {
        return Ok(None);
    };
    Ok(Some((bounds.min().x, bounds.max().x)))
}

/// `arc`'s curve and its STEP interval on it, as [`BoundaryEdge`] takes them: an edge runs
/// along its curve's parameter from its start vertex to its end vertex.
fn step_arc(k: &Kernel, b: &Brep, arc: EdgeId, tol: f64) -> Result<(Curve, Extent1d)> {
    let nul = || SolidError::invalid_input(OP, "a chain edge without curve or ends");
    let curve = edge::curve(b, arc)?.ok_or_else(nul)?.clone();
    let (Some(s), Some(z)) = edge::start_end_vertices(b, arc)? else {
        return Err(nul());
    };
    let vertices = EdgeVertices::Pair {
        start: b.vertex(s)?.point,
        end: b.vertex(z)?.point,
    };
    let at = edge_interval(k, &curve, vertices, true, tol)?;
    Ok((curve, at.interval()))
}

#[cfg(test)]
mod widest_free_span_middle_tests {
    use super::widest_free_span_middle;

    /// The gaps of #35658 on the domain [0, 10]: an inside gap is found past a wider end gap,
    /// and a chain that touches the seam on one side only leaves the open gap on the other.
    #[test]
    fn an_end_gap_neither_hides_an_inside_gap_nor_is_lost_when_one_side_is_touched() {
        // the chain reaches the seam at 10: the open end gap (0, 4) is the widest
        assert_eq!(
            widest_free_span_middle(vec![(8.0, 10.0), (4.0, 5.0)], 0.0, 10.0),
            Some(2.0)
        );
        // the inside gap (5, 8) wider than the end gap (0, 1)
        assert_eq!(
            widest_free_span_middle(vec![(1.0, 5.0), (8.0, 10.0)], 0.0, 10.0),
            Some(6.5)
        );
        assert_eq!(
            widest_free_span_middle(vec![(4.0, 10.0)], 0.0, 10.0),
            Some(2.0)
        );
        assert_eq!(
            widest_free_span_middle(vec![(0.0, 6.0)], 0.0, 10.0),
            Some(8.0)
        );
    }

    /// Spans that reach both ends leave only their inside gaps; spans that reach neither keep
    /// the seam in the gap across it unless an inside gap is wider than both its parts.
    #[test]
    fn the_gap_across_the_seam_counts_as_one() {
        assert_eq!(
            widest_free_span_middle(vec![(0.0, 2.0), (5.0, 10.0)], 0.0, 10.0),
            Some(3.5)
        );
        assert_eq!(widest_free_span_middle(vec![(0.0, 10.0)], 0.0, 10.0), None);
        // across: 1 + 3 = 4, inside (2, 7) is 5
        assert_eq!(
            widest_free_span_middle(vec![(1.0, 2.0), (7.0, 7.0)], 0.0, 10.0),
            Some(4.5)
        );
        // across: 3 + 3 = 6, inside (4, 7) is 3: the seam stays
        assert_eq!(
            widest_free_span_middle(vec![(3.0, 4.0), (7.0, 7.0)], 0.0, 10.0),
            None
        );
        // overlapping spans leave no gap between them
        assert_eq!(
            widest_free_span_middle(vec![(0.0, 6.0), (5.0, 10.0)], 0.0, 10.0),
            None
        );
        assert_eq!(widest_free_span_middle(Vec::new(), 0.0, 10.0), None);
    }
}
