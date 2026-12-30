//! Moving things between components while the timeline is rolled back (#40902).
//!
//! Which component a feature or a placement belongs to isn't a step in the timeline, so such a move
//! is made on the whole design and the history marker goes back to where it was. A body goes over at
//! the marker, as every step made there does; what later features keep of its faces and places goes
//! with it, they must still build, and every body must stay where it is in the finished design.

use super::*;
use solidcraft_doc::{BodyName, IDENTITY, PatternKind, PatternMemberIdentity, PatternMemberKey, apply_point, mat_inverse, mat_mul};

/// Where the history marker stands when features come after it.
pub(super) fn rolled_back(s: &Session) -> Option<usize> {
    s.doc.marker.filter(|at| *at < s.doc.features.len())
}

/// Editing a sketch rolls the timeline back for as long as it is open, and closing it puts the
/// marker back: nothing moves between components in between.
fn refuse_open_sketch(s: &Session, cmd: &str) -> Result<()> {
    if s.active_sketch.is_some() {
        return Err(bad(cmd, "finish or cancel the open sketch before moving: the timeline is rolled back while it is edited"));
    }
    Ok(())
}

/// A scratch copy of `s` with every feature evaluated.
fn whole_design(s: &Session) -> Session {
    let mut whole = s.scratch();
    whole.doc_mut().marker = None;
    whole.refresh();
    whole
}

/// `change` made on the whole design when the timeline is rolled back, with the marker put back
/// after it. What it moves must stay where it is both at the marker and in the finished design,
/// whose components may stand elsewhere (a later Capture Position moves them): `shifted` names what
/// the second session shows elsewhere than the first. One undo step, and a refusal changes nothing.
pub(super) fn on_whole_design(
    s: &mut Session,
    cmd: &str,
    change: impl FnOnce(&mut Session) -> Result<Value>,
    shifted: impl Fn(&Session, &Session) -> Option<String>,
) -> Result<Value> {
    let Some(marker) = rolled_back(s) else { return change(s) };
    refuse_open_sketch(s, cmd)?;
    let finished = whole_design(s);
    let mut whole = whole_design(s);
    let reply = change(&mut whole)?;
    if let Some(name) = shifted(&finished, &whole) {
        return Err(bad(cmd, format!("moving would shift {name} in the finished design: a later step moves its component or the one it goes into")));
    }
    whole.doc_mut().marker = Some(marker);
    whole.refresh();
    if let Some(name) = shifted(s, &whole) {
        return Err(bad(
            cmd,
            format!(
                "moving would shift {name} at the history marker: a later step moves its component or the one it goes into; roll the timeline to the end first"
            ),
        ));
    }
    whole.undo.clear();
    s.accept_computed(whole)?;
    Ok(reply)
}

/// Whether the features after the marker of `after` still build as they do in `s`, with every body
/// where it is. `after` is `s` with bodies moved to another component at the marker.
pub(super) fn check_later_features(s: &Session, after: &Session, cmd: &str) -> Result<()> {
    if rolled_back(after).is_none() {
        return Ok(());
    }
    refuse_open_sketch(s, cmd)?;
    let (before, after) = (whole_design(s), whole_design(after));
    let failed = |whole: &Session, id: u64| whole.model.result(id).and_then(|r| r.error.clone());
    let errors: std::collections::BTreeMap<u64, bool> = before.doc.features.iter().map(|f| (f.id, failed(&before, f.id).is_some())).collect();
    for f in &after.doc.features {
        if let Some(error) = failed(&after, f.id).filter(|_| errors.get(&f.id) != Some(&true)) {
            return Err(bad(cmd, format!("moving would break {}, which comes later in the timeline: {error}", f.name)));
        }
    }
    match move_features::displaced_body(&before, &after, &errors) {
        Some(name) => Err(bad(cmd, format!("moving would shift the body {name}, which later features change or copy"))),
        None => Ok(()),
    }
}

/// A body a Body Transfer takes from one component to another.
pub(super) struct Transferred<'a> {
    pub(super) body: &'a str,
    pub(super) from: u64,
    pub(super) to: u64,
    /// The placements it goes from and to, each with its frame.
    pub(super) source: &'a (Vec<u64>, Mat),
    pub(super) destination: &'a (Vec<u64>, Mat),
    /// From its geometry's old frame into the new one ([`FeatureKind::BodyTransfer`]).
    pub(super) transform: Mat,
}

impl Transferred<'_> {
    /// The features after the marker go on working on the body: the faces, placements and points
    /// they keep of it are written as they are in its new component. One that can't follow is
    /// found by [`check_later_features`].
    pub(super) fn carry_later_features(&self, s: &mut Session) -> solidcraft_doc::Result<()> {
        let Some(marker) = rolled_back(s) else { return Ok(()) };
        let pinned = self.pinned_mirrors(s, marker);
        let doc = s.doc_mut();
        for (id, paths) in pinned {
            if let Some(FeatureKind::Mirror { placements, .. }) = doc.feature_mut(id).map(|f| &mut f.kind) {
                *placements = paths;
            }
        }
        let into_new = mat_inverse(&self.destination.1).map(|inverse| mat_mul(&inverse, &self.source.1)).unwrap_or(IDENTITY);
        let moved = |name: &str| (name == self.body).then_some(self.transform);
        let carry = |path: &mut Vec<u64>| {
            if *path == self.source.0 {
                path.clone_from(&self.destination.0);
            }
        };
        for f in doc.features.iter_mut().skip(marker) {
            if f.kind.keeps_picks_on_bodies() {
                f.kind.transform_geometry_with_bodies(&IDENTITY, &moved);
            }
            match &mut f.kind {
                FeatureKind::Sketch { plane, .. } => {
                    if let Some(anchor) = crate::cmd::sketch::face::anchor_mut(plane)
                        && anchor.target.body == self.body
                        && anchor.component == self.from
                        && anchor.path == self.source.0
                    {
                        anchor.reframe_placement(&IDENTITY, &into_new)?;
                        anchor.component = self.to;
                        carry(&mut anchor.path);
                    }
                }
                FeatureKind::Emboss { face: Some(face), .. } if face.body.as_ref() == self.body => carry(&mut face.path),
                FeatureKind::Pattern { bodies, placements, pattern, .. } => {
                    bodies.iter().zip(placements).filter(|(body, _)| body.as_ref() == self.body).for_each(|(_, path)| carry(path));
                    let (PatternKind::Rectangular { skip_members, .. }
                    | PatternKind::Circular { skip_members, .. }
                    | PatternKind::Path { skip_members, .. }) = pattern;
                    for member in skip_members {
                        if let PatternMemberKey::Stable(PatternMemberIdentity::Body { body, path }) = &mut member.2
                            && body.as_ref() == self.body
                        {
                            carry(path);
                        }
                    }
                }
                FeatureKind::Mirror { bodies, placements, .. } => {
                    bodies.iter().zip(placements).filter(|(body, _)| body.as_ref() == self.body).for_each(|(_, path)| carry(path));
                }
                // Both points are in the target body's frame.
                FeatureKind::Split { body, keep_name_at, plane_trim, .. } if body.as_ref() == self.body => {
                    let piece = plane_trim.as_mut().and_then(|trim| trim.keep_piece.as_mut()).and_then(|piece| piece.at.as_mut());
                    for point in keep_name_at.as_mut().into_iter().chain(piece) {
                        point.0 = apply_point(&self.transform, point.0);
                    }
                }
                // A Scale's point and directions are in the frame of the first body it works on.
                FeatureKind::Scale { bodies, .. } if bodies.first().is_some_and(|body| body.as_ref() == self.body) => {
                    f.kind.transform_geometry_on_bodies(&IDENTITY, &self.transform);
                }
                // Its up turns with the surface whose frame it is in.
                FeatureKind::SurfaceChamfer { a, b, .. } if a.body.as_ref() == self.body && b.body.as_ref() == self.body => {
                    f.kind.turn_chamfer_up(&self.transform);
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// A mirror of bodies that saved no placements mirrors each body as if it were in the mirror's
    /// frame. Where the body goes into another frame, the mirror names the placement that shows
    /// each body, as a move of features does it (`pin_split_mirrors`).
    fn pinned_mirrors(&self, s: &Session, marker: usize) -> Vec<(u64, Vec<Vec<u64>>)> {
        let state = s.model.state();
        let mut pinned = Vec::new();
        for f in s.doc.features.iter().skip(marker) {
            let FeatureKind::Mirror { bodies, placements, .. } = &f.kind else { continue };
            let frame = s.doc.component_transform(f.component);
            if !placements.is_empty()
                || !bodies.iter().any(|body| body.as_ref() == self.body)
                || move_features::same_frame(&frame, &self.destination.1)
            {
                continue;
            }
            let shown_at = |name: &BodyName| {
                let body = state.body(name.as_ref()).filter(|b| move_features::same_frame(&frame, &move_features::body_frame(&s.doc, b)))?;
                let owner = s.doc.model_body_component(body);
                Some(if name.as_ref() == self.body { self.destination.0.clone() } else { s.doc.first_placed_path(owner) })
            };
            if let Some(paths) = bodies.iter().map(shown_at).collect() {
                pinned.push((f.id, paths));
            }
        }
        pinned
    }
}
