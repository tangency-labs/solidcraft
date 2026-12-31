//! The face rebinding as it was before the batch (#27260): one clone of the whole design per linked
//! source and a linear search of the bodies for every certificate. Kept here so the tests can
//! compare the batch with it bit for bit, and count what each one does.

use super::*;
use std::cell::Cell;

thread_local! {
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { clones: 0, bodies_visited: 0, body_maps: 0 }) };
}

/// What a rebinding did on this thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Counts {
    /// Whole-design clones.
    pub clones: usize,
    /// Bodies of a state looked at to find a body by its name: each body a search in order
    /// passes (before), each body put in a name map (now).
    pub bodies_visited: usize,
    /// Name maps of a state's bodies built.
    pub body_maps: usize,
}

pub(super) fn count(f: impl FnOnce(&mut Counts)) {
    COUNTS.with(|c| {
        let mut counts = c.get();
        f(&mut counts);
        c.set(counts);
    });
}

pub(super) fn counted(f: impl FnOnce()) -> Counts {
    COUNTS.with(|c| c.set(Counts::default()));
    f();
    COUNTS.with(Cell::get)
}

impl Document {
    /// Renew exact import certificates after an explicit linked-source replacement. Match
    /// only the old face's persistent name, as linked joints do; never use its picked point.
    /// Persisting the renewed certificate also keeps the attachment valid after Break Link.
    pub(super) fn rebind_linked_faces_legacy(&mut self, feature: u64, before: &ModelState, after: &ModelState) -> Vec<String> {
        let pick = |target: &ConfigFaceTarget| {
            (target.origin_feature == feature && matches!(target.certificate, Some(crate::config::FaceCertificate::Imported { .. })))
                .then(|| target.name.clone())
        };
        self.rebind_faces_legacy(None, feature, before, after, &pick, &|_| true)
    }

    /// Move the face attachments on `body` to the faces of the base feature `feature` that Remove
    /// History put in its place: `renamed` gives each of the body's face names the name of the
    /// base feature's face it became. `before_doc` is the design before, whose features made the
    /// faces the attachments name now. A sketch on such a face stays where it was. What can't
    /// move is said, never dropped.
    pub(super) fn rebind_frozen_faces_legacy(
        &mut self,
        before_doc: &Document,
        body: &str,
        feature: u64,
        renamed: &std::collections::BTreeMap<String, String>,
        before: &ModelState,
        after: &ModelState,
    ) -> Vec<String> {
        let pick = |target: &ConfigFaceTarget| {
            if target.body != body {
                return None;
            }
            renamed.get(&target.name).or_else(|| renamed.get(crate::naming::strip_piece(&target.name))).cloned()
        };
        // A feature before the base feature still finds the faces the features kept before it
        // made; only those after it are built on the base feature's faces.
        let at = self.feature_index(feature).unwrap_or(usize::MAX);
        let later: std::collections::BTreeSet<u64> = self.features.iter().skip(at.saturating_add(1)).map(|f| f.id).collect();
        self.rebind_faces_legacy(Some(before_doc), feature, before, after, &pick, &|id| later.contains(&id))
    }

    /// The face attachments `pick` names a face of `feature`'s for (by its name there), given that
    /// face's certificate in `after`, with sketches on them kept where they were in `before`.
    /// `before_doc` is the design `before` was evaluated from, when it is not this one. Only the
    /// features `moves` takes have their attachments moved.
    fn rebind_faces_legacy(
        &mut self,
        before_doc: Option<&Document>,
        feature: u64,
        before: &ModelState,
        after: &ModelState,
        pick: &dyn Fn(&ConfigFaceTarget) -> Option<String>,
        moves: &dyn Fn(u64) -> bool,
    ) -> Vec<String> {
        use crate::config::FaceCertificate;
        use crate::feature_geometry::Geo;
        use crate::walk::Walk;

        fn plane<'a>(p: &'a mut PlaneRef, depth: usize, targets: &mut Vec<&'a mut FaceAnchor>) {
            if depth > 64 {
                return;
            }
            match p {
                PlaneRef::Face { anchor: Some(anchor), .. } => targets.push(anchor),
                PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => plane(base, depth + 1, targets),
                PlaneRef::Attached { base, attachment } => {
                    plane(base, depth + 1, targets);
                    for point in attachment.refs_mut() {
                        geometry(point, depth + 1, targets);
                    }
                }
                PlaneRef::ThroughPoint { base, point } => {
                    plane(base, depth + 1, targets);
                    geometry(point, depth + 1, targets);
                }
                PlaneRef::AtAngle { base, line, .. } => {
                    plane(base, depth + 1, targets);
                    if let Some(line) = line {
                        geometry(line, depth + 1, targets);
                    }
                }
                PlaneRef::Midplane { a, b, .. } | PlaneRef::TwoEdges { a, b } => {
                    geometry(a, depth + 1, targets);
                    geometry(b, depth + 1, targets);
                }
                PlaneRef::AxisPoint { axis, point } => {
                    geometry(axis, depth + 1, targets);
                    geometry(point, depth + 1, targets);
                }
                PlaneRef::ThreePoints { a, b, c } => {
                    geometry(a, depth + 1, targets);
                    geometry(b, depth + 1, targets);
                    geometry(c, depth + 1, targets);
                }
                PlaneRef::FacePairs { a, b, c, d } => {
                    for g in [a, b, c, d] {
                        geometry(g, depth + 1, targets);
                    }
                }
                PlaneRef::Tangent { face, .. } => geometry(face, depth + 1, targets),
                PlaneRef::AlongPath { path, .. } => geometry(path, depth + 1, targets),
                PlaneRef::Perpendicular { plane, line } => {
                    geometry(plane, depth + 1, targets);
                    geometry(line, depth + 1, targets);
                }
                _ => {}
            }
        }
        fn geometry<'a>(g: &'a mut crate::construct::GeoRef, depth: usize, targets: &mut Vec<&'a mut FaceAnchor>) {
            if let crate::construct::GeoRef::Plane { plane: p } = g {
                plane(p, depth + 1, targets);
            }
        }

        count(|c| c.clones += 1);
        let doc = self.clone();
        let old_doc = before_doc.unwrap_or(&doc);
        let linked = before_doc.is_none();
        let mut warnings = Vec::new();
        let mut flat_lost: Vec<String> = Vec::new();
        let mut renew = |target: &mut ConfigFaceTarget, label: &str| -> bool {
            let Some(name) = pick(target) else {
                return false;
            };
            let certificate = || -> Result<FaceCertificate> {
                let missing = || {
                    let what = if linked { "linked face" } else { "face" };
                    DocError::Unknown(format!("{what} `{}` on `{}` no longer exists", target.name, target.body))
                };
                let visit = |_: &&ModelBody| count(|c| c.bodies_visited += 1);
                let old = before.bodies.iter().inspect(visit).find(|b| b.definition_name() == target.body).ok_or_else(missing)?;
                old_doc.configuration_face_indices(old, target)?;
                let new = after.bodies.iter().inspect(visit).find(|b| b.definition_name() == target.body).ok_or_else(missing)?;
                // A linked face told from its siblings only by a positional tie number (`#k`)
                // must be that exact face after the update, never a sibling sharing its stem.
                let tie_numbered = linked && crate::naming::is_tie_numbered_link_face(&name, feature);
                let indices: Vec<usize> = crate::naming::faces_with_stem(new, &name)
                    .into_iter()
                    .filter(|&index| !tie_numbered || crate::naming::face_has_name(new, index, &name))
                    .collect();
                let mut certificate = None;
                for index in indices {
                    if !matches!(new.body.face_sources().and_then(|sources| sources.get(index)), Some(Some(solidcraft_kernel::FaceSource::Imported { producer: Some(id), .. })) if *id == feature)
                    {
                        return Err(missing());
                    }
                    let current = doc.configuration_face_certificate(new, index)?.ok_or_else(missing)?;
                    if certificate.as_ref().is_some_and(|previous| previous != &current) {
                        return Err(DocError::Invalid("linked face name is ambiguous after update".into()));
                    }
                    certificate = Some(current);
                }
                certificate.ok_or_else(missing)
            };
            match certificate() {
                Ok(certificate) => {
                    target.certificate = Some(certificate);
                    target.name = name;
                    target.origin_feature = feature;
                    if linked && target.name.starts_with(&format!("F{feature}:face:")) {
                        warnings.push(format!("{label} refers to a linked face by its place in the file; check its attachment after this update"));
                    } else if linked && crate::naming::is_tie_numbered_link_face(&target.name, feature) {
                        warnings.push(format!(
                            "{label} refers to a linked face by a positional tie number (`{}`); check its attachment after this update",
                            target.name
                        ));
                    }
                    true
                }
                Err(error) => {
                    warnings.push(format!("{label}: {error}"));
                    false
                }
            }
        };
        for f in self.features.iter_mut().filter(|f| moves(f.id)) {
            let mut targets = Vec::new();
            f.kind.walk_geometry_mut(&mut |g| match g {
                Geo::Plane(p) => plane(p, 0, &mut targets),
                Geo::Construct(g) => geometry(g, 0, &mut targets),
                _ => {}
            });
            for anchor in targets {
                // The anchor's coordinates are measured from the face's own plane, whose origin
                // moves with the source. Keep the sketch where it was when the face stays in its plane.
                let old = old_doc.anchor_canonical_plane(anchor, f.component, before);
                if renew(&mut anchor.target, &format!("feature {}", f.name))
                    && let Some(old) = old
                {
                    let Some(new) = doc.anchor_canonical_plane(anchor, f.component, after) else {
                        flat_lost.push(format!(
                            "feature {}: {} `{}` on `{}` no longer exists as a flat face",
                            f.name,
                            if linked { "linked face" } else { "face" },
                            anchor.target.name,
                            anchor.target.body
                        ));
                        continue;
                    };
                    if crate::config::same_oriented_plane(&new, &old, 0.) {
                        // Same plane: carry the point and axis through world space with the
                        // planes' own maps, so no geometry is computed here.
                        let origin = old.to_world(cad_values::Vec2::new(anchor.coordinates[0], anchor.coordinates[1]));
                        let x = old.dir_to_world(cad_values::Vec2::new(anchor.x_axis[0], anchor.x_axis[1]));
                        let at = new.to_local(origin);
                        let along = new.to_local(new.origin + x);
                        anchor.coordinates = [at.x, at.y];
                        anchor.x_axis = [along.x, along.y];
                    }
                }
            }
        }
        for column in &mut self.configs.columns {
            if let crate::config::Column::FaceAppearance(target) = column {
                renew(target, "configured face appearance");
            }
        }
        for (name, target) in &mut self.print_faces {
            renew(target, &format!("print face {name}"));
        }
        let faces =
            self.appearances.faces.iter_mut().chain(
                self.links.values_mut().flat_map(|link| link.inherited.iter_mut().flat_map(|properties| properties.faces.iter_mut().flatten())),
            );
        for face in faces {
            if let Some(name) = &face.name {
                let mut target = ConfigFaceTarget {
                    body: face.body.clone(),
                    origin_feature: crate::persistent_name::made_by(name).unwrap_or_default(),
                    name: name.clone(),
                    point: face.point,
                    certificate: face.certificate.clone(),
                };
                if renew(&mut target, "face appearance") {
                    face.name = Some(target.name);
                }
                // As the rebinding it is compared with: a painted face takes the name only.
                if face.strict_name || face.certificate.is_some() {
                    face.certificate = target.certificate;
                }
            }
        }
        warnings.extend(flat_lost);
        warnings
    }
}

// ---------------------------------------------------------------------------------------------
// The batch against the rebinding it replaces.

use crate::{Feature, Model};
use cad_values::Vec3;
use solidcraft_kernel as kernel;
use solidcraft_sketch::Sketch;
use std::sync::Arc;

fn step_box(x: f64, size: f64) -> Arc<str> {
    let solid = kernel::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + size, size, size)).unwrap();
    kernel::step_export(&[&solid], "link").unwrap().into()
}

/// `links` linked sources in the root, each one box; a sketch attached to a face of each source
/// in `anchored` (one per time it is named there), and the face of source `printed` (if any) as
/// its print face.
struct Design {
    doc: Document,
    features: Vec<u64>,
    model: Model,
}

fn design(links: usize, anchored: &[usize], printed: Option<usize>) -> Design {
    design_in(links, anchored, printed, false)
}

/// [`design`], with the attached sketches in a component of their own (`in_part`), so that each
/// anchor is measured in that component's frame (author not 0).
fn design_in(links: usize, anchored: &[usize], printed: Option<usize>, in_part: bool) -> Design {
    let mut doc = Document::new("links");
    let mut features = Vec::new();
    for i in 0..links {
        let kind = FeatureKind::Import {
            file: format!("link{i}.step"),
            step: step_box(40.0 * i as f64, 10.0),
            components: Vec::new(),
            skip: Vec::new(),
            records: None,
            body_index: None,
        };
        let id = doc.add_feature(kind, Some(&format!("Link {i}"))).unwrap();
        doc.feature_mut(id).unwrap().body_names = vec![format!("Link{i}")];
        features.push(id);
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let (author, author_path) = if in_part {
        let part = doc.add_component(Some("Part"), 0).unwrap();
        (part, doc.first_path(part))
    } else {
        (0, Vec::new())
    };
    let mut sources = anchored.to_vec();
    sources.extend(printed.filter(|p| !anchored.contains(p)));
    for (n, i) in sources.into_iter().enumerate() {
        let state = model.state();
        let raw = state.bodies.iter().find(|b| b.feature == features[i]).expect("the source's body");
        let index = (0..raw.body.face_sources().map_or(0, <[_]>::len))
            .find(|&index| {
                matches!(raw.body.face_sources().and_then(|s| s.get(index)), Some(Some(kernel::FaceSource::Imported { producer: Some(_), .. })))
                    && raw.body.face_plane(index).is_some()
            })
            .expect("an imported flat face");
        let picked = raw.body.face_plane(index).unwrap();
        if printed == Some(i) {
            let target = doc.flat_face_target(raw, index).unwrap();
            doc.print_faces.insert(raw.name.clone(), target);
        }
        if anchored.contains(&i) {
            let anchor = doc.capture_face_anchor(raw, index, &picked, &[], author, &author_path).unwrap();
            assert!(matches!(anchor.target.certificate, Some(crate::config::FaceCertificate::Imported { .. })), "{:?}", anchor.target);
            assert_eq!(anchor.placement.is_some(), in_part, "an anchor in the part keeps where the source was placed");
            let plane = PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: Some(Box::new(anchor)), centred: false };
            let mut sketch = Sketch::new();
            let a = sketch.add_point(cad_values::Vec2::ZERO, None).unwrap();
            let b = sketch.add_point(cad_values::Vec2::new(3., 3.), None).unwrap();
            sketch.add_line_pts(a, b, None).unwrap();
            let id = doc.add_feature(FeatureKind::Sketch { plane, sketch }, Some(&format!("On {i} {n}"))).unwrap();
            doc.feature_mut(id).unwrap().component = author;
        }
    }
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    Design { doc, features, model }
}

/// The design after the sources in `changed` got another file (a taller box: the faces keep their
/// names and their import certificates change), with each changed source's `(feature, before,
/// after)`.
struct Update {
    doc: Document,
    changed: Vec<(u64, Arc<ModelState>, Arc<ModelState>)>,
}

fn update(design: &Design, changed: &[usize]) -> Update {
    let mut doc = design.doc.clone();
    for &i in changed {
        let f: &mut Feature = doc.feature_mut(design.features[i]).unwrap();
        if let FeatureKind::Import { step, .. } = &mut f.kind {
            *step = step_box(40.0 * i as f64, 14.0);
        }
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let changed = changed
        .iter()
        .map(|&i| {
            let id = design.features[i];
            (id, design.model.result(id).unwrap().state.clone(), model.result(id).unwrap().state.clone())
        })
        .collect();
    Update { doc, changed }
}

fn links_of(update: &Update) -> Vec<(u64, &ModelState, &ModelState)> {
    update.changed.iter().map(|(id, before, after)| (*id, &**before, &**after)).collect()
}

fn run_legacy(update: &Update) -> (Document, Vec<Vec<String>>, Counts) {
    let mut doc = update.doc.clone();
    let mut notes = Vec::new();
    let counts = counted(|| {
        for (id, before, after) in links_of(update) {
            notes.push(doc.rebind_linked_faces_legacy(id, before, after));
        }
    });
    (doc, notes, counts)
}

fn run_batch(update: &Update) -> (Document, Vec<Vec<String>>, Counts) {
    let mut doc = update.doc.clone();
    let mut notes = Vec::new();
    let counts = counted(|| notes = doc.rebind_linked_faces_batch(&links_of(update)));
    (doc, notes, counts)
}

/// Both ways give the same design (every byte of it) and the same notes; returns the counts.
fn same_result(update: &Update) -> (Counts, Counts, bool) {
    let (old_doc, old_notes, old) = run_legacy(update);
    let (new_doc, new_notes, new) = run_batch(update);
    assert_eq!(old_doc.to_json(), new_doc.to_json(), "the design differs");
    assert_eq!(old_notes, new_notes, "the notes differ");
    let (single, single_notes) = {
        let mut doc = update.doc.clone();
        let notes: Vec<_> = links_of(update).into_iter().map(|(id, before, after)| doc.rebind_linked_faces(id, before, after)).collect();
        (doc.to_json(), notes)
    };
    assert_eq!(single, old_doc.to_json(), "the one-source form differs");
    assert_eq!(single_notes, old_notes, "the notes of the one-source form differ");
    (old, new, old_doc.to_json() != update.doc.to_json())
}

/// The bodies the batch looks at to find them by name: for each source in `held` (those with an
/// attachment to renew), every body of its states before and after, each put once in a name map.
fn mapped(update: &Update, held: &[u64]) -> usize {
    update.changed.iter().filter(|(id, ..)| held.contains(id)).map(|(_, before, after)| before.bodies.len() + after.bodies.len()).sum()
}

/// Several sources, only one changed: the attachments of that source are renewed, the others stay.
#[test]
fn one_changed_source_among_several_is_renewed_as_before() {
    let design = design(5, &[0, 1, 2, 3, 4], Some(2));
    let update = update(&design, &[2]);
    let (old, new, renewed) = same_result(&update);
    assert!(renewed, "the attachments of the changed source are renewed");
    assert_eq!((old.clones, new.clones), (1, 1));
    assert_eq!(new.body_maps, 2, "one map of the bodies before and one after, for the one source with attachments");
    assert_eq!(new.bodies_visited, mapped(&update, &[design.features[2]]), "{old:?} {new:?}");
}

/// A changed source no attachment names a face of: nothing is copied, nothing changes.
#[test]
fn a_source_without_an_imported_attachment_copies_nothing() {
    let design = design(4, &[0, 1], None);
    let update = update(&design, &[3]);
    let (old, new, renewed) = same_result(&update);
    assert!(!renewed);
    assert_eq!((old.clones, new.clones), (1, 0));
    assert_eq!((new.body_maps, new.bodies_visited), (0, 0));
}

/// A changed source whose body is gone after the update: the attachment is not renewed and says
/// so, with the same note as before.
#[test]
fn an_attachment_whose_body_is_gone_gives_the_same_warning() {
    let design = design(4, &[0, 2], None);
    let mut update = update(&design, &[2]);
    update.changed[0].2 = Arc::new(ModelState::default());
    let (old_notes, ..) = {
        let (_, notes, counts) = run_legacy(&update);
        (notes, counts)
    };
    assert!(old_notes.iter().flatten().any(|note| note.contains("no longer exists")), "{old_notes:?}");
    let (old, new, renewed) = same_result(&update);
    assert!(!renewed, "nothing is renewed when the body is gone");
    assert_eq!(old.clones, 1);
    assert_eq!(new.body_maps, 2, "the map after is made, and is empty");
    assert_eq!(new.bodies_visited, mapped(&update, &[design.features[2]]), "{old:?} {new:?}");
}

/// Several sources changed, some with attachments and some without: one copy for all of them,
/// where each took its own, and the same design.
#[test]
fn several_changed_sources_share_one_copy_and_give_the_same_design() {
    let design = design(6, &[1, 3, 4], Some(4));
    let update = update(&design, &[1, 2, 3, 5]);
    let (old, new, renewed) = same_result(&update);
    assert!(renewed);
    assert_eq!((old.clones, new.clones), (4, 1));
    assert_eq!(new.body_maps, 4, "two maps for each of the two sources with attachments");
    assert_eq!(new.bodies_visited, mapped(&update, &[design.features[1], design.features[3]]), "{old:?} {new:?}");
}

/// Many attachments on one source: the search in order passed the bodies again for each of them,
/// the maps take each body once.
#[test]
fn many_attachments_on_one_source_look_at_each_body_once() {
    let design = design(3, &[2; 8], Some(2));
    let update = update(&design, &[2]);
    let (old, new, renewed) = same_result(&update);
    assert!(renewed);
    assert_eq!(new.bodies_visited, mapped(&update, &[design.features[2]]));
    // Nine attachments, each passing at least one body before and one after; at most three
    // bodies in each state.
    assert!(new.bodies_visited <= 6 && old.bodies_visited >= 18, "{old:?} {new:?}");
    assert!(old.bodies_visited >= 3 * new.bodies_visited, "{old:?} {new:?}");
}

/// The sources in another order give the same design as the sources one after the other in that order.
#[test]
fn the_order_of_the_sources_is_kept() {
    let design = design(5, &[0, 1, 2, 3], None);
    for order in [[0usize, 1, 3], [3, 1, 0], [1, 3, 0]] {
        let update = update(&design, &order);
        let (.., renewed) = same_result(&update);
        assert!(renewed);
    }
}

/// One source named twice in the batch: renewed twice, the second time from what the first left,
/// as two calls one after the other did, each with its own copy.
#[test]
fn the_same_source_twice_is_renewed_twice_as_before() {
    let design = design(4, &[1, 2], Some(2));
    let mut update = update(&design, &[2, 1]);
    update.changed.push(update.changed[0].clone());
    let (old, new, renewed) = same_result(&update);
    assert!(renewed);
    assert_eq!((old.clones, new.clones), (3, 1));
}

/// Two bodies of one name in a state: the first is the one found, by the search in order as by
/// the map, whether it is the source's body or another.
#[test]
fn two_bodies_of_one_name_find_the_first_as_before() {
    let design = design(4, &[1, 2], Some(2));
    let other = design.model.state().bodies.iter().find(|b| b.feature == design.features[1]).unwrap().clone();
    for first in [true, false] {
        let mut update = update(&design, &[2, 1]);
        for (id, before, after) in &mut update.changed {
            if *id != design.features[2] {
                continue;
            }
            for state in [before, after] {
                let mut copy = (**state).clone();
                let own = copy.bodies.iter().find(|b| b.feature == design.features[2]).unwrap();
                let mut twin = other.clone();
                twin.name = own.name.clone();
                twin.source_name = own.source_name.clone();
                if first {
                    copy.bodies.insert(0, twin);
                } else {
                    copy.bodies.push(twin);
                }
                *state = Arc::new(copy);
            }
        }
        let (.., renewed) = same_result(&update);
        assert!(renewed, "source 1 is renewed in any case");
    }
}

/// Sketches in a component, whose anchors are measured in its frame (author not 0).
#[test]
fn anchors_in_a_component_are_renewed_as_before() {
    let design = design_in(4, &[1, 2, 2], Some(3), true);
    assert!(design.doc.features.iter().any(|f| f.component != 0 && matches!(f.kind, FeatureKind::Sketch { .. })));
    for changed in [&[2usize][..], &[1, 2, 3], &[3, 2]] {
        let update = update(&design, changed);
        let (.., renewed) = same_result(&update);
        assert!(renewed);
    }
}

/// Remove History's rebinding ([`Document::rebind_frozen_faces`]) against the one it replaces,
/// which took its own copy too, with the design before (`before_doc`) read for the faces before:
/// faces renamed to themselves (renewed), to a face that is gone, to the faces of another
/// producer, and none renamed; the base feature before the sketches or after them; the sketches
/// in the root or in a component.
#[test]
fn the_frozen_rebinding_is_the_same_as_before() {
    for in_part in [false, true] {
        let design = design_in(4, &[1, 2, 2], Some(2), in_part);
        let update = update(&design, &[2]);
        let (id, before, after) = &update.changed[0];
        let own = before.bodies.iter().find(|b| b.feature == *id).unwrap();
        let body = own.definition_name().to_string();
        // The body's face names, and the names its attachments hold (the print face's is one).
        let mut names: Vec<String> = crate::naming::face_names(own).iter().filter(|name| !name.is_empty()).cloned().collect();
        names.extend(design.doc.print_faces.values().filter(|target| target.body == body).map(|target| target.name.clone()));
        assert!(!names.is_empty());
        let to = |name: &dyn Fn(&str) -> String| -> std::collections::BTreeMap<String, String> {
            names.iter().map(|old| (old.clone(), name(old))).collect()
        };
        let last = design.doc.features.last().unwrap().id;
        let cases = [
            ("renamed to themselves", *id, to(&|old| old.to_string()), true),
            ("renamed to a face that is gone", *id, to(&|_| format!("F{id}:link:gone")), false),
            ("of another producer", design.features[1], to(&|old| old.to_string()), false),
            ("none renamed", *id, std::collections::BTreeMap::new(), false),
            ("the base after every feature", last, to(&|old| old.to_string()), false),
        ];
        for (what, feature, renamed, renews) in cases {
            let run = |legacy: bool| {
                let mut doc = update.doc.clone();
                let mut notes = Vec::new();
                let counts = counted(|| {
                    notes = if legacy {
                        doc.rebind_frozen_faces_legacy(&design.doc, &body, feature, &renamed, before, after)
                    } else {
                        doc.rebind_frozen_faces(&design.doc, &body, feature, &renamed, before, after)
                    }
                });
                (doc.to_json(), notes, counts)
            };
            let (old_doc, old_notes, old) = run(true);
            let (new_doc, new_notes, new) = run(false);
            assert_eq!(old_doc, new_doc, "{what} (in a part: {in_part}): the design differs");
            assert_eq!(old_notes, new_notes, "{what} (in a part: {in_part}): the notes differ");
            assert_eq!((old.clones, new.clones), (1, 1), "{what}");
            if renews {
                assert_ne!(new_doc, update.doc.to_json(), "{what}: the attachments are renewed");
                assert_eq!(new.body_maps, 2, "{what}");
            } else {
                assert!(new.body_maps <= 2, "{what}");
            }
            if renamed.is_empty() {
                assert_eq!((new.body_maps, new.bodies_visited), (0, 0), "{what}: nothing named, nothing looked at");
                assert!(old_notes.is_empty(), "{what}");
            } else if !renews {
                assert!(!new_notes.is_empty(), "{what}: what can't move is said");
            }
        }
    }
}

/// Bench A (of #27260), in the profiling profile, never in release:
/// `cargo test --profile profiling -p solidcraft-doc face_anchor::rebind_tests::bench -- --ignored --nocapture`
/// The rebinding of `L` linked sources, before and after, with what each does counted.
#[test]
#[ignore = "bench, run with the profiling profile"]
fn bench_rebind() {
    use std::time::Instant;
    for links in [10usize, 50, 200] {
        let anchored: Vec<usize> = (0..links).step_by(4).collect();
        let design = design(links, &anchored, None);
        for (what, changed) in [("all changed", (0..links).collect::<Vec<_>>()), ("one changed", vec![1])] {
            let update = update(&design, &changed);
            let (old_doc, _, old) = run_legacy(&update);
            let (new_doc, _, new) = run_batch(&update);
            assert_eq!(old_doc.to_json(), new_doc.to_json());
            let (mut old_ms, mut new_ms) = (f64::MAX, f64::MAX);
            for _ in 0..3 {
                let mut doc = update.doc.clone();
                let start = Instant::now();
                for (id, before, after) in links_of(&update) {
                    doc.rebind_linked_faces_legacy(id, before, after);
                }
                old_ms = old_ms.min(start.elapsed().as_secs_f64() * 1e3);
                let mut doc = update.doc.clone();
                let start = Instant::now();
                doc.rebind_linked_faces_batch(&links_of(&update));
                new_ms = new_ms.min(start.elapsed().as_secs_f64() * 1e3);
            }
            println!(
                "A rebind L={links:<3} {what:<11} clones {}->{}  bodies visited {}->{}  body maps {}->{}  time {old_ms:.2} ms -> {new_ms:.2} ms",
                old.clones, new.clones, old.bodies_visited, new.bodies_visited, old.body_maps, new.body_maps
            );
        }
    }
}
