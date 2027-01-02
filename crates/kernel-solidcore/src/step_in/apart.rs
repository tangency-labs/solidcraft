//! Faces a file writes apart: one object whose faces each have edges of their own, so that nothing
//! in the file says which of them meet. They are sewn as [`crate::stitch`] sews surface bodies, at
//! the accuracy the file gives and no wider: a solid where they close, else one sheet of them.
//!
//! An edge joins two faces. Where more meet at one place (two parts that touch, in one object)
//! nothing says which two belong together, so such faces are never sewn: they stay as the file
//! has them.

use std::collections::{BTreeMap, HashSet};

use solidcore_record::brep::{Brep, Curve, MAX_SHELLS, Surface};
use solidcore_step::p21::Exchange;
use solidcraft_kernel_api::import::{OpenSheet, Opening};

use super::Units;
use super::parallel::{Note, Part, repaired_alone, stitched_at};
use crate::body::Body;

/// How many times as far apart the faces of an object that did not close are tried, only to say that
/// they nearly close: as the reader sews the faces of a refused solid.
const NEARLY: f64 = 10.0;

/// What sewing an object's faces came to.
pub(crate) struct Sewn {
    /// The faces sewn, each of them in it; `None` where they stay as the file has them.
    pub part: Option<Part>,
    /// What there is to say of them, with SMLib's finding first where its check fails the body.
    pub notes: Vec<Note>,
}

/// The one body of `item`'s faces, where the file writes them apart
/// ([`solidcore_step::topology::faces_written_apart`]) and each of them reads; `None` where the item
/// is to be read as the file has it, without more to say.
pub(super) fn part(ex: &Exchange, item: u64, units: Units) -> Option<Sewn> {
    let groups = solidcore_step::topology::faces_written_apart(ex, item)?;
    let _span = solidcraft_profile::span("import", "step.faces_apart").arg("item", format_args!("#{item}"));
    let faces = solidcore_step::topology::read_faces_written_apart(ex, item, units, &solidcraft_smlib::pcurves::SmlibImportTrims).ok()?;
    let alone = |f: &solidcore_step::topology::FaceRead| (f.again == 0).then(|| Body::from_record(f.record.clone().ok()?).ok()).flatten();
    let pieces: Vec<(u64, Body)> = faces.iter().map(|f| Some((f.face, alone(f)?))).collect::<Option<_>>()?;
    let mut sewn = sewn(&pieces, groups, solidcore_step::topology::joining_tolerance(&units))?;
    if let Some(part) = &sewn.part {
        sewn.notes.extend(repaired_alone(&faces, &part.face_origin));
    }
    Some(sewn)
}

/// The one-face surface bodies `pieces` (each with its file face) sewn within `tolerance`, which
/// the file joins into `groups` already; `None` where there is nothing to sew, as of one piece
/// alone.
pub(crate) fn sewn(pieces: &[(u64, Body)], groups: usize, tolerance: f64) -> Option<Sewn> {
    let apart = |why: Option<String>| Some(Sewn { part: None, notes: why.map(Note::Open).into_iter().collect() });
    if pieces.len() < 2 {
        return None;
    }
    let count = pieces.len();
    let nearly = || {
        matches!(joined(pieces, NEARLY * tolerance), Ok((part, None, _)) if part.closed)
            .then(|| format!("imported as an open body: its {count} faces do not meet within {tolerance} mm, as the file says they do"))
    };
    // More faces apart than a body may have shells: joined is the one way to have them at all.
    let only_joined = count > MAX_SHELLS;
    let (part, crowded, fails) = match joined(pieces, tolerance) {
        Ok(joined) => joined,
        Err(why) => return apart(nearly().or_else(|| Some(format!("imported as an open body: its {count} faces could not be joined: {why}")))),
    };
    if let Some(crowded) = crowded.filter(|_| !only_joined) {
        // Bodies that touch, with no other edge open: the file's faces are no surface. A sheet that
        // branches is one.
        let touching = part.body.open_edge_count().is_ok_and(|open| open <= crowded);
        return apart(
            touching.then(|| format!("imported as an open body: more than two of its {count} faces meet at one edge, so they were left apart")),
        );
    }
    if part.closed {
        return Some(Sewn { part: Some(part), notes: fails.into_iter().collect() });
    }
    let sheets = open_sheets(part.body.record());
    if sheets.len() >= groups && !only_joined {
        // No two of the file's groups meet: it is as good as the file has it, in the file's order.
        return apart(nearly());
    }
    let unfinished = sheets.iter().any(OpenSheet::is_unfinished);
    let (why, nearly) = match unfinished.then(|| format!("imported as an open body: its {count} faces leave an opening")) {
        None => (nearly(), true),
        why => (why, false),
    };
    // Faces that miss each other by more than the file says are joined in some places only, which
    // is no better than apart: what joins them all is for the person to say.
    if (fails.is_some() || (nearly && why.is_some())) && !only_joined {
        return apart(why);
    }
    Some(Sewn { part: Some(part), notes: why.map(Note::Open).into_iter().chain(fails).collect() })
}

/// `pieces` sewn within `tolerance` with each of them in the result, how many of its edges lie where
/// two others of them meet already (`None` for none), and the note of SMLib's check where that fails
/// the result.
fn joined(pieces: &[(u64, Body)], tolerance: f64) -> Result<(Part, Option<usize>, Option<Note>), String> {
    let (part, fails) = stitched_at(pieces, pieces.len(), None, tolerance).map_err(|e| e.to_string())?;
    let kept: HashSet<u64> = part.face_origin.iter().copied().collect();
    if part.face_origin.len() != pieces.len() || pieces.iter().any(|(face, _)| !kept.contains(face)) {
        return Err("joining them would lose some".into());
    }
    let crowded = part.body.edges_on_shared_edges(tolerance).map_err(|e| e.to_string())?.len();
    Ok((part, (crowded > 0).then_some(crowded), fails))
}

/// How many groups the faces of `record` fall into by the edges two of them share.
pub(crate) fn groups(record: &Brep) -> usize {
    let mut faces = Groups::by_edges(record);
    (0..record.faces.len()).filter(|f| faces.of(*f) == *f).count()
}

/// The sheets of `record`, each the faces joined by edges two of them share, with the openings in
/// each: its edges of one use, chained at their vertices.
fn open_sheets(record: &Brep) -> Vec<OpenSheet> {
    let mut faces = Groups::by_edges(record);
    let mut corners = Groups::new(record.vertices.len());
    let (mut edges, mut open): (BTreeMap<usize, Vec<usize>>, BTreeMap<(usize, usize), Vec<usize>>) = Default::default();
    for (e, edge) in record.edges.iter().enumerate() {
        let Some(first) = edge.uses.first() else { continue };
        edges.entry(faces.of(first.face as usize)).or_default().push(e);
        if edge.uses.len() == 1 {
            corners.join(edge.vertices[0] as usize, edge.vertices[1] as usize);
        }
    }
    for (e, edge) in record.edges.iter().enumerate() {
        let [only] = edge.uses.as_slice() else { continue };
        open.entry((faces.of(only.face as usize), corners.of(edge.vertices[0] as usize))).or_default().push(e);
    }
    let mut counts: BTreeMap<usize, (usize, bool)> = BTreeMap::new();
    for (f, face) in record.faces.iter().enumerate() {
        let (count, flat) = counts.entry(faces.of(f)).or_insert((0, true));
        *count += 1;
        *flat &= matches!(face.surface, Surface::Plane { .. } | Surface::PlaneThrough { .. });
    }
    let sheet = |(group, edges): (usize, Vec<usize>)| {
        let (faces, planes) = counts.get(&group).copied().unwrap_or((0, false));
        let openings = open.range((group, 0)..=(group, usize::MAX));
        OpenSheet {
            faces,
            flat: planes && in_one_plane(record, &edges),
            size: size_of(record, &edges),
            openings: openings.map(|(_, edges)| Opening { flat: in_one_plane(record, edges), size: size_of(record, edges) }).collect(),
        }
    };
    edges.into_iter().map(sheet).collect()
}

/// Whether the curves of `edges` are proved to lie in one plane.
fn in_one_plane(record: &Brep, edges: &[usize]) -> bool {
    let curves: Vec<Curve> = edges.iter().filter_map(|e| Some(record.edges.get(*e)?.parameters().clone())).collect();
    solidcore_ops::curve_plane::plane_of(&curves).is_ok_and(|p| p.is_some())
}

/// How far `edges` reach along x, y and z, by points along them.
fn size_of(record: &Brep, edges: &[usize]) -> [f64; 3] {
    let points = edges.iter().filter_map(|e| u32::try_from(*e).ok()).flat_map(|e| crate::repair::points(record, e, 8));
    points.collect::<solidcraft_geom::Aabb3>().size().into()
}

/// Numbers joined into groups.
struct Groups(Vec<usize>);

impl Groups {
    fn new(count: usize) -> Self {
        Groups((0..count).collect())
    }

    /// The faces of `record`, those that share an edge in one group.
    fn by_edges(record: &Brep) -> Self {
        let mut faces = Groups::new(record.faces.len());
        for edge in &record.edges {
            if let Some((first, rest)) = edge.uses.split_first() {
                rest.iter().for_each(|u| faces.join(first.face as usize, u.face as usize));
            }
        }
        faces
    }

    /// The group `at` is in, by its lowest number. Each step points a number one further up, so the
    /// next walk from it is half as long.
    fn of(&mut self, mut at: usize) -> usize {
        while let Some(&up) = self.0.get(at).filter(|up| **up != at) {
            let above = self.0.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.0.get_mut(at) {
                *slot = above;
            }
            at = above;
        }
        at
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        if let Some(slot) = self.0.get_mut(a.max(b)) {
            *slot = a.min(b);
        }
    }
}
