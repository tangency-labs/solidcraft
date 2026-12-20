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
//! | [`turn_seams`]            | those turns made ([`turn_seam`])                           |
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
//! The gap's window reads an ellipse's (a circle's) arc from its vertices, and any other chain
//! edge by its own interval on its curve: an edge across the start of a closed curve that is
//! not periodic is read where it lies.
//!
//! The turned seam may pass close to another loop of the face (a hole's opening off the chain):
//! the gap is the chain's alone, and the seam may cross or graze other loops as it may anywhere.
//!
//! Deviations: none (not a port). No recursion.

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::step_edge::{edge_interval, EdgeVertices};
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{det, Vec3, PI};
use crate::surface::sphere::Sphere;
use crate::surface::spline_seam::spline_seam_at;
use crate::surface::step_seam::seam_into_widest_gap;
use crate::surface::step_window::{has_exact_nurb, BoundaryEdge};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::turn_seam;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, Brep, EdgeId, FaceId};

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
/// one of the chain's vertices: a box set into a sphere with a corner on the seam's meridian.
/// The seam edge is one more edge at that corner, and the corner is then built as one where an
/// unrounded edge comes in: lopsided against the corners off the seam, though the sphere is the
/// same point set there. Each such sphere is placed again about the axis through its centre
/// ([`seam_clear_of`]) whose seam (the half circle from pole to pole) and poles keep farthest
/// from every edge of the face, so the seam meets none of them. `None` of a sphere is turned
/// where no placement keeps [`SEAM_CLEARANCE_DEG`] from its edges, or another face lies on the
/// placed sphere already ([`seams_back`] leaves spheres turned).
///
/// # Errors
/// Those of the topology walks, the seam tests, the edges' evaluations and the placement.
pub fn sphere_seam_turns_off_corners(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
) -> Result<Vec<(FaceId, TurnedSeam)>> {
    if std::env::var_os("T7759_OFF").is_some() { return Ok(Vec::new()); } // DBG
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
        let mut seam_at_corner = false;
        let edges = face4::edges(b, f, None, false, None)?;
        for &e in &edges {
            if chain.contains(&e)
                || edge::faces(b, e, None)?.as_slice() != [f]
                || !edge::is_seam(k, b, e)?
            {
                continue;
            }
            let (start, end) = edge::start_end_vertices(b, e)?;
            seam_at_corner |= [start, end]
                .into_iter()
                .flatten()
                .any(|v| chain_vertices.contains(&v));
        }
        if !seam_at_corner {
            continue;
        }
        let centre = sphere.base().position().origin();
        let mut dirs = Vec::new();
        for &e in &edges {
            if edge::faces(b, e, None)?.as_slice() == [f] && edge::is_seam(k, b, e)? {
                continue;
            }
            let Some(curve) = edge::curve(b, e)? else {
                continue;
            };
            let on = b.edge(e)?.interval;
            for i in 0..=EDGE_SAMPLES {
                let p =
                    curve.evaluate_point(k, on.evaluate(f64::from(i) / f64::from(EDGE_SAMPLES)))?;
                if let Some((_, d)) = (p - centre).length_and_unit() {
                    dirs.push(d);
                }
            }
        }
        let Some((axis, x)) = seam_clear_of(&dirs) else {
            eprintln!("DBG t7759 face {f:?}: no clear seam");
            continue;
        };
        eprintln!("DBG t7759 face {f:?}: axis {axis:?} x {x:?} from {} dirs", dirs.len());
        let y = axis.cross(x);
        // outward exactly when the flags agree (`Sphere::evaluate_normal`), as
        // `clear_sphere_poles` places one again
        let inside_out = sphere.base().swap_uv() != sphere.inside_out();
        let radius = sphere.radius();
        let signed = if inside_out { -radius } else { radius };
        let placed = Sphere::create_canonical(k, &Axis2Placement::new(centre, x, y), signed)?;
        let turned = Surface::from(placed);
        let key = turned_placed(&turned);
        let mut taken = turns.iter().any(|(_, t)| turned_placed(&t.turned) == key);
        for &g in b.face_list() {
            taken |= g != f && b.face(g)?.surface.as_ref().and_then(turned_placed) == key;
        }
        if taken {
            continue;
        }
        turns.push((f, TurnedSeam { was, turned }));
    }
    Ok(turns)
}

/// Samples along each edge of a sphere's face for [`sphere_seam_turns_off_corners`].
const EDGE_SAMPLES: u32 = 32;

/// The least angle, in degrees, a sphere's placed seam and poles keep from the face's edges
/// ([`sphere_seam_turns_off_corners`]); a placement that keeps less is not made.
pub const SEAM_CLEARANCE_DEG: f64 = 10.0;

/// The candidate axes [`seam_clear_of`] tries, spread evenly over the sphere.
const CANDIDATE_AXES: u32 = 256;

/// The turns of a seam about each candidate axis [`seam_clear_of`] tries, evenly round.
const CANDIDATE_TURNS: u32 = 36;

/// The angle, in radians, from unit direction `d` to the half circle from `axis` through `x` to
/// `-axis` (a sphere's seam placed with `axis` and longitude start `x`, both unit and square).
fn angle_to_seam(d: Vec3, axis: Vec3, x: Vec3) -> f64 {
    let (da, dx) = (d.dot(axis), d.dot(x));
    if dx >= 0.0 {
        // square off the seam's plane, onto the half circle
        let dy = d.dot(axis.cross(x)).abs();
        det::atan2(dy, (da * da + dx * dx).sqrt())
    } else {
        // past the poles' line: the nearer pole
        det::acos(da.abs().min(1.0))
    }
}

/// The sphere placement (`axis`, longitude start `x`) whose seam keeps the widest angle from
/// every unit direction `dirs` (the face's edges seen from the centre), among
/// [`CANDIDATE_AXES`] axes spread evenly over the sphere (a Fibonacci lattice) each turned to
/// [`CANDIDATE_TURNS`] longitudes; `None` where the widest is under [`SEAM_CLEARANCE_DEG`].
/// The first candidate wins a tie, so the choice is the same on every run.
fn seam_clear_of(dirs: &[Vec3]) -> Option<(Vec3, Vec3)> {
    let golden = PI * (3.0 - 5.0f64.sqrt());
    let mut best: Option<(f64, Vec3, Vec3)> = None;
    for i in 0..CANDIDATE_AXES {
        let z = 1.0 - (2.0 * f64::from(i) + 1.0) / f64::from(CANDIDATE_AXES);
        let r = (1.0 - z * z).max(0.0).sqrt();
        let th = golden * f64::from(i);
        let axis = Vec3::new(r * det::cos(th), r * det::sin(th), z);
        let Ok([axis, x0, y0]) = axis.make_unit_ortho_vectors(None) else {
            continue;
        };
        for j in 0..CANDIDATE_TURNS {
            let ph = 2.0 * PI * f64::from(j) / f64::from(CANDIDATE_TURNS);
            let x = x0 * det::cos(ph) + y0 * det::sin(ph);
            let clear = dirs
                .iter()
                .map(|&d| angle_to_seam(d, axis, x))
                .fold(f64::INFINITY, f64::min);
            if best.is_none_or(|(c, ..)| clear > c) {
                best = Some((clear, axis, x));
            }
        }
    }
    best.filter(|&(c, ..)| c.to_degrees() >= SEAM_CLEARANCE_DEG)
        .map(|(_, axis, x)| (axis, x))
}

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
        let Some((turned, _)) = seam_in_gap(k, b, f, &on, tol, stored_arc)?
            .filter(|&(_, by)| by.min(360.0 - by) > k.tolerances.ang_tol_deg)
        else {
            continue;
        };
        // [`seams_back`] finds the turned faces by their turned surface: no other face, before
        // or turned, may already lie on it
        let key = turned_placed(&turned);
        let mut taken = turns.iter().any(|(_, t)| turned_placed(&t.turned) == key);
        for &g in b.face_list() {
            taken |= g != f && b.face(g)?.surface.as_ref().and_then(turned_placed) == key;
        }
        if taken {
            continue;
        }
        turns.push((f, TurnedSeam { was, turned }));
    }
    Ok(turns)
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

/// The seams `turned` put back once the blend has built: every face of `b` on a turned
/// cylinder (the same placement and radius, to the bit: the face the turn was made on, or a
/// piece of it) is given the surface it had ([`turn_seam`]), so the seam's ruling is the
/// input's and the edges the turned seam split are whole again. A turn of another surface is
/// left as it is.
///
/// # Errors
/// Those of the face walk and [`turn_seam`].
pub fn seams_back(k: &mut Kernel, b: &mut Brep, turned: &[TurnedSeam]) -> Result<()> {
    for t in turned {
        let Some(placed) = cylinder_placed(&t.turned) else {
            continue;
        };
        let mut on = Vec::new();
        for &f in b.face_list() {
            if b.face(f)?.surface.as_ref().and_then(cylinder_placed) == Some(placed) {
                on.push(f);
            }
        }
        for f in on {
            turn_seam(k, b, f, t.was.clone())?;
        }
    }
    Ok(())
}

/// A turned surface's placement and radius, a cylinder's ([`cylinder_placed`]) or a sphere's: no
/// other face may already lie on a surface a face is turned onto.
fn turned_placed(s: &Surface) -> Option<(Axis2Placement, u64)> {
    match s.kind() {
        SurfaceKind::Sphere(sphere) => Some((*sphere.base().position(), sphere.radius().to_bits())),
        _ => cylinder_placed(s),
    }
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

/// The surface of face `f` (a cylinder, cone, sphere, torus or other surface of revolution
/// closed about its axis) turned about its axis so that its seam lies in the middle of the
/// widest gap that the edges `arcs` on it leave ([`seam_into_widest_gap`], each arc there and
/// back a closed boundary whose window is the arc's own, its points within `tol` of the
/// surface), with the turn in degrees, in `[0, 360)` from the input's seam. `None` where they
/// leave no gap, or `f` has no surface.
///
/// # Errors
/// Those of reading the arcs and of [`seam_into_widest_gap`].
pub fn analytic_seam_in_gap(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    arcs: &[EdgeId],
    tol: f64,
) -> Result<Option<(Surface, f64)>> {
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
) -> Result<Option<(Surface, f64)>> {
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
    Ok(placed.u.angle.map(|by| (placed.surface, by)))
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
    spans.sort_by(|a, z| a.0.total_cmp(&z.0));
    let mut best: Option<(f64, f64)> = None;
    let mut reached = u0;
    for (lo, hi) in spans {
        if lo > reached && best.is_none_or(|(a, z)| lo - reached > z - a) {
            best = Some((reached, lo));
        }
        reached = reached.max(hi);
    }
    // the gaps at the domain's ends are one gap across the seam, where the seam already is
    Ok(best
        .filter(|&(a, z)| a > u0 && z < u1 && z > a)
        .map(|(a, z)| a + (z - a) / 2.0))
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
