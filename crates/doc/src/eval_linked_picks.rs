//! The edges or faces of a feature that follows a named selection (`Feature::pick_selection`,
//! #40203): which kinds can follow one, and what the evaluation does with those that are gone.

use super::*;

/// What a kind of feature takes from a named selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkablePicks {
    Edges,
    Faces,
}

impl FeatureKind {
    /// What this feature can take from a named selection, with the points it has now and the body
    /// they are on. `None` for a kind whose picks are no list of edges or faces of one body.
    pub fn linkable_picks(&self) -> Option<(LinkablePicks, Vec<Vec3>, Option<&str>)> {
        match self {
            FeatureKind::Fillet { edges, body, .. }
            | FeatureKind::Chamfer { edges, body, .. }
            | FeatureKind::Dogbone { edges, body, .. }
            | FeatureKind::Patch { edges, body, sketch: None, .. } => Some((LinkablePicks::Edges, crate::plain(edges), body.as_deref())),
            FeatureKind::SurfaceExtend { edges, body, .. } => Some((LinkablePicks::Edges, crate::plain(edges), Some(body.as_ref()))),
            FeatureKind::Shell { faces, body, .. }
            | FeatureKind::Draft { faces, body, .. }
            | FeatureKind::OffsetFace { faces, body, .. }
            | FeatureKind::DeleteFace { faces, body, .. }
            | FeatureKind::ReplaceFace { faces, body, .. }
            | FeatureKind::SurfaceOffset { faces, body, .. } => Some((LinkablePicks::Faces, crate::plain(faces), body.as_deref())),
            FeatureKind::SplitFace { faces, body, face_bodies, .. } if face_bodies.is_empty() => {
                Some((LinkablePicks::Faces, crate::plain(faces), body.as_deref()))
            }
            _ => None,
        }
    }

    /// Give a feature that can follow a named selection these edges or faces of `on`.
    pub fn set_linkable_picks(&mut self, on: &str, points: &[Vec3]) {
        match self {
            FeatureKind::Fillet { edges, body, .. }
            | FeatureKind::Chamfer { edges, body, .. }
            | FeatureKind::Dogbone { edges, body, .. }
            | FeatureKind::Patch { edges, body, .. } => {
                *edges = points.iter().copied().map(crate::Position).collect();
                *body = Some(on.into());
            }
            FeatureKind::SurfaceExtend { edges, body, .. } => {
                *edges = points.iter().copied().map(crate::Position).collect();
                *body = on.into();
            }
            FeatureKind::Shell { faces, body, .. }
            | FeatureKind::Draft { faces, body, .. }
            | FeatureKind::OffsetFace { faces, body, .. }
            | FeatureKind::DeleteFace { faces, body, .. }
            | FeatureKind::ReplaceFace { faces, body, .. }
            | FeatureKind::SurfaceOffset { faces, body, .. }
            | FeatureKind::SplitFace { faces, body, .. } => {
                *faces = points.iter().copied().map(crate::FacePick).collect();
                *body = Some(on.into());
            }
            _ => {}
        }
    }

    /// The list of faces a feature takes from a named selection: the first of its face points.
    fn linkable_faces_mut(&mut self) -> Option<&mut Vec<crate::FacePick>> {
        match self {
            FeatureKind::Shell { faces, .. }
            | FeatureKind::Draft { faces, .. }
            | FeatureKind::OffsetFace { faces, .. }
            | FeatureKind::DeleteFace { faces, .. }
            | FeatureKind::ReplaceFace { faces, .. }
            | FeatureKind::SurfaceOffset { faces, .. }
            | FeatureKind::SplitFace { faces, .. } => Some(faces),
            _ => None,
        }
    }
}

/// Feature `f`, which takes its edges from a named selection, with those that `st`, the model
/// before it, still has, and the warning that says how many it hasn't. `None` when it has them
/// all, so the feature builds as it is.
pub(super) fn without_lost(doc: &Document, st: &ModelState, f: &Feature) -> Result<Option<(Feature, String)>> {
    if f.pick_selection.is_none() {
        return Ok(None);
    }
    let lost = lost_edges(doc, st, f)?;
    if lost.is_empty() {
        return Ok(None);
    }
    refuse_later(doc, f, &lost, &f.edge_names, "an edge")?;
    let Some((kept, count)) = without(f, &lost) else { return Ok(None) };
    Ok(Some((kept, warning(lost.len(), count, ["edge", "edges"]))))
}

/// Feature `f`, which takes its faces from a named selection, without those `finds` can't find, and
/// the warning that says how many. `None` when it follows none, or finds them all.
pub(super) fn without_lost_faces(doc: &Document, f: &Feature, finds: impl Fn(&Feature) -> bool) -> Result<Option<(Feature, String)>> {
    let lost = lost_faces(f, finds);
    if lost.is_empty() {
        return Ok(None);
    }
    refuse_later(doc, f, &lost, &f.face_names, "a face")?;
    let Some((mut kept, count)) = without(f, &lost) else { return Ok(None) };
    // Its other face points are found as before, and it still follows the selection: with none of
    // its faces left it changes nothing ([`nothing_left`]).
    kept.pick_selection.clone_from(&f.pick_selection);
    Ok(Some((kept, warning(lost.len(), count, ["face", "faces"]))))
}

/// The faces of `f`'s named selection that `finds` can't find, each asked for alone.
fn lost_faces(f: &Feature, finds: impl Fn(&Feature) -> bool) -> Vec<usize> {
    let Some((LinkablePicks::Faces, faces, _)) = f.pick_selection.as_ref().and_then(|_| f.kind.linkable_picks()) else { return Vec::new() };
    let found = |i: &usize| {
        let Some((at, name)) = faces.get(*i).zip(f.face_names.get(*i)) else { return true };
        let mut one = f.clone();
        if let Some(faces) = one.kind.linkable_faces_mut() {
            *faces = vec![crate::FacePick(*at)];
        }
        one.face_names = vec![name.clone()];
        finds(&one)
    };
    (0..faces.len()).filter(|i| !found(i)).collect()
}

/// A pick that is gone but made by feature `f` itself or by one after it is not lost: the feature
/// is before it, and says so.
fn refuse_later(doc: &Document, f: &Feature, lost: &[usize], names: &[String], what: &str) -> Result<()> {
    let place = doc.feature_index(f.id).unwrap_or(doc.features.len());
    match lost.iter().filter_map(|i| names.get(*i)).find_map(|name| later_maker(doc, place, name)) {
        Some(maker) => Err(DocError::Invalid(format!(
            "{what} of its named selection is made by `{}`, which is not before this feature in the timeline",
            maker.name
        ))),
        None => Ok(()),
    }
}

fn warning(lost: usize, count: usize, [one, many]: [&str; 2]) -> String {
    let words = if count == 1 { one } else { many };
    if lost == count {
        format!("none of the {count} {words} in its named selection exists any more, so nothing is changed")
    } else {
        format!("{lost} of the {count} {words} in its named selection no longer exist and were skipped")
    }
}

/// Whether `f`, which can take its edges from a named selection, has picked faces to work on too.
fn works_on_faces(f: &Feature) -> bool {
    matches!(&f.kind, FeatureKind::Fillet { faces, .. } | FeatureKind::Dogbone { faces, .. } if !faces.is_empty())
}

/// Whether `f` follows a named selection none of whose edges or faces it has now, and has nothing
/// else to work on: it changes nothing until one comes back.
pub(super) fn nothing_left(f: &Feature) -> bool {
    !works_on_faces(f) && f.kind.linkable_picks().is_some_and(|(_, points, _)| points.is_empty())
}

/// The edges of linked feature `f` (indices into its `edges`) that are not in `st`: every one where
/// their body is gone, or where none is left because their makers are suppressed.
fn lost_edges(doc: &Document, st: &ModelState, f: &Feature) -> Result<Vec<usize>> {
    let lost = match &f.kind {
        FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } | FeatureKind::Dogbone { edges, body, .. } => {
            resolve_saved_picks(doc, st, f, edges, body).map(|(lost, found)| {
                let none = !works_on_faces(f) && found.iter().all(|(_, points)| points.is_empty());
                if none { (0..edges.len()).collect() } else { lost }
            })
        }
        FeatureKind::Patch { edges, .. } | FeatureKind::SurfaceExtend { edges, .. } => lost_surface_picks(doc, st, f, edges),
        _ => Ok(Vec::new()),
    };
    match (lost, f.kind.linkable_picks()) {
        (Err(DocError::Unknown(_)), Some((_, edges, Some(body)))) if st.body(body).is_none() => Ok((0..edges.len()).collect()),
        (lost, _) => lost,
    }
}

/// Feature `f` without its link to a named selection, building what it built with it: its picks
/// are normal ones, without those `st`, the model before it, no longer has. One that has none of
/// them keeps them under a link to no selection (an empty name): it goes on changing nothing, with
/// the warning, until other picks are made or one comes back.
pub fn without_link(doc: &Document, st: &ModelState, f: &Feature) -> Feature {
    let mut out = f.clone();
    out.pick_selection = None;
    let Some((what, points, _)) = f.pick_selection.as_ref().and_then(|_| f.kind.linkable_picks()) else { return out };
    // As its evaluation reads it: a body it names that merged into another is that body.
    let merged = merged_pieces_resolved(doc, st, f);
    let read = merged.as_ref().unwrap_or(f);
    let (vals, _) = doc.param_values();
    let lost = match what {
        LinkablePicks::Edges => lost_edges(doc, st, read).unwrap_or_default(),
        LinkablePicks::Faces => lost_faces(read, |one| found_face_points(doc, &vals, st, one).is_ok()),
    };
    if !lost.is_empty() && lost.len() == points.len() {
        out.pick_selection = Some(String::new());
    } else if let Some((kept, _)) = without(f, &lost).filter(|_| !lost.is_empty()) {
        out = kept;
    }
    out
}

/// Feature `f` without its link and its edges or faces at `lost`, and how many it had.
fn without(f: &Feature, lost: &[usize]) -> Option<(Feature, usize)> {
    let (what, points, _) = f.kind.linkable_picks()?;
    let mut kept = f.clone();
    kept.pick_selection = None;
    match what {
        LinkablePicks::Faces => {
            drop_at(&mut kept.face_names, lost);
            drop_at(kept.kind.linkable_faces_mut()?, lost);
        }
        LinkablePicks::Edges => {
            drop_at(&mut kept.edge_names, lost);
            drop_at(&mut kept.edge_refs, lost);
            if let FeatureKind::Fillet { edge_radii, .. } = &mut kept.kind {
                drop_at(edge_radii, lost);
            }
            let (FeatureKind::Fillet { edges, .. }
            | FeatureKind::Chamfer { edges, .. }
            | FeatureKind::Dogbone { edges, .. }
            | FeatureKind::Patch { edges, .. }
            | FeatureKind::SurfaceExtend { edges, .. }) = &mut kept.kind
            else {
                return None;
            };
            drop_at(edges, lost);
        }
    }
    Some((kept, points.len()))
}

/// `list` without the entries at `lost` (sorted): a list shorter than the picks loses those it has.
fn drop_at<T>(list: &mut Vec<T>, lost: &[usize]) {
    let mut i = 0usize;
    list.retain(|_| {
        let keep = lost.binary_search(&i).is_err();
        i = i.saturating_add(1);
        keep
    });
}

/// Whether `src` found none of its named selection's edges or faces in the model it ran on, and
/// changed nothing: neither does a copy of it.
pub(super) fn found_none(st: &ModelState, src: &Feature) -> bool {
    src.pick_selection.is_some()
        && (st.blend_edges.get(&src.id).is_some_and(Vec::is_empty)
            || st.named_faces.get(&src.id).is_some_and(|points| nothing_left(&at_found_faces(src, points))))
}

/// `src` with its face points where its evaluation found them (`ModelState::named_faces`). One
/// that follows a named selection found fewer when some of its faces were gone, so it has as many.
pub(super) fn at_found_faces(src: &Feature, points: &[Vec3]) -> Feature {
    let mut g = src.clone();
    let gone = g.kind.face_points().len().saturating_sub(points.len());
    if g.pick_selection.is_some()
        && let Some(faces) = g.kind.linkable_faces_mut()
    {
        faces.truncate(faces.len().saturating_sub(gone));
    }
    for (p, q) in g.kind.face_points_mut().into_iter().zip(points) {
        *p = *q;
    }
    g
}

/// The feature at `place` in the timeline or after it that made the face, or a face of the edge,
/// called `name`: a feature at `place` cannot use it.
pub fn later_maker<'a>(doc: &'a Document, place: usize, name: &str) -> Option<&'a Feature> {
    let makers = edge_maker_ids(name);
    doc.features.iter().skip(place).find(|g| makers.contains(&g.id))
}
