//! The body a Shell or a Surface Thicken of a finished Form offsets (#24961).
//!
//! Finish fits each patch of a Form on its own. At a smooth star point the patches then meet in
//! position but not in tangent plane, and the offset leaves a gap there that the shell refuses. A
//! fit with one tangent plane at each such point ([`StarFit::SharedTangentPlane`]) closes it, but
//! costs more than Finish should: the feature that offsets the body makes it.
//!
//! It stands in only for a body that is still the Form's own fit, wherever Moves and components
//! have put it ([`ModelBody::support_frame`]). That is read from the Form's definition and the
//! body's record, so a design read from a file builds as it did before it was saved.

use super::*;
use crate::forms::StarFit;
use crate::lineage::{Lineage, Operand};
use kernel::history::{BodyHistory, EdgeOrigin, FaceOrigin, History};

/// `mb` and the `picks` on its faces as a Shell or a Surface Thicken offsets them: a finished
/// Form's body fitted again, under its name and its faces' and edges' names, else as they are.
/// Last, what a failed offset says of it after its own words: which fit of a Form with star points
/// was offset.
pub(super) fn for_offset(doc: &Document, vals: &BTreeMap<String, Value>, mb: ModelBody, picks: Vec<Vec3>) -> Result<(ModelBody, Vec<Vec3>, String)> {
    let Some(form) = doc.feature(mb.feature) else { return Ok((mb, picks, String::new())) };
    let FeatureKind::Form { definition, tolerance, .. } = &form.kind else { return Ok((mb, picks, String::new())) };
    // A Form Surface fills a body it did not make, a pipe and a Match follow the model at the Form,
    // and a refined Form's cage is not its surface: they keep their fit.
    let keeps_its_fit = definition.profile.is_some() || definition.pipe.is_some() || definition.matching.is_some() || definition.hierarchy.is_some();
    let counts = if keeps_its_fit { None } else { definition.cage.star_fit_counts().unwrap_or(None) };
    let Some(counts) = counts else { return Ok((mb, picks, String::new())) };
    let name = &form.name;
    let again = if (mb.body.face_count(), mb.body.edge_count()) == counts {
        fitted_again(definition, val(vals, tolerance, Kind::Length)?, &mb, &picks)?
    } else {
        Err(FACES_CHANGED.into())
    };
    Ok(match again {
        Ok((mb, picks)) => {
            (mb, picks, format!(" (the body of Form `{name}` was fitted again for this, with one tangent plane at each star point inside it)"))
        }
        Err(why) => {
            let note = format!(
                " (the body of Form `{name}` could not be fitted again for this, with one tangent plane at each star point inside it: {why})"
            );
            (mb, picks, note)
        }
    })
}

/// Why a body is not fitted again: a later feature added or removed faces or edges.
const FACES_CHANGED: &str = "a feature after the Form changed its faces or edges";

/// `mb` and `picks` on the Form's second fit, or why there is none.
fn fitted_again(
    definition: &crate::forms::Definition,
    tolerance: f64,
    mb: &ModelBody,
    picks: &[Vec3],
) -> Result<std::result::Result<(ModelBody, Vec<Vec3>), String>> {
    // Without the Form's placement the fits keep their stitching's history.
    let mut definition = definition.clone();
    let frame = crate::mat_mul(&mb.support_frame(), &std::mem::take(&mut definition.placement).matrix());
    let (own, report) = crate::forms::convert(&definition, tolerance)?;
    if !mb.body.is_moved_from(&own, &frame) {
        return Ok(Err("it is not the body the Form finishes as, moved or turned as a whole".into()));
    }
    let refit = match crate::forms::convert_with(&definition, report.tolerance_mm, StarFit::SharedTangentPlane) {
        Ok((refit, ..)) => refit,
        Err(error) if crate::progress::cancelled() => return Err(error),
        Err(error) => return Ok(Err(error.to_string())),
    };
    let Some(history) = matched(&refit, &own) else {
        return Ok(Err("that fit does not have the body's faces and edges one for one".into()));
    };
    let refit = kernel::transform_matrix(&refit, frame)?;
    // Each pick on the same face of the second fit. One that is on no face stays for the shell to
    // refuse.
    let reach = mb.body.size() * 1e-3 + 1e-6;
    let mut moved = Vec::with_capacity(picks.len());
    for p in picks {
        let face = mb.body.face_within(*p, reach)?;
        let again = face.and_then(|face| history.faces.iter().position(|f| f.origins == [FaceOrigin::Face { operand: 0, face }]));
        let on = again.map(|face| refit.closest_to_point(&[face], &[], (*p).into())).transpose()?.flatten();
        moved.push(on.map_or(*p, |on| on.to.into()));
    }
    let lineage =
        Lineage { history, operands: vec![Arc::new(Operand::Body(mb.name.clone()))], cap_pieces: Vec::new(), pieces: None, placed: Vec::new() };
    Ok(Ok((mb.remade(Traced { body: refit, lineage: Some(lineage), recipe: None }), moved)))
}

/// The history that takes each face and edge of `refit` to the one of `own` stitched from the same
/// patch, or the same patches' sides. `None` where that is not one for one.
fn matched(refit: &Body, own: &Body) -> Option<History> {
    let own = own.history()?;
    let mut faces: BTreeMap<_, _> = own.faces.iter().enumerate().map(|(i, f)| (&f.origins, i)).collect();
    let mut edges: BTreeMap<_, _> = own.edges.iter().enumerate().map(|(i, e)| (&e.origins, i)).collect();
    if (faces.len(), edges.len()) != (own.faces.len(), own.edges.len()) {
        return None;
    }
    let mut history = History::identity(refit);
    for (face, stitched) in history.faces.iter_mut().zip(&refit.history()?.faces) {
        face.origins = vec![FaceOrigin::Face { operand: 0, face: faces.remove(&stitched.origins)? }];
    }
    for (edge, stitched) in history.edges.iter_mut().zip(&refit.history()?.edges) {
        edge.origins = vec![EdgeOrigin::Edge { operand: 0, edge: edges.remove(&stitched.origins)? }];
    }
    (faces.is_empty() && edges.is_empty()).then_some(history)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_feature_forms::{Cage, primitives::Parameters};

    fn cage(kind: &str, dimensions: [f64; 3], segments: [usize; 3]) -> Cage {
        Parameters { kind: kind.into(), dimensions, segments, ..Default::default() }.build().unwrap()
    }

    /// A design of the Form of `cage`, then `then`, with the Form's body at its end.
    fn evaluated(cage: Cage, then: Vec<FeatureKind>) -> (Document, ModelBody) {
        let definition = crate::forms::Definition {
            placement: Default::default(),
            parameters: Default::default(),
            cage,
            symmetry: None,
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let form = FeatureKind::Form {
            definition: Box::new(definition),
            tolerance: "0.02 mm".into(),
            operation: Operation::NewBody,
            targets: Vec::new(),
            target_features: Vec::new(),
        };
        let mut document = Document::default();
        let id = document.add_feature(form, None).unwrap();
        for kind in then {
            document.add_feature(kind, None).unwrap();
        }
        let mut model = crate::Model::new();
        model.evaluate(&document);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        let body = model.state().bodies.iter().find(|b| b.feature == id).unwrap().clone();
        (document, body)
    }

    fn moved(x: &str, angle: &str) -> FeatureKind {
        FeatureKind::Move {
            bodies: vec!["Body1".into()],
            body_features: Vec::new(),
            translate: [x.into(), "3".into(), "0".into()],
            rotate_axis: Some(Vec3::new(0.6, 0.0, 0.8).into()),
            rotate_about: None,
            origin: None,
            angle: Some(angle.into()),
            copy: false,
            copy_frames: vec![],
            carry: vec![],
            leave: vec![],
            follows_bodies: None,
        }
    }

    /// What the note says where the Form was fitted again.
    const AGAIN: &str = "was fitted again for this";

    fn offset(document: &Document, mb: &ModelBody, picks: &[Vec3]) -> (ModelBody, Vec<Vec3>, String) {
        for_offset(document, &document.evaluation_values(), mb.clone(), picks.to_vec()).unwrap()
    }

    /// For each face and edge of a body fitted again, the Form body's it is named as.
    fn named_as(again: &ModelBody) -> (Vec<usize>, Vec<usize>) {
        let lineage = again.lineage().unwrap();
        assert!(matches!(lineage.operands.as_slice(), [op] if matches!(op.as_ref(), Operand::Body(n) if *n == again.name)));
        let face = |f: &kernel::history::FaceProv| match f.origins.as_slice() {
            [FaceOrigin::Face { operand: 0, face }] => *face,
            other => panic!("{other:?}"),
        };
        let edge = |e: &kernel::history::EdgeProv| match e.origins.as_slice() {
            [EdgeOrigin::Edge { operand: 0, edge }] => *edge,
            other => panic!("{other:?}"),
        };
        (lineage.history.faces.iter().map(face).collect(), lineage.history.edges.iter().map(edge).collect())
    }

    #[test]
    fn a_form_fitted_again_has_the_names_of_the_faces_and_edges_it_lies_on() {
        let open = cage("box", [40.0; 3], [1; 3]).delete_faces(&[0]).unwrap();
        for (name, cage) in [
            ("straight seams", cage("box", [40.0; 3], [3; 3])),
            ("long", cage("box", [160.0, 40.0, 40.0], [4, 1, 1])),
            ("another face order", cage("quadball", [40.0; 3], [2; 3])),
            ("open", open),
            ("several faces a root", cage("cylinder", [40.0; 3], [2; 3])),
        ] {
            let (document, mb) = evaluated(cage, Vec::new());
            let (again, _, note) = offset(&document, &mb, &[]);
            assert!(note.contains(AGAIN), "{name}: {note}");
            assert!(again.body.try_record().unwrap() != mb.body.try_record().unwrap(), "{name}: fitted again");
            let (faces, edges) = named_as(&again);
            // Told independently: where it lies. The fits are each within 0.02 of one surface.
            let near = |p: Option<Vec3>, q: &[Vec3]| q.windows(2).any(|s| p.unwrap().dist_to_segment(s[0], s[1]) < 0.1);
            let (ours, theirs) = (again.body.edge_faces_and_points(), mb.body.edge_faces_and_points());
            for (edge, onto) in edges.iter().enumerate() {
                for t in [0.3, 0.5] {
                    assert!(near(cad_geom::polyline::polyline_point_at(&ours[edge].1, t), &theirs[*onto].1), "{name}: edge {edge} named as {onto}");
                }
            }
            for (face, onto) in faces.iter().enumerate() {
                let rim: Vec<Vec3> = again.body.face_edge_polylines(face).into_iter().flatten().collect();
                let middle = rim.iter().fold(Vec3::ZERO, |sum, p| sum + *p) * (1.0 / rim.len() as f64);
                let on = again.body.closest_to_point(&[face], &[], middle.into()).unwrap().unwrap().to;
                let nearest = mb.body.nearest_face(on.into()).unwrap();
                assert!(nearest.1 == *onto && nearest.0 < 0.05, "{name}: face {face} named as {onto}, on {nearest:?}");
            }
        }
    }

    #[test]
    fn a_form_moved_and_read_from_a_file_is_fitted_again_where_it_is() {
        // Splines alone, then with the flat caps of a cylinder.
        for (kind, dimensions, segments) in [("box", [160.0, 40.0, 40.0], [4, 1, 1]), ("cylinder", [40.0; 3], [2; 3])] {
            let form = || cage(kind, dimensions, segments);
            let (document, mb) = evaluated(form(), Vec::new());
            let at = Vec3::new(90.0, 3.0, 4.0);
            let face = mb.body.nearest_face(at).unwrap().1;
            let pick: Vec3 = mb.body.closest_to_point(&[face], &[], at.into()).unwrap().unwrap().to.into();
            let (unmoved, picked, note) = offset(&document, &mb, &[pick]);
            assert!(note.contains(AGAIN), "{kind}: {note}");
            let (gap, again) = unmoved.body.nearest_face(picked[0]).unwrap();
            assert!(gap < 1e-9 && named_as(&unmoved).0[again] == face, "{kind}");

            let (document, mb) = evaluated(form(), vec![moved("700", "25 deg"), moved("-5", "-70 deg")]);
            // As read from a file that kept only the last state: nothing of the Form's own result.
            let mut read = mb.clone();
            read.body = Body::from_record(mb.body.try_record().unwrap().clone()).unwrap();
            assert!(!read.body.same(&mb.body));
            for mb in [mb, read] {
                let frame = mb.support_frame();
                let (again, picks, note) = offset(&document, &mb, &[crate::apply_point(&frame, pick)]);
                assert!(note.contains(AGAIN), "{kind}: {note}");
                assert!(again.body.is_moved_from(&unmoved.body, &frame), "{kind}");
                assert!(picks[0].dist(crate::apply_point(&frame, picked[0])) < 1e-6, "{kind}");
            }
        }
    }

    fn scaled() -> FeatureKind {
        FeatureKind::Scale {
            bodies: vec!["Body1".into()],
            body_features: Vec::new(),
            origin: Default::default(),
            about: None,
            factor: "1.001".into(),
            factors: None,
            turn: None,
            keeps_thread_records: false,
        }
    }

    #[test]
    fn a_form_changed_after_it_or_without_a_star_point_is_offset_as_it_is() {
        // A scale keeps every face, edge and count; another Form's body does not.
        let (document, scaled) = evaluated(cage("box", [40.0; 3], [3; 3]), vec![scaled()]);
        let (_, other) = evaluated(cage("box", [40.0; 3], [2; 3]), Vec::new());
        for (mb, why) in [(scaled, "it is not the body the Form finishes as, moved or turned as a whole"), (other, FACES_CHANGED)] {
            let (same, _, note) = offset(&document, &mb, &[]);
            assert!(same.body.same(&mb.body) && note.contains("could not be fitted again for this") && note.contains(why), "{note}");
        }

        let (document, mb) = evaluated(cage("torus", [40.0; 3], [8; 3]), Vec::new());
        let (same, _, note) = offset(&document, &mb, &[]);
        assert!(same.body.same(&mb.body) && note.is_empty(), "{note}");
    }

    #[test]
    fn a_wall_that_folds_says_which_fit_of_the_form_it_was_and_keeps_its_code() {
        for (then, which) in [(Vec::new(), AGAIN), (vec![scaled()], "could not be fitted again for this")] {
            let (mut document, mb) = evaluated(cage("box", [40.0; 3], [1; 3]), then);
            let offset = offset(&document, &mb, &[]).0.body;
            let refused = kernel::shell(&offset, &[], 12.0).unwrap_err();
            let code = kernel::failure::code_for(&refused);
            assert!(matches!(refused, kernel::KernelError::WallFolds { .. }) && code.is_some(), "{refused:?} {code:?}");
            let shell = FeatureKind::Shell {
                faces: Vec::new(),
                thickness: "12 mm".into(),
                body: Some("Body1".into()),
                direction: String::new(),
                tangent_chain: false,
            };
            document.add_feature(shell, None).unwrap();
            let mut model = crate::Model::new();
            model.evaluate(&document);
            let result = model.results.last().unwrap();
            let error = result.error.clone().unwrap();
            let words = refused.to_string().split_once("shell").unwrap().1.to_string();
            assert!(error.contains(which) && error.ends_with(&words), "{error}");
            assert_eq!(result.error_code, code);
        }
    }
}
