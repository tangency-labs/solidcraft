//! How smoothly the patches of a fitted Form meet (#23996): its seams sorted by kind, each kind
//! with the largest normal angle (G1) and curvature jump (G2) along its seams.
//!
//! The numbers are solidcore's ([`crate::kernel::Body::seam_extremes`]); this module only sorts
//! the seams. The kinds come from the body's topology and the cage, never from geometry: a star
//! point is a vertex where other than four seams meet (more than three on an open boundary,
//! where three is the regular count), and a crease is a seam between two cage faces whose shared
//! cage edges are all creased. A sharp cage point (a vertex crease) is not told apart: its seams
//! keep the kind their vertices give.
use super::Definition;
use crate::{DocError, Result};
use solidcraft_geom::CollectBTree as _;
use solidcraft_geom::SliceSort as _;
use std::collections::BTreeSet;

/// Stations along each seam, its ends included, so a seam's star-point end is one of them.
pub const STATIONS: usize = crate::kernel::DEFAULT_SAMPLES;

/// Which kind of seam ([`seam_continuity`]), in the order the report lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SeamKind {
    /// Neither face touches a star point.
    Regular,
    /// A face of it touches a star point, but the seam does not end at one.
    BesideStarPoint,
    /// The seam ends at a star point.
    EndingAtStarPoint,
    /// Between two cage faces whose shared edges are all creased: sharp by design, never flagged.
    Crease,
}

impl SeamKind {
    const ALL: [SeamKind; 4] = [SeamKind::Regular, SeamKind::BesideStarPoint, SeamKind::EndingAtStarPoint, SeamKind::Crease];
}

/// One kind's seams ([`seam_continuity`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SeamKindContinuity {
    pub kind: SeamKind,
    /// Seams of this kind that measured.
    pub seams: usize,
    /// The largest angle between the faces' normals over those seams, degrees.
    pub max_normal_angle_deg: f64,
    /// The largest curvature jump over those seams, 1/mm.
    pub max_curvature_jump_per_mm: f64,
    /// Seams past [`thresholds`]: at a station, or proved by the kernel to kink past the angle
    /// somewhere along the seam. Always 0 for creases.
    pub over_threshold: usize,
    /// Seams of this kind of which no station measured.
    pub unmeasured: usize,
}

/// The normal angle (degrees) and curvature jump (1/mm) past which a seam is flagged: Inspect
/// Continuity's defaults, one degree and 1/100 mm, which [`crate::kernel::Body::seam_extremes`]
/// judges the seams against.
pub fn thresholds() -> (f64, f64) {
    let defaults = crate::kernel::ContinuityTolerances::default();
    (defaults.angle_deg, defaults.curvature_per_mm)
}

/// The seams between two faces of `body`, the fitted Form of `definition`, one entry per kind
/// that has any, in [`SeamKind`] order. `patch_roots` names each face's cage face, in record
/// order; without it no seam is a crease.
pub fn seam_continuity(definition: &Definition, body: &crate::kernel::Body, patch_roots: Option<&[usize]>) -> Result<Vec<SeamKindContinuity>> {
    let kinds = seam_kinds(definition, body, patch_roots)?;
    let measured = body.seam_extremes(STATIONS)?;
    let mut rows: Vec<SeamKindContinuity> = SeamKind::ALL
        .into_iter()
        .map(|kind| SeamKindContinuity {
            kind,
            seams: 0,
            max_normal_angle_deg: 0.0,
            max_curvature_jump_per_mm: 0.0,
            over_threshold: 0,
            unmeasured: 0,
        })
        .collect();
    let kind_of = |edge: usize| kinds.get(edge).copied().flatten();
    for seam in &measured.seams {
        let Some(row) = kind_of(seam.edge).and_then(|kind| rows.iter_mut().find(|row| row.kind == kind)) else { continue };
        row.seams += 1;
        row.max_normal_angle_deg = row.max_normal_angle_deg.max(seam.normal_angle_deg);
        row.max_curvature_jump_per_mm = row.max_curvature_jump_per_mm.max(seam.curvature_jump_per_mm);
        // solidcore's verdicts at the thresholds: a value that is not a number fails them too.
        if row.kind != SeamKind::Crease && (!seam.smooth_at_stations || seam.kink_proved) {
            row.over_threshold += 1;
        }
    }
    for &edge in &measured.unmeasured {
        if let Some(row) = kind_of(edge).and_then(|kind| rows.iter_mut().find(|row| row.kind == kind)) {
            row.unmeasured += 1;
        }
    }
    rows.retain(|row| row.seams + row.unmeasured > 0);
    Ok(rows)
}

/// Each record edge's kind; `None` for an edge that is not a seam between two faces.
fn seam_kinds(definition: &Definition, body: &crate::kernel::Body, patch_roots: Option<&[usize]>) -> Result<Vec<Option<SeamKind>>> {
    let topology = body.topology();
    let ends: Vec<[u32; 2]> = (0..topology.edge_count()).map(|e| topology.edge_vertices(e).unwrap_or_default()).collect();
    let faces: Vec<Vec<u32>> = (0..topology.edge_count())
        .map(|e| {
            let mut faces: Vec<u32> = topology.edge_uses(e).into_iter().flatten().map(|u| u.face).collect();
            faces.sort_erased();
            faces.dedup();
            faces
        })
        .collect();
    // Per vertex: the edges that meet there, and whether one of them is on an open boundary.
    let mut meets = vec![(0_usize, false); topology.vertex_count()];
    for (&[start, end], faces) in ends.iter().zip(&faces) {
        for vertex in if start == end { vec![start] } else { vec![start, end] } {
            if let Some(meet) = meets.get_mut(vertex as usize) {
                meet.0 += 1;
                meet.1 |= faces.len() < 2;
            }
        }
    }
    let star = |vertex: u32| meets.get(vertex as usize).is_some_and(|&(edges, boundary)| if boundary { edges > 3 } else { edges != 4 });
    let mut star_face = vec![false; topology.face_count()];
    for (vertices, faces) in ends.iter().zip(&faces) {
        if vertices.iter().any(|&v| star(v)) {
            for &face in faces {
                if let Some(slot) = star_face.get_mut(face as usize) {
                    *slot = true;
                }
            }
        }
    }
    let creased = creased_face_pairs(definition, patch_roots)?;
    Ok(ends
        .iter()
        .zip(&faces)
        .map(|(vertices, faces)| {
            let &[a, b] = faces.as_slice() else { return None };
            let root = |face: u32| patch_roots.and_then(|roots| roots.get(face as usize)).copied();
            let on_crease = matches!((root(a), root(b)), (Some(ra), Some(rb)) if creased.contains(&(ra.min(rb), ra.max(rb))));
            Some(if on_crease {
                SeamKind::Crease
            } else if vertices.iter().any(|&v| star(v)) {
                SeamKind::EndingAtStarPoint
            } else if [a, b].iter().any(|&f| star_face.get(f as usize).copied().unwrap_or(false)) {
                SeamKind::BesideStarPoint
            } else {
                SeamKind::Regular
            })
        })
        .collect())
}

/// The pairs of cage faces (by their patch-root index, smaller first) whose shared cage edges
/// are all creased. A hierarchical Form's roots are its layout's faces, as Finish names them.
/// Two faces may share more than one edge (Dissolve Edge can leave them so); their seams are not
/// told apart by edge, so a pair that shares a creased and an uncreased edge is not a crease:
/// all its seams are judged, and a kink on the uncreased edge is reported, not hidden.
fn creased_face_pairs(definition: &Definition, patch_roots: Option<&[usize]>) -> Result<BTreeSet<(usize, usize)>> {
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let creases: BTreeSet<(usize, usize)> =
        definition.cage.edge_creases.iter().filter(|c| c.sharpness > 0.0).map(|c| key(c.edge[0], c.edge[1])).collect_btree_set();
    if creases.is_empty() || patch_roots.is_none() {
        return Ok(BTreeSet::new());
    }
    let layout = definition.hierarchy.as_ref().map(|h| h.layout()).transpose().map_err(|e| DocError::Invalid(e.to_string()))?;
    let cage_faces = layout.as_ref().map_or(&definition.cage.faces, |layout| &layout.faces);
    // A hierarchical layout's edge runs along a path of cage edges; it is creased where one is.
    let mut creased: BTreeSet<(usize, usize)> = creases.clone();
    if let Some(layout) = &layout {
        for ([a, b], path) in &layout.paths {
            if path.windows(2).any(|step| matches!(step, &[x, y] if creases.contains(&key(x, y)))) {
                creased.insert(key(*a, *b));
            }
        }
    }
    // Each edge of the faces to the faces that hold it.
    let mut holders: std::collections::BTreeMap<(usize, usize), Vec<usize>> = std::collections::BTreeMap::new();
    for (index, face) in cage_faces.iter().enumerate() {
        for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)).take(face.len()) {
            holders.entry(key(a, b)).or_default().push(index);
        }
    }
    let (mut pairs, mut smooth) = (BTreeSet::new(), BTreeSet::new());
    for (edge, faces) in &holders {
        let into = if creased.contains(edge) { &mut pairs } else { &mut smooth };
        for (i, &a) in faces.iter().enumerate() {
            for &b in faces.iter().skip(i + 1) {
                into.insert(key(a, b));
            }
        }
    }
    Ok(pairs.difference(&smooth).copied().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_feature_forms::{EdgeCrease, primitives::Parameters};

    /// A Form of the 2×2 flat sheet's points with `faces` and these cage edges creased.
    fn sheet(faces: Vec<Vec<usize>>, creased: &[[usize; 2]]) -> Definition {
        let parameters = Parameters { kind: "plane".into(), dimensions: [40.0; 3], segments: [2, 2, 1], ..Default::default() };
        let mut cage = parameters.build().unwrap();
        assert_eq!(cage.points.len(), 9);
        cage.faces = faces;
        cage.edge_creases = creased.iter().map(|&edge| EdgeCrease { edge, sharpness: 10.0 }).collect();
        Definition {
            placement: Default::default(),
            cage,
            parameters,
            symmetry: None,
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        }
    }

    #[test]
    fn two_cage_faces_are_a_crease_only_where_every_edge_they_share_is_creased() {
        // The 2×2 grid's four quads: a crease on edge 4–5 is the one between quads 1 and 3.
        let grid = vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4], vec![3, 4, 7, 6], vec![4, 5, 8, 7]];
        let pairs = creased_face_pairs(&sheet(grid, &[[4, 5]]), Some(&[0, 1, 2, 3])).unwrap();
        assert_eq!(pairs.into_iter().collect::<Vec<_>>(), [(1, 3)]);
        // Dissolve Edge on 1–4 and then 3–4 leaves an 8-gon and quad 4-5-8-7, which share edges
        // 4–5 and 4–7 (CodeRabbit on #24047). Their seams cannot be told apart by the faces, so
        // with only 4–5 creased the pair is not a crease and its seams are judged: a kink on 4–7
        // is reported rather than hidden.
        let dissolved = vec![vec![0, 1, 2, 5, 4, 7, 6, 3], vec![4, 5, 8, 7]];
        assert!(creased_face_pairs(&sheet(dissolved.clone(), &[[4, 5]]), Some(&[0, 1])).unwrap().is_empty());
        let both = creased_face_pairs(&sheet(dissolved, &[[4, 5], [7, 4]]), Some(&[0, 1])).unwrap();
        assert_eq!(both.into_iter().collect::<Vec<_>>(), [(0, 1)]);
    }
}
