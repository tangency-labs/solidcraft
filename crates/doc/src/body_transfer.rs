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
/// moved without naming them ([`took_along`]).
pub fn carried_between(doc: &Document, st: &ModelState, source: u64, until: u64, bodies: &[String]) -> (Mat, Option<u64>) {
    let (Some(from), Some(to)) = (doc.feature_index(source), doc.feature_index(until)) else { return (crate::IDENTITY, None) };
    let mut carried = crate::IDENTITY;
    let mut component = None;
    let along: HashSet<u64> = bodies.iter().filter_map(|name| st.body(name)).flat_map(|body| took_along(doc, st, body)).collect();
    for step in doc.features.iter().take(to).skip(from.saturating_add(1)).filter(|step| !step.suppressed) {
        let crate::FeatureKind::BodyTransfer { bodies: moved, to, transform, .. } = &step.kind else { continue };
        let named = || moved.iter().any(|m| bodies.iter().any(|b| b == m.as_ref()));
        if valid_transfer_matrix(transform) && (bodies.is_empty() || named() || along.contains(&step.id)) {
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

/// What a transfer of body `name` of `st`, the model of `doc`, keeps as `pieces_left`
/// ([`crate::FeatureKind::BodyTransfer`]): the pieces split off it, and off those pieces. One that
/// a step between used up (a Remove, a Join) counts too: with that step switched off it comes back
/// where it was. Of a body that is a piece itself, also the name of the one it was split off.
/// Empty for a body that nothing was split off: it is moved whole.
pub fn pieces_split_off(doc: &Document, st: &ModelState, name: &str) -> Vec<String> {
    let split = st.split_from_each(doc);
    let mut found: BTreeSet<&str> = BTreeSet::new();
    let mut from = vec![name];
    while let Some(of) = from.pop() {
        for &piece in split.get(of).into_iter().flatten() {
            if piece != name && found.insert(piece) {
                from.push(piece);
            }
        }
    }
    found.extend(st.body(name).and_then(|body| st.split_off_from(body)));
    found.into_iter().map(str::to_string).collect()
}

/// Whether a transfer with this `pieces_left` takes along the pieces split off its bodies since:
/// only one that moved them whole, for then each was part of what it moved.
///
/// A change of a cut hands the names out anew. Where a transfer left `Bar (1)` and a slot before
/// that cut goes through too, the piece it left is `Bar (2)`, and `Bar (1)` is a piece of the bar
/// it moved. Which is which isn't known, so both stay where they were, and the transfer says so
/// ([`pieces_left_notes`]).
fn takes_later_pieces(pieces_left: Option<&[String]>) -> bool {
    pieces_left.is_some_and(<[String]>::is_empty)
}

/// The pieces that a transfer of `bodies` from component `from` takes along in `st`, the state
/// before it, by their place there: those split off them since it was made. They were part of the
/// body it moved, so leaving them would take the part apart when a value changes (#46122). None
/// where that isn't known ([`takes_later_pieces`]), as in a transfer saved without `pieces_left`.
pub(crate) fn later_pieces(doc: &Document, st: &ModelState, bodies: &[impl AsRef<str>], from: u64, pieces_left: Option<&[String]>) -> Vec<usize> {
    let pieces = takes_later_pieces(pieces_left).then(|| Pieces::of(st)).flatten();
    pieces.map(|pieces| pieces.along(bodies, |piece| doc.model_body_component(piece) == from)).unwrap_or_default()
}

/// A body that [`took_along`] follows through the timeline: the place of the step that split it
/// off, and the component it is in by then, once that is known.
struct Followed<'a> {
    name: &'a str,
    split: usize,
    at: Option<u64>,
}

/// The transfers that moved `body` of `st`, a state after them, without naming it, by id: those of
/// a body it was split off that took it along ([`later_pieces`]). None for a body that is no piece.
pub fn took_along(doc: &Document, st: &ModelState, body: &ModelBody) -> Vec<u64> {
    // The piece, the one it was split off if that is a piece too, and so on up to a whole body. No
    // body is split off itself, so there are no more steps up than there are bodies.
    let mut line: Vec<Followed<'_>> = Vec::new();
    let mut whole = body.name.as_str();
    let mut at = Some(body);
    for _ in &st.bodies {
        let Some((piece, from)) = at.and_then(|piece| Some((piece, st.split_off_from(piece)?))) else { break };
        let Some(split) = doc.feature_index(st.split_by(piece)) else { break };
        line.push(Followed { name: &piece.name, split, at: None });
        whole = from;
        at = st.body(from);
    }
    let Some(first) = line.last().map(|piece| piece.split) else { return Vec::new() };
    line.push(Followed { name: whole, split: first, at: None });
    line.reverse();
    let mut along = Vec::new();
    for (i, step) in doc.features.iter().enumerate().skip(first.saturating_add(1)).filter(|(_, step)| !step.suppressed) {
        let crate::FeatureKind::BodyTransfer { bodies, from, to, pieces_left, .. } = &step.kind else { continue };
        let named = |name: &str| bodies.iter().any(|b| b.0 == name);
        if !line.iter().any(|body| named(body.name)) {
            continue;
        }
        let takes = takes_later_pieces(pieces_left.as_deref());
        // Where the one each was split off is before this step, and whether the step moves that.
        // Until one of them is moved they are all in one component: where it is moved from.
        let (mut before, mut moved) = (Some(*from), false);
        for body in &mut line {
            // A piece is first where the body it was split off is.
            if body.split < i && body.at.is_none() {
                body.at = before;
            }
            before = body.at;
            moved = before == Some(*from) && (named(body.name) || (moved && takes));
            if moved {
                body.at = Some(*to);
            }
        }
        if moved && !named(&body.name) {
            along.push(step.id);
        }
    }
    along
}

/// What each transfer of the timeline says of the pieces of its bodies that are still where it
/// moved those from in `st`, the finished model, when it does not list them all as left: it isn't
/// known then which were part of what it moved ([`takes_later_pieces`]). By the transfer's id.
/// Information, not a warning: such a piece is where it always was, and may be meant to be.
pub fn pieces_left_notes(doc: &Document, st: &ModelState) -> BTreeMap<u64, String> {
    let mut notes = BTreeMap::new();
    let Some(pieces) = Pieces::of(st) else { return notes };
    let steps = doc.features.iter().enumerate().take(doc.marker.unwrap_or(usize::MAX)).filter(|(_, step)| !step.suppressed);
    for (i, step) in steps {
        let crate::FeatureKind::BodyTransfer { bodies, from, pieces_left, .. } = &step.kind else { continue };
        let listed: HashSet<&str> = pieces_left.iter().flatten().map(String::as_str).collect();
        // (one split off after the transfer was not there to be taken)
        let stayed = |piece: &&ModelBody| {
            doc.model_body_component(piece) == *from
                && doc.feature_index(st.split_by(piece)).is_some_and(|split| split < i)
                && !took_along(doc, st, piece).contains(&step.id)
        };
        // A listed piece keeps its own pieces with it: those are not told of.
        let unlisted = pieces.along(bodies, |piece| !listed.contains(piece.name.as_str()));
        if !unlisted.into_iter().filter_map(|at| st.bodies.get(at)).any(|piece| stayed(&piece)) {
            continue;
        }
        let all = pieces.along(bodies, |_| true);
        let left: Vec<&str> = all.into_iter().filter_map(|at| st.bodies.get(at)).filter(stayed).map(|b| b.name.as_str()).collect();
        let why = match pieces_left {
            None => {
                "This step was saved before a transfer took such pieces along. With timeline.edit, set its `pieces_left` to [] to take them, or to \
                 their names to keep them there."
            }
            Some(_) => {
                "The body was in pieces already when this step was made, and a change of the cuts hands out the names of the pieces anew, so which of \
                 these were part of what it moved isn't known. With timeline.edit, add those to `bodies` of this step to take them, and list the \
                 others in its `pieces_left` to keep them there."
            }
        };
        notes.insert(step.id, format!("pieces of the moved bodies left where they were: {}. {why}", crate::eval::quoted_bodies(&left)));
    }
    notes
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

/// Validate the names a transfer keeps as `pieces_left` before they are allocated or loaded. A cut
/// can leave many more pieces than one transfer moves, and a piece's name is a little longer than
/// that of the body it was split off, so neither may refuse a transfer that used to be made. A name
/// may stand there twice: that of a piece used up, which another was given since.
pub fn validate_pieces_left(pieces_left: Option<&[String]>) -> Result<()> {
    let names = pieces_left.unwrap_or_default();
    if names.len() > 100_000 || names.iter().any(|name| name.trim().is_empty() || name.len() > 1024 || name.chars().any(char::is_control)) {
        return Err(DocError::Invalid("invalid list of the pieces a body transfer leaves".into()));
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
    validate_pieces_left(pieces_left)?;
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
mod tests {
    use super::*;
    use crate::{BodyName, FeatureKind, IDENTITY, Model};
    use serde_json::json;

    #[test]
    fn a_transferred_coil_keeps_its_recorded_profile_frame() {
        use crate::{AxisRef, PlaneRef, rigid, world_state};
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

    // The pieces that a size change splits off a body after the body was moved (#46122).
    //
    // A bar of 60 x 20 x 10 mm has a slot 10 mm wide at x = 30 to 40. Cut 10 mm deep it leaves pieces
    // of 30 x 20 x 10 = 6000 and 20 x 20 x 10 = 4000 mm³; 5 mm deep, one body of 11000 mm³.

    /// The list of a transfer that moved a body whole: a piece that comes later goes along.
    const WHOLE: &[&str] = &[];

    fn box_kind(corner: [f64; 3], size: [f64; 3], operation: &str) -> FeatureKind {
        let [length, width, height] = size.map(|v| v.to_string());
        let kind = json!({"type": "box", "corner": corner, "length": length, "width": width, "height": height, "operation": operation});
        serde_json::from_value(kind).unwrap()
    }

    /// A step that cuts `body` only. Where it splits it, the largest piece keeps the name, as with a
    /// cut made in the program now.
    fn cut(doc: &mut Document, name: &str, kind: FeatureKind, body: &str) -> u64 {
        let id = doc.add_feature(kind, Some(name)).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.participants = vec![body.into()];
        f.name_kept_by = Some(Vec::new());
        id
    }

    fn slot(depth: f64) -> FeatureKind {
        box_kind([30.0, -5.0, 10.0 - depth], [10.0, 30.0, depth], "cut")
    }

    /// The bar and its slot, `depth` deep, with the slot's id.
    fn bar(depth: f64) -> (Document, u64) {
        let mut doc = Document::new("a bar cut in two");
        let bar = doc.add_feature(box_kind([0.0; 3], [60.0, 20.0, 10.0], "new_body"), Some("Bar")).unwrap();
        doc.feature_mut(bar).unwrap().body_names = vec!["Bar".into()];
        let id = cut(&mut doc, "Slot", slot(depth), "Bar");
        (doc, id)
    }

    fn up(z: f64) -> Mat {
        let mut up = IDENTITY;
        up[3][2] = z;
        up
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    /// A transfer of `bodies` between components that puts them `z` higher.
    fn transfer(doc: &mut Document, bodies: &[&str], from: u64, to: u64, z: f64, pieces_left: Option<&[&str]>) -> u64 {
        let bodies = bodies.iter().map(|b| BodyName(b.to_string())).collect();
        let kind = FeatureKind::BodyTransfer { bodies, from, to, transform: up(z), pieces_left: pieces_left.map(names) };
        let id = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(id).unwrap().component = to;
        id
    }

    /// The bar with its slot `depth` deep, put into a component, Part, 100 mm up. Returned with the
    /// slot, the component and the transfer.
    fn moved_bar(depth: f64, pieces_left: Option<&[&str]>) -> (Document, u64, u64, u64) {
        let (mut doc, slot) = bar(depth);
        let part = doc.add_component(Some("Part"), 0).unwrap();
        let moved = transfer(&mut doc, &["Bar"], 0, part, 100.0, pieces_left);
        (doc, slot, part, moved)
    }

    /// Each body of `state`: where it belongs, how high it lies and its volume.
    fn told(doc: &Document, state: &ModelState) -> Vec<String> {
        let mut told: Vec<_> = state
            .bodies
            .iter()
            .map(|b| {
                let owner = match doc.model_body_component(b) {
                    0 => "the design",
                    id => doc.components.iter().find(|c| c.id == id).unwrap().name.as_str(),
                };
                // (+ 0.0 makes a zero of either sign the same)
                let z = (b.body.exact_bounds().unwrap().min.z * 1e3).round() / 1e3 + 0.0;
                format!("{} in {owner} at z {z}: {}", b.name, b.body.volume_at(0.0).unwrap().round())
            })
            .collect();
        told.sort();
        told
    }

    /// The bodies `model` has once it is brought up to `doc`, which are those of a model built anew.
    /// No step has an error, and no transfer a warning.
    fn built(model: &mut Model, doc: &Document) -> Vec<String> {
        model.evaluate(doc);
        for r in &model.results {
            assert!(r.error.is_none(), "{}: {:?}", r.name, r.error);
            let transfer = matches!(doc.feature(r.id).unwrap().kind, FeatureKind::BodyTransfer { .. });
            assert!(!transfer || r.warning.is_none(), "{}: {:?}", r.name, r.warning);
        }
        let now = told(doc, &model.state());
        let mut anew = Model::new();
        anew.evaluate(doc);
        assert_eq!(now, told(doc, &anew.state()), "as built anew");
        now
    }

    /// What step `id` says of the pieces it leaves.
    fn said(doc: &Document, model: &Model, id: u64) -> Option<String> {
        pieces_left_notes(doc, &model.state()).remove(&id)
    }

    /// The transfer takes the piece along, and the slot made shallow again gives the one body back.
    #[test]
    fn a_piece_split_off_later_goes_with_its_body() {
        let (mut doc, id, _, moved) = moved_bar(5.0, Some(WHOLE));
        let mut model = Model::new();
        for _ in 0..2 {
            doc.feature_mut(id).unwrap().kind = slot(5.0);
            assert_eq!(built(&mut model, &doc), ["Bar in Part at z 100: 11000"]);
            doc.feature_mut(id).unwrap().kind = slot(10.0);
            assert_eq!(built(&mut model, &doc), ["Bar (1) in Part at z 100: 4000", "Bar in Part at z 100: 6000"]);
            assert_eq!(said(&doc, &model, moved), None);
        }
    }

    /// A piece that was there and not taken stays where it is, before and after the slot was shallow.
    #[test]
    fn a_piece_left_out_on_purpose_stays() {
        let (mut doc, id, _, moved) = moved_bar(10.0, Some(&["Bar (1)"]));
        let mut model = Model::new();
        let apart = ["Bar (1) in the design at z 0: 4000", "Bar in Part at z 100: 6000"];
        assert_eq!(built(&mut model, &doc), apart);
        doc.feature_mut(id).unwrap().kind = slot(5.0);
        assert_eq!(built(&mut model, &doc), ["Bar in Part at z 100: 11000"]);
        doc.feature_mut(id).unwrap().kind = slot(10.0);
        assert_eq!(built(&mut model, &doc), apart);
        assert_eq!(said(&doc, &model, moved), None, "it was meant");
    }

    /// A second slot cuts the 4000 mm³ piece into 10 x 20 x 10 = 2000 and 8 x 20 x 10 = 1600 mm³, and a
    /// notch takes 4 x 20 x 5 = 400 mm³ off the last. That piece goes where the one it was split off
    /// goes, also once the notch has changed it.
    #[test]
    fn a_piece_of_a_piece_goes_where_that_piece_goes() {
        let pieces = || {
            let (mut doc, _) = bar(10.0);
            cut(&mut doc, "Second slot", box_kind([50.0, -5.0, 0.0], [2.0, 30.0, 10.0], "cut"), "Bar (1)");
            cut(&mut doc, "Notch", box_kind([54.0, -5.0, 5.0], [4.0, 30.0, 5.0], "cut"), "Bar (1) (1)");
            doc
        };
        for (left, expected) in [
            (WHOLE, ["Bar (1) (1) in Part at z 100: 1200", "Bar (1) in Part at z 100: 2000", "Bar in Part at z 100: 6000"]),
            (&["Bar (1)"][..], ["Bar (1) (1) in the design at z 0: 1200", "Bar (1) in the design at z 0: 2000", "Bar in Part at z 100: 6000"]),
        ] {
            let mut doc = pieces();
            let part = doc.add_component(Some("Part"), 0).unwrap();
            let moved = transfer(&mut doc, &["Bar"], 0, part, 100.0, Some(left));
            let mut model = Model::new();
            assert_eq!(built(&mut model, &doc), expected, "left: {left:?}");
            assert_eq!(said(&doc, &model, moved), None, "left: {left:?}");
        }
        // What a transfer made of each keeps: also the body that a piece was split off.
        let doc = pieces();
        let mut model = Model::new();
        model.evaluate(&doc);
        let left = |name: &str| pieces_split_off(&doc, &model.state(), name);
        assert_eq!(left("Bar"), ["Bar (1)", "Bar (1) (1)"]);
        assert_eq!(left("Bar (1)"), ["Bar", "Bar (1) (1)"]);
        assert_eq!(left("Bar (1) (1)"), ["Bar (1)"]);
    }

    /// Moved on into another component, the bar takes the later piece along there too. One that
    /// either transfer left stays where that one left it, and only the steps that moved the piece count
    /// as having carried it.
    #[test]
    fn a_second_transfer_takes_the_later_piece_on() {
        let here = "Bar (1) in the design at z 0: 4000";
        for (first, second, piece, carried) in [
            (Some(WHOLE), WHOLE, "Bar (1) in Other at z 110: 4000", 2),
            (Some(WHOLE), &["Bar (1)"][..], "Bar (1) in Part at z 100: 4000", 1),
            (Some(&["Bar (1)"][..]), WHOLE, here, 0),
            (None, WHOLE, here, 0),
        ] {
            let (mut doc, id, part, one) = moved_bar(10.0, first);
            let other = doc.add_component(Some("Other"), 0).unwrap();
            let two = transfer(&mut doc, &["Bar"], part, other, 10.0, Some(second));
            let last = doc.add_feature(box_kind([200.0, 0.0, 0.0], [5.0; 3], "new_body"), Some("Last")).unwrap();
            let mut model = Model::new();
            let what = format!("the transfers leave {first:?} and {second:?}");
            let bodies = built(&mut model, &doc);
            assert!(bodies.iter().any(|b| b == piece), "{what}: {bodies:?}");
            assert!(bodies.iter().any(|b| b == "Bar in Other at z 110: 6000"), "{what}: {bodies:?}");

            let state = model.state();
            assert_eq!(took_along(&doc, &state, state.body("Bar (1)").unwrap()), [one, two][..carried], "{what}");
            assert!(took_along(&doc, &state, state.body("Bar").unwrap()).is_empty(), "{what}: the steps name it");
            let at = |name: &str| carried_between(&doc, &state, id, last, &names(&[name]));
            assert_eq!(at("Bar"), (up(110.0), Some(other)), "{what}");
            let to = [(IDENTITY, None), (up(100.0), Some(part)), (up(110.0), Some(other))][carried];
            assert_eq!(at("Bar (1)"), to, "{what}");
            assert_eq!(doc.body_component_in(&state, "Bar (1)", id), to.1.unwrap_or(0), "{what}");
        }
    }

    /// A design saved before the list was kept moves no body it did not move, and its transfer names
    /// the piece it leaves: as long as it is left, and also in a model read from the file.
    #[test]
    fn a_transfer_saved_without_the_list_leaves_the_piece_and_says_so() {
        let note = "pieces of the moved bodies left where they were: `Bar (1)`. This step was saved before a transfer took such pieces along. \
                    With timeline.edit, set its `pieces_left` to [] to take them, or to their names to keep them there.";
        let (doc, id, part, moved) = moved_bar(5.0, None);
        assert!(!doc.to_json().contains("pieces_left"), "nothing is added to such a design");
        let mut doc = Document::from_json(&doc.to_json()).unwrap();
        let mut model = Model::new();
        assert_eq!(built(&mut model, &doc), ["Bar in Part at z 100: 11000"]);
        assert_eq!(said(&doc, &model, moved), None);

        doc.feature_mut(id).unwrap().kind = slot(10.0);
        let apart = ["Bar (1) in the design at z 0: 4000", "Bar in Part at z 100: 6000"];
        assert_eq!(built(&mut model, &doc), apart);
        assert_eq!(said(&doc, &model, moved).as_deref(), Some(note));
        let opened = Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();
        assert_eq!((told(&doc, &opened.state()), said(&doc, &opened, moved).as_deref()), (names(&apart), Some(note)));

        // Shallow again, there is no piece to name.
        let mut shallow = doc.clone();
        shallow.feature_mut(id).unwrap().kind = slot(5.0);
        assert_eq!(built(&mut model, &shallow), ["Bar in Part at z 100: 11000"]);
        assert_eq!(said(&shallow, &model, moved), None);

        // A later step that moves the piece has dealt with it.
        let mut followed = doc.clone();
        transfer(&mut followed, &["Bar (1)"], 0, part, 100.0, Some(&["Bar"]));
        let both = ["Bar (1) in Part at z 100: 4000", "Bar in Part at z 100: 6000"];
        assert_eq!(built(&mut model, &followed), both);
        assert_eq!(said(&followed, &model, moved), None);

        // So has either thing the note says to do.
        for (list, expected) in [(&["Bar (1)"][..], apart), (WHOLE, both)] {
            let FeatureKind::BodyTransfer { pieces_left, .. } = &mut doc.feature_mut(moved).unwrap().kind else { panic!("a transfer") };
            *pieces_left = Some(names(list));
            assert_eq!(built(&mut model, &doc), expected);
            assert_eq!(said(&doc, &model, moved), None);
        }
    }

    /// A piece cut off in the component, after the transfer, was not left by it: nothing is said of it.
    #[test]
    fn a_piece_cut_off_after_an_older_transfer_is_not_named() {
        let (mut doc, _, part, moved) = moved_bar(5.0, None);
        let id = cut(&mut doc, "Through", box_kind([30.0, -5.0, 100.0], [10.0, 30.0, 10.0], "cut"), "Bar");
        doc.feature_mut(id).unwrap().component = part;
        let mut model = Model::new();
        assert_eq!(built(&mut model, &doc), ["Bar (1) in Part at z 100: 4000", "Bar in Part at z 100: 6000"]);
        assert_eq!(said(&doc, &model, moved), None);
    }

    /// The list of pieces left is written to the file and read from it, an empty one too.
    #[test]
    fn the_pieces_left_are_saved() {
        for (left, expected) in [
            (WHOLE, ["Bar (1) in Part at z 100: 4000", "Bar in Part at z 100: 6000"]),
            (&["Bar (1)"][..], ["Bar (1) in the design at z 0: 4000", "Bar in Part at z 100: 6000"]),
        ] {
            let (doc, _, _, moved) = moved_bar(10.0, Some(left));
            let opened = Document::from_json(&doc.to_json()).unwrap();
            assert_eq!(opened.feature(moved).unwrap().kind, doc.feature(moved).unwrap().kind);
            assert_eq!(opened.to_json(), doc.to_json());
            assert_eq!(built(&mut Model::new(), &opened), expected);
        }
    }

    /// The list is checked where a step is added and where one from a file is built. More pieces than
    /// one step moves, and a name numbered after the longest a step takes, are let through.
    #[test]
    fn a_list_of_pieces_left_that_no_model_gives_is_refused() {
        let (long, numbered) = ("x".repeat(1025), format!("{} (1)", "x".repeat(512)));
        let many: Vec<String> = (1..=2000).map(|n| format!("Bar ({n})")).collect();
        for (left, fine) in [
            (names(&["Bar (1)", "Bar (1)"]), true),
            (vec![numbered], true),
            (many, true),
            (names(&["Bar (1)", "  "]), false),
            (names(&["Bar (1)\n"]), false),
            (vec![long], false),
            (vec!["Bar (1)".to_string(); 100_001], false),
        ] {
            let what = format!("{} names, the first {:?}", left.len(), left.first());
            let (mut doc, _, part, moved) = moved_bar(5.0, Some(WHOLE));
            let FeatureKind::BodyTransfer { pieces_left, .. } = &mut doc.feature_mut(moved).unwrap().kind else { panic!("a transfer") };
            *pieces_left = Some(left);
            let kind = doc.feature(moved).unwrap().kind.clone();
            let mut model = Model::new();
            model.evaluate(&doc);
            assert_eq!(model.result(moved).unwrap().error.is_none(), fine, "{what}");
            let before = doc.to_json();
            assert_eq!(doc.add_feature(kind, None).is_ok(), fine, "{what}");
            assert!(fine || doc.to_json() == before, "{what}: the design is as it was");
            assert_eq!(doc.feature(moved).unwrap().component, part);
        }
    }
}
