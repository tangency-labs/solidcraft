//! Recorded ownership changes are evaluated at their timeline position.
use crate::{DocError, Document, Mat, ModelBody, ModelState, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// A profile and references from its component are read through the recorded transfer frame
/// when that component receives the profile's body. Reading live placements would move the
/// source geometry when the component moves, then move the transferred body a second time.
/// All outputs of a constructor must reach the profile's component through the same frame.
/// Independent cross-component references retain their ordinary live placement.
pub(crate) fn profile_frame(doc: &Document, feature: &crate::Feature, sketch: u64) -> Option<Mat> {
    if feature.body_names.is_empty() {
        return None;
    }
    let profile = match &feature.kind {
        crate::FeatureKind::Extrude { sketch, operation: crate::Operation::NewBody, .. }
        | crate::FeatureKind::Revolve { sketch, operation: crate::Operation::NewBody, .. }
        | crate::FeatureKind::Coil { sketch: Some(sketch), operation: crate::Operation::NewBody, .. } => sketch,
        _ => return None,
    };
    let owner = doc.feature(profile.0)?.component;
    if owner == feature.component || (profile.0 != sketch && doc.feature(sketch)?.component != owner) {
        return None;
    }
    let mut frames: std::collections::BTreeMap<&str, (u64, Mat)> =
        feature.body_names.iter().map(|name| (name.as_str(), (feature.component, crate::IDENTITY))).collect();
    let start = doc.feature_index(feature.id)?.saturating_add(1);
    for step in doc.features.iter().take(doc.marker.unwrap_or(usize::MAX)).skip(start).filter(|step| !step.suppressed) {
        let crate::FeatureKind::BodyTransfer { bodies, from, to, transform, .. } = &step.kind else { continue };
        for name in bodies {
            if let Some((component, frame)) = frames.get_mut(name.as_ref()) {
                if *component != *from || !valid_transfer_matrix(transform) {
                    return None;
                }
                *component = *to;
                *frame = crate::mat_mul(transform, frame);
            }
        }
        if frames.values().all(|(component, _)| *component == owner) {
            let (_, first) = frames.values().next()?;
            return frames.values().all(|(_, frame)| frame == first).then(|| crate::mat_inverse(first)).flatten();
        }
    }
    None
}

/// Where a feature's geometry was carried between `source` and `until` in the timeline: the
/// product of the transforms of the body transfers in between that move one of `bodies` (every
/// transfer when `bodies` is empty), and the component the last of them moved into. A pattern
/// placed after a transfer finds the hole it copies in the carried frame, not at its authored
/// spot. `st`, a state after the transfers, tells which of `bodies` are pieces that a transfer
/// took along ([`took_along`]).
pub fn carried_between(doc: &Document, st: &ModelState, source: u64, until: u64, bodies: &[String]) -> (Mat, Option<u64>) {
    let (Some(from), Some(to)) = (doc.feature_index(source), doc.feature_index(until)) else { return (crate::IDENTITY, None) };
    let mut carried = crate::IDENTITY;
    let mut component = None;
    let pieces: Vec<&ModelBody> = bodies.iter().filter_map(|name| st.body(name)).filter(|b| st.split_off_from(b).is_some()).collect();
    for step in doc.features.iter().take(to).skip(from.saturating_add(1)).filter(|step| !step.suppressed) {
        let crate::FeatureKind::BodyTransfer { bodies: moved, to, transform, .. } = &step.kind else { continue };
        let named = || moved.iter().any(|m| bodies.iter().any(|b| b == m.as_ref()));
        let piece = || pieces.iter().any(|b| took_along(doc, st, step, b));
        if valid_transfer_matrix(transform) && (bodies.is_empty() || named() || piece()) {
            carried = crate::mat_mul(transform, &carried);
            component = Some(*to);
        }
    }
    (carried, component)
}

/// The bodies of a state that a cut or a join split off others, under the name of the body each was
/// split off.
pub(crate) struct Pieces<'a> {
    st: &'a ModelState,
    split_off: HashMap<&'a str, Vec<usize>>,
}

impl<'a> Pieces<'a> {
    /// `None` in the many designs where no body is a piece of another.
    pub(crate) fn of(st: &'a ModelState) -> Option<Self> {
        let mut split_off: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, from) in st.split_pieces() {
            split_off.entry(from).or_default().push(i);
        }
        (!split_off.is_empty()).then_some(Self { st, split_off })
    }

    /// The pieces split off `bodies`, and off those pieces in turn, by their place in the state.
    /// One that does not `go` keeps its own pieces with it. A piece that is itself one of `bodies`
    /// is not listed.
    pub(crate) fn along(&self, bodies: &[impl AsRef<str>], go: impl Fn(&ModelBody) -> bool) -> Vec<usize> {
        let mut from: Vec<&str> = bodies.iter().map(AsRef::as_ref).collect();
        let mut seen: HashSet<&str> = from.iter().copied().collect();
        let mut found = Vec::new();
        while let Some(name) = from.pop() {
            for &i in self.split_off.get(name).into_iter().flatten() {
                let Some(piece) = self.st.bodies.get(i) else { continue };
                if !seen.contains(piece.name.as_str()) && go(piece) {
                    seen.insert(&piece.name);
                    from.push(&piece.name);
                    found.push(i);
                }
            }
        }
        found.sort_unstable();
        found
    }
}

/// The pieces split off body `name` in `st`, and off those pieces, which a transfer made there
/// keeps as the ones it leaves ([`crate::FeatureKind::BodyTransfer`]).
pub fn pieces_split_off(st: &ModelState, name: &str) -> Vec<String> {
    let Some(pieces) = Pieces::of(st) else { return Vec::new() };
    pieces.along(&[name], |_| true).into_iter().filter_map(|i| st.bodies.get(i)).map(|b| b.name.clone()).collect()
}

/// The pieces that a transfer of `bodies` from component `from` takes along in `st`, the state
/// before it, by their place there: those split off them that were not there when it was made. They
/// were part of the body it moved, so leaving them would take the part apart when a value changes
/// (#46122). None for a transfer saved without `pieces_left`.
pub(crate) fn later_pieces(doc: &Document, st: &ModelState, bodies: &[impl AsRef<str>], from: u64, pieces_left: Option<&[String]>) -> Vec<usize> {
    let Some(left) = pieces_left else { return Vec::new() };
    let Some(pieces) = Pieces::of(st) else { return Vec::new() };
    let left: HashSet<&str> = left.iter().map(String::as_str).collect();
    pieces.along(bodies, |piece| !left.contains(piece.name.as_str()) && doc.model_body_component(piece) == from)
}

/// Whether transfer `step` moved `body` of `st`, a state after it, without naming it: a piece that
/// it took along ([`later_pieces`]). (A piece that a later Join separates has the feature of the
/// body it was part of, and was moved as part of it.)
pub fn took_along(doc: &Document, st: &ModelState, step: &crate::Feature, body: &ModelBody) -> bool {
    let crate::FeatureKind::BodyTransfer { bodies, from: source, pieces_left: Some(left), .. } = &step.kind else { return false };
    let named = |name: &str| bodies.iter().any(|b| b.0 == name);
    if named(&body.name) {
        return false;
    }
    let mut at = Some(body);
    // No body is split off itself, so there are no more steps up than there are bodies.
    for _ in &st.bodies {
        let Some(piece) = at.filter(|piece| !left.contains(&piece.name)) else { return false };
        let Some(from) = st.split_off_from(piece) else { return false };
        if named(from) {
            // A cut after the transfer splits the body where it is by then, and a transfer before it
            // that names the piece may have put it in another component.
            let between = doc.feature_index(body.feature).zip(doc.feature_index(step.id)).and_then(|(made, moved)| doc.features.get(made..moved));
            return between.is_some_and(|steps| {
                let put = steps.iter().rev().filter(|g| !g.suppressed).find_map(|g| match &g.kind {
                    crate::FeatureKind::BodyTransfer { bodies, to, .. } if bodies.iter().any(|b| b.0 == body.name) => Some(to),
                    _ => None,
                });
                put.is_none_or(|to| to == source)
            });
        }
        at = st.body(from);
    }
    false
}

pub fn valid_transfer_matrix(m: &Mat) -> bool {
    crate::is_placement(m)
}

/// Validate the stored boundary before allocation, loading, or evaluation.
pub fn validate_body_transfer(doc: &Document, bodies: &[String], from: u64, to: u64, transform: &Mat) -> Result<()> {
    if bodies.is_empty()
        || bodies.len() > 1000
        || bodies.iter().any(|name| name.trim().is_empty() || name.len() > 512 || name.chars().any(char::is_control))
        || bodies.iter().collect::<BTreeSet<_>>().len() != bodies.len()
        || !valid_transfer_matrix(transform)
        || [from, to].iter().any(|id| *id != 0 && !doc.components.iter().any(|c| c.id == *id))
    {
        return Err(DocError::Invalid("invalid body transfer boundary".into()));
    }
    Ok(())
}

/// The components that are left without a body because a suppressed feature makes it: where the
/// transfers before the marker last moved such a body. Lists count these as switched off
/// ([`crate::bom::suppressing_components`]), as they do a part whose own feature is suppressed.
pub(crate) fn switched_off_destinations(doc: &Document) -> impl Iterator<Item = u64> {
    let mut unmade: BTreeSet<&str> = BTreeSet::new();
    let mut at: BTreeMap<&str, u64> = BTreeMap::new();
    for f in doc.features.iter().take(doc.marker.unwrap_or(usize::MAX)) {
        if f.suppressed {
            unmade.extend(f.made_names());
        } else if let crate::FeatureKind::BodyTransfer { bodies, to, .. } = &f.kind {
            at.extend(bodies.iter().map(AsRef::<str>::as_ref).filter(|name| unmade.contains(name)).map(|name| (name, *to)));
        }
    }
    at.into_values()
}

/// Moves the bodies in `st`, which the evaluator discards when this fails (so it is changed in
/// place rather than copied: a copy of every body for each moved one was most of the cost). A body
/// whose maker before `feature` is suppressed is left out with a warning, as Combine leaves out
/// such a tool (#13474). The pieces split off the bodies since the transfer was made go with them
/// ([`later_pieces`]).
pub(crate) fn evaluate(
    doc: &Document,
    st: &mut ModelState,
    feature: &crate::Feature,
    bodies: &[String],
    from: u64,
    to: u64,
    transform: Mat,
    pieces_left: Option<&[String]>,
    warning: &mut Option<String>,
) -> Result<()> {
    validate_body_transfer(doc, bodies, from, to, &transform)?;
    let later = later_pieces(doc, st, bodies, from, pieces_left);
    let carried = |old: &ModelBody| -> Result<ModelBody> {
        let shape = if crate::is_identity(&transform) { old.body.clone() } else { solidcraft_kernel::transform_matrix(&old.body, transform)? };
        let mut body = ModelBody::new(old.name.clone(), shape, old.feature);
        body.component = to;
        body.transferred = true;
        body.separated_from = old.separated_from.clone();
        body.source_name = old.source_name.clone();
        body.source_transform = crate::mat_mul(&transform, &old.source_transform).into();
        body.support_frame = old.support_frame.as_ref().map(|s| std::sync::Arc::new(crate::mat_mul(&transform, s)));
        body.imported = old.imported.clone();
        body.repair_issue = old.repair_issue.clone();
        body.names = crate::naming::NameCell::same(old).moved_by(&transform);
        body.drawn_as_moved(old, &transform);
        Ok(body)
    };
    let mut names = bodies.to_vec();
    let mut moved = Vec::with_capacity(bodies.len() + later.len());
    for name in bodies {
        let Some((slot, old)) = st.bodies.iter().enumerate().find(|(_, b)| b.name == *name) else {
            if crate::eval::body_made_by_suppressed_feature(doc, feature, name) {
                crate::eval::append_warning(warning, format!("`{name}` is left out: the feature that makes it is suppressed"));
                continue;
            }
            return Err(DocError::Unknown(format!("transferred body `{name}`")));
        };
        if doc.model_body_component(old) != from {
            return Err(DocError::Invalid(format!("body `{name}` no longer belongs to transfer source component {from}")));
        }
        moved.push((slot, carried(old)?));
    }
    for slot in later {
        let Some(old) = st.bodies.get(slot) else { continue };
        let mut body = carried(old)?;
        // The piece still takes its material and look from the body it was split off.
        body.split_from.clone_from(&old.split_from);
        names.push(body.name.clone());
        moved.push((slot, body));
    }
    for (slot, body) in moved {
        if let Some(b) = st.bodies.get_mut(slot) {
            *b = body;
        }
    }
    // (it takes 1000 names at a time, the most a transfer has)
    names.chunks(1000).try_for_each(|names| crate::body_transfer_sheet::remap_sheet_metadata(st, names, &transform))
}

#[cfg(test)]
#[path = "body_transfer_pieces_tests.rs"]
mod pieces_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transferred_coil_keeps_its_recorded_profile_frame() {
        use crate::{AxisRef, BodyName, FeatureKind, Model, PlaneRef, rigid, world_state};
        use cad_values::{Vec2, Vec3};

        for use_sketch_axis in [false, true] {
            let mut doc = Document::new("transferred coil");
            let destination = doc.add_component(Some("Profile part"), 0).unwrap();
            let placement = |y, z| rigid(Vec3::new(0., y, z), Vec3::ZERO, Vec3::Z, 0.);
            doc.occurrences.iter_mut().find(|o| o.component == destination).unwrap().transform = placement(0., 7.);
            let mut profile = crate::sketch::Sketch::new();
            profile.add_circle(Vec2::new(20., 0.), 1., None, None).unwrap();
            let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "YZ".into() }, sketch: profile }, None).unwrap();
            doc.feature_mut(sketch).unwrap().component = destination;
            let axis_ref = use_sketch_axis.then(|| AxisRef::SketchAxis { axis: "y".into() });
            let coil = serde_json::from_value(serde_json::json!({
                "type": "coil", "base": ["0", "0", "0"], "sketch": sketch, "axis_ref": axis_ref,
                "pitch": "8", "turns": "2", "operation": "new_body"
            }))
            .unwrap();
            let coil = doc.add_feature(coil, Some("Coil")).unwrap();
            doc.feature_mut(coil).unwrap().body_names = vec!["Coil".into()];
            let transfer = doc
                .add_feature(
                    FeatureKind::BodyTransfer {
                        bodies: vec![BodyName("Coil".into())],
                        from: 0,
                        to: destination,
                        transform: placement(0., -7.),
                        pieces_left: None,
                    },
                    None,
                )
                .unwrap();

            let mut model = Model::new();
            let check = |model: &mut Model, doc: &Document, owner, min_z: f64| {
                model.evaluate(doc);
                let errors: Vec<_> = model.results.iter().filter_map(|r| r.error.as_ref()).collect();
                assert!(errors.is_empty(), "{errors:?}");
                let world = world_state(doc, &model.state()).unwrap();
                let body = world.body("Coil").unwrap();
                assert_eq!(body.component, owner);
                let bounds = body.body.exact_bounds().unwrap();
                // The coil starts one section radius below its profile centre and rises by 16 mm.
                assert!((bounds.min.z - min_z).abs() < 1e-6 && (bounds.max.z - (min_z + 18.)).abs() < 1e-6, "{bounds:?}");
                bounds
            };
            let before = check(&mut model, &doc, destination, 6.);
            let dy = if use_sketch_axis { 40. } else { 0. };
            doc.occurrences.iter_mut().find(|o| o.component == destination).unwrap().transform = placement(dy, 47.);
            let after = check(&mut model, &doc, destination, 46.);
            assert!((after.min.y - before.min.y - dy).abs() < 1e-6 && (after.max.y - before.max.y - dy).abs() < 1e-6, "{before:?} -> {after:?}");

            // Without the transfer, the coil is back in the root and uses the live sketch frame.
            doc.feature_mut(transfer).unwrap().suppressed = true;
            let live = check(&mut model, &doc, 0, 46.);
            assert!((live.min.y - after.min.y).abs() < 1e-6 && (live.max.y - after.max.y).abs() < 1e-6, "{live:?}");
        }
    }

    #[test]
    fn a_transferred_coil_keeps_a_separate_axis_in_the_profile_component_frame() {
        use crate::{BodyName, FeatureKind, Model, PlaneRef, rigid, world_state};
        use cad_values::{Vec2, Vec3};

        for independent_axis in [false, true] {
            let mut doc = Document::new("transferred coil with a separate axis sketch");
            let profile_owner = doc.add_component(Some("Profile part"), 0).unwrap();
            let axis_owner = if independent_axis { doc.add_component(Some("Axis part"), 0).unwrap() } else { profile_owner };
            let plane = || PlaneRef::Origin { name: "YZ".into() };
            let mut profile = crate::sketch::Sketch::new();
            profile.add_circle(Vec2::new(20., 0.), 1., None, None).unwrap();
            let sketch = doc.add_feature(FeatureKind::Sketch { plane: plane(), sketch: profile }, None).unwrap();
            doc.feature_mut(sketch).unwrap().component = profile_owner;
            let mut line = crate::sketch::Sketch::new();
            line.add_line(Vec2::ZERO, Vec2::new(0., 10.), None, None, Some("l1")).unwrap();
            let axis_sketch = doc.add_feature(FeatureKind::Sketch { plane: plane(), sketch: line }, None).unwrap();
            doc.feature_mut(axis_sketch).unwrap().component = axis_owner;
            let coil = serde_json::from_value(serde_json::json!({
                "type": "coil", "base": ["0", "0", "0"], "sketch": sketch,
                "axis_ref": {"type": "sketch_line", "sketch": axis_sketch, "curve": "l1"},
                "pitch": "8", "turns": "2", "operation": "new_body"
            }))
            .unwrap();
            let coil = doc.add_feature(coil, Some("Coil")).unwrap();
            doc.feature_mut(coil).unwrap().body_names = vec!["Coil".into()];
            let transfer = |from, to| FeatureKind::BodyTransfer {
                bodies: vec![BodyName("Coil".into())],
                from,
                to,
                transform: crate::IDENTITY,
                pieces_left: None,
            };
            doc.add_feature(transfer(0, profile_owner), None).unwrap();
            if independent_axis {
                doc.add_feature(transfer(profile_owner, axis_owner), None).unwrap();
            }

            let mut model = Model::new();
            model.evaluate(&doc);
            doc.occurrences.iter_mut().find(|o| o.component == axis_owner).unwrap().transform =
                rigid(Vec3::new(0., 10., 0.), Vec3::ZERO, Vec3::Z, 0.);
            model.evaluate(&doc);
            let errors: Vec<_> = model.results.iter().filter_map(|r| r.error.as_ref()).collect();
            assert!(errors.is_empty(), "{errors:?}");
            let world = world_state(&doc, &model.state()).unwrap();
            let body = world.body("Coil").unwrap();
            assert_eq!(body.component, axis_owner);
            // The section adds 1 mm to the axis radius. An axis in the profile's component
            // keeps its recorded 20 mm radius. An independent axis moves 10 mm toward the profile.
            let half_width = if independent_axis { 11. } else { 21. };
            let bounds = body.body.exact_bounds().unwrap();
            assert!((bounds.max.x - half_width).abs() < 1e-6, "independent axis: {independent_axis}, {bounds:?}");
        }
    }

    #[test]
    fn a_transferred_coil_keeps_a_construction_axis_in_the_profile_component_frame() {
        use crate::{BodyName, FeatureKind, Model, PlaneRef, rigid, world_state};
        use cad_values::{Vec2, Vec3};

        for independent_axis in [false, true] {
            let mut doc = Document::new("transferred coil on a construction axis");
            let destination = doc.add_component(Some("Profile part"), 0).unwrap();
            let axis_owner = if independent_axis { doc.add_component(Some("Axis part"), 0).unwrap() } else { destination };
            let placement = |y| rigid(Vec3::new(0., y, 0.), Vec3::ZERO, Vec3::Z, 0.);
            if independent_axis {
                doc.occurrences.iter_mut().find(|o| o.component == axis_owner).unwrap().transform = placement(7.);
            }
            let mut profile = crate::sketch::Sketch::new();
            profile.add_circle(Vec2::new(20., 0.), 1., None, None).unwrap();
            let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "YZ".into() }, sketch: profile }, None).unwrap();
            doc.feature_mut(sketch).unwrap().component = destination;
            let axis = serde_json::from_value(serde_json::json!({
                "type": "construction_axis", "def": {"type": "two_points",
                    "a": {"type": "point", "p": [0, 0, 0]}, "b": {"type": "point", "p": [0, 0, 1]}}
            }))
            .unwrap();
            let axis = doc.add_feature(axis, Some("Winding axis")).unwrap();
            doc.feature_mut(axis).unwrap().component = axis_owner;
            let coil = serde_json::from_value(serde_json::json!({
                "type": "coil", "base": ["0", "0", "0"], "sketch": sketch,
                "axis_ref": {"type": "construction", "feature": axis},
                "pitch": "8", "turns": "2", "operation": "new_body"
            }))
            .unwrap();
            let coil = doc.add_feature(coil, Some("Coil")).unwrap();
            doc.feature_mut(coil).unwrap().body_names = vec!["Coil".into()];
            doc.add_feature(
                FeatureKind::BodyTransfer {
                    bodies: vec![BodyName("Coil".into())],
                    from: 0,
                    to: destination,
                    transform: placement(-7.),
                    pieces_left: None,
                },
                None,
            )
            .unwrap();

            let mut model = Model::new();
            let half_width = |model: &mut Model, doc: &Document| {
                model.evaluate(doc);
                let errors: Vec<_> = model.results.iter().filter_map(|r| r.error.as_ref()).collect();
                assert!(errors.is_empty(), "{errors:?}");
                let world = world_state(doc, &model.state()).unwrap();
                let body = world.body("Coil").unwrap();
                assert_eq!(body.component, destination);
                body.body.exact_bounds().unwrap().max.x
            };
            assert!((half_width(&mut model, &doc) - 21.).abs() < 1e-6);
            doc.occurrences.iter_mut().find(|o| o.component == destination).unwrap().transform = placement(10.);
            if independent_axis {
                doc.occurrences.iter_mut().find(|o| o.component == axis_owner).unwrap().transform = placement(17.);
            }
            // The destination's axis retains the profile's recorded 20 mm radius.
            // A separate axis moves 10 mm toward the profile, reducing that radius to 10 mm.
            let expected = if independent_axis { 11. } else { 21. };
            let after = half_width(&mut model, &doc);
            assert!((after - expected).abs() < 1e-6, "independent axis: {independent_axis}, half width: {after}");
        }
    }

    #[test]
    fn invalid_transfer_constructor_preserves_document_and_allocator() {
        let mut doc = Document::default();
        let before = doc.to_json();
        let mut scaled = crate::IDENTITY;
        scaled[0][0] = 2.0;
        for (bodies, from, transform) in [
            (vec!["Block".into()], 42, crate::IDENTITY),
            (vec!["Block".into(), "Block".into()], 0, crate::IDENTITY),
            (vec![String::new()], 0, crate::IDENTITY),
            (vec!["   ".into()], 0, crate::IDENTITY),
            (vec!["bad\nname".into()], 0, crate::IDENTITY),
            (vec!["Block".into()], 0, scaled),
        ] {
            assert!(
                doc.add_feature(
                    crate::FeatureKind::BodyTransfer {
                        bodies: bodies.into_iter().map(crate::BodyName).collect(),
                        from,
                        to: 0,
                        transform,
                        pieces_left: None
                    },
                    None
                )
                .is_err()
            );
            assert_eq!(doc.to_json(), before);
        }
    }
}
