//! A Rectangular or Circular Pattern (#32080) or a Mirror (#38664) of picked faces: what the faces
//! close in (a pocket, hole or boss) is copied to each placement and cut from, or joined to, their
//! body. A mirror is one copy placed by a reflection, whose turned faces
//! [`kernel::transform_matrix`] sets right.

use super::{
    Document, Feature, FeatureKind, ModelBody, ModelState, Operation, Result, Traced, append_warning, apply_traced, body_at, body_world,
    count_copy_misses, kernel, moved_in,
};
use cad_values::Vec3;

use crate::lineage::Operand;
use crate::{BodyName, DocError, FacePick, Mat};

/// Copies what `faces` of `faces_body` close in by `mats`, the copies' transforms in the
/// frame of the component `f`, the pattern or mirror, is in.
pub(super) fn evaluate(
    doc: &Document,
    f: &Feature,
    st: &mut ModelState,
    faces: &[FacePick],
    faces_body: &Option<BodyName>,
    mats: &[Mat],
    warning: &mut Option<String>,
) -> Result<()> {
    let mirror = matches!(f.kind, FeatureKind::Mirror { .. });
    // The feature, and what it does, in what it says.
    let (title, verb) = if mirror { ("Mirror", "mirror") } else { ("Pattern", "pattern") };
    let points: Vec<Vec3> = crate::plain(faces);
    let i = body_at(st, faces_body, &points)?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    if mb.body.is_mesh() || mb.is_surface() {
        let kind = if mb.body.is_mesh() { "mesh" } else { "surface" };
        return Err(DocError::Invalid(format!("{} is a {kind} body: a {verb} of faces needs a solid body", mb.name)));
    }
    let mut picked: Vec<usize> = Vec::new();
    for p in &points {
        // The face nearest the pick by the kernel's exact distance, not by the display mesh. A
        // kernel failure or a stopped build is the kernel's error, not a lost pick.
        let face = mb
            .body
            .face_within(*p, crate::appearance::pick_tolerance(&mb))?
            .ok_or_else(|| DocError::Invalid(format!("{title}: no face of {} at {p}: edit the {verb} and pick the faces again", mb.name)))?;
        if !picked.contains(&face) {
            picked.push(face);
        }
    }
    let all = kernel::with_same_surface(&mb.body, &picked);
    let set = kernel::face_set_tool(&mb.body, &all).map_err(|why| match why {
        kernel::FaceSetRefusal::Open(e @ kernel::KernelError::Invalid(_)) => {
            let reason = e.to_string();
            let reason = reason.split_once("Delete Face: ").map_or(reason.as_str(), |(_, r)| r);
            DocError::Invalid(format!(
                "the picked faces do not close into a pocket or a boss ({reason}): pick every face of the pocket or boss, or {verb} the feature that made it"
            ))
        }
        kernel::FaceSetRefusal::Empty => {
            DocError::Invalid("the picked faces hold no volume to copy: pick the faces of a pocket, hole or boss".into())
        }
        kernel::FaceSetRefusal::Mixed => {
            DocError::Invalid(format!("the picked faces are partly a recess and partly a raised shape: {verb} them in two {verb}s"))
        }
        // A stopped build or a kernel failure is not the picks' fault.
        kernel::FaceSetRefusal::Open(e) | kernel::FaceSetRefusal::Kernel(e) => e.into(),
    })?;
    match set.added.len() {
        0 => {}
        1 => append_warning(warning, "also copied 1 more face of the same pocket or boss, which the picked faces need to close".into()),
        n => append_warning(warning, format!("also copied {n} more faces of the same pocket or boss, which the picked faces need to close")),
    }
    // The tool is in the body's frame, which is not the feature's for a body placed differently.
    let (frame, world) = (doc.component_transform(f.component), body_world(doc, &mb));
    let back = (world != frame).then(|| crate::mat_inverse(&frame).map(|inv| crate::mat_mul(&inv, &world))).flatten();
    let mut copies = Vec::with_capacity(mats.len());
    for m in mats {
        let m = match &back {
            Some(back) => moved_in(m, back)?,
            None => *m,
        };
        let copy = kernel::transform_matrix(&set.tool, m)?;
        copies.push(if mirror { named_copy(&mb, &set, copy) } else { Traced::unnamed(copy) });
    }
    if copies.is_empty() {
        return Ok(());
    }
    let targets = [mb.name.clone()];
    if !set.joins {
        let instances: Vec<_> = (0..copies.len()).map(|k| k..k + 1).collect();
        let (missed, total) = count_copy_misses(st, f, &targets, &copies, &instances, &[]);
        // The one copy of a mirror: off the body, it is the wrong plane. One that only finds the body
        // cut away there already (a pocket the plane halves) is the shape's own mirror image.
        if mirror && missed > 0 {
            for copy in &copies {
                if !mb.body.meets(&copy.body)? {
                    return Err(off_the_body(&mb));
                }
            }
            append_warning(warning, format!("the mirrored copy of the picked shape takes nothing more from {}", mb.name));
        } else if missed > 0 {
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
        if !mb.body.meets(&copy.body)? {
            return Err(if mirror { off_the_body(&mb) } else { apart(k + 1) });
        }
    }
    let before = st.bodies.len();
    apply_traced(doc, st, f, copies, Operation::Join, &targets)?;
    // A copy that meets the body only along an edge or at a point comes out as a body of its own.
    if st.bodies.len() != before {
        let change = if mirror { "choose another mirror plane" } else { "change the spacing or count" };
        return Err(DocError::Invalid(format!("a copy of the picked shape only touches {} along an edge or at a point: {change}", mb.name)));
    }
    // A boss that is its own mirror image adds nothing: said, as for a pocket.
    if mirror && let Some(joined) = st.body(&mb.name) {
        let (was, now) = (kernel::measure_mass(&mb.body)?.volume, kernel::measure_mass(&joined.body)?.volume);
        // Less than this is the noise of measuring, as in `kernel::face_set_tool`.
        if (now - was).abs() <= was.abs() * 1e-9 {
            append_warning(warning, format!("the mirrored copy of the picked shape adds nothing to {}", mb.name));
        }
    }
    Ok(())
}

/// The refusal of a mirror whose copy lies off its body.
fn off_the_body(mb: &ModelBody) -> DocError {
    DocError::Invalid(format!("the mirrored copy of the picked shape does not touch {}: choose a mirror plane that puts it on the body", mb.name))
}

/// `copy`, the tool `set` of faces of `mb` reflected: its faces named after those of `mb` they
/// mirror (`<name>@F<mirror>.1`), as a mirrored body's or feature's are. The copies of a pattern
/// keep the numbered names designs were saved with.
fn named_copy(mb: &ModelBody, set: &kernel::FaceSetTool, copy: kernel::Body) -> Traced {
    let source = mb.before_as(Operand::Copy { body: mb.name.clone(), instance: 1 });
    let healed = Traced::step(set.healed.clone(), &[&source]);
    let operands = if set.joins { [&source, &healed] } else { [&healed, &source] };
    let tool = Traced::step(set.tool.clone(), &operands);
    let named = Traced::step(copy, &[&tool]);
    if named.lineage.is_some() { named } else { Traced::unnamed(named.body) }
}
