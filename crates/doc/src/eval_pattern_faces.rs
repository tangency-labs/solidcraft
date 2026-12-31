//! A Rectangular or Circular Pattern of picked faces (#32080): what the faces close in (a
//! pocket, hole or boss) is copied to each placement and cut from, or joined to, their body.

use super::{
    Document, Feature, ModelBody, ModelState, Operation, Result, Traced, append_warning, apply_traced, body_at, body_world, count_copy_misses,
    kernel, merged_pieces_resolved, moved_in,
};
use cad_values::Vec3;

use crate::{BodyName, DocError, FacePick, FeatureKind, Mat};

/// The faces of `mb` picked at `points`, with those on the same surfaces.
fn picked_faces(mb: &ModelBody, points: &[Vec3]) -> Result<Vec<usize>> {
    let mut picked: Vec<usize> = Vec::new();
    for p in points {
        // The face nearest the pick by the kernel's exact distance, not by the display mesh. A
        // kernel failure or a stopped build is the kernel's error, not a lost pick.
        let face = mb
            .body
            .face_within(*p, crate::appearance::pick_tolerance(mb))?
            .ok_or_else(|| DocError::Invalid(format!("Pattern: no face of {} at {p}: edit the pattern and pick the faces again", mb.name)))?;
        if !picked.contains(&face) {
            picked.push(face);
        }
    }
    Ok(kernel::with_same_surface(&mb.body, &picked))
}

/// Whether what the Pattern of picked faces `f` closes in takes a face whose name starts with
/// `prefix`: the picked faces, and those added to close them. `before` is the model `f` starts
/// from and `after` the one it made, which keeps the picks where `f` moved them onto their named
/// faces.
pub(crate) fn takes_face_of(doc: &Document, before: &ModelState, after: &ModelState, f: &Feature, prefix: &str) -> Result<bool> {
    let merged = merged_pieces_resolved(doc, before, f);
    let f = merged.as_ref().unwrap_or(f);
    let FeatureKind::Pattern { faces, faces_body, .. } = &f.kind else { return Ok(false) };
    let points = after.named_faces.get(&f.id).cloned().unwrap_or_else(|| crate::plain(faces));
    let i = body_at(before, faces_body, &points)?;
    let Some(mb) = before.bodies.get(i).filter(|mb| !mb.body.is_mesh() && !mb.is_surface()) else { return Ok(false) };
    let picked = picked_faces(mb, &points)?;
    let names = crate::naming::face_names(mb);
    let takes = |faces: &[usize]| faces.iter().any(|&i| names.get(i).is_some_and(|n| n.starts_with(prefix)));
    // The names settle most cases without asking what else would close the shape.
    Ok(takes(&picked) || takes(&kernel::face_set_tool(&mb.body, &picked).map(|set| set.added).unwrap_or_default()))
}

/// Copies what `faces` of `faces_body` close in by `mats`, the copies' transforms in the
/// pattern's component's frame.
pub(super) fn evaluate(
    doc: &Document,
    f: &Feature,
    st: &mut ModelState,
    faces: &[FacePick],
    faces_body: &Option<BodyName>,
    mats: &[Mat],
    warning: &mut Option<String>,
) -> Result<()> {
    let points: Vec<Vec3> = crate::plain(faces);
    let i = body_at(st, faces_body, &points)?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    if mb.body.is_mesh() || mb.is_surface() {
        let kind = if mb.body.is_mesh() { "mesh" } else { "surface" };
        return Err(DocError::Invalid(format!("{} is a {kind} body: a pattern of faces needs a solid body", mb.name)));
    }
    let all = picked_faces(&mb, &points)?;
    let set = kernel::face_set_tool(&mb.body, &all).map_err(|why| match why {
        kernel::FaceSetRefusal::Open(e @ kernel::KernelError::Invalid(_)) => {
            let reason = e.to_string();
            let reason = reason.split_once("Delete Face: ").map_or(reason.as_str(), |(_, r)| r);
            DocError::Invalid(format!(
                "the picked faces do not close into a pocket or a boss ({reason}): pick every face of the pocket or boss, or pattern the feature that made it"
            ))
        }
        kernel::FaceSetRefusal::Empty => {
            DocError::Invalid("the picked faces hold no volume to copy: pick the faces of a pocket, hole or boss".into())
        }
        kernel::FaceSetRefusal::Mixed => {
            DocError::Invalid("the picked faces are partly a recess and partly a raised shape: pattern them in two patterns".into())
        }
        // A stopped build or a kernel failure is not the picks' fault.
        kernel::FaceSetRefusal::Open(e) | kernel::FaceSetRefusal::Kernel(e) => e.into(),
    })?;
    match set.added.len() {
        0 => {}
        1 => append_warning(warning, "also copied 1 more face of the same pocket or boss, which the picked faces need to close".into()),
        n => append_warning(warning, format!("also copied {n} more faces of the same pocket or boss, which the picked faces need to close")),
    }
    // The tool is in the body's frame, which is not the pattern's for a body placed differently.
    let (frame, world) = (doc.component_transform(f.component), body_world(doc, &mb));
    let back = (world != frame).then(|| crate::mat_inverse(&frame).map(|inv| crate::mat_mul(&inv, &world))).flatten();
    let mut copies = Vec::with_capacity(mats.len());
    for m in mats {
        let m = match &back {
            Some(back) => moved_in(m, back)?,
            None => *m,
        };
        copies.push(Traced::unnamed(kernel::transform_matrix(&set.tool, m)?));
    }
    if copies.is_empty() {
        return Ok(());
    }
    let targets = [mb.name.clone()];
    if !set.joins {
        let instances: Vec<_> = (0..copies.len()).map(|k| k..k + 1).collect();
        let (missed, total) = count_copy_misses(st, f, &targets, &copies, &instances, &[]);
        if missed > 0 {
            append_warning(warning, format!("{missed} of {total} copies fall outside {} and change nothing", mb.name));
        }
        return apply_traced(doc, st, f, copies, Operation::Cut, &targets);
    }
    let apart = |k: usize| {
        DocError::Invalid(format!(
            "copy {k} of the picked shape does not touch {}: change the spacing or count so every copy lands on the body",
            mb.name
        ))
    };
    for (k, copy) in copies.iter().enumerate() {
        if !super::meets_on_one_kernel(&mb.body, &copy.body)? {
            return Err(apart(k + 1));
        }
    }
    let before = st.bodies.len();
    apply_traced(doc, st, f, copies, Operation::Join, &targets)?;
    // A copy that meets the body only along an edge or at a point comes out as a body of its own.
    if st.bodies.len() != before {
        return Err(DocError::Invalid(format!(
            "a copy of the picked shape only touches {} along an edge or at a point: change the spacing or count",
            mb.name
        )));
    }
    Ok(())
}
