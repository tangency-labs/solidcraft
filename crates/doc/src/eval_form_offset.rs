//! A Shell or a Surface Thicken of a finished Form's body fits the Form again for its offset
//! (#24961).
//!
//! Finish fits each root patch of a Form on its own. At a smooth star point (a cage vertex where
//! three, five or more edges meet, with no crease) those patches meet in position but not in
//! tangent plane, and the offset leaves a gap there that the shell refuses. A fit with one
//! tangent plane at each such point ([`StarFit::SharedTangentPlane`]) closes it, but costs more
//! than Finish should. So the feature that offsets the body makes that fit, from the Form's own
//! definition, and the Form builds the same whatever follows it.
//!
//! The body fitted again has the faces and edges of the Form's body, though not always in the
//! same order: each of its edges is the body's edge whose middle lies on it, each face the body's
//! face that its edges all border. It stands in for the body in the offset under that history,
//! so the walls are named from the Form's own faces, as they would be without the second fit.
//!
//! Only a body that reaches the offset exactly as its Form made it is fitted again, since the
//! Form's definition says nothing of what a later feature did to it. A body changed in between
//! (moved, joined, cut, filleted, ...) is offset as it is, and if that fails, the error says why
//! the second fit was not made.

use super::*;
use crate::forms::StarFit;
use crate::lineage::{Lineage, Operand};
use kernel::history::{EdgeOrigin, FaceOrigin, History};

/// What a Shell or a Surface Thicken offsets for a body it was given.
pub(super) enum OffsetSource {
    /// Not a finished Form's body, or a Form that keeps its own fit (a refined, matched or
    /// piped Form, a Form Surface): the body as it is.
    Plain,
    /// The Form's body fitted again for the offset, standing in for the body under its name:
    /// `history` takes each of its faces and edges to the body's, and the picked points lie on
    /// the same faces of it.
    Refitted { body: Box<ModelBody>, history: History, points: Vec<Vec3> },
    /// A finished Form's body that is offset as it is, and why it is not fitted again.
    AsItIs(String),
}

impl OffsetSource {
    /// What to offset for `mb`, a body of the model before the feature, with `points` picked on
    /// its faces. `history` is the evaluated timeline before the feature, where the Form's own
    /// result is found.
    pub(super) fn of(
        doc: &Document,
        vals: &BTreeMap<String, Value>,
        history: &[FeatureResult],
        mb: &ModelBody,
        points: &[Vec3],
    ) -> Result<OffsetSource> {
        let Some(form) = doc.feature(mb.feature) else { return Ok(OffsetSource::Plain) };
        let FeatureKind::Form { definition, tolerance, operation, .. } = &form.kind else { return Ok(OffsetSource::Plain) };
        // A Form Surface fills a body it did not make; a pipe's cage and a Match follow the model
        // at the Form, and a refined Form's evaluator cage is not its surface: all keep their fit.
        if definition.profile.is_some() || definition.pipe.is_some() || definition.matching.is_some() || definition.hierarchy.is_some() {
            return Ok(OffsetSource::Plain);
        }
        let as_it_is = |why: &str| {
            Ok(OffsetSource::AsItIs(format!(
                "the body of Form `{}` was offset as it is, without the fit with one tangent plane at each star point that its offset needs, because {why}",
                form.name
            )))
        };
        if *operation != Operation::NewBody {
            return as_it_is("the Form does not make a new body");
        }
        let Some(original) = history
            .iter()
            .find(|r| r.id == form.id && !r.skipped && !r.stale && r.error.is_none())
            .and_then(|r| r.state.bodies.iter().find(|b| b.feature == form.id && b.name == mb.name))
        else {
            return as_it_is("the Form's own result is not at hand");
        };
        if !unchanged(original, mb) {
            return as_it_is("a feature after the Form changed it (only a Form's body that reaches the offset unchanged is fitted again)");
        }
        let tolerance = val(vals, tolerance, Kind::Length)?;
        let refit = match crate::forms::convert_with(definition, tolerance, StarFit::SharedTangentPlane) {
            Ok((body, _)) => body,
            Err(error @ DocError::Kernel(kernel::KernelError::Internal(_))) => return Err(error),
            Err(error) if kernel::watch::cancelled() || crate::progress::cancelled() => return Err(error),
            Err(error) => return as_it_is(&format!("fitting it again failed ({error})")),
        };
        let Some((faces, edges)) = correspondence(&refit, &mb.body) else {
            return as_it_is("fitted again, its faces and edges could not each be told for one of the body's");
        };
        let mut history = <History as kernel::history::BodyHistory>::identity(&refit);
        for (face, onto) in history.faces.iter_mut().zip(faces) {
            face.origins = vec![FaceOrigin::Face { operand: 0, face: onto }];
        }
        for (edge, onto) in history.edges.iter_mut().zip(edges) {
            edge.origins = vec![EdgeOrigin::Edge { operand: 0, edge: onto }];
        }
        // Each pick onto the same face of the body fitted again, as the shell finds faces. A pick
        // that finds no face is left to the shell's own refusal, on the body as it is.
        let reach = mb.body.size() * 1e-3 + 1e-6;
        let mut moved = Vec::with_capacity(points.len());
        for p in points {
            let Some((_, face)) = mb.body.nearest_face(*p).filter(|(d, _)| *d < reach) else { return Ok(OffsetSource::Plain) };
            let Some(again) = history.faces.iter().position(|f| f.origins == [FaceOrigin::Face { operand: 0, face }]) else {
                return as_it_is("a picked face has no face fitted again");
            };
            match refit.closest_to_point(&[again], &[], [p.x, p.y, p.z]) {
                Ok(Some(on)) => moved.push(Vec3::new(on.to[0], on.to[1], on.to[2])),
                Ok(None) | Err(_) => return as_it_is("a picked face could not be found on it fitted again"),
            }
        }
        // Named after the body it stands in for, which the model before the feature holds.
        let mut body = ModelBody::new(mb.name.clone(), refit, mb.feature);
        let lineage =
            Lineage { history: history.clone(), operands: vec![Arc::new(Operand::Body(mb.name.clone()))], cap_pieces: Vec::new(), pieces: None };
        body.made = crate::lineage::Made::Traced(Arc::new(lineage));
        body.component = mb.component;
        body.transferred = mb.transferred;
        body.source_name = mb.source_name.clone();
        body.source_transform = mb.source_transform.clone();
        body.support_frame = mb.support_frame.clone();
        body.sheet = mb.sheet;
        Ok(OffsetSource::Refitted { body: Box::new(body), history, points: moved })
    }

    /// The body to offset in place of `mb`.
    pub(super) fn body<'a>(&'a self, mb: &'a ModelBody) -> &'a ModelBody {
        match self {
            OffsetSource::Refitted { body, .. } => body,
            OffsetSource::Plain | OffsetSource::AsItIs(_) => mb,
        }
    }

    /// The picked points on [`Self::body`], given `points` on `mb`.
    pub(super) fn points<'a>(&'a self, points: &'a [Vec3]) -> &'a [Vec3] {
        match self {
            OffsetSource::Refitted { points, .. } => points,
            OffsetSource::Plain | OffsetSource::AsItIs(_) => points,
        }
    }

    /// [`ModelBody::before_as`] for [`Self::body`]: `mb`, the body before the feature, as an
    /// operand named by `operand`, or the body fitted again in its place, its faces and edges
    /// named as the body's they stand for.
    pub(super) fn before_as(&self, mb: &ModelBody, operand: Operand) -> Traced {
        match self {
            OffsetSource::Refitted { body, history, .. } => Traced {
                body: body.body.clone(),
                lineage: Some(Lineage { history: history.clone(), operands: vec![Arc::new(operand)], cap_pieces: Vec::new(), pieces: None }),
                recipe: None,
            },
            OffsetSource::Plain | OffsetSource::AsItIs(_) => mb.before_as(operand),
        }
    }

    /// `error`, the offset's failure, with why a finished Form's body was offset as it is. The
    /// error keeps its kind: what follows a failure reads that, never its words.
    pub(super) fn explain(&self, error: DocError) -> DocError {
        use kernel::KernelError as K;
        let OffsetSource::AsItIs(why) = self else { return error };
        let note = format!("; {why}");
        match error {
            DocError::Kernel(e @ (K::Failed(_) | K::Wrapper { .. })) => DocError::Kernel(e.failed_and(&note)),
            DocError::Kernel(K::Invalid(words)) => DocError::Kernel(K::Invalid(words + &note)),
            DocError::Invalid(words) => DocError::Invalid(words + &note),
            other => other,
        }
    }
}

/// Whether `current`, a body of the model at a later feature, is `original`, the body its Form
/// made, as it was: the very same shape, frame and owner.
fn unchanged(original: &ModelBody, current: &ModelBody) -> bool {
    current.feature == original.feature
        && current.component == original.component
        && current.transferred == original.transferred
        && current.source_name == original.source_name
        && current.source_transform == original.source_transform
        && current.support_frame() == original.support_frame()
        && current.body.same(&original.body)
}

/// For each face and each edge of `refit`, the face and edge of `body` it stands for, where
/// both are fits of one surface within their tolerance: each edge is the edge of `body` whose
/// middle point lies nearest it, ten times nearer than any other's (no two taking the same), and
/// each face the one face of `body` that all of its edges' counterparts border, every edge then
/// between the counterparts of its own faces. `None` where any of that fails: the two have no
/// such likeness.
fn correspondence(refit: &Body, body: &Body) -> Option<(Vec<usize>, Vec<usize>)> {
    if refit.is_mesh() || body.is_mesh() || refit.face_count() != body.face_count() || refit.edge_count() != body.edge_count() {
        return None;
    }
    let (ours, theirs) = (refit.edge_faces_and_points(), body.edge_faces_and_points());
    if ours.len() != refit.edge_count() || theirs.len() != body.edge_count() {
        return None;
    }
    let mut edges = Vec::with_capacity(ours.len());
    let mut taken = vec![false; theirs.len()];
    for (_, points) in &ours {
        let middle = *points.get(points.len() / 2)?;
        let (mut best, mut second) = ((f64::INFINITY, usize::MAX), f64::INFINITY);
        for (index, (_, line)) in theirs.iter().enumerate() {
            let d = distance_to_polyline(middle, line);
            if d < best.0 {
                second = best.0;
                best = (d, index);
            } else if d < second {
                second = d;
            }
        }
        let slot = taken.get_mut(best.1)?;
        if !(best.0 * 10.0 < second) || std::mem::replace(slot, true) {
            return None;
        }
        edges.push(best.1);
    }
    let mut faces = Vec::with_capacity(refit.face_count());
    let mut seen = vec![false; body.face_count()];
    for face in 0..refit.face_count() {
        let mut common: Option<Vec<u32>> = None;
        for (edge, (bordered, _)) in ours.iter().enumerate() {
            if !bordered.contains(&u32::try_from(face).ok()?) {
                continue;
            }
            let counterpart = &theirs.get(*edges.get(edge)?)?.0;
            common = Some(match common {
                None => counterpart.clone(),
                Some(kept) => kept.into_iter().filter(|f| counterpart.contains(f)).collect(),
            });
        }
        let common = common?;
        let [onto] = common.as_slice() else { return None };
        let onto = usize::try_from(*onto).ok()?;
        if std::mem::replace(seen.get_mut(onto)?, true) {
            return None;
        }
        faces.push(onto);
    }
    // Every edge between the counterparts of its own faces.
    let sorted = |mut faces: Vec<usize>| {
        faces.sort_unstable();
        faces
    };
    for ((bordered, _), onto) in ours.iter().zip(&edges) {
        let mapped: Option<Vec<usize>> = bordered.iter().map(|f| faces.get(usize::try_from(*f).ok()?).copied()).collect();
        let counterpart: Option<Vec<usize>> = theirs.get(*onto)?.0.iter().map(|f| usize::try_from(*f).ok()).collect();
        if sorted(mapped?) != sorted(counterpart?) {
            return None;
        }
    }
    Some((faces, edges))
}

/// The distance from `p` to the polyline through `line`.
fn distance_to_polyline(p: Vec3, line: &[Vec3]) -> f64 {
    line.windows(2).filter_map(|pair| if let &[a, b] = pair { Some(p.dist_to_segment(a, b)) } else { None }).fold(f64::INFINITY, f64::min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::KernelError as K;
    use solidcraft_geom::subdivision::primitives::Parameters;

    /// An unedited box Form of 40 mm, one cage face a side, fitted to 0.02 mm (#24961's box).
    fn box_definition() -> crate::forms::Definition {
        let parameters = Parameters { dimensions: [40.0; 3], segments: [1; 3], ..Default::default() };
        crate::forms::Definition {
            placement: Default::default(),
            cage: parameters.build().unwrap(),
            parameters,
            symmetry: None,
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
        }
    }

    /// A design of the box Form, then `then`, evaluated: the design, its model and the Form's id.
    fn evaluated(then: Option<FeatureKind>) -> (Document, crate::Model, u64) {
        evaluated_form(box_definition(), then)
    }

    /// [`evaluated`] for the Form of `definition`.
    fn evaluated_form(definition: crate::forms::Definition, then: Option<FeatureKind>) -> (Document, crate::Model, u64) {
        let mut document = Document::default();
        let form = document
            .add_feature(
                FeatureKind::Form {
                    definition: Box::new(definition),
                    tolerance: "0.02 mm".into(),
                    operation: Operation::NewBody,
                    targets: Vec::new(),
                },
                None,
            )
            .unwrap();
        if let Some(kind) = then {
            document.add_feature(kind, None).unwrap();
        }
        let mut model = crate::Model::new();
        model.evaluate(&document);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        (document, model, form)
    }

    #[test]
    fn an_unchanged_form_body_is_fitted_again_for_the_offset_under_its_name() {
        let (document, model, form) = evaluated(None);
        let state = model.state();
        let mb = state.bodies.iter().find(|b| b.feature == form).unwrap();
        // The middle of the top face: on the Form, by its symmetry.
        let bounds = mb.body.exact_bounds().unwrap();
        let top = Vec3::new(0.5 * (bounds.min.x + bounds.max.x), 0.5 * (bounds.min.y + bounds.max.y), bounds.max.z);
        let (gap, face) = mb.body.nearest_face(top).unwrap();
        assert!(gap < 1e-6, "{gap}");
        let source = OffsetSource::of(&document, &document.evaluation_values(), &model.results, mb, &[top]).unwrap();
        let OffsetSource::Refitted { body, points, .. } = &source else { panic!("an unchanged Form's body is fitted again") };
        let shared = crate::forms::convert_with(&box_definition(), 0.02, StarFit::SharedTangentPlane).unwrap().0;
        assert!(*body.body.record() == *shared.record(), "the fit with one tangent plane at each star point");
        assert!(*body.body.record() != *mb.body.record());
        // In the body's place: its name, and its faces named as the body's by their index.
        assert!(std::ptr::eq(source.body(mb), &**body));
        assert_eq!((body.name.as_str(), body.feature, body.component), (mb.name.as_str(), mb.feature, mb.component));
        let lineage = body.traced().lineage.unwrap();
        assert!(matches!(lineage.operands.as_slice(), [op] if matches!(op.as_ref(), crate::lineage::Operand::Body(n) if *n == mb.name)));
        assert_eq!(lineage.history.faces.len(), mb.body.face_count());
        // The pick lies on the same face of it.
        assert_eq!(source.points(&[top]), points.as_slice());
        let (gap, again) = body.body.nearest_face(points[0]).unwrap();
        assert!(gap < 1e-6 && again == face, "{gap} {again} {face}");
        // Without the timeline before the feature, the Form's own result is not at hand.
        let unseen = OffsetSource::of(&document, &document.evaluation_values(), &[], mb, &[]).unwrap();
        assert!(matches!(&unseen, OffsetSource::AsItIs(why) if why.contains("not at hand")));
    }

    #[test]
    fn a_form_body_changed_after_its_form_is_offset_as_it_is_and_a_failure_says_why() {
        let moved = FeatureKind::Move {
            bodies: vec!["Body1".into()],
            translate: ["5".into(), "0".into(), "0".into()],
            rotate_axis: None,
            rotate_about: None,
            origin: None,
            angle: None,
            copy: false,
            copy_frames: vec![],
            carry: vec![],
            leave: vec![],
        };
        let (document, model, form) = evaluated(Some(moved));
        let state = model.state();
        let mb = state.bodies.iter().find(|b| b.feature == form).unwrap();
        let picks = [Vec3::new(1.0, 2.0, 3.0)];
        let source = OffsetSource::of(&document, &document.evaluation_values(), &model.results, mb, &picks).unwrap();
        let OffsetSource::AsItIs(why) = &source else { panic!("a moved Form body is not fitted again where the Form was") };
        assert!(why.starts_with("the body of Form `") && why.contains("a feature after the Form changed it"), "{why}");
        assert!(std::ptr::eq(source.body(mb), mb));
        assert_eq!(source.points(&picks), picks.as_slice());
        // A failed offset says why, and keeps its kind.
        let failed = source.explain(DocError::Kernel(K::Invalid("shell: a wall of 0.8 mm does not fit".into())));
        let DocError::Kernel(K::Invalid(words)) = failed else { panic!("the kind is kept") };
        assert_eq!(words, format!("shell: a wall of 0.8 mm does not fit; {why}"));
        let failed = source.explain(DocError::Kernel(K::Failed("thicken: offset".into())));
        assert!(matches!(failed, DocError::Kernel(K::Failed(words)) if words == format!("thicken: offset; {why}")));
        // Not a Form's body: nothing to say.
        let plain = OffsetSource::Plain.explain(DocError::Kernel(K::Invalid("shell".into())));
        assert!(matches!(plain, DocError::Kernel(K::Invalid(words)) if words == "shell"));
    }

    #[test]
    fn a_quadball_fitted_again_stands_in_by_its_faces_and_edges_in_another_order() {
        // The second fit of the 24-face quadball stitches its faces and edges in another order
        // than the Form's: each is taken to the body's that it stands for.
        let parameters = Parameters { kind: "quadball".into(), dimensions: [40.0; 3], ..Default::default() };
        let mut definition = box_definition();
        definition.cage = parameters.build().unwrap();
        definition.parameters = parameters;
        let (document, model, form) = evaluated_form(definition, None);
        let state = model.state();
        let mb = state.bodies.iter().find(|b| b.feature == form).unwrap();
        let source = OffsetSource::of(&document, &document.evaluation_values(), &model.results, mb, &[]).unwrap();
        let OffsetSource::Refitted { body, history, .. } = &source else { panic!("the quadball is fitted again") };
        let faces: Vec<usize> = history
            .faces
            .iter()
            .map(|f| match f.origins.as_slice() {
                [FaceOrigin::Face { operand: 0, face }] => *face,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(faces.len(), 24);
        assert!(faces.iter().enumerate().any(|(i, f)| i != *f), "the order differs, so an index alone would misname the walls");
        // Told apart independently: a point inside each face fitted again lies on the face of
        // the body it is taken to.
        for (face, onto) in faces.iter().enumerate() {
            let rim: Vec<Vec3> = body.body.face_edge_polylines(face).into_iter().flatten().collect();
            let middle = rim.iter().fold(Vec3::ZERO, |sum, p| sum + *p) * (1.0 / rim.len() as f64);
            let on = body.body.closest_to_point(&[face], &[], [middle.x, middle.y, middle.z]).unwrap().unwrap().to;
            let (gap, nearest) = mb.body.nearest_face(Vec3::new(on[0], on[1], on[2])).unwrap();
            assert!(nearest == *onto && gap < 0.05, "face {face}: taken to {onto}, lies on {nearest} at {gap}");
        }
        // The walls are traced through that history to the body's faces.
        let traced = source.before_as(mb, crate::lineage::Operand::Inner(mb.name.clone()));
        assert!(traced.lineage.is_some_and(|l| l.history == *history));
    }
}
