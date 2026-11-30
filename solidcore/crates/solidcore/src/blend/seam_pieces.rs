//! (not upstream) A blend's chain taken off the seam of a closed B-spline face where the seam's
//! vertex cuts off a piece of the chain shorter than the blend reaches.
//!
//! Upstream: none (SolidCraft #19691). A seam is the surface's parameterisation, not a feature
//! of the body (#2864). The session blends a chain across a seam's vertex with two solvers
//! joined there. Where the seam cuts a piece off the chain shorter than the blend's sizes (a
//! notch cut 0.0001 mm past the seam of an extruded spline outline leaves a 0.0001 mm piece of
//! the rim between the seam and the notch), the piece's blend cannot hold a corner: the corner
//! at the piece's other end mitres the next blend against the blend past the seam, which the
//! piece's solver does not reach, and its rails run on past both its ends. The rim is one curve
//! there, which only the seam splits.
//!
//! | Rust                            | What                                                   |
//! |---------------------------------|--------------------------------------------------------|
//! | [`chain_off_short_seam_pieces`] | each such face's seam moved into the widest gap the chain leaves on it, the pieces joined |
//!
//! **The face and its seam.** The seam's face is closed in u, a B-spline surface G1 across its
//! seam. Its seam is moved into the middle of the widest gap the chain's edges on it leave in u
//! (their trim curves' certified boxes), by [`spline_seam_in_gap`] and [`turn_seam`]: the face
//! keeps its point set, its id and its attributes, and the pieces the old seam split are one
//! edge again ([`turn_seam`] joins them where they meet G1 between the same faces). The
//! Roll-over's second pass does the same for its cylinders
//! ([`crate::blend::blend_corner::rollover::chain_off_seams`], #19505). The seam is not put back
//! after the blend: put back, it would split the blend's rail on the face at the old seam's
//! line, as close to the corner as the piece was.
//!
//! **Which pieces.** A chain edge that ends at a seam's vertex where the chain runs on into its
//! next piece across the seam ([`side_edgeuse_across_seam_vertex`]: the only other edge there
//! is the seam, the two pieces G1 between the same two faces), one of the two pieces proved no
//! longer than `reach`
//! ([`Curve::proved_length_at_most`](crate::curve::curve::Curve::proved_length_at_most)). A
//! chain whose pieces at a seam are all longer is blended as before: the Join at the seam
//! holds.
//!
//! Deviations: not a port. No recursion.

use crate::blend::blend_corner::end::side_edgeuse_across_seam_vertex;
use crate::blend::chain_seams::spline_seam_in_gap;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::topology::brep::seam_turn::turn_seam;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId};

/// The most halvings a piece's certified length takes
/// ([`Curve::proved_length_at_most`](crate::curve::curve::Curve::proved_length_at_most)).
const LENGTH_PIECES: usize = 256;

/// The chain `edges` of a blend that reaches `reach` (its largest size) taken off the seams of
/// closed B-spline faces where a seam's vertex cuts off a piece of the chain no longer than
/// `reach` (module docs), in `b`. `Some` with the places in `edges` of the edges still on `b`
/// where a seam was moved (of two pieces joined, the longer edge stays and runs over both);
/// `None`, and `b` untouched, where none was.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `reach` that is not finite or not positive; those of the
/// topology walks, the seam and tangency tests, the length enclosure and [`turn_seam`]. After an
/// error `b` may have a seam moved: the caller works on a copy.
pub fn chain_off_short_seam_pieces(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: f64,
) -> Result<Option<Vec<usize>>> {
    if !(reach.is_finite() && reach > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "reach not finite and positive",
        ));
    }
    let tol_deg = k.tolerances.ang_tol_deg;
    let mut faces: Vec<FaceId> = Vec::new();
    for &e in edges {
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
            if !edges.contains(&n)
                || !(no_longer_than(k, b, e, reach)? || no_longer_than(k, b, n, reach)?)
            {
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
    let mut moved = false;
    for f in faces {
        let Some(turned) = spline_seam_in_gap(k, b, f, edges, false)? else {
            continue;
        };
        turn_seam(k, b, f, turned)?;
        moved = true;
    }
    if !moved {
        return Ok(None);
    }
    let now = b.edge_list();
    Ok(Some(
        edges
            .iter()
            .enumerate()
            .filter(|(_, e)| now.contains(e))
            .map(|(i, _)| i)
            .collect(),
    ))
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
