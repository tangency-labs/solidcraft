//! Not upstream (solidcraft#40915): the parts of an opened flat end that were not opened.
//!
//! Two bars that start at one point and still overlap at their far ends each pass through the
//! other's flat end. Each end is then two flat faces on one plane that meet only at two corners:
//! the bar's own end, and a small piece over the overlap that stands on the other bar's end. A
//! shell opened at the two large faces alone would have to leave a lid over the overlap.
//!
//! [`rest_of_flat_ends`] finds such pieces, and says where no lid can be made. A piece and the
//! closed faces joined to it by edges that stand on open faces alone meet the other walls at
//! corners only. Where they rise above an open face by no more than the wall, each flat piece's
//! inset lies past that open face, so the wall holds nothing under the piece: it would be left
//! standing on nothing, as a thin feature on an open face is (`thin_features`).
//!
//! Deviations: none (no upstream counterpart).

use std::collections::BTreeSet;

use crate::error::Result;
use crate::kernel::Kernel;
use crate::offset::offset_executive::consumed::{plane, Plane};
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1::faces;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};

/// The parts of a shell's opened flat ends that are not open ([`rest_of_flat_ends`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlatEndRest {
    /// The flat faces, none of them open, that lie on the plane of an open face, face the same
    /// way and meet it, or another of these, at corners only. In the body's order.
    pub faces: Vec<FaceId>,
    /// Whether the wall can hold no lid over any of them (module docs).
    pub no_lid: bool,
}

/// A flat face with what bounds it.
struct Part {
    plane: Plane,
    edges: BTreeSet<EdgeId>,
    corners: BTreeSet<VertexId>,
}

impl Part {
    fn of(b: &Brep, f: FaceId) -> Result<Option<Self>> {
        let Some(plane) = plane(b, f)? else {
            return Ok(None);
        };
        let edges: BTreeSet<_> = face_edges(b, f)?.into_iter().collect();
        let corners = corners(b, &edges)?;
        Ok(Some(Self {
            plane,
            edges,
            corners,
        }))
    }
}

/// The vertices at the ends of `edges`.
fn corners(b: &Brep, edges: &BTreeSet<EdgeId>) -> Result<BTreeSet<VertexId>> {
    let mut out = BTreeSet::new();
    for &e in edges {
        let (start, end) = edge::start_end_vertices(b, e)?;
        out.extend(start.into_iter().chain(end));
    }
    Ok(out)
}

/// The least and the greatest height of `edges` over `on`, along its normal; `None` without an
/// edge, or for one without a curve.
fn heights(k: &Kernel, b: &Brep, edges: &BTreeSet<EdgeId>, on: Plane) -> Result<Option<[f64; 2]>> {
    let mut span: Option<[f64; 2]> = None;
    for &e in edges {
        let e = b.edge(e)?;
        let Some(curve) = e.curve.as_ref() else {
            return Ok(None);
        };
        let ends = curve.directional_ends(k, &e.interval, on.normal)?;
        let [lo, hi] = ends.map(|p| on.normal.dot(p - on.origin));
        span = Some(span.map_or([lo, hi], |[l, h]| [l.min(lo), h.max(hi)]));
    }
    Ok(span)
}

/// The parts of the flat ends `open` opens of `b` that are not open themselves, and whether an
/// inward shell of `wall` can hold no lid over them (module docs).
///
/// A piece that shares an edge with an open face on its plane is none: the two are one flat face
/// cut on purpose. Two faces lie on one plane where the outlines of both are within the body's
/// tolerance of it.
///
/// # Errors
///
/// Those of the topology's reads and of the edges' extremes along a normal.
pub fn rest_of_flat_ends(k: &Kernel, b: &Brep, open: &[FaceId], wall: f64) -> Result<FlatEndRest> {
    let tol = b.tolerance();
    let level = |f: &Part, on: Plane| -> Result<bool> {
        Ok(f.plane.normal.dot(on.normal) > 0.0
            && heights(k, b, &f.edges, on)?.is_some_and(|[lo, hi]| -tol <= lo && hi <= tol))
    };
    let mut opened = Vec::new();
    for &f in open {
        opened.extend(Part::of(b, f)?);
    }
    let mut found: Vec<(FaceId, Part)> = Vec::new();
    if opened.is_empty() {
        return Ok(FlatEndRest::default());
    }
    let mut left = Vec::new();
    for f in faces(b, None)? {
        if open.contains(&f) {
            continue;
        }
        let Some(part) = Part::of(b, f)? else {
            continue;
        };
        let mut apart = true;
        for o in &opened {
            if !o.edges.is_disjoint(&part.edges) && level(&part, o.plane)? {
                apart = false;
                break;
            }
        }
        if apart {
            left.push((f, part));
        }
    }
    // each piece found can have a further one at its own corners
    loop {
        let before = found.len();
        let mut apart = Vec::new();
        for (f, part) in left {
            let mut joined = false;
            for on in opened.iter().chain(found.iter().map(|(_, p)| p)) {
                if !on.corners.is_disjoint(&part.corners) && level(&part, on.plane)? {
                    joined = true;
                    break;
                }
            }
            if joined {
                found.push((f, part));
            } else {
                apart.push((f, part));
            }
        }
        left = apart;
        if found.len() == before {
            break;
        }
    }
    let no_lid = !found.is_empty() && no_lid(k, b, open, &opened, &found, wall)?;
    let mut faces: Vec<FaceId> = found.into_iter().map(|(f, _)| f).collect();
    faces.sort_unstable();
    Ok(FlatEndRest { faces, no_lid })
}

/// Whether a wall of `wall` holds no lid over the pieces `found` (module docs): they and every
/// closed face joined to them across edges are flat or ruled, so their outlines bound their
/// heights, and each rises from an open face `opened` it touches, but does not lie on, by at most
/// what an inset of `wall` takes off every piece's height over that face.
fn no_lid(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    opened: &[Part],
    found: &[(FaceId, Part)],
    wall: f64,
) -> Result<bool> {
    let tol = b.tolerance();
    let mut standing: Vec<FaceId> = found.iter().map(|(f, _)| *f).collect();
    let mut at = 0;
    while let Some(&f) = standing.get(at) {
        at += 1;
        // a cylinder is a cone of no slope
        let ruled = b
            .face(f)?
            .surface
            .as_ref()
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_) | SurfaceKind::Cone(_)));
        if !ruled {
            return Ok(false);
        }
        let edges = face_edges(b, f)?.into_iter().collect();
        let touches = corners(b, &edges)?;
        let mut low = false;
        for on in opened {
            if on.corners.is_disjoint(&touches) {
                continue;
            }
            let Some([lo, hi]) = heights(k, b, &edges, on.plane)? else {
                return Ok(false);
            };
            let taken = found
                .iter()
                .map(|(_, p)| p.plane.normal.dot(on.plane.normal))
                .fold(1.0, f64::min)
                * wall;
            if -tol <= lo && tol < hi && hi <= taken {
                low = true;
                break;
            }
        }
        if !low {
            return Ok(false);
        }
        for e in edges {
            for g in edge::faces(b, e, None)? {
                if !open.contains(&g) && !standing.contains(&g) {
                    standing.push(g);
                }
            }
        }
    }
    Ok(true)
}
