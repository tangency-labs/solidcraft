//! (not upstream) A blend's chain taken off the seam of a closed face (a closed B-spline face,
//! a cone or cylinder, a torus) where the seam's vertex cuts off a piece of the chain shorter
//! than the blend reaches.
//!
//! Upstream: none (SolidCraft #19691; cones and tori #23648, #19689). A seam is the surface's parameterisation, not a feature
//! of the body (#2864). The session blends a chain across a seam's vertex with two solvers
//! joined there. Where the seam cuts a piece off the chain shorter than the blend's sizes (a
//! notch cut 0.0001 mm past the seam of an extruded spline outline leaves a 0.0001 mm piece of
//! the rim between the seam and the notch), the piece's blend cannot hold a corner: the corner
//! at the piece's other end mitres the next blend against the blend past the seam, which the
//! piece's solver does not reach, and its rails run on past both its ends. The rim is one curve
//! there, which only the seam splits. A cone's rim notched 2.788e-5 rad past its seam leaves a
//! piece whose rails are within the part's resolution at every size (#23648); a half torus's
//! flat rim notched 9.75e-5 mm past its seam puts the corner at the notch past the seam, on the
//! next piece's rail (#19689).
//!
//! | Rust                            | What                                                   |
//! |---------------------------------|--------------------------------------------------------|
//! | [`chain_off_short_seam_pieces`] | each such face's seam moved into the widest gap the chain leaves on it, the pieces joined |
//! | [`short_seam_piece_faces`]      | the faces it would turn, `b` not edited (for a caller that turns on a copy) |
//!
//! **The face and its seam.** The seam's face is closed in u. Its seam is moved into the middle
//! of the widest gap the chain's edges on it leave in u, by [`turn_seam`]: the face keeps its
//! point set, its id and its attributes, and the pieces the old seam split are one edge again
//! ([`turn_seam`] joins them where they meet G1 between the same faces).
//! - A B-spline surface G1 across its seam (or an extrusion of a closed B-spline curve): the
//!   gap from the chain's trim curves' certified boxes, the surface split and joined the other
//!   way round there by [`spline_seam_at`].
//! - A cone or cylinder, or a torus: the surface turned about its own axis by
//!   [`seam_into_widest_gap`], given the chain's arcs on the face as its boundary (each arc
//!   there and back, so the window is the arcs' own, found exactly from their extrema). A
//!   closed edge of the chain on the face (a whole circle) is left out: any seam crosses it,
//!   and it keeps one vertex wherever the seam is. A torus is turned only about its axis.
//!
//! The Roll-over's second pass does the same for its cylinders
//! ([`crate::blend::blend_corner::rollover::chain_off_seams`], #19505). The seam is not put back
//! after the blend: put back, it would split the blend's rail on the face at the old seam's
//! line, as close to the corner as the piece was.
//!
//! **Which pieces.** A chain edge that ends at a seam's vertex where the chain runs on into its
//! next piece across the seam ([`side_edgeuse_across_seam_vertex`]: the only other edge there
//! is the seam, the two pieces G1 between the same two faces), the two asked at one reach and
//! one of them proved no longer than it ([`Curve::proved_length_at_most`]). A chain whose
//! pieces at a seam are all longer, or asked at different sizes (joined, they are one edge,
//! which takes one size), is blended as before: the Join at the seam holds.
//!
//! Deviations: not a port. No recursion.

use crate::blend::blend_corner::end::side_edgeuse_across_seam_vertex;
use crate::blend::blend_corner::rollover::step_arc;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::surface::spline_seam::spline_seam_at;
use crate::surface::step_seam::seam_into_widest_gap;
use crate::surface::step_window::BoundaryEdge;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::turn_seam;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId};

/// The most halvings a piece's certified length takes ([`Curve::proved_length_at_most`]).
const LENGTH_PIECES: usize = 256;

/// The chain `edges` of a blend taken off the seams of closed faces where a seam's vertex cuts
/// off a piece of the chain no longer than the blend reaches there (module docs), in `b`.
/// `reach` is how far the blend of each edge reaches (its largest size; a round's radius): one
/// for every edge, or one an edge. `Some` where a seam was moved, with each edge
/// of the chain as it is on `b` now, and its place in `edges`: an edge the turn left, or the
/// edge that took its place, between the same two faces and through its middle (a closed edge
/// of the chain on the face, a whole circle, split at the new seam and joined again at the old
/// seam's vertex, may be another edge now). Of two pieces joined, one edge runs over both and
/// is given once, at the place of the piece that is left. `None`, and `b` untouched, where no
/// seam was moved.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `reach` that is not finite or not positive, or that is
/// neither one nor one an edge; those of the topology walks, the seam and tangency tests, the
/// length enclosure, [`seam_into_widest_gap`] and [`turn_seam`]. After an error `b` may have a
/// seam moved: the caller works on a copy.
pub fn chain_off_short_seam_pieces(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: &[f64],
) -> Result<Option<Vec<(usize, EdgeId)>>> {
    let faces = short_seam_piece_faces(k, b, edges, reach)?;
    if faces.is_empty() {
        return Ok(None);
    }
    // each chain edge's faces and its middle, for the edge that takes its place
    let mut marks = Vec::with_capacity(edges.len());
    for &e in edges {
        let mut on = edge::faces(b, e, None)?;
        on.sort();
        marks.push((on, middle(k, b, e)?));
    }
    let mut moved = false;
    for f in faces {
        let Some(surface) = b.face(f)?.surface.clone() else {
            continue;
        };
        let turned = if matches!(surface.kind(), SurfaceKind::Cone(_) | SurfaceKind::Torus(_)) {
            turned_about_axis(k, b, f, &surface, edges)?
        } else {
            match widest_gap_middle(k, b, f, edges)? {
                Some(u) => spline_seam_at(k, &surface, u, b.tolerance())?,
                None => None,
            }
        };
        let Some(turned) = turned else {
            continue;
        };
        turn_seam(k, b, f, turned)?;
        moved = true;
    }
    if !moved {
        return Ok(None);
    }
    let now = b.edge_list().to_vec();
    let mut left: Vec<(usize, EdgeId)> = Vec::with_capacity(edges.len());
    let mut gone = Vec::new();
    for (i, &e) in edges.iter().enumerate() {
        if now.contains(&e) {
            left.push((i, e));
        } else {
            gone.push(i);
        }
    }
    for i in gone {
        let Some((on, Some(at))) = marks.get(i) else {
            continue;
        };
        for &x in &now {
            if left.iter().any(|&(_, y)| y == x) {
                continue;
            }
            let mut faces = edge::faces(b, x, None)?;
            faces.sort();
            if faces != *on {
                continue;
            }
            let near = b.tolerance().max(b.edge(x)?.tolerance);
            if crate::query::edge::closest_point(k, b, x, *at)?.is_some_and(|c| c.distance <= near)
            {
                left.push((i, x));
                break;
            }
        }
    }
    left.sort_by_key(|&(i, _)| i);
    Ok(Some(left))
}

/// The point of edge `e` at the middle of its interval; `None` for an edge without curve.
fn middle(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Point3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let interval = b.edge(e)?.interval;
    let t = interval.min() + (interval.max() - interval.min()) / 2.0;
    Ok(Some(curve.evaluate_point(k, t)?))
}

/// The faces of `b` whose seam [`chain_off_short_seam_pieces`] would move off the chain
/// `edges` (`reach` as it takes it): each seam's face at a vertex where the seam cuts off a
/// piece of the chain no longer than the blend reaches, whatever its surface. Empty where there
/// is none; `b` is not edited.
///
/// # Errors
/// As [`chain_off_short_seam_pieces`], but for the turns.
pub fn short_seam_piece_faces(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: &[f64],
) -> Result<Vec<FaceId>> {
    if !(reach.len() == 1 || reach.len() == edges.len()) {
        return Err(SolidError::invalid_input(
            OP,
            "reach neither one nor one an edge",
        ));
    }
    if !reach.iter().all(|r| r.is_finite() && *r > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "reach not finite and positive",
        ));
    }
    let reach_of = |i: usize| reach.get(if reach.len() == 1 { 0 } else { i }).copied();
    let tol_deg = k.tolerances.ang_tol_deg;
    let mut faces: Vec<FaceId> = Vec::new();
    for (i, &e) in edges.iter().enumerate() {
        let Some(&eu) = edge::edgeuses(b, e, None, None)?.first() else {
            continue;
        };
        let (start, end) = edge::start_end_vertices(b, e)?;
        for at in [start, end].into_iter().flatten() {
            let Some(next) = side_edgeuse_across_seam_vertex(k, b, eu, at, tol_deg)? else {
                continue;
            };
            let Some(n) = eu1::edge(b, next)? else {
                continue;
            };
            // two pieces joined are one edge, which takes one size
            let Some(reach) = edges
                .iter()
                .position(|&x| x == n)
                .and_then(reach_of)
                .filter(|r| reach_of(i).is_some_and(|q| q.to_bits() == r.to_bits()))
            else {
                continue;
            };
            if !(no_longer_than(k, b, e, reach)? || no_longer_than(k, b, n, reach)?) {
                continue;
            }
            for x in vertex::edges(b, at, None)? {
                if x == e || x == n {
                    continue;
                }
                let on = edge::faces(b, x, None)?;
                if let [f] = on.as_slice() {
                    if !faces.contains(f) && edge::is_seam(k, b, x)? {
                        faces.push(*f);
                    }
                }
            }
        }
    }
    Ok(faces)
}

const OP: &str = "blend::seam_pieces::chain_off_short_seam_pieces";

/// Whether edge `e` is proved no longer than `limit`; a curve whose length has no enclosure is
/// not.
fn no_longer_than(k: &Kernel, b: &Brep, e: EdgeId, limit: f64) -> Result<bool> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    match curve.proved_length_at_most(k, &b.edge(e)?.interval, limit, LENGTH_PIECES) {
        Ok(at_most) => Ok(at_most == Some(true)),
        Err(SolidError::Unsupported { .. }) => Ok(false),
        Err(x) => Err(x),
    }
}

/// A cone's or a torus's `surface` (that of face `f`) turned about its axis so that its seam is
/// in the middle of the widest gap the chain's arcs on `f` leave about the axis
/// ([`seam_into_widest_gap`], the arcs as its boundary, each there and back; closed edges left
/// out). `None` where the chain has no arc on `f` that is not closed, or its arcs leave no gap.
fn turned_about_axis(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    edges: &[EdgeId],
) -> Result<Option<Surface>> {
    let tol = b.tolerance();
    let mut curves = Vec::new();
    for &e in edges {
        if !edge::faces(b, e, None)?.contains(&f) || edge::is_closed(b, e)? {
            continue;
        }
        curves.push(step_arc(k, b, e, tol)?);
    }
    if curves.is_empty() {
        return Ok(None);
    }
    // each arc there and back: a closed boundary whose window is the arc's own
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
    Ok(placed.u.angle.map(|_| placed.surface))
}

/// The middle of the widest gap, inside `f`'s u domain, that the chain's edges on `f` leave in
/// u: each edge's u is enclosed by its trim curve's certified box. `None` where an edge on `f`
/// has no trim curve or no certified box, or no gap is left.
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
