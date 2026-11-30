//! (not upstream) The seams of the closed faces beside a blend's chain turned into the widest
//! gap the chain leaves on them before the blend, and put back after it.
//!
//! Upstream: none (solidcore#3459). A seam is the surface's parameterisation, not a feature of
//! the body (#2864): the same face, the same point set, its seam on another ruling. The session
//! traces a closed face on its parameter domain continued past the seam, and gives back a rail
//! that crosses the seam in that continued chart: insertion then finds no vertex sector for the
//! piece one period off (status 1006), and a closed round's end row misses its start at the Join
//! ("Corner Edge Computation Failure"). Where the seam of a face beside the chain does not meet
//! the chain and the chain leaves the face a gap, the seam is turned into the middle of the
//! widest gap ([`seam_turns_off_chain`], [`turn_seams`]): there it is as far from the chain as a
//! ruling can be, out of the band the blend covers. [`seams_back`] puts it back after the blend.
//!
//! | Rust                      | What                                                       |
//! |---------------------------|------------------------------------------------------------|
//! | [`TurnedSeam`]            | a face's surface before and after its seam was turned     |
//! | [`seam_turns_off_chain`]  | the turns the faces beside a chain take: which faces, to which surfaces |
//! | [`turn_seams`]            | those turns made ([`turn_seam`])                           |
//! | [`seams_back`]            | the turned seams put back once the blend has built         |
//! | [`analytic_seam_in_gap`]  | a cone's, sphere's or torus's surface turned so its seam lies in the middle of the widest gap the chain's edges leave ([`seam_into_widest_gap`]) |
//! | [`spline_seam_in_gap`]    | a closed B-spline's or extrusion's, by the chain's trim curves' certified boxes ([`spline_seam_at`]) |
//!
//! The Roll-over's second pass (`blend_corner::rollover::chain_off_seams`, #19505) and the
//! short seam pieces of a chamfer's chain (`blend::seam_pieces`, #19691) take a chain off a seam
//! that meets it, joining the chain's pieces the seam split; they use the gap and the turns
//! here. The turn here takes no chain edge off: the seam does not meet the chain, so the chain's
//! edges stay as they are.
//!
//! A band that wraps the whole turn (a groove round a pin) leaves no gap: the face is left as
//! it is.
//!
//! Deviations: none (not a port). No recursion.

use crate::curve::curve::Curve;
use crate::curve::step_edge::{edge_interval, EdgeVertices};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::surface::spline_seam::spline_seam_at;
use crate::surface::step_seam::seam_into_widest_gap;
use crate::surface::step_window::BoundaryEdge;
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
    /// Its surface turned about its axis, or with its seam on another u isoline.
    pub turned: Surface,
}

/// The faces beside the chain `chain` whose seam [`turn_seams`] turns, each with its surface
/// before and after: each face of a chain edge, once, in the chain's order, that has a seam edge
/// (both its sides on the face, [`edge::is_seam`]), whose seam edges share no vertex with an
/// edge of the chain, and on which the chain's edges leave a gap: a cone's, sphere's or torus's
/// ([`analytic_seam_in_gap`]), or a closed B-spline's or extrusion's ([`spline_seam_in_gap`],
/// the gap across the seam counted). A face whose seam already lies within the kernel's angular
/// tolerance of the gap's middle takes no turn: the two rulings are one direction, and a turn by
/// less would split the edges the seam crosses into slivers beside the vertices it leaves.
///
/// # Errors
/// Those of the topology walks, the seam tests and the placements.
pub fn seam_turns_off_chain(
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
    let mut turns = Vec::new();
    for f in faces {
        let mut seamed = false;
        let mut meets = false;
        for e in face4::edges(b, f, None, false, None)? {
            if edge::faces(b, e, None)?.as_slice() != [f] || !edge::is_seam(k, b, e)? {
                continue;
            }
            seamed = true;
            let (s, z) = edge::start_end_vertices(b, e)?;
            meets |= [s, z]
                .into_iter()
                .flatten()
                .any(|v| chain_vertices.contains(&v));
        }
        if !seamed || meets {
            continue;
        }
        let Some(was) = b.face(f)?.surface.clone() else {
            continue;
        };
        let mut on: Vec<EdgeId> = Vec::new();
        for &e in chain {
            if edge::faces(b, e, None)?.contains(&f) {
                on.push(e);
            }
        }
        let turned = match was.kind() {
            SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => {
                analytic_seam_in_gap(k, b, f, &on)?
                    .filter(|&(_, by)| by.min(360.0 - by) > k.tolerances.ang_tol_deg)
                    .map(|(turned, _)| turned)
            }
            SurfaceKind::BSpline(_) | SurfaceKind::SurfOfExtrusion(_) => {
                spline_seam_in_gap(k, b, f, &on, true)?
            }
            _ => None,
        };
        let Some(turned) = turned else {
            continue;
        };
        turns.push((f, TurnedSeam { was, turned }));
    }
    Ok(turns)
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

/// The seams `turned` put back once the blend has built: every face of `b` on a turned surface
/// ([`Surface::approx_eq`]: the face the turn was made on, or a piece of it) is given the
/// surface it had ([`turn_seam`]), so the seam's ruling is the input's and the edges the turned
/// seam split are whole again.
///
/// # Errors
/// Those of the face walk, [`Surface::approx_eq`] and [`turn_seam`].
pub fn seams_back(k: &mut Kernel, b: &mut Brep, turned: &[TurnedSeam]) -> Result<()> {
    for t in turned {
        let mut on = Vec::new();
        for &f in b.face_list() {
            if let Some(s) = b.face(f)?.surface.as_ref() {
                if s.approx_eq(k, &t.turned)? {
                    on.push(f);
                }
            }
        }
        for f in on {
            turn_seam(k, b, f, t.was.clone())?;
        }
    }
    Ok(())
}

/// The surface of face `f` (a cone, sphere or torus closed about its axis) turned about its
/// axis so that its seam lies in the middle of the widest gap that the edges `arcs` on it leave
/// ([`seam_into_widest_gap`], each arc there and back a closed boundary whose window is the
/// arc's own), with the turn in degrees, in `[0, 360)` from the input's seam. `None` where they
/// leave no gap, or `f` has no surface.
///
/// # Errors
/// Those of reading the arcs and of [`seam_into_widest_gap`].
pub fn analytic_seam_in_gap(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    arcs: &[EdgeId],
) -> Result<Option<(Surface, f64)>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let tol = b.tolerance();
    let mut curves = Vec::new();
    for &arc in arcs {
        curves.push(step_arc(k, b, arc, tol)?);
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
/// by its trim curve's certified box ([`spline_seam_at`]). With `across_seam` the gap across
/// the surface's seam (from the last edge to the first one period on) is one of the gaps;
/// without, only the gaps inside the domain are, and with it a middle within the kernel's angular
/// tolerance of the seam (as a share of the turn: the domain's length) is the seam's own place.
/// `None` where an edge on `f` has no trim curve or no certified box, no gap is left, the middle
/// is the seam's place, or the surface is not one [`spline_seam_at`] takes.
///
/// # Errors
/// Those of the trim curves' boxes and of [`spline_seam_at`].
pub fn spline_seam_in_gap(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
    across_seam: bool,
) -> Result<Option<Surface>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(u) = widest_gap_middle(k, b, f, edges, across_seam)? else {
        return Ok(None);
    };
    spline_seam_at(k, surface, u, b.tolerance())
}

/// The middle of the widest gap, in `f`'s u domain, that the edges `edges` on `f` leave in u
/// ([`spline_seam_in_gap`]).
fn widest_gap_middle(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
    across_seam: bool,
) -> Result<Option<f64>> {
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
    let mut first = None;
    for (lo, hi) in spans {
        if first.is_none() {
            first = Some(lo);
        }
        if lo > reached && best.is_none_or(|(a, z)| lo - reached > z - a) {
            best = Some((reached, lo));
        }
        reached = reached.max(hi);
    }
    // the gaps at the domain's ends are one gap across the seam, where the seam already is
    let best = best.filter(|&(a, z)| a > u0 && z < u1 && z > a);
    if !across_seam {
        return Ok(best.map(|(a, z)| a + (z - a) / 2.0));
    }
    let Some(first) = first else {
        return Ok(None);
    };
    let wrap = (first - u0) + (u1 - reached);
    let middle = match best {
        Some((a, z)) if z - a >= wrap => a + (z - a) / 2.0,
        _ if wrap > 0.0 => {
            let m = reached + wrap / 2.0;
            if m >= u1 {
                m - (u1 - u0)
            } else {
                m
            }
        }
        _ => return Ok(None),
    };
    let near = (u1 - u0) * k.tolerances.ang_tol_deg / 360.0;
    Ok((middle - u0 > near && u1 - middle > near).then_some(middle))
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
