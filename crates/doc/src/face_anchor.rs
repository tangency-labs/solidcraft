//! Exact face attachments. Explicit linked updates may recover a face on the same surface at
//! its stored pick; ordinary evaluation never uses a proximity fallback.
use crate::config::ConfigFaceTarget;
use crate::{DocError, Document, EmbossFace, Feature, FeatureKind, Model, ModelBody, ModelState, PlaneRef, Result};
use cad_geom::det::DetMath;
use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_geom::prelude::*;

/// What [`Document::rebind_faces`] calls a face painted in this design while it works.
const OWN_LOOK: &str = "painted face";

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod rebind_tests;
mod renamed_links;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceAnchor {
    pub target: ConfigFaceTarget,
    pub component: u64,
    pub path: Vec<u64>,
    pub author_path: Vec<u64>,
    /// Source component to author component at capture, for an independently placed part.
    /// Body offsets and source geometry remain live; later assembly moves do not reshape it.
    /// Older attachments without this field retain their live placement relationship.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<crate::Mat>,
    /// Origin and x direction in the exact canonical face plane's coordinates.
    pub coordinates: [f64; 2],
    pub x_axis: [f64; 2],
    /// Saved in format 48 or before: on a reversed plane face of an imported body, `coordinates`
    /// and `x_axis` are in 0.30.1's frame, the surface's axes swapped (#15891).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub old_kernel_frame: bool,
    /// The frame of a face named by its history ([`crate::config::FaceCertificate::Lineage`])
    /// takes the in-place Moves of its body too, as 0.52 and 0.53 measured it (formats 75 and 76,
    /// T-2073). Such an anchor of those designs gets it as they open, so it stays where it was
    /// drawn; a new anchor never has it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved_frame: bool,
    /// On a sheet metal panel past a bend, where that bend lay in the flat pattern when `coordinates` and
    /// `x_axis` were taken: the sketch keeps its place from the bend (#39066). An anchor of a
    /// design saved without it keeps its place from the flat pattern's origin until the design is
    /// next edited ([`Document::with_sheet_holds`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<crate::BendHold>,
}

/// A face of the rebuilt body behind a body kept as it was saved ([`Document::kept_faces`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptFace {
    /// The face's name on the rebuilt body.
    pub name: String,
    /// The exact frame of a flat face, in its body's own coordinates. An attachment is measured
    /// from it, so what is on the face follows it to where an edit has put it since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Plane>,
}

/// Bodies behind a body kept as it was saved that the design does not build at the moment, each by
/// its name and the feature that makes it ([`Document::kept_pieces`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptPieces {
    /// Those the kept body holds: its Remove feature takes them away again when they come back.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub hidden: std::collections::BTreeSet<(String, u64)>,
    /// Those that stand beside it as bodies of their own.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub own: std::collections::BTreeSet<(String, u64)>,
}

/// What holds each sketch an older design keeps on a sheet metal panel to the panel's bend, by the
/// sketch's feature, with the attachment it was worked out for ([`Document::find_sheet_holds`]).
/// Kept with the open design and never saved: a sketch that is rolled back or suppressed when the
/// design is first edited is not in the model any more, and is held all the same.
#[derive(Clone, Debug, Default)]
pub struct SheetHolds(std::collections::BTreeMap<u64, (FaceAnchor, crate::BendHold)>);

impl SheetHolds {
    fn knows(&self, feature: u64, anchor: &FaceAnchor) -> bool {
        self.0.get(&feature).is_some_and(|(known, _)| known == anchor)
    }
}

/// The plane and attachment of a sketch on a face that saves nothing of a bend.
fn unheld(feature: &Feature) -> Option<(&PlaneRef, &FaceAnchor)> {
    let FeatureKind::Sketch { plane, .. } = &feature.kind else { return None };
    plane_face_anchor(plane).filter(|anchor| anchor.held.is_none()).map(|anchor| (plane, anchor))
}

impl FaceAnchor {
    /// Re-express a captured context when definitions (not their occurrences) change frames.
    pub fn reframe_placement(&mut self, author: &crate::Mat, source: &crate::Mat) -> Result<()> {
        if let Some(placement) = self.placement {
            let inverse = crate::mat_inverse(source).ok_or_else(|| DocError::Invalid("attached source frame is invalid".into()))?;
            let placement = crate::mat_mul(&crate::mat_mul(author, &placement), &inverse);
            if !crate::valid_transfer_matrix(&placement) {
                return Err(DocError::Invalid("invalid captured face placement".into()));
            }
            self.placement = Some(placement);
        }
        Ok(())
    }

    pub fn remap_target(
        &mut self,
        features: &std::collections::BTreeMap<u64, u64>,
        bodies: &std::collections::BTreeMap<String, String>,
    ) -> Result<()> {
        self.remap_target_with_frozen(features, bodies, &std::collections::BTreeMap::new())
    }

    pub fn remap_target_with_frozen(
        &mut self,
        features: &std::collections::BTreeMap<u64, u64>,
        bodies: &std::collections::BTreeMap<String, String>,
        frozen_body_imports: &std::collections::BTreeMap<String, u64>,
    ) -> Result<()> {
        let frozen_import =
            (!features.contains_key(&self.target.origin_feature)).then(|| frozen_body_imports.get(&self.target.body).copied()).flatten();
        if bodies.contains_key(&self.target.body) && !features.contains_key(&self.target.origin_feature) && frozen_import.is_none() {
            return Err(DocError::Invalid("cannot clone an attached face without its certified producer".into()));
        }
        self.target.name = crate::remap_topology(&self.target.name, features, bodies);
        if let Some(body) = bodies.get(&self.target.body) {
            self.target.body = body.clone();
        }
        if let Some(feature) = features.get(&self.target.origin_feature) {
            self.target.origin_feature = *feature;
        } else if let Some(import_id) = frozen_import {
            self.target.origin_feature = import_id;
        }
        if let Some(certificate) = &mut self.target.certificate {
            certificate.remap_features(features);
        }
        self.validate()
    }
    pub fn validate(&self) -> Result<()> {
        self.target.validate()?;
        if self.target.certificate.is_none()
            || self.path.len() > 64
            || self.author_path.len() > 64
            || self.path.iter().chain(&self.author_path).any(|id| *id == 0)
            || (self.component == 0 && !self.path.is_empty())
            || (self.component != 0 && self.path.is_empty())
            || self.placement.as_ref().is_some_and(|m| !crate::valid_transfer_matrix(m))
            || self.coordinates.iter().any(|value| !value.is_finite() || value.abs() > 1e9)
            || self.x_axis.iter().any(|value| !value.is_finite())
            || (self.x_axis[0].det_hypot(self.x_axis[1]) - 1.).abs() > 1e-6
            || self.held.as_ref().is_some_and(|held| !held.is_valid())
        {
            return Err(DocError::Invalid("invalid exact face attachment".into()));
        }
        Ok(())
    }
    pub fn author_frame(&self, doc: &Document, author: u64) -> Result<crate::Mat> {
        if author != 0 && self.author_path.is_empty() {
            return Err(DocError::Invalid(
                "attached sketch requires an explicit author occurrence path; activate a placement or choose a fixed plane".into(),
            ));
        }
        EmbossFace::component_frame(doc, author, &self.author_path)
    }
    pub fn source_to_author(&self, doc: &Document, author: u64, body: &ModelBody) -> Result<crate::Mat> {
        self.validate()?;
        if doc.model_body_component(body) != self.component {
            return Err(DocError::Invalid("attached face's component ownership changed; reattach explicitly".into()));
        }
        // In one component, through one placement, no placement comes between the two: the
        // attachment holds wherever the component is placed, also once that placement has moved
        // into another component.
        if author == self.component && self.path == self.author_path && self.placement.is_none() {
            return Ok(doc.model_body_offset(body).copied().unwrap_or(crate::IDENTITY));
        }
        let inverse = crate::mat_inverse(&self.author_frame(doc, author)?)
            .ok_or_else(|| DocError::Invalid("attached sketch author frame is invalid".into()))?;
        // Resolve both paths even with a captured placement: a missing or reparented source
        // must still fail explicitly rather than silently reusing an unrelated definition.
        let source = EmbossFace::component_frame(doc, self.component, &self.path)?;
        let relative = self.placement.unwrap_or_else(|| crate::mat_mul(&inverse, &source));
        Ok(doc.model_body_offset(body).map_or(relative, |offset| crate::mat_mul(&relative, offset)))
    }
}

pub fn plane_face_anchor(plane: &PlaneRef) -> Option<&FaceAnchor> {
    match plane {
        PlaneRef::Face { anchor, .. } => anchor.as_deref(),
        PlaneRef::Offset { base, .. }
        | PlaneRef::Attached { base, .. }
        | PlaneRef::ThroughPoint { base, .. }
        | PlaneRef::AtAngle { base, .. }
        | PlaneRef::Flipped { base, .. } => plane_face_anchor(base),
        _ => None,
    }
}

/// Whether `name` is the name a join gives a piece it split off the body `of` (`Body1 (2)`): the
/// body's name, a space and a number in brackets.
pub(crate) fn split_piece_of(name: &str, of: &str) -> bool {
    name.strip_prefix(of)
        .and_then(|rest| rest.strip_prefix(" ("))
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `body` is a piece a join split off the body `of`: by its name ([`split_piece_of`]), or, once
/// either has another name, by what `state` records of the join (#40814). A piece counts as made by
/// the feature that made the whole.
fn is_split_piece(state: &ModelState, body: &ModelBody, of: &str) -> bool {
    let name = body.definition_name();
    let same_maker = || state.body(of).is_some_and(|whole| whole.feature == body.feature);
    name != of && (split_piece_of(name, of) || state.was_split_off(name) && (body.split_from.as_deref() == Some(of) || same_maker()))
}

fn has_face_reference(plane: &PlaneRef) -> bool {
    match plane {
        PlaneRef::Face { .. } => true,
        PlaneRef::Offset { base, .. }
        | PlaneRef::Attached { base, .. }
        | PlaneRef::ThroughPoint { base, .. }
        | PlaneRef::AtAngle { base, .. }
        | PlaneRef::Flipped { base, .. } => has_face_reference(base),
        _ => false,
    }
}

/// Whether `name` is of a piece of a face told from the other pieces by the faces around it (`#[…]`),
/// not by a number, which another piece can get.
fn is_piece_by_its_neighbours(name: &str) -> bool {
    crate::naming::strip_piece(name) != name && !crate::piece_names::has_tie_number(name)
}

/// The one face of `body` with the whole of `name`, a piece's name by its neighbours
/// ([`is_piece_by_its_neighbours`]): that piece, wherever it lies now.
fn piece_named(body: &ModelBody, name: &str) -> Option<usize> {
    if !is_piece_by_its_neighbours(name) {
        return None;
    }
    let names = crate::naming::face_names(body);
    let mut called = names.iter().enumerate().filter(|(_, n)| *n == name).map(|(face, _)| face);
    let face = called.next()?;
    called.next().is_none().then_some(face)
}

/// The face `name` of `body` picked at `point`: the only one of that name, wherever the point is, since
/// the face may have moved under its name after the pick; of several, the one the point lies on.
fn picked_face(body: &ModelBody, name: &str, point: Vec3) -> Option<usize> {
    if let Some(piece) = piece_named(body, name) {
        return Some(piece);
    }
    let named = crate::naming::faces_with_stem(body, name);
    if let [only] = named[..] {
        return Some(only);
    }
    let mut under = named.into_iter().filter(|&index| body.body.point_lies_on_face(index, point, LINKED_FACE_TOLERANCE).ok().flatten().is_some());
    let face = under.next()?;
    under.next().is_none().then_some(face)
}

// Resolve a replacement only from the old surface and this reference's own pick.
// The kernel checks both surface membership and the trimmed boundary.
fn linked_face_at(old: &ModelBody, new: &ModelBody, name: &str, point: Vec3) -> Option<usize> {
    let old_index = picked_face(old, name, point)?;
    let surface = old.body.face_exact(old_index)?;
    let region = new.body.exact_bounds().ok()?;
    let analytic = analytic_surface(old, old_index);
    let mut candidates = (0..new.body.face_count()).filter(|&index| {
        on_surface(analytic.as_ref(), &surface, new, index, analytic_surface(new, index).as_ref(), &region)
            && new.body.point_lies_on_face(index, point, LINKED_FACE_TOLERANCE).ok().flatten().is_some()
    });
    let found = candidates.next()?;
    candidates.next().is_none().then_some(found)
}

/// How far apart two faces' surfaces, edges and points may lie for an update of a linked design to
/// take one for the other.
const LINKED_FACE_TOLERANCE: f64 = 1e-6;

/// The analytic surface of face `face` of `b` that two linked faces are compared by: none for a
/// lemon (a turned barrel's side, #34092), compared by its exact surface as before it was read as a
/// torus.
fn analytic_surface(b: &ModelBody, face: usize) -> Option<solidcraft_kernel::FaceSurface> {
    solidcraft_kernel::face_surface(&b.body, face).filter(|s| !s.is_lemon())
}

/// Whether face `index` of `new` lies on the surface of a face of another body, within
/// [`LINKED_FACE_TOLERANCE`] inside `region`: on `analytic`, that face's analytic surface, where
/// `now`, face `index`'s ([`analytic_surface`]), is one too, else on `exact`, its exact surface.
fn on_surface(
    analytic: Option<&solidcraft_kernel::FaceSurface>,
    exact: &solidcraft_kernel::api::FaceExact,
    new: &ModelBody,
    index: usize,
    now: Option<&solidcraft_kernel::FaceSurface>,
    region: &cad_geom::Aabb3,
) -> bool {
    match (analytic, now) {
        (Some(a), Some(b)) => solidcraft_kernel::same_surface(a, b, LINKED_FACE_TOLERANCE, region),
        _ => new.body.face_exact(index).is_some_and(|b| solidcraft_kernel::same_exact_surface(exact, &b, LINKED_FACE_TOLERANCE)),
    }
}

/// Whether, and how surely, a joint picked at `point` on the face `name` of `old` may go to face
/// `index` of `new`, which lies there now: it still has the name, is the same face, is a piece of the
/// face the joint's piece was of and not known to be another one, or is the only one on that surface
/// that can be it, since every other one there is accounted for.
fn joint_follows((old, name, point): (&ModelBody, &str, Vec3), (new, index): (&ModelBody, usize)) -> Option<Follows> {
    let of_the_face = crate::naming::faces_with_stem(new, name).contains(&index);
    if of_the_face && !is_piece_by_its_neighbours(name) {
        return Some(Follows::Surely);
    }
    let was = picked_face(old, name, point)?;
    if same_place((new, index), (old, was)) {
        return Some(Follows::Surely);
    }
    if of_the_face {
        let names = crate::naming::face_names(new);
        let another = names.get(index).and_then(|now| piece_named(new, now).and(piece_named(old, now))).is_some_and(|before| before != was);
        if another {
            return None;
        }
        // A cut beside it that came, went or got shorter gives the piece other neighbours, and so another
        // name. Where the rest of the face is accounted for, it is still that piece, grown or cut.
        let in_place = lies_in_face((new, index), (old, was)) || lies_in_face((old, was), (new, index));
        let sure = in_place && only_one_left((old, was), (new, index));
        return Some(if sure { Follows::Surely } else { Follows::Likely });
    }
    only_one_left((old, was), (new, index)).then_some(Follows::Likely)
}

/// How sure it is that a joint's face is the one found where it was picked ([`joint_follows`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Follows {
    /// It has the name or the place and size the joint's face had, or is the same piece of its face,
    /// grown or cut where it was.
    Surely,
    /// It is not in the same place and of the same size, but is a piece of the same face, or no other
    /// face is left that could be it.
    Likely,
}

/// A joint or named joint origin that went to a face which is not in the same place and of the same
/// size as the one it was on ([`Follows::Likely`]), or a joint origin whose face is lost.
struct ChangedFace {
    /// The first of the updated links it did so for.
    link: usize,
    /// The joint's id; `None` for a named joint origin.
    joint: Option<u64>,
    name: String,
    constraint: bool,
    /// Which of the joint's two sides, 1 or 2.
    sides: Vec<u8>,
    /// Another face lies where a joint origin was: it did not go there, and its own is lost.
    lost: bool,
}

impl ChangedFace {
    /// What Update Links says of it: which joint, and how to pick the face again.
    fn line(&self) -> String {
        let (what, again) = if self.joint.is_none() {
            ("joint origin", "delete this joint origin and place it again with Joint Origin".to_string())
        } else {
            let (command, field) = if self.constraint { ("Edit Constraint", "Reference") } else { ("Edit Joint", "Component") };
            let fields: Vec<String> = self.sides.iter().map(|side| format!("{field} {side}")).collect();
            ("joint", format!("pick {} again in {command}", fields.join(" and ")))
        };
        let name = &self.name;
        if self.lost {
            return format!("{what} {name}: the face it was on is lost. To put it on a face, {again}");
        }
        format!(
            "{what} {name} is now on a face that is not in the same place and of the same size as the one it was on. If it is the wrong face, {again}"
        )
    }
}

/// Whether faces `was` of `old` and `index` of `new` are the only ones on `was`'s surface that no other
/// face accounts for. A face is accounted for by the one that has its name in the other body, where
/// one face has it on each side, or by the only one there of the same place and size.
fn only_one_left((old, was): (&ModelBody, usize), (new, index): (&ModelBody, usize)) -> bool {
    let (names_old, names_new) = (crate::naming::face_names(old), crate::naming::face_names(new));
    let once = |names: &[String], name: &String| names.iter().filter(|n| *n == name).count() == 1;
    let named = |name: &String| once(&names_old, name) && once(&names_new, name);
    let left = |body: &ModelBody, names: &[String]| -> Vec<usize> {
        faces_on_surface(body, (old, was)).into_iter().filter(|&face| !names.get(face).is_some_and(named)).collect()
    };
    let (before, after) = (left(old, &names_old), left(new, &names_new));
    let pairs: Vec<(usize, usize)> =
        before.iter().flat_map(|&b| after.iter().map(move |&a| (b, a))).filter(|&(b, a)| same_place((new, a), (old, b))).collect();
    let sure = |&(b, a): &(usize, usize)| pairs.iter().filter(|p| p.0 == b || p.1 == a).count() == 1;
    let rest = |faces: &[usize], side: fn(&(usize, usize)) -> usize| -> Vec<usize> {
        faces.iter().copied().filter(|face| !pairs.iter().any(|p| side(p) == *face && sure(p))).collect()
    };
    rest(&before, |p| p.0) == [was] && rest(&after, |p| p.1) == [index]
}

/// The faces of `body` that lie on the surface of face `face` of `of`.
fn faces_on_surface(body: &ModelBody, (of, face): (&ModelBody, usize)) -> Vec<usize> {
    let (Some(exact), Ok(region)) = (of.body.face_exact(face), body.body.exact_bounds()) else { return Vec::new() };
    let analytic = analytic_surface(of, face);
    (0..body.body.face_count())
        .filter(|&index| on_surface(analytic.as_ref(), &exact, body, index, analytic_surface(body, index).as_ref(), &region))
        .collect()
}

/// The one face of `state` that `target` is, as an attachment finds it: by its certificate, since the
/// name of a linked face's piece is only the name its pieces share.
fn target_face<'a>(design: &Document, state: &'a ModelState, target: &ConfigFaceTarget) -> Option<(&'a ModelBody, usize)> {
    let body = state.bodies.iter().find(|b| b.definition_name() == target.body)?;
    match design.configuration_face_indices(body, target).ok()?.as_slice() {
        [face] => Some((body, *face)),
        _ => None,
    }
}

/// Whether `new` and `old` are the same face: each lies in the other, and their areas are the same (a
/// hole that is gone, or a new one, does not show on the outer edge).
fn same_place(new: (&ModelBody, usize), old: (&ModelBody, usize)) -> bool {
    let area = |(body, face): (&ModelBody, usize)| body.body.face_area(face).ok().flatten();
    let same = area(new).zip(area(old)).is_some_and(|(a, b)| (a - b).abs() <= 1e-6 * a.max(b));
    same && lies_in_face(new, old) && lies_in_face(old, new)
}

/// Whether every edge of face `new` lies on face `old`.
fn lies_in_face((new, face): (&ModelBody, usize), (old, whole): (&ModelBody, usize)) -> bool {
    let edges = new.body.face_edge_polylines(face);
    let on = |p: &Vec3| old.body.point_lies_on_face(whole, *p, LINKED_FACE_TOLERANCE).ok().flatten().is_some();
    !edges.is_empty() && edges.iter().flatten().all(on)
}

// Each wall of a between-faces origin has its own pick, independent of the inner snap.
fn joint_face_picks(snap: &mut crate::joints::Snap) -> Vec<(&mut String, Vec3)> {
    use crate::joints::Snap;
    match snap {
        Snap::FaceCenter { pick, face, .. } | Snap::CircleCenter { pick, face, .. } | Snap::Edge { pick, face, .. } => {
            face.iter_mut().map(|name| (name, *pick)).collect()
        }
        Snap::BetweenFaces { a, b, snap } => {
            let mut picks = vec![(&mut a.face, a.pick), (&mut b.face, b.pick)];
            if let Some(inner) = snap {
                picks.extend(joint_face_picks(inner));
            }
            picks
        }
        _ => Vec::new(),
    }
}

impl Document {
    /// Renew exact import certificates after an explicit linked-source replacement. Match
    /// the persistent name first, then the same surface at the reference’s stored pick.
    /// Persisting the renewed certificate also keeps the attachment valid after Break Link.
    /// One source: [`Document::rebind_linked_faces_batch`] of one.
    pub fn rebind_linked_faces(&mut self, feature: u64, before: &ModelState, after: &ModelState) -> Vec<String> {
        self.rebind_linked_faces_batch(&[(feature, before, after)]).pop().unwrap_or_default()
    }

    /// [`Document::rebind_linked_faces`] for several linked sources one after the other, each with
    /// its own `(feature, before, after)`; the notes come back in the same order. A source no
    /// attachment names a face of costs nothing, and the design is copied once, before the first
    /// source, only when some source has an attachment to renew.
    ///
    /// One copy for all the sources reads what a copy of its own, taken after the sources before
    /// it, read. A renewal writes only face attachments: the anchors inside the features' kinds
    /// (`PlaneRef::Face { anchor }`, their target, coordinates and axis) and the canvases'
    /// planes, the configured face appearances, the print faces and the face appearances (the
    /// design's and those its links inherit). The copy is read, through [`Document::configuration_face_indices`],
    /// [`Document::configuration_face_certificate`] and `anchor_canonical_plane` (whose anchor is
    /// the design's own, never the copy's), only for: the features' ids, names, components,
    /// `suppressed` and kinds apart from their face anchors (which kind made a face, an extrude's
    /// sketch, extent and `thin`, a sketch's curves, a pattern's occurrences), the timeline
    /// marker, the occurrences, `body_components` and `body_offsets`. It reads no joints, no
    /// parameters (a taper is taken only as a literal) and no face attachments.
    pub fn rebind_linked_faces_batch(&mut self, links: &[(u64, &ModelState, &ModelState)]) -> Vec<Vec<String>> {
        let mut notes = vec![Vec::new(); links.len()];
        let wanted: std::collections::HashSet<u64> = links.iter().map(|link| link.0).collect();
        let held = std::cell::RefCell::new(std::collections::HashSet::new());
        let seen = |target: &ConfigFaceTarget| -> Option<String> {
            if wanted.contains(&target.origin_feature) && matches!(target.certificate, Some(crate::config::FaceCertificate::Imported { .. })) {
                held.borrow_mut().insert(target.origin_feature);
            }
            None
        };
        // A joint face that Update Links split follows the piece at its own pick, per source.
        let mut changed: Vec<ChangedFace> = Vec::new();
        for (link, &(feature, before, after)) in links.iter().enumerate() {
            let joints = self.assembly.joints.iter_mut().flat_map(|joint| {
                let (id, name, constraint) = (Some(joint.id), joint.name.as_str(), joint.constraint.is_some());
                [(id, name, constraint, 1, &mut joint.a), (id, name, constraint, 2, &mut joint.b)]
            });
            let origins = self.assembly.origins.iter_mut().map(|named| (None, named.name.as_str(), false, 1, &mut named.origin));
            for (joint, holder, constraint, side, origin) in joints.chain(origins) {
                let Some(component) = self.occurrences.iter().find(|o| o.id == origin.part()).map(|o| o.component) else { continue };
                for (name, pick) in joint_face_picks(&mut origin.snap) {
                    for old in before.bodies.iter().filter(|b| b.component == component && b.feature == feature) {
                        let Some(new) = after.bodies.iter().find(|b| b.definition_name() == old.definition_name()) else { continue };
                        if crate::naming::faces_with_stem(new, name).len() == 1 || piece_named(new, name).is_some() {
                            continue;
                        }
                        let local =
                            self.body_offsets.get(old.definition_name()).and_then(crate::mat_inverse).map_or(pick, |m| crate::apply_point(&m, pick));
                        let Some(index) = linked_face_at(old, new, name, local) else { continue };
                        let follows = joint_follows((old, name, local), (new, index));
                        let lost = follows.is_none();
                        if !lost && let Some(replacement) = crate::naming::face_names(new).get(index) {
                            *name = replacement.clone();
                        }
                        // A joint whose face is lost is an error of its own; a joint origin has none.
                        if follows == Some(Follows::Surely) || lost && joint.is_some() {
                            continue;
                        }
                        match changed.iter_mut().find(|c| c.joint == joint && c.name == holder) {
                            Some(c) => {
                                c.lost |= lost;
                                if !c.sides.contains(&side) {
                                    c.sides.push(side);
                                }
                            }
                            None => changed.push(ChangedFace { link, joint, name: holder.to_string(), constraint, sides: vec![side], lost }),
                        }
                    }
                }
            }
        }
        for face in &changed {
            if let Some(note) = notes.get_mut(face.link) {
                note.push(face.line());
            }
        }
        // The same walk as the renewal, which renews nothing without a design to read.
        self.rebind_faces(None, None, Become::Feature(0), &ModelState::default(), After::Now(&ModelState::default()), &seen, &|_| true);
        let held = held.into_inner();
        if held.is_empty() {
            return notes;
        }
        #[cfg(test)]
        rebind_tests::count(|c| c.clones += 1);
        let snapshot = self.clone();
        for (note, &(feature, before, after)) in notes.iter_mut().zip(links) {
            if !held.contains(&feature) {
                continue;
            }
            let pick = |target: &ConfigFaceTarget| {
                (target.origin_feature == feature && matches!(target.certificate, Some(crate::config::FaceCertificate::Imported { .. })))
                    .then(|| target.name.clone())
            };
            note.extend(self.rebind_faces(Some(&snapshot), None, Become::Feature(feature), before, After::Now(after), &pick, &|_| true));
        }
        notes
    }

    /// Whether a canvas or decal is attached to a face of the bodies linked Import `feature` makes.
    pub fn has_canvas_on_linked_face(&self, feature: u64) -> bool {
        self.canvases.iter().any(|c| plane_face_anchor(&c.plane).is_some_and(|anchor| anchor.target.origin_feature == feature))
    }

    /// [`Document::rebind_linked_faces`] for the canvases and decals alone: what else is on the
    /// linked faces stays as it is.
    pub fn rebind_linked_canvases(&mut self, feature: u64, before: &ModelState, after: &ModelState) -> Vec<String> {
        if !self.has_canvas_on_linked_face(feature) {
            return Vec::new();
        }
        let mut images = self.clone();
        images.configs.columns.clear();
        images.print_faces.clear();
        images.appearances.faces.clear();
        images.links.clear();
        let pick = |target: &ConfigFaceTarget| {
            (target.origin_feature == feature && matches!(target.certificate, Some(crate::config::FaceCertificate::Imported { .. })))
                .then(|| target.name.clone())
        };
        let notes = images.rebind_faces(Some(self), None, Become::Feature(feature), before, After::Now(after), &pick, &|_| false);
        self.canvases = images.canvases;
        notes
    }

    /// Move the face attachments on `body` to the faces of the base feature `feature` that Remove
    /// History put in its place: `renamed` gives each of the body's face names the name of the
    /// base feature's face it became. `before_doc` is the design before, whose features made the
    /// faces the attachments name now. A sketch on such a face stays where it was. What can't
    /// move is said, never dropped.
    pub fn rebind_frozen_faces(
        &mut self,
        before_doc: &Document,
        body: &str,
        feature: u64,
        renamed: &std::collections::BTreeMap<String, String>,
        before: &ModelState,
        after: &ModelState,
    ) -> Vec<String> {
        self.rebind_frozen_faces_with(before_doc, body, feature, renamed, before, After::Now(after))
    }

    /// [`Document::rebind_frozen_faces`] with the state after given as `After`: Remove History
    /// passes how to build it ([`After::Later`]), since most bodies have no attachment on their
    /// faces and that build is a whole evaluation of the design.
    pub fn rebind_frozen_faces_with(
        &mut self,
        before_doc: &Document,
        body: &str,
        feature: u64,
        renamed: &std::collections::BTreeMap<String, String>,
        before: &ModelState,
        after: After<'_>,
    ) -> Vec<String> {
        self.rebind_body_faces(before_doc, body, feature, Become::Feature(feature), renamed, before, after)
    }

    /// The other way round: the base feature `base` goes, and the body the features before it build
    /// takes its place again. That body is called `rebuilt` in `after`; the attachments keep the
    /// name `body`. `renamed` gives each of the base feature's face names the full name of the face
    /// it is on that body, whichever feature made it. An attachment moves only where its face lies
    /// in the same plane in `after`, so that what is on it stays in place; any other is left as it
    /// is and said.
    #[expect(clippy::too_many_arguments, reason = "the arguments of `rebind_frozen_faces_with`, and the body's name")]
    pub fn rebind_unfrozen_faces_with(
        &mut self,
        before_doc: &Document,
        body: &str,
        base: u64,
        rebuilt: &str,
        renamed: &std::collections::BTreeMap<String, String>,
        before: &ModelState,
        after: After<'_>,
    ) -> Vec<String> {
        self.rebind_body_faces(before_doc, body, base, Become::Body(rebuilt), renamed, before, after)
    }

    #[expect(clippy::too_many_arguments, reason = "the two public forms, and which feature the faces become")]
    fn rebind_body_faces(
        &mut self,
        before_doc: &Document,
        body: &str,
        feature: u64,
        becomes: Become<'_>,
        renamed: &std::collections::BTreeMap<String, String>,
        before: &ModelState,
        after: After<'_>,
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
        #[cfg(test)]
        rebind_tests::count(|c| c.clones += 1);
        let doc = self.clone();
        self.rebind_faces(Some(&doc), Some(before_doc), becomes, before, after, &pick, &|id| later.contains(&id))
    }

    /// The face attachments `pick` names a face of `becomes`'s for (by its name there), given that
    /// face's certificate in `after`, with sketches on them kept where they were in `before`.
    /// `doc` is a copy of this design to read while its attachments are written, `before_doc` the
    /// design `before` was evaluated from, when it is not this one. Only the features `moves`
    /// takes have their attachments moved. With no `doc` nothing is renewed: the walk only asks
    /// `pick` about every attachment.
    fn rebind_faces(
        &mut self,
        doc: Option<&Document>,
        before_doc: Option<&Document>,
        becomes: Become<'_>,
        before: &ModelState,
        after: After<'_>,
        pick: &dyn Fn(&ConfigFaceTarget) -> Option<String>,
        moves: &dyn Fn(u64) -> bool,
    ) -> Vec<String> {
        // Built at the first face that needs it, then kept.
        let later = std::cell::OnceCell::new();
        let after = || -> &ModelState {
            match &after {
                After::Now(state) => state,
                After::Later(make) => later.get_or_init(make).as_ref(),
            }
        };
        use crate::config::FaceCertificate;
        use crate::feature_geometry::Geo;
        use crate::walk::Walk;

        fn plane<'a>(p: &'a mut PlaneRef, depth: usize, targets: &mut Vec<(&'a mut FaceAnchor, Vec3)>) {
            if depth > 64 {
                return;
            }
            match p {
                PlaneRef::Face { anchor: Some(anchor), at, .. } => targets.push((anchor, *at)),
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
                PlaneRef::BestFit { points } => points.iter_mut().for_each(|g| geometry(g, depth + 1, targets)),
                PlaneRef::ThreePoints { a, b, c } => {
                    geometry(a, depth + 1, targets);
                    geometry(b, depth + 1, targets);
                    geometry(c, depth + 1, targets);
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
        fn geometry<'a>(g: &'a mut crate::construct::GeoRef, depth: usize, targets: &mut Vec<(&'a mut FaceAnchor, Vec3)>) {
            if let crate::construct::GeoRef::Plane { plane: p } = g {
                plane(p, depth + 1, targets);
            }
        }

        fn by_name(state: &ModelState) -> std::collections::HashMap<&str, &ModelBody> {
            #[cfg(test)]
            rebind_tests::count(|c| {
                c.body_maps += 1;
                c.bodies_visited += state.bodies.len();
            });
            let mut bodies = std::collections::HashMap::new();
            for body in &state.bodies {
                bodies.entry(body.definition_name()).or_insert(body);
            }
            bodies
        }
        let linked = before_doc.is_none();
        // The bodies of each state by the name they are looked up by (the first of a name, as a
        // search in order finds it), made once for all the attachments, when the first one looks.
        let (old_bodies, new_bodies) = (std::cell::OnceCell::new(), std::cell::OnceCell::new());
        let mut warnings = Vec::new();
        let mut flat_lost: Vec<String> = Vec::new();
        let mut renew = |target: &mut ConfigFaceTarget, label: &str, point: Option<Vec3>| -> bool {
            let Some(mut name) = pick(target) else {
                return false;
            };
            let Some(doc) = doc else {
                return false;
            };
            let old_doc = before_doc.unwrap_or(doc);
            let mut moved = false;
            let mut certificate = || -> Result<(u64, Option<FaceCertificate>)> {
                let missing = || {
                    let what = if linked { "linked face" } else { "face" };
                    DocError::Unknown(format!("{what} `{}` on `{}` no longer exists", target.name, target.body))
                };
                let old = old_bodies.get_or_init(|| by_name(before)).get(target.body.as_str()).copied().ok_or_else(missing)?;
                old_doc.configuration_face_indices(old, target)?;
                let now = match becomes {
                    Become::Feature(_) => target.body.as_str(),
                    Become::Body(rebuilt) => rebuilt,
                };
                let new = new_bodies.get_or_init(|| by_name(after())).get(now).copied().ok_or_else(missing)?;
                let feature = match becomes {
                    Become::Feature(feature) => feature,
                    Become::Body(_) => {
                        // Any feature may have made the face: it is held as one picked now is.
                        let names = crate::naming::face_names(new);
                        let mut named = (0..names.len()).filter(|&index| names.get(index) == Some(&name));
                        let (Some(index), None) = (named.next(), named.next()) else { return Err(missing()) };
                        let found = match crate::merged_side_names::target_on_a_line(doc, after(), new, index) {
                            Ok(found) => found,
                            // A sketch needs a flat face; a face's appearance does not.
                            Err(_) if point.is_none() => doc.strong_face_target(new, index, target.point)?,
                            Err(error) => return Err(error),
                        };
                        name = found.name;
                        return Ok((found.origin_feature, found.certificate));
                    }
                };
                // A linked face told from its siblings only by a positional tie number (`#k`)
                // must be that exact face after the update, never a sibling sharing its stem.
                let tie_numbered = linked && crate::naming::is_tie_numbered_link_face(&name, feature);
                let indices: Vec<usize> = crate::naming::faces_with_stem(new, &name)
                    .into_iter()
                    .filter(|&index| !tie_numbered || crate::naming::face_has_name(new, index, &name))
                    .collect();
                // Only attachments with their own pick select a single split piece.
                // Styles and print faces keep main's shared-certificate acceptance.
                let indices = if linked && point.is_some() && indices.len() != 1 {
                    if let Some(index) = linked_face_at(old, new, &target.name, point.unwrap_or(target.point)) {
                        // Imported targets retain the lineage stem; their renewed certificate
                        // identifies the selected piece exactly. Joints keep the full piece name.
                        let names = crate::naming::face_names(new);
                        name = crate::naming::strip_piece(names.get(index).ok_or_else(missing)?).to_string();
                        vec![index]
                    } else if indices.len() > 1 {
                        return Err(DocError::Invalid("linked face name is ambiguous after update".into()));
                    } else {
                        return Err(missing());
                    }
                } else {
                    indices
                };
                // A face with a number for its name is the one it was when it still lies on the
                // same surface, in a file that names no faces: only there does the update match
                // the numbered faces (`linked_face_numbers`).
                if linked && ["face", "within"].iter().any(|of| name.starts_with(&format!("F{feature}:{of}:"))) {
                    let was = crate::naming::faces_with_stem(old, &target.name);
                    let same = |now: &usize| was.iter().any(|was| crate::linked_face_numbers::one_surface(&old.body, *was, &new.body, *now));
                    let matched = doc.feature(feature).is_some_and(|f| f.link_faces.iter().all(Vec::is_empty));
                    moved = !matched || !indices.iter().all(same);
                }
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
                Ok((feature, Some(certificate.ok_or_else(missing)?)))
            };
            match certificate() {
                Ok((feature, certificate)) => {
                    target.certificate = certificate;
                    target.name = name;
                    target.origin_feature = feature;
                    if moved {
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
        // Each feature's attachments, then, for a linked source, each canvas's and decal's: what
        // they are said to be, the component they are in, and the anchors with their picks.
        let mut attached: Vec<(String, u64, Vec<(&mut FaceAnchor, Vec3)>)> = Vec::new();
        for f in self.features.iter_mut().filter(|f| moves(f.id)) {
            let mut targets = Vec::new();
            f.kind.walk_geometry_mut(&mut |g| match g {
                Geo::Plane(p) => plane(p, 0, &mut targets),
                Geo::Construct(g) => geometry(g, 0, &mut targets),
                _ => {}
            });
            if !targets.is_empty() {
                attached.push((format!("feature {}", f.name), f.component, targets));
            }
        }
        for c in self.canvases.iter_mut().filter(|_| linked) {
            let mut targets = Vec::new();
            plane(&mut c.plane, 0, &mut targets);
            if !targets.is_empty() {
                attached.push((format!("image {}", c.name), c.component, targets));
            }
        }
        for (label, component, targets) in attached {
            for (anchor, at) in targets {
                // The anchor's coordinates are measured from the face's own plane, whose origin
                // moves with the source. Keep the sketch where it was when the face stays in its plane.
                let old_doc = doc.filter(|_| pick(&anchor.target).is_some()).map(|doc| before_doc.unwrap_or(doc));
                let old = old_doc.and_then(|old_doc| old_doc.anchor_canonical_plane(anchor, component, before));
                // Its place as it is now, on a sheet metal panel its bend carried.
                let mut placed = anchor.clone();
                if let Some(old_doc) = old_doc {
                    old_doc.settle_anchor(&mut placed, before);
                }
                let point = old_doc.and_then(|old_doc| {
                    before.bodies.iter().find(|b| b.definition_name() == anchor.target.body).and_then(|body| {
                        anchor
                            .source_to_author(old_doc, component, body)
                            .ok()
                            .and_then(|m| crate::mat_inverse(&m))
                            .map(|m| crate::apply_point(&m, at))
                    })
                });
                // The place on a rebuilt body's face is carried over below or not at all: with the
                // new face's name alone, the coordinates would put the sketch somewhere else.
                let untouched = matches!(becomes, Become::Body(_)).then(|| anchor.clone());
                // Where a save kept this face on the rebuilt body from before the design's edits.
                let kept = matches!(becomes, Become::Body(_))
                    .then(|| {
                        let faces = &doc?.kept_faces;
                        faces.get(&anchor.target.name).or_else(|| faces.get(crate::naming::strip_piece(&anchor.target.name)))?.frame
                    })
                    .flatten();
                if !renew(&mut anchor.target, &label, point) {
                    continue;
                }
                let mut carried = false;
                if let Some(old) = old {
                    let mut today = FaceAnchor { old_kernel_frame: false, ..anchor.clone() };
                    // A rebuilt body's faces were matched by place, within its tolerance.
                    let mut scale = 0.;
                    if let Become::Body(rebuilt) = becomes {
                        today.target.body = rebuilt.to_string();
                        scale = 100.;
                    }
                    let new = doc.and_then(|doc| match &kept {
                        Some(frame) => doc.kept_anchor_frame(&today, component, after(), frame),
                        None => doc.anchor_canonical_plane(&today, component, after()),
                    });
                    let Some(new) = new else {
                        flat_lost.push(format!(
                            "{label}: {} `{}` on `{}` no longer exists as a flat face",
                            if linked { "linked face" } else { "face" },
                            anchor.target.name,
                            anchor.target.body
                        ));
                        if let Some(untouched) = untouched {
                            *anchor = untouched;
                        }
                        continue;
                    };
                    if crate::config::same_oriented_plane(&new, &old, scale) {
                        // Same plane: carry the point and axis through world space with the
                        // planes' own maps, so no geometry is computed here.
                        let origin = old.to_world(cad_values::Vec2::new(placed.coordinates[0], placed.coordinates[1]));
                        let x = old.dir_to_world(cad_values::Vec2::new(placed.x_axis[0], placed.x_axis[1]));
                        let at = new.to_local(origin);
                        let along = new.to_local(new.origin + x);
                        anchor.coordinates = [at.x, at.y];
                        anchor.x_axis = [along.x, along.y];
                        anchor.old_kernel_frame = false;
                        anchor.held = doc.and_then(|doc| doc.anchor_hold(&today, after())).filter(|held| !held.is_flat_origin());
                        carried = true;
                    }
                }
                if !carried && let Some(untouched) = untouched {
                    flat_lost.push(format!("{label}: face `{}` on `{}` is not where it was", untouched.target.name, untouched.target.body));
                    *anchor = untouched;
                }
            }
        }
        for column in &mut self.configs.columns {
            if let crate::config::Column::FaceAppearance(target) = column {
                renew(target, "configured face appearance", None);
            }
        }
        for (name, target) in &mut self.print_faces {
            renew(target, &format!("print face {name}"), None);
        }
        // A face painted in this design is also found by its place, so one that isn't renewed can
        // still have its look. Who rebuilds the body says which are lost, on the body it is then
        // ([`Document::painted_faces_found`]).
        let own = self.appearances.faces.iter_mut().map(|face| (face, if linked { "face appearance" } else { OWN_LOOK }));
        let inherited =
            self.links.values_mut().flat_map(|link| link.inherited.iter_mut().flat_map(|properties| properties.faces.iter_mut().flatten()));
        for (face, label) in own.chain(inherited.map(|face| (face, "face appearance"))) {
            if let Some(name) = &face.name {
                let mut target = ConfigFaceTarget {
                    body: face.body.clone(),
                    origin_feature: crate::persistent_name::made_by(name).unwrap_or_default(),
                    name: name.clone(),
                    point: face.point,
                    certificate: face.certificate.clone(),
                };
                if renew(&mut target, label, None) {
                    face.name = Some(target.name);
                }
                // A painted face (not strict, with no certificate) follows its face by name and
                // by point, and stays so: it takes the new name only. A design file keeps a
                // certificate on a strict appearance alone, and one on any other is refused when
                // the file is read, so the design could no longer be saved.
                if face.strict_name || face.certificate.is_some() {
                    face.certificate = target.certificate;
                }
            }
        }
        if let Some(design) = doc.filter(|_| linked) {
            self.rename_attached_outlines(design, before, after());
        }
        warnings.retain(|warning| !warning.starts_with(OWN_LOOK));
        warnings.extend(flat_lost);
        warnings
    }

    /// Gives the outline a sketch projected from the face it is on that face's new name, where the
    /// sketch's attachment has another name now than in `design`: the outline is read only while
    /// both name the same face (#43684). The attachment is found by its place, which another face of
    /// the same plane can have taken when the part changed: the outline follows only where the face is
    /// the one it was, in the same place and of the same size, so it is asked for again otherwise.
    fn rename_attached_outlines(&mut self, design: &Document, before: &ModelState, after: &ModelState) {
        for feature in &mut self.features {
            let FeatureKind::Sketch { plane, sketch } = &mut feature.kind else { continue };
            let Some(now) = plane_face_anchor(plane).map(|anchor| &anchor.target) else { continue };
            let Some(FeatureKind::Sketch { plane: was, .. }) = design.feature(feature.id).map(|f| &f.kind) else { continue };
            let Some(was) = plane_face_anchor(was).map(|anchor| &anchor.target).filter(|was| was.name != now.name) else { continue };
            let faces = target_face(design, before, was).zip(target_face(design, after, now));
            if !faces.is_some_and(|(old, new)| same_place(new, old)) {
                continue;
            }
            for link in sketch.links.iter_mut().filter(|link| link.auto_face) {
                let on_it = matches!(&link.source, solidcraft_sketch::LinkSource::Face { body, .. } if *body == was.body);
                if on_it && link.face_name.as_deref().is_some_and(|name| crate::persistent_name::same_face(name, &was.name)) {
                    link.face_name = Some(now.name.clone());
                }
            }
        }
    }

    /// Compute the canonical face name and unique `FaceCertificate::Imported` for `old_face_name`
    /// on the frozen `Import` feature `import_feature` (`new_body`) in `after_import`.
    fn frozen_import_face_certificate(
        &self,
        old_face_name: &str,
        new_body: &str,
        import_feature: u64,
        face_map: &std::collections::BTreeMap<String, Option<String>>,
        after_import: &ModelState,
    ) -> Result<(String, crate::config::FaceCertificate)> {
        let new_face_name = face_map
            .get(old_face_name)
            .or_else(|| face_map.get(crate::naming::strip_piece(old_face_name)))
            .and_then(|mapped| mapped.as_ref())
            .ok_or_else(|| DocError::Invalid(format!("copied face `{old_face_name}` has no unique exact correspondence")))?
            .clone();
        let new_body_state =
            after_import.body(new_body).ok_or_else(|| DocError::Unknown(format!("frozen body `{new_body}` missing after import")))?;
        let indices = crate::naming::faces_with_stem(new_body_state, &new_face_name);
        let mut certificate: Option<crate::config::FaceCertificate> = None;
        for index in indices {
            if !matches!(
                new_body_state.body.face_sources().and_then(|sources| sources.get(index)),
                Some(Some(solidcraft_kernel::FaceSource::Imported { producer: Some(id), .. })) if *id == import_feature
            ) {
                return Err(DocError::Unknown(format!("frozen face `{new_face_name}` on `{new_body}` has no imported source")));
            }
            let current = self
                .configuration_face_certificate(new_body_state, index)?
                .ok_or_else(|| DocError::Unknown(format!("frozen face `{new_face_name}` on `{new_body}` has no certificate")))?;
            if certificate.as_ref().is_some_and(|previous| previous != &current) {
                return Err(DocError::Invalid(format!("copied face `{new_face_name}` is ambiguous after freeze")));
            }
            certificate = Some(current);
        }
        let certificate = certificate.ok_or_else(|| DocError::Unknown(format!("frozen face `{new_face_name}` on `{new_body}` not found")))?;
        Ok((new_face_name, certificate))
    }

    /// Rebind exact face attachments on `cloned_feature_id` whose source face belonged to `old_body`
    /// at or before `source_cut_idx` onto the frozen `Import` feature `import_feature` (`new_body`),
    /// preserving the exact attached plane and local `(coordinates, x_axis)`.
    /// Returns `true` if at least one attachment on `cloned_feature_id` was rebound.
    #[allow(clippy::too_many_arguments)]
    pub fn rebind_cloned_face_anchors(
        &mut self,
        cloned_feature_id: u64,
        source_doc: &Document,
        source_feature: &crate::Feature,
        old_body: &str,
        new_body: &str,
        import_feature: u64,
        source_cut_idx: usize,
        face_map: &std::collections::BTreeMap<String, Option<String>>,
        before_source: &ModelState,
        after_import: &ModelState,
        before_cloned: &ModelState,
    ) -> Result<bool> {
        use crate::walk::{GeoItem, GeoItemMut, Walk};

        let mut source_targets = Vec::new();
        source_feature.kind.walk_geometry(&mut |g| match g {
            GeoItem::Plane(p) => collect_plane_anchors(p, 0, &mut source_targets),
            GeoItem::Construct(g) => collect_geo_anchors(g, 0, &mut source_targets),
            _ => {}
        });
        if source_targets.is_empty() {
            return Ok(false);
        }

        let snapshot = self.clone();
        let Some(cloned_feature) = self.feature_mut(cloned_feature_id) else {
            return Err(DocError::Invalid("missing cloned feature for face anchor rebind".into()));
        };
        let cloned_component = cloned_feature.component;
        let mut cloned_targets = Vec::new();
        cloned_feature.kind.walk_geometry_mut(&mut |g| match g {
            GeoItemMut::Plane(p) => collect_plane_anchors_mut(p, 0, &mut cloned_targets),
            GeoItemMut::Construct(g) => collect_geo_anchors_mut(g, 0, &mut cloned_targets),
            _ => {}
        });
        if cloned_targets.len() != source_targets.len() {
            return Err(DocError::Invalid("cloned feature geometry layout differs from source".into()));
        }

        let mut rebound = false;
        let mut rebound_face_name: Option<String> = None;
        for ((cloned_plane_name, anchor), old_anchor) in cloned_targets.into_iter().zip(source_targets) {
            if old_anchor.target.body != old_body {
                continue;
            }
            if source_doc.feature_index(old_anchor.target.origin_feature).is_some_and(|idx| idx > source_cut_idx) {
                continue;
            }
            let old_body_state = before_source
                .body(old_body)
                .ok_or_else(|| DocError::Unknown(format!("face `{}` on `{old_body}` no longer exists", old_anchor.target.name)))?;
            source_doc.configuration_face_indices(old_body_state, &old_anchor.target)?;
            let mut old_anchor = old_anchor.clone();
            source_doc.settle_anchor(&mut old_anchor, before_source);
            let old_anchor = &old_anchor;
            let old_plane = source_doc
                .anchor_canonical_plane(old_anchor, source_feature.component, before_source)
                .ok_or_else(|| DocError::Invalid(format!("cannot compute source plane for `{}`", old_anchor.target.name)))?;

            let (new_face_name, certificate) =
                snapshot.frozen_import_face_certificate(&old_anchor.target.name, new_body, import_feature, face_map, after_import)?;

            anchor.target.body = new_body.to_string();
            anchor.target.name = new_face_name.clone();
            anchor.target.origin_feature = import_feature;
            anchor.target.certificate = Some(certificate);
            if let Some(plane_name) = cloned_plane_name {
                *plane_name = new_face_name.clone();
            }
            anchor.moved_frame = false;

            let new_plane = snapshot
                .anchor_canonical_plane(anchor, cloned_component, before_cloned)
                .ok_or_else(|| DocError::Invalid(format!("cannot compute rebound plane for `{new_face_name}`")))?;
            let scale = old_plane.origin.len().max(new_plane.origin.len());
            if !crate::config::same_oriented_plane(&new_plane, &old_plane, scale) {
                return Err(DocError::Invalid(format!("rebound face `{new_face_name}` changed plane")));
            }
            let origin = old_plane.to_world(cad_values::Vec2::new(old_anchor.coordinates[0], old_anchor.coordinates[1]));
            let x = old_plane.dir_to_world(cad_values::Vec2::new(old_anchor.x_axis[0], old_anchor.x_axis[1]));
            let at = new_plane.to_local(origin);
            let along = new_plane.to_local(new_plane.origin + x);
            anchor.coordinates = [at.x, at.y];
            anchor.x_axis = [along.x, along.y];
            anchor.held = snapshot.anchor_hold(anchor, before_cloned).filter(|held| !held.is_flat_origin());
            anchor.validate()?;
            rebound_face_name = Some(new_face_name);
            rebound = true;
        }
        if let (Some(new_face_name), FeatureKind::Sketch { sketch, .. }) = (rebound_face_name, &mut cloned_feature.kind) {
            for link in &mut sketch.links {
                if link.auto_face && matches!(&link.source, solidcraft_sketch::LinkSource::Face { body, .. } if body == new_body) {
                    link.face_name = Some(new_face_name.clone());
                }
            }
        }
        Ok(rebound)
    }

    /// Rebind a cloned configuration `FaceAppearance` target onto the frozen `Import` feature
    /// `import_feature` (`new_body`) when its source face was created at or before `source_cut_idx`.
    #[allow(clippy::too_many_arguments)]
    pub fn rebind_cloned_config_face_column(
        &self,
        column_index: usize,
        source_doc: &Document,
        old_target: &ConfigFaceTarget,
        import_feature: u64,
        source_cut_idx: usize,
        face_map: &std::collections::BTreeMap<String, Option<String>>,
        after_import: &ModelState,
    ) -> Result<Option<ConfigFaceTarget>> {
        if source_doc.feature_index(old_target.origin_feature).is_some_and(|idx| idx > source_cut_idx) {
            return Ok(None);
        }
        let Some(crate::config::Column::FaceAppearance(target)) = self.configs.columns.get(column_index) else {
            return Ok(None);
        };
        let (new_face_name, certificate) =
            self.frozen_import_face_certificate(&old_target.name, &target.body, import_feature, face_map, after_import)?;
        let mut updated = target.clone();
        updated.name = new_face_name;
        updated.origin_feature = import_feature;
        updated.certificate = Some(certificate);
        Ok(Some(updated))
    }

    pub fn resolve_attached_plane(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        plane: &PlaneRef,
        author: u64,
        state: &ModelState,
        framed: &ModelState,
    ) -> Result<Plane> {
        self.resolve_attached_plane_noted(vals, plane, author, state, framed).map(|(plane, _)| plane)
    }

    /// A sketch attached by 0.30.1 to the cap of an extrude (an `extrude_cap` certificate), whose
    /// cap the SMLib kernel no longer marks as that extrude's after a join (#13323), or attached to
    /// an extrude's flat side (an `extrude_side` certificate) that a join merged with a coplanar
    /// face of another feature, which no source marks then (T-5161): the attachment also stores the
    /// face's history name, a point on it and the plane the sketch was in. The sketch keeps that
    /// plane when exactly that face is still there: the name finds the face, made by the extrude
    /// the certificate names, on a body whose certified face is nowhere else, a saved point lies on
    /// it, and it still lies in the saved plane. A moved or edited face stays lost.
    ///
    /// A box's face (a `box` certificate) and a cylinder's cap (a `cylinder_cap` one) are kept the
    /// same way (#28794). A join merges such a face with a coplanar face beside it, and a draft or
    /// an offset of a neighbouring face leaves the body without face sources: an image on the face
    /// (a canvas or a decal, which looks for its face in the body as it is now) was no longer drawn.
    fn old_cap_plane(
        &self,
        anchor: &FaceAnchor,
        author: u64,
        name: Option<&str>,
        at: cad_values::Vec3,
        saved: &Plane,
        state: &ModelState,
    ) -> Option<(Plane, Option<String>)> {
        let target = &anchor.target;
        let certificate = target.certificate.as_ref()?;
        if !matches!(
            certificate,
            crate::config::FaceCertificate::Box { .. }
                | crate::config::FaceCertificate::CylinderCap { .. }
                | crate::config::FaceCertificate::ExtrudeCap { .. }
                | crate::config::FaceCertificate::ExtrudeSide { .. }
        ) {
            return None;
        }
        if anchor.component != author || anchor.path != anchor.author_path || anchor.placement.is_some() {
            return None;
        }
        let name = name.filter(|n| crate::persistent_name::made_by(crate::naming::strip_piece(n)) == Some(target.origin_feature))?;
        let body = state.body(&target.body)?;
        // The body is still in the component the attachment was made in. One made a component of
        // its own stays lost, as an attachment that still has its mark does
        // ([`FaceAnchor::source_to_author`]).
        if self.model_body_component(body) != anchor.component {
            return None;
        }
        // Resolve both paths to reject deleted or reparented occurrences. The equal
        // component and paths above establish the same definition frame without requiring
        // inverse(frame) * frame to round to exact identity for rotated occurrences.
        anchor.source_to_author(self, author, body).ok()?;
        // The feature the certificate names is still of the kind that makes such a face.
        let solid = self.feature(target.origin_feature).is_some_and(|f| match certificate {
            crate::config::FaceCertificate::Box { .. } => {
                matches!(f.kind, FeatureKind::Box { operation: crate::Operation::NewBody | crate::Operation::Join, .. })
            }
            crate::config::FaceCertificate::CylinderCap { .. } => {
                matches!(f.kind, FeatureKind::Cylinder { operation: crate::Operation::NewBody | crate::Operation::Join, .. })
            }
            _ => matches!(f.kind, FeatureKind::Extrude { thin: None, .. }),
        });
        if !solid || body.body.is_mesh() || body.definition_name() != target.body || !at.is_finite() {
            return None;
        }
        // The checks below compare the body as built, before its offset: an offset body stays lost.
        if self.model_body_offset(body).is_some_and(|offset| *offset != crate::IDENTITY) {
            return None;
        }
        // The certified face must be gone: while some body still has it, the attachment is exact.
        let certified = |source: &Option<solidcraft_kernel::FaceSource>| match (certificate, source) {
            (
                crate::config::FaceCertificate::ExtrudeCap { sketch, high, outer, holes },
                Some(solidcraft_kernel::FaceSource::CertifiedExtrudeCap { producer, sketch: from, high: end, outer: around, holes: inside, .. }),
            ) => *producer == target.origin_feature && from == sketch && end == high && around == outer && inside == holes,
            (
                crate::config::FaceCertificate::ExtrudeSide { sketch, curve },
                Some(solidcraft_kernel::FaceSource::CertifiedExtrudeSide { producer, sketch: from, curve: along, .. }),
            ) => *producer == target.origin_feature && from == sketch && along == curve,
            (
                crate::config::FaceCertificate::Box { axis, high },
                Some(solidcraft_kernel::FaceSource::Box { producer: Some(producer), axis: along, high: end, .. }),
            ) => *producer == target.origin_feature && along == axis && end == high,
            (crate::config::FaceCertificate::CylinderCap { high }, Some(solidcraft_kernel::FaceSource::CylinderCap { producer, high: end, .. })) => {
                *producer == target.origin_feature && end == high
            }
            _ => false,
        };
        if state.bodies.iter().any(|other| other.body.face_sources().is_some_and(|sources| sources.iter().any(certified))) {
            return None;
        }
        let indices = self.lineage_face_indices(body, name).ok()?;
        let tolerance = (body.body.size() * 1e-6).max(1e-6);
        let same_plane = |index: usize| {
            body.body.planar_face(index).is_some_and(|face| {
                face.normal().dot(saved.normal()) > 1. - 1e-8 && (face.origin - saved.origin).dot(saved.normal()).abs() <= tolerance
            })
        };
        if indices.is_empty() || !indices.iter().all(|index| same_plane(*index)) || !crate::name_lookup::locate_on(body, name, at)?.on_point {
            return None;
        }
        let note = match certificate {
            crate::config::FaceCertificate::ExtrudeCap { .. } => {
                format!("the face this sketch sits on was found again by its name `{name}`: its extrude-cap certificate no longer marks it")
            }
            _ => format!("the face this sketch sits on was found again by its name `{name}`"),
        };
        Some((*saved, Some(note)))
    }

    /// [`Document::resolve_attached_plane`] with the note of an attachment found by fallback
    /// ([`Document::anchored_face_indices`]).
    pub fn resolve_attached_plane_noted(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        plane: &PlaneRef,
        author: u64,
        state: &ModelState,
        framed: &ModelState,
    ) -> Result<(Plane, Option<String>)> {
        fn replace(doc: &Document, plane: &mut PlaneRef, author: u64, state: &ModelState, depth: usize) -> Result<Option<String>> {
            if depth > 64 {
                return Err(DocError::Invalid("attached plane nesting exceeds budget".into()));
            }
            match plane {
                PlaneRef::Face { anchor: Some(anchor), name, at, plane: saved, centred } => {
                    let found = match doc.resolve_face_anchor_saved(anchor, author, state, Some((saved, *at))) {
                        Ok(found) => found,
                        Err(error) => doc.old_cap_plane(anchor, author, name.as_deref(), *at, saved, state).ok_or(error)?,
                    };
                    let (mut resolved, note) = found;
                    // The middle of the face as it is now, on the face's plane.
                    if *centred && let Some(centre) = doc.face_anchor_centre(anchor, author, state, (saved, *at)) {
                        resolved.origin = resolved.to_world(resolved.to_local(centre));
                    }
                    *plane = PlaneRef::Custom { plane: resolved };
                    Ok(note)
                }
                PlaneRef::Offset { base, .. }
                | PlaneRef::Attached { base, .. }
                | PlaneRef::ThroughPoint { base, .. }
                | PlaneRef::AtAngle { base, .. }
                | PlaneRef::Flipped { base, .. } => replace(doc, base, author, state, depth + 1),
                _ => Ok(None),
            }
        }
        let mut resolved = plane.clone();
        let note = replace(self, &mut resolved, author, state, 0)?;
        Ok((self.resolve_plane_in(vals, &resolved, 0, author, Some(framed))?, note))
    }
}

/// All status planes are world-space. A lost plane is a repair guide only. A sketch a design saved
/// before kept on a flat face of a sheet metal body by the name of its panel
/// (`sheet::sheet_face_name`) is `Lost`: no sheet names a face so now.
#[derive(Clone, Debug)]
pub enum FaceAttachmentStatus {
    Fixed { plane: Option<Plane> },
    Legacy { plane: Option<Plane> },
    Healthy { plane: Plane, target: ConfigFaceTarget, path: Vec<u64> },
    Lost { message: String, repair_plane: Option<Plane> },
}

/// The area centroid of faces `indices` of `body` together, in the body's own coordinates, from
/// each face's exact surface and trim (`Body::face_centroid`). `None` when there are none, or any
/// of them can't be measured: a centre of only some of the pieces would be the wrong one.
pub fn face_centroid(body: &ModelBody, indices: &[usize]) -> Option<Vec3> {
    let mut area = 0.0;
    let mut moment = Vec3::ZERO;
    for index in indices {
        let (a, c) = body.body.face_centroid(*index).ok().flatten().filter(|(a, c)| *a > 0.0 && c.is_finite())?;
        area += a;
        moment += c * a;
    }
    (area > 0.0).then(|| moment * (1.0 / area)).filter(|c| c.is_finite())
}

fn map_plane(matrix: &crate::Mat, plane: &Plane) -> Result<Plane> {
    crate::map_plane(matrix, plane).ok_or_else(|| DocError::Invalid("attached plane transform is degenerate".into()))
}

impl Document {
    /// Capture a known selected face in the definition model, without another nearest pick.
    pub fn capture_face_anchor(
        &self,
        body: &ModelBody,
        index: usize,
        picked: &Plane,
        target_path: &[u64],
        author: u64,
        author_path: &[u64],
    ) -> Result<FaceAnchor> {
        self.anchor_on(self.flat_face_target(body, index)?, body, index, picked, target_path, author, author_path)
    }

    /// [`capture_face_anchor`](Self::capture_face_anchor) of the face picked at a point, in the
    /// body's own coordinates, of `body` in `state`: on a side made from several sketch lines it
    /// follows the line under the point (#35622).
    #[allow(clippy::too_many_arguments)]
    pub fn capture_face_anchor_at(
        &self,
        (state, point): (&ModelState, Vec3),
        body: &ModelBody,
        index: usize,
        picked: &Plane,
        target_path: &[u64],
        author: u64,
        author_path: &[u64],
    ) -> Result<FaceAnchor> {
        let target = crate::merged_side_names::target_by_line_at(self, state, body, index, point)?;
        self.anchor_on(target, body, index, picked, target_path, author, author_path)
    }

    #[allow(clippy::too_many_arguments)]
    fn anchor_on(
        &self,
        target: ConfigFaceTarget,
        body: &ModelBody,
        index: usize,
        picked: &Plane,
        target_path: &[u64],
        author: u64,
        author_path: &[u64],
    ) -> Result<FaceAnchor> {
        let source = self
            .anchor_face_plane(body, index, target.certificate.as_ref(), false)
            .ok_or_else(|| DocError::Invalid("this face has no exact planar source; choose a fixed plane instead".into()))?;
        let mut anchor = FaceAnchor {
            target,
            component: self.model_body_component(body),
            path: target_path.to_vec(),
            author_path: author_path.to_vec(),
            placement: None,
            coordinates: [0., 0.],
            x_axis: [1., 0.],
            old_kernel_frame: false,
            moved_frame: false,
            held: None,
        };
        let canonical = map_plane(&anchor.source_to_author(self, author, body)?, &source)?;
        if !canonical.matches_oriented_face(picked.origin, picked.normal(), 1. - 1e-7, 1e-7) {
            return Err(DocError::Invalid("picked plane does not match its exact source face".into()));
        }
        let (at, along) = (canonical.to_local(picked.origin), canonical.dir_to_local(picked.x));
        (anchor.coordinates, anchor.x_axis) = ([at.x, at.y], [along.x, along.y]);
        // A part built against another component uses that assembly context to define its
        // own shape. Moving either occurrence later must not move the sketch inside the part.
        // Root sketches, references inside the same component, and sketches in an assembly on
        // a face of one of its own descendant occurrences keep their live placements (#35553).
        if author != 0 && author != anchor.component && !anchor.path.starts_with(&anchor.author_path) {
            let inverse = crate::mat_inverse(&anchor.author_frame(self, author)?)
                .ok_or_else(|| DocError::Invalid("attached sketch author frame is invalid".into()))?;
            let source = EmbossFace::component_frame(self, anchor.component, &anchor.path)?;
            anchor.placement = Some(crate::mat_mul(&inverse, &source));
        }
        anchor.validate()?;
        Ok(anchor)
    }

    /// A target for flat face `index` of `body` that a rebuild finds again: a construction
    /// certificate that names this face alone, else its exact history name. What a sketch on a
    /// face and a print face hold.
    pub(crate) fn flat_face_target(&self, body: &ModelBody, index: usize) -> Result<ConfigFaceTarget> {
        let certified = body
            .body
            .face_plane(index)
            .ok_or_else(|| DocError::Invalid("this face has no exact planar source; choose a fixed plane instead".into()))
            .and_then(|source| {
                let target = self.strong_face_target(body, index, source.origin)?;
                if target.certificate.is_none() {
                    return Err(DocError::Invalid("this face has no supported construction certificate; choose a fixed plane instead".into()));
                }
                let indices = self.configuration_face_indices(body, &target)?;
                // A copy a pattern or mirror made on the same body carries its seed's certificate,
                // which finds the seed's face: the copy is attached by its own history name below.
                // A face that is no copy, on the plane of the pieces the certificate finds, is
                // another piece of that face (a piece a later join left bordering another body,
                // and named after it): the certificate stands for it too (#9465).
                if !indices.contains(&index) {
                    let names = crate::naming::names(body);
                    let copy = names.faces.get(index).is_none_or(|name| crate::persistent_name::is_copy(name));
                    let all: Vec<usize> = indices.iter().copied().chain([index]).collect();
                    if copy || self.coplanar_pieces(body, &all, |_| true).is_err() {
                        return Err(DocError::Invalid("this face has no supported construction certificate; choose a fixed plane instead".into()));
                    }
                }
                self.coplanar_pieces(body, &indices, |_| true)?;
                Ok(target)
            });
        match certified {
            Ok(target) => Ok(target),
            Err(error) => body.body.planar_face(index).and_then(|plane| self.lineage_face_target(body, index, plane.origin)).ok_or(error),
        }
    }

    /// The faces an attachment stands for, and a note when they were found by fallback.
    ///
    /// An extrude's cap is certified by the loop of sketch curves around it, so editing that
    /// sketch's outline (a curve that now cuts the profile, a side deleted and drawn again, a
    /// notch trimmed into it) leaves no face with the exact certificate. The attachment then
    /// takes the cap of the same (solid) extrude, at the same end, from the same sketch, on the
    /// same body, whose loop shares the most of the stored curves, at least half of them (a tie
    /// is not guessed). It never does while the exact cap is still on another body (profiles
    /// reordered: the bodies swapped names). The note names what changed. Every other identity
    /// stays exact.
    ///
    /// On a piece a join split off the attached body ([`Document::anchored_body`]), only the exact
    /// face counts. A side whose sketch lines an edit left meeting a hair off straight is not one:
    /// an attachment is not made on it either, and it can have the name of a line that was not
    /// picked (#35622).
    ///
    /// On the body a joined mirror's piece merged into, the face is looked for as on the piece. A
    /// construction certificate is the same on a face and on its mirror image, so of the faces it
    /// finds there only the image counts, never the source's own face across the mirror plane.
    pub fn anchored_face_indices(&self, state: &ModelState, body: &ModelBody, target: &ConfigFaceTarget) -> Result<(Vec<usize>, Option<String>)> {
        self.anchored_faces(state, body, target, None)
    }

    /// [`Document::anchored_face_indices`], where a converted mesh's face that another build named
    /// must face along the plane the attachment was saved in, when known, and lie under its pick
    /// (`saved`: both in the body's coordinates).
    fn anchored_faces(
        &self,
        state: &ModelState,
        body: &ModelBody,
        target: &ConfigFaceTarget,
        saved: Option<(&Plane, Option<Vec3>)>,
    ) -> Result<(Vec<usize>, Option<String>)> {
        if body.definition_name() != target.body
            && state.merged_mirror_pieces.get(&target.body).is_some_and(|source| source == body.definition_name())
        {
            let mut on_source = target.clone();
            on_source.body = body.definition_name().to_string();
            if matches!(target.certificate, Some(crate::config::FaceCertificate::Lineage)) {
                return self.anchored_faces(state, body, &on_source, saved);
            }
            self.certify_config_face(&on_source)?;
            let names = crate::naming::names(body);
            let copied = |i: usize| {
                names.faces.get(i).is_some_and(|name| crate::persistent_name::is_copy(name))
                    || names
                        .info
                        .get(i)
                        .is_some_and(|info| info.synonyms.iter().chain(&info.aliases).any(|name| crate::persistent_name::is_copy(name)))
            };
            let same_certificate = |i: usize| {
                self.strong_face_target(body, i, target.point)
                    .is_ok_and(|found| found.origin_feature == target.origin_feature && found.certificate == target.certificate)
            };
            let indices: Vec<usize> = (0..body.body.face_count()).filter(|&i| copied(i) && same_certificate(i)).collect();
            if indices.is_empty() {
                return Err(DocError::Unknown(format!("face `{}` on `{}` no longer exists", target.name, target.body)));
            }
            self.coplanar_pieces(body, &indices, |_| true)?;
            return Ok((indices, None));
        }
        let exact = |indices: Vec<usize>| {
            let off = |index: &usize| crate::merged_side_names::lies_off_its_lines(self, state, body, *index);
            if target.certificate == Some(crate::config::FaceCertificate::Lineage) && indices.iter().any(off) {
                return Err(DocError::Invalid("this face's history is not exact".into()));
            }
            Ok((indices, None))
        };
        if is_split_piece(state, body, &target.body) {
            return self.split_face_indices(body, target).and_then(exact);
        }
        let error = match self.configuration_face_indices(body, target) {
            Ok(indices) => return exact(indices),
            Err(error) => error,
        };
        // A converted mesh's face that another build named: the one its saved point lies on.
        if let Some(face) = crate::name_lookup::reconverted_face_on(body, target, saved) {
            return Ok((vec![face], None));
        }
        let Some(crate::config::FaceCertificate::ExtrudeCap { sketch, high, outer, holes }) = &target.certificate else { return Err(error) };
        let exact = |source: &Option<solidcraft_kernel::FaceSource>| {
            matches!(source, Some(solidcraft_kernel::FaceSource::CertifiedExtrudeCap { producer, sketch: from, high: end, outer: around, holes: inside, .. })
                if *producer == target.origin_feature && from == sketch && end == high && around == outer && inside == holes)
        };
        if state.bodies.iter().any(|other| other.body.face_sources().is_some_and(|sources| sources.iter().any(exact))) {
            return Err(error);
        }
        // A thin wall's cap is signed by the curves the wall follows: a wall along other curves
        // is another wall, whose cap never stands for this one.
        let solid = self.feature(target.origin_feature).is_some_and(|feature| matches!(feature.kind, FeatureKind::Extrude { thin: None, .. }));
        if !solid || self.certify_config_face(target).is_err() || body.body.is_mesh() || body.definition_name() != target.body {
            return Err(error);
        }
        // The producer's caps at that end, grouped by the loop each was made from.
        let mut caps: std::collections::BTreeMap<&Vec<String>, Vec<usize>> = std::collections::BTreeMap::new();
        for (index, source) in body.body.face_sources().into_iter().flatten().enumerate() {
            if let Some(solidcraft_kernel::FaceSource::CertifiedExtrudeCap { producer, sketch: from, high: end, outer: around, .. }) = source
                && *producer == target.origin_feature
                && from == sketch
                && end == high
            {
                caps.entry(around).or_default().push(index);
            }
        }
        let stored: std::collections::BTreeSet<&str> = outer.iter().map(String::as_str).collect();
        let shared = |around: &[String]| around.iter().filter(|id| stored.contains(id.as_str())).count();
        let best = caps.keys().map(|around| shared(around)).max().unwrap_or(0);
        if best == 0 || best.saturating_mul(2) < stored.len() {
            return Err(error);
        }
        let mut chosen = caps.iter().filter(|(around, _)| shared(around) == best);
        let (Some((around, indices)), None) = (chosen.next(), chosen.next()) else { return Err(error) };
        let indices = self.certified_pieces(body, indices.clone(), target.origin_feature).map_err(|_| error)?;
        let now: std::collections::BTreeSet<&str> = around.iter().map(String::as_str).collect();
        let list = |ids: Vec<&str>| ids.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ");
        let mut changes = Vec::new();
        let gone: Vec<&str> = stored.difference(&now).copied().collect();
        if !gone.is_empty() {
            changes.push(format!("{} no longer around it", list(gone)));
        }
        let new: Vec<&str> = now.difference(&stored).copied().collect();
        if !new.is_empty() {
            changes.push(format!("{} new", list(new)));
        }
        let feature = self.feature(target.origin_feature).map_or_else(|| format!("F{}", target.origin_feature), |f| f.name.clone());
        let note = format!(
            "the face this sketch sits on, {}, changed when its sketch was edited ({}); using the {} cap of {feature} as it is now",
            self.describe_face_target(target),
            changes.join(", "),
            if *high { "top" } else { "bottom" },
        );
        Ok((indices, Some(note)))
    }

    /// The body an attachment's face is on now: the body it was attached on while that body has
    /// the face. A join that leaves a piece touching the rest only along an edge or at a point
    /// makes it a body of its own (`Body1 (2)`, [`Touching::Separate`](crate::Touching)); when
    /// that piece took the face with it, the attachment follows it there, as long as it is the
    /// only such piece holding the exact face. A joined mirror's piece that merged into its source
    /// is that body. `None` when the body is gone.
    pub fn anchored_body<'a>(&self, state: &'a ModelState, target: &ConfigFaceTarget) -> Option<&'a ModelBody> {
        let own = state.body(&target.body).or_else(|| state.merged_mirror_pieces.get(&target.body).and_then(|source| state.body(source)));
        if own.is_some_and(|body| self.anchored_face_indices(state, body, target).is_ok()) {
            return own;
        }
        let mut pieces =
            state.bodies.iter().filter(|body| is_split_piece(state, body, &target.body) && self.split_face_indices(body, target).is_ok());
        match (pieces.next(), pieces.next()) {
            (Some(piece), None) => Some(piece),
            _ => own,
        }
    }

    /// [`Document::configuration_face_indices`] on a piece a join split off `target`'s body
    /// ([`is_split_piece`]): the same exact certificate, on the piece that took the face with it.
    pub(crate) fn split_face_indices(&self, body: &ModelBody, target: &ConfigFaceTarget) -> Result<Vec<usize>> {
        let mut on_piece = target.clone();
        on_piece.body = body.definition_name().to_string();
        self.configuration_face_indices(body, &on_piece)
    }

    /// The face of `body` called `name`, as [`Document::kept_faces`] holds it.
    pub fn kept_face(&self, body: &ModelBody, name: &str) -> Option<KeptFace> {
        let names = crate::naming::face_names(body);
        let mut named = (0..names.len()).filter(|&index| names.get(index).is_some_and(|n| n == name));
        let (Some(index), None) = (named.next(), named.next()) else { return None };
        let frame = self.flat_face_target(body, index).ok().and_then(|t| self.anchor_face_plane(body, index, t.certificate.as_ref(), false));
        Some(KeptFace { name: name.to_string(), frame })
    }

    /// [`Document::anchor_canonical_plane`] with the face where it was: `frame`, in its body's own
    /// coordinates, on the body the anchor names in `state`.
    fn kept_anchor_frame(&self, anchor: &FaceAnchor, author: u64, state: &ModelState, frame: &Plane) -> Option<Plane> {
        let body = self.anchored_body(state, &anchor.target)?;
        let (indices, _) = self.anchored_face_indices(state, body, &anchor.target).ok()?;
        // A file is input: the axes are made a frame again.
        let frame = Plane::new(frame.origin, frame.x, frame.y)?;
        self.anchor_frame(anchor, author, body, *indices.first()?, &frame).ok()
    }

    /// The face's exact plane in the author's frame, from which the anchor's coordinates are measured.
    fn anchor_canonical_plane(&self, anchor: &FaceAnchor, author: u64, state: &ModelState) -> Option<Plane> {
        let body = self.anchored_body(state, &anchor.target)?;
        let (indices, _) = self.anchored_face_indices(state, body, &anchor.target).ok()?;
        let first = *indices.first()?;
        let plane = self.anchor_face_plane(body, first, anchor.target.certificate.as_ref(), anchor.moved_frame)?;
        self.anchor_frame(anchor, author, body, first, &plane).ok()
    }

    /// The anchor's coordinates and x direction in its face's plane as `state` has it: as saved, or
    /// on a sheet metal panel as far from the panel's bend as they were ([`FaceAnchor::held`]).
    fn anchor_place(anchor: &FaceAnchor, state: &ModelState, body: &ModelBody, first: usize) -> ([f64; 2], [f64; 2]) {
        match anchor.held.and_then(|held| Some((held, crate::sheet_bend_hold::hold_of(state, body, first)?))) {
            Some((held, now)) => held.carried(&now, anchor.coordinates, anchor.x_axis),
            None => (anchor.coordinates, anchor.x_axis),
        }
    }

    /// The anchor's face as `state` has it, and where that face's panel is held there.
    fn anchor_hold(&self, anchor: &FaceAnchor, state: &ModelState) -> Option<crate::BendHold> {
        let body = self.anchored_body(state, &anchor.target)?;
        let (indices, _) = self.anchored_face_indices(state, body, &anchor.target).ok()?;
        crate::sheet_bend_hold::hold_of(state, body, *indices.first()?)
    }

    /// The anchor measured from its face as `state` has it: its place there, and what holds it there.
    fn settle_anchor(&self, anchor: &mut FaceAnchor, state: &ModelState) {
        let Some(held) = anchor.held else { return };
        let Some(now) = self.anchor_hold(anchor, state) else { return };
        (anchor.coordinates, anchor.x_axis) = held.carried(&now, anchor.coordinates, anchor.x_axis);
        anchor.held = Some(now);
    }

    /// Hold `anchor`, just captured on face `index` of `body` in `state`, to the bend of its sheet
    /// metal panel. An anchor on any other face is left as it is.
    pub fn hold_to_bend(anchor: &mut FaceAnchor, state: &ModelState, body: &ModelBody, index: usize) {
        anchor.held = crate::sheet_bend_hold::hold_of(state, body, index).filter(|held| !held.is_flat_origin());
    }

    /// Work out for each sketch an older design keeps on a sheet metal panel what holds it to the
    /// panel's bend, as `model` was last evaluated, and add it to `holds` (#39066). A sketch `model`
    /// has elsewhere than its attachment puts it (an undo brought the attachment back) is left out.
    pub fn find_sheet_holds(&self, model: &Model, holds: &mut SheetHolds) {
        if model.state().surface_sheets.is_empty() {
            return;
        }
        // The sketches as they were evaluated: the marker or a suppression may have been set since.
        let mut active: Option<Document> = None;
        for feature in &self.features {
            let Some((plane, anchor)) = unheld(feature).filter(|(_, anchor)| !holds.knows(feature.id, anchor)) else { continue };
            let Some(was) = model.result(feature.id).and_then(|result| result.state.sketch(feature.id)).map(|sketch| sketch.plane) else { continue };
            let state = model.state_before(feature.id);
            if !state.surface_sheets.iter().any(|sheet| sheet.body == anchor.target.body) {
                continue;
            }
            let doc = active.get_or_insert_with(|| {
                let mut doc = self.clone();
                doc.marker = None;
                doc.features.iter_mut().for_each(|f| f.suppressed = false);
                doc
            });
            let Some(held) = doc.anchor_hold(anchor, &state) else { continue };
            let Ok(now) = crate::state_in_face_anchor_frame(doc, &state, anchor, feature.component)
                .and_then(|framed| doc.resolve_attached_plane(&doc.evaluation_values(), plane, feature.component, &state, &framed))
            else {
                continue;
            };
            // Along the plane only: the edit may be the one that sets its offset from the face.
            let slid = cad_geom::vec_geom::line_point_distance(was.origin, was.normal(), now.origin);
            if slid <= 1e-6 && now.x.dist(was.x) <= 1e-9 && now.y.dist(was.y) <= 1e-9 {
                holds.0.insert(feature.id, (anchor.clone(), held));
            }
        }
    }

    /// The design with each sketch of `holds` still attached as it was then held to its bend: from
    /// this edit on it stays there. `None` when there is none.
    pub fn with_sheet_holds(&self, holds: &SheetHolds) -> Option<Document> {
        let held = |f: &Feature| {
            let (known, held) = holds.0.get(&f.id)?;
            unheld(f).filter(|(_, anchor)| *anchor == known && !held.is_flat_origin()).map(|_| *held)
        };
        let found: Vec<_> = self.features.iter().filter_map(|f| Some((f.id, held(f)?))).collect();
        if found.is_empty() {
            return None;
        }
        let mut next = self.clone();
        for (id, held) in found {
            let FeatureKind::Sketch { plane, .. } = &mut next.feature_mut(id)?.kind else { return None };
            let mut anchors = Vec::new();
            collect_plane_anchors_mut(plane, 0, &mut anchors);
            for (_, anchor) in anchors.into_iter().take(1) {
                anchor.held = Some(held);
            }
        }
        Some(next)
    }

    /// The face plane `plane` of the anchor's face `first` in the author's frame, in the frame its
    /// coordinates were saved in ([`FaceAnchor::old_kernel_frame`]).
    fn anchor_frame(&self, anchor: &FaceAnchor, author: u64, body: &ModelBody, first: usize, plane: &Plane) -> Result<Plane> {
        let canonical = map_plane(&anchor.source_to_author(self, author, body)?, plane)?;
        if anchor.old_kernel_frame
            && matches!(anchor.target.certificate, Some(crate::config::FaceCertificate::Imported { .. }))
            && !body.body.face_forward(first)
        {
            // 0.30.1 read the reversed plane (u, v) as (v, u); today's reads it as (u, -v).
            return Plane::new(canonical.origin, -canonical.y, canonical.x)
                .ok_or_else(|| DocError::Invalid("attached sketch basis is degenerate".into()));
        }
        Ok(canonical)
    }

    pub fn resolve_face_anchor(&self, anchor: &FaceAnchor, author: u64, state: &ModelState) -> Result<Plane> {
        self.resolve_face_anchor_saved(anchor, author, state, None).map(|(plane, _)| plane)
    }

    /// [`Document::anchored_face_indices`] for an attachment the design `saved` with the plane it
    /// resolved to and the point picked on the face, in the author's frame, which tell the face where its name no longer does: one cap of an
    /// offset extrude ([`Document::lineage_cap_end_at`]), or a converted mesh's face that another
    /// build named ([`crate::name_lookup::reconverted_face_on`]).
    pub(crate) fn attachment_face_indices(
        &self,
        anchor: &FaceAnchor,
        author: u64,
        state: &ModelState,
        body: &ModelBody,
        (saved, at): (&Plane, Vec3),
    ) -> Result<(Vec<usize>, Option<String>)> {
        let to_body = anchor.source_to_author(self, author, body).ok().and_then(|matrix| crate::mat_inverse(&matrix));
        let facing = to_body.and_then(|matrix| crate::map_plane(&matrix, saved));
        let at = to_body.map(|matrix| crate::apply_point(&matrix, at));
        self.anchored_faces(state, body, &anchor.target, facing.as_ref().map(|plane| (plane, at))).or_else(|error| {
            let cap = || {
                self.certify_config_face(&anchor.target).ok()?;
                self.lineage_cap_end_at(body, &anchor.target, facing.as_ref()?)
            };
            Ok((cap().ok_or(error)?, None))
        })
    }

    /// The middle of the face an attachment holds, as `state` has it, in the author's frame: the
    /// area centroid of its pieces together. The pieces are the ones the attachment resolves to
    /// ([`Document::resolve_face_anchor_saved`]), with its fallback to the face that faces the way
    /// the `saved` plane does. `None` when the face or its area can't be found, so the plane keeps
    /// the origin the attachment gives it.
    pub fn face_anchor_centre(&self, anchor: &FaceAnchor, author: u64, state: &ModelState, saved: (&Plane, Vec3)) -> Option<Vec3> {
        let body = self.anchored_body(state, &anchor.target)?;
        let (indices, _) = self.attachment_face_indices(anchor, author, state, body, saved).ok()?;
        let centre = face_centroid(body, &indices)?;
        Some(crate::apply_point(&anchor.source_to_author(self, author, body).ok()?, centre))
    }

    /// [`Document::resolve_face_anchor`] with the note of an attachment found by fallback
    /// ([`Document::anchored_face_indices`]), for an attachment the design saved with the plane
    /// it resolved to, `saved`. An attachment a 0.52 or 0.53 design saved
    /// ([`FaceAnchor::moved_frame`]) may have been drawn in either frame, since those releases
    /// opened older designs too: the frame with the body's Moves is taken only when it puts the
    /// sketch nearer where the design saved it than the frame without them (T-2073, T-3665).
    /// Without a saved plane, such an attachment keeps the frame with the Moves.
    pub fn resolve_face_anchor_saved(
        &self,
        anchor: &FaceAnchor,
        author: u64,
        state: &ModelState,
        saved: Option<(&Plane, Vec3)>,
    ) -> Result<(Plane, Option<String>)> {
        if !anchor.moved_frame {
            return self.resolve_face_anchor_noted(anchor, author, state, false, saved);
        }
        let moved = self.resolve_face_anchor_noted(anchor, author, state, true, saved)?;
        let Some(saved) = saved else { return Ok(moved) };
        let (plane, _) = saved;
        let off = |p: &Plane| (p.origin - plane.origin).len() + (p.x - plane.x).len() * (1. + plane.origin.len());
        match self.resolve_face_anchor_noted(anchor, author, state, false, Some(saved)) {
            Ok(plain) if off(&plain.0) <= off(&moved.0) => Ok(plain),
            _ => Ok(moved),
        }
    }

    /// The attachment's plane, with the note of an attachment found by fallback
    /// ([`Document::anchored_face_indices`]); its face's frame takes the body's in-place Moves
    /// when `moved`. With `facing`, the sketch's saved plane in the author's frame, a history name
    /// that now finds pieces of both caps of an offset extrude keeps the cap that faces the way the
    /// sketch does ([`Document::lineage_cap_end_at`]).
    fn resolve_face_anchor_noted(
        &self,
        anchor: &FaceAnchor,
        author: u64,
        state: &ModelState,
        moved: bool,
        facing: Option<(&Plane, Vec3)>,
    ) -> Result<(Plane, Option<String>)> {
        anchor.validate()?;
        let body = self
            .anchored_body(state, &anchor.target)
            .ok_or_else(|| DocError::Unknown(format!("attached body `{}` no longer exists", anchor.target.body)))?;
        let (indices, note) = match facing {
            Some(saved) => self.attachment_face_indices(anchor, author, state, body, saved)?,
            None => self.anchored_face_indices(state, body, &anchor.target)?,
        };
        // The attachment keeps its face. Where the point it was picked at lies on another
        // feature's face now (a join that made one face of two parted again), it says so.
        let moved_off = facing.and_then(|(_, at)| {
            let to_body = crate::mat_inverse(&anchor.source_to_author(self, author, body).ok()?)?;
            let other = crate::name_lookup::face_at_pick_instead(body, &indices, crate::apply_point(&to_body, at))?;
            Some(crate::name_lookup::picked_on_another("face", &anchor.target.name, crate::naming::face_names(body).get(other)?))
        });
        let note = match (note, moved_off) {
            (Some(note), Some(moved_off)) => Some(format!("{note}; {moved_off}")),
            (note, moved_off) => note.or(moved_off),
        };
        let first = indices.first().copied().ok_or_else(|| DocError::Unknown("attached face no longer exists".into()))?;
        let certificate = anchor.target.certificate.as_ref();
        let plane = self
            .anchor_face_plane(body, first, certificate, moved)
            .ok_or_else(|| DocError::Invalid("attached face no longer has an exact planar source".into()))?;
        for index in indices.iter().skip(1) {
            let other = self
                .anchor_face_plane(body, *index, certificate, moved)
                .ok_or_else(|| DocError::Invalid("attached face pieces are not exactly planar".into()))?;
            if plane.normal().dot(other.normal()) < 1. - 1e-8 || (other.origin - plane.origin).dot(plane.normal()).abs() > 1e-7 {
                return Err(DocError::Invalid("attached face pieces no longer share one oriented plane".into()));
            }
        }
        let canonical = self.anchor_frame(anchor, author, body, first, &plane)?;
        let (at, along) = Self::anchor_place(anchor, state, body, first);
        let origin = canonical.origin + canonical.x * at[0] + canonical.y * at[1];
        let x = canonical.x * along[0] + canonical.y * along[1];
        let plane =
            Plane::new(origin, x, canonical.normal().cross(x)).ok_or_else(|| DocError::Invalid("attached sketch basis is degenerate".into()))?;
        Ok((plane, note))
    }

    /// [`Document::anchored_face_indices`] for the face a sketch in `plane` (in `state`'s frame) is
    /// attached to: when its history name now finds pieces of both caps of an offset extrude, the
    /// cap that faces the way the sketch does ([`Document::lineage_cap_end_at`]).
    pub(crate) fn anchored_face_indices_in(
        &self,
        state: &ModelState,
        body: &ModelBody,
        target: &ConfigFaceTarget,
        plane: &Plane,
    ) -> Result<(Vec<usize>, Option<String>)> {
        match self.anchored_faces(state, body, target, Some((plane, None))) {
            Ok(found) => Ok(found),
            Err(error) => self.lineage_cap_end_at(body, target, plane).map(|indices| (indices, None)).ok_or(error),
        }
    }

    /// The pieces of a face attached by a history name (`Lineage`) on `body` (as built) when the
    /// name finds pieces of both caps of one extrude: the cap that faces the way `facing` does.
    /// An extrude whose start is offset off its sketch plane names both caps by one height role
    /// (`top`, or `bottom`), so once an edit leaves a piece of the other cap too (a cut from that
    /// offset now reaches under a boss, and its start cap shows there as a ceiling), the name finds
    /// faces on two planes. Each cap also answers to the end it closes (`cap:low`, `cap:high`),
    /// and the two ends face opposite ways along the extrusion: the pieces of the one end that faces
    /// along `facing` are the face that was picked, wherever an edit has moved its level. Any other
    /// name or attachment, no end or both ends facing that way, or an end whose pieces are not on
    /// one plane finds nothing.
    fn lineage_cap_end_at(&self, body: &ModelBody, target: &ConfigFaceTarget, facing: &Plane) -> Option<Vec<usize>> {
        if !matches!(target.certificate, Some(crate::config::FaceCertificate::Lineage))
            || body.body.is_mesh()
            || body.definition_name() != target.body
        {
            return None;
        }
        let name = &*crate::persistent_name::written_now(&target.name);
        let (core, _) = crate::history_names::instance_suffix(name);
        let origin = crate::persistent_name::made_by(core)?;
        let role = core.strip_prefix(&format!("F{origin}:"))?;
        if role != "top" && role != "bottom" {
            return None;
        }
        let names = crate::naming::names(body);
        let pieces: Vec<usize> = (0..names.faces.len())
            .filter(|&i| {
                matches!(
                    crate::history_names::matches(&names, i, name),
                    Some(crate::history_names::Match::Exact | crate::history_names::Match::Piece)
                )
            })
            .collect();
        if pieces.len() < 2 {
            return None;
        }
        let end_of = |i: usize| {
            names.info.get(i).and_then(|info| {
                info.synonyms
                    .iter()
                    .find(|s| {
                        // A copy's faces carry their instance after the name (`F7:cap:low@F9.1`).
                        let (end, _) = crate::history_names::instance_suffix(s);
                        crate::persistent_name::made_by(end) == Some(origin) && (end.ends_with(":cap:low") || end.ends_with(":cap:high"))
                    })
                    .cloned()
            })
        };
        // The face faces along `facing` when it lies in one oriented plane with `facing`'s axes
        // laid through its own origin.
        let along = |i: usize| {
            body.body.planar_face(i).is_some_and(|face| {
                Plane::new(face.origin, facing.x, facing.y).is_some_and(|turned| crate::config::same_oriented_plane(&face, &turned, 0.))
            })
        };
        let mut ends: Vec<String> = pieces.iter().filter_map(|&i| end_of(i)).collect();
        ends.sort();
        ends.dedup();
        let mut wanted = ends.into_iter().filter(|end| {
            let mut of_end = pieces.iter().copied().filter(|&i| end_of(i).as_deref() == Some(end.as_str())).peekable();
            of_end.peek().is_some() && of_end.all(along)
        });
        let (Some(end), None) = (wanted.next(), wanted.next()) else { return None };
        let kept: Vec<usize> = pieces.into_iter().filter(|&i| end_of(i).as_deref() == Some(end.as_str())).collect();
        self.coplanar_pieces(body, &kept, |i| names.verified(i)).ok()?;
        Some(kept)
    }

    pub fn sketch_face_attachment(&self, feature: u64, model: &Model) -> FaceAttachmentStatus {
        let Some(feature) = self.feature(feature) else {
            return FaceAttachmentStatus::Lost { message: "sketch no longer exists".into(), repair_plane: None };
        };
        let FeatureKind::Sketch { plane, .. } = &feature.kind else {
            return FaceAttachmentStatus::Fixed { plane: None };
        };
        let Some(anchor) = plane_face_anchor(plane) else {
            let path = self.first_path(feature.component);
            let unique = path.iter().all(|id| {
                self.occurrences
                    .iter()
                    .find(|o| o.id == *id)
                    .is_some_and(|selected| self.occurrences.iter().filter(|o| o.component == selected.component).count() == 1)
            });
            let world = unique.then(|| EmbossFace::component_frame(self, feature.component, &path).ok()).flatten();
            let current =
                model.state().sketch(feature.id).map(|sketch| sketch.plane).or_else(|| self.resolve_plane(&self.evaluation_values(), plane, 0).ok());
            let current = world.and_then(|world| current.and_then(|plane| map_plane(&world, &plane).ok()));
            // Attached by the sheet's name for a face, which no sheet gives a face now.
            if crate::sheet::plane_sheet_face(plane).is_some()
                && crate::eval::state_in_frame(self, &model.state_before(feature.id), feature.component)
                    .and_then(|framed| crate::eval::legacy_sheet_plane(self, &self.evaluation_values(), &framed, plane, feature.component))
                    .is_err()
            {
                // The saved plane is a repair guide only: it must not make evaluation or
                // the Legacy path accept an unresolved sheet face. Keep outer offsets and
                // rotations, and use the same unique author occurrence as the solved guide.
                let repair_plane = current.or_else(|| {
                    let mut saved = plane.clone();
                    let mut base = &mut saved;
                    for _ in 0..=32 {
                        match base {
                            PlaneRef::Face { name, .. } => {
                                *name = None;
                                break;
                            }
                            PlaneRef::Offset { base: inner, .. }
                            | PlaneRef::Attached { base: inner, .. }
                            | PlaneRef::ThroughPoint { base: inner, .. }
                            | PlaneRef::AtAngle { base: inner, .. }
                            | PlaneRef::Flipped { base: inner, .. } => base = inner,
                            _ => return None,
                        }
                    }
                    let saved = self.resolve_plane(&self.evaluation_values(), &saved, 0).ok()?;
                    map_plane(&world?, &saved).ok()
                });
                return FaceAttachmentStatus::Lost { message: crate::eval::lost_sheet_face(plane).to_string(), repair_plane };
            }
            return if has_face_reference(plane) {
                FaceAttachmentStatus::Legacy { plane: current }
            } else {
                FaceAttachmentStatus::Fixed { plane: current }
            };
        };
        let vals = self.evaluation_values();
        let picked = self.resolve_plane(&vals, plane, 0).ok();
        let world = anchor.author_frame(self, feature.component);
        let repair_plane = world.as_ref().ok().and_then(|matrix| picked.as_ref().and_then(|picked| map_plane(matrix, picked).ok()));
        let state = model.state_before(feature.id);
        match crate::state_in_face_anchor_frame(self, &state, anchor, feature.component)
            .and_then(|framed| self.resolve_attached_plane(&vals, plane, feature.component, &state, &framed))
            .and_then(|plane| map_plane(&world?, &plane))
        {
            Ok(plane) => FaceAttachmentStatus::Healthy { plane, target: anchor.target.clone(), path: anchor.path.clone() },
            Err(error) => FaceAttachmentStatus::Lost { message: format!("lost face attachment on `{}`: {error}", anchor.target.body), repair_plane },
        }
    }
}

pub fn validate_face_anchor_json(value: &Value) -> Result<()> {
    let fields = value.as_object().ok_or_else(|| DocError::Invalid("face anchor must be an object".into()))?;
    if !(6..=10).contains(&fields.len())
        || fields.keys().any(|key| {
            !["target", "component", "path", "author_path", "placement", "coordinates", "x_axis", "old_kernel_frame", "moved_frame", "held"]
                .contains(&key.as_str())
        })
        || fields.get("old_kernel_frame").is_some_and(|flag| !flag.is_boolean())
        || fields.get("moved_frame").is_some_and(|moved| !moved.is_boolean())
        || fields.get("held").is_some_and(|held| !serde_json::from_value::<crate::BendHold>(held.clone()).is_ok_and(|held| held.is_valid()))
    {
        return Err(DocError::Invalid("unknown or missing face anchor fields".into()));
    }
    let target = fields.get("target").ok_or_else(|| DocError::Invalid("face anchor target missing".into()))?;
    crate::config::validate_face_target_json(target)?;
    if target.get("certificate").is_none_or(Value::is_null) {
        return Err(DocError::Invalid("face anchor needs a source certificate".into()));
    }
    let component =
        fields.get("component").and_then(Value::as_u64).ok_or_else(|| DocError::Invalid("face anchor component must be an integer".into()))?;
    for key in ["path", "author_path"] {
        if fields.get(key).and_then(Value::as_array).is_none_or(|path| {
            path.len() > 64
                || path.iter().any(|id| id.as_u64().is_none_or(|id| id == 0))
                || (key == "path" && component == 0 && !path.is_empty())
                || (key == "path" && component != 0 && path.is_empty())
        }) {
            return Err(DocError::Invalid("face anchor path is invalid or oversized".into()));
        }
    }
    for key in ["coordinates", "x_axis"] {
        let values = fields
            .get(key)
            .and_then(Value::as_array)
            .filter(|values| values.len() == 2)
            .ok_or_else(|| DocError::Invalid("face anchor vectors require exactly two values".into()))?;
        if values.iter().any(|value| value.as_f64().is_none_or(|value| !value.is_finite() || value.abs() > 1e9)) {
            return Err(DocError::Invalid("face anchor vector is invalid".into()));
        }
        if key == "x_axis" && (values[0].as_f64().unwrap_or(0.).det_hypot(values[1].as_f64().unwrap_or(0.)) - 1.).abs() > 1e-6 {
            return Err(DocError::Invalid("face anchor basis must be normalized".into()));
        }
    }
    if let Some(placement) = fields.get("placement").filter(|v| !v.is_null()) {
        if placement.as_array().is_none_or(|rows| rows.len() != 4 || rows.iter().any(|row| row.as_array().is_none_or(|row| row.len() != 4))) {
            return Err(DocError::Invalid("face anchor placement requires a 4x4 matrix".into()));
        }
        let matrix: crate::Mat = serde_json::from_value(placement.clone()).map_err(|_| DocError::Invalid("invalid face anchor placement".into()))?;
        if !crate::valid_transfer_matrix(&matrix) {
            return Err(DocError::Invalid("face anchor placement must be a finite rigid transform".into()));
        }
    }
    Ok(())
}

fn collect_plane_anchors<'a>(p: &'a PlaneRef, depth: usize, out: &mut Vec<&'a FaceAnchor>) {
    if depth > 64 {
        return;
    }
    match p {
        PlaneRef::Face { anchor: Some(anchor), .. } => out.push(anchor),
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => collect_plane_anchors(base, depth + 1, out),
        PlaneRef::Attached { base, attachment } => {
            collect_plane_anchors(base, depth + 1, out);
            for point in attachment.refs() {
                collect_geo_anchors(point, depth + 1, out);
            }
        }
        PlaneRef::ThroughPoint { base, point } => {
            collect_plane_anchors(base, depth + 1, out);
            collect_geo_anchors(point, depth + 1, out);
        }
        PlaneRef::AtAngle { base, line, pivot, .. } => {
            collect_plane_anchors(base, depth + 1, out);
            if let Some(line) = line {
                collect_geo_anchors(line, depth + 1, out);
            }
            if let Some(pivot) = pivot {
                collect_geo_anchors(pivot, depth + 1, out);
            }
        }
        PlaneRef::Midplane { a, b, .. }
        | PlaneRef::TwoEdges { a, b }
        | PlaneRef::AxisPoint { axis: a, point: b }
        | PlaneRef::SquareToLine { line: a, point: b, .. } => {
            collect_geo_anchors(a, depth + 1, out);
            collect_geo_anchors(b, depth + 1, out);
        }
        PlaneRef::Perpendicular { plane, line } => {
            collect_geo_anchors(plane, depth + 1, out);
            collect_geo_anchors(line, depth + 1, out);
        }
        PlaneRef::BestFit { points } => points.iter().for_each(|g| collect_geo_anchors(g, depth + 1, out)),
        PlaneRef::ThreePoints { a, b, c } => {
            collect_geo_anchors(a, depth + 1, out);
            collect_geo_anchors(b, depth + 1, out);
            collect_geo_anchors(c, depth + 1, out);
        }
        PlaneRef::Tangent { face, reference, .. } => {
            collect_geo_anchors(face, depth + 1, out);
            if let Some(reference) = reference {
                collect_geo_anchors(reference, depth + 1, out);
            }
        }
        PlaneRef::AlongPath { path, .. } => collect_geo_anchors(path, depth + 1, out),
        _ => {}
    }
}

fn collect_geo_anchors<'a>(g: &'a crate::construct::GeoRef, depth: usize, out: &mut Vec<&'a FaceAnchor>) {
    if depth > 64 {
        return;
    }
    match g {
        crate::construct::GeoRef::Plane { plane } => collect_plane_anchors(plane, depth + 1, out),
        crate::construct::GeoRef::Snap { of, .. } => collect_geo_anchors(of, depth + 1, out),
        _ => {}
    }
}

fn collect_plane_anchors_mut<'a>(p: &'a mut PlaneRef, depth: usize, out: &mut Vec<(&'a mut Option<String>, &'a mut FaceAnchor)>) {
    if depth > 64 {
        return;
    }
    match p {
        PlaneRef::Face { name, anchor: Some(anchor), .. } => out.push((name, anchor)),
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => collect_plane_anchors_mut(base, depth + 1, out),
        PlaneRef::Attached { base, attachment } => {
            collect_plane_anchors_mut(base, depth + 1, out);
            for point in attachment.refs_mut() {
                collect_geo_anchors_mut(point, depth + 1, out);
            }
        }
        PlaneRef::ThroughPoint { base, point } => {
            collect_plane_anchors_mut(base, depth + 1, out);
            collect_geo_anchors_mut(point, depth + 1, out);
        }
        PlaneRef::AtAngle { base, line, pivot, .. } => {
            collect_plane_anchors_mut(base, depth + 1, out);
            if let Some(line) = line {
                collect_geo_anchors_mut(line, depth + 1, out);
            }
            if let Some(pivot) = pivot {
                collect_geo_anchors_mut(pivot, depth + 1, out);
            }
        }
        PlaneRef::Midplane { a, b, .. }
        | PlaneRef::TwoEdges { a, b }
        | PlaneRef::AxisPoint { axis: a, point: b }
        | PlaneRef::SquareToLine { line: a, point: b, .. } => {
            collect_geo_anchors_mut(a, depth + 1, out);
            collect_geo_anchors_mut(b, depth + 1, out);
        }
        PlaneRef::Perpendicular { plane, line } => {
            collect_geo_anchors_mut(plane, depth + 1, out);
            collect_geo_anchors_mut(line, depth + 1, out);
        }
        PlaneRef::BestFit { points } => points.iter_mut().for_each(|g| collect_geo_anchors_mut(g, depth + 1, out)),
        PlaneRef::ThreePoints { a, b, c } => {
            collect_geo_anchors_mut(a, depth + 1, out);
            collect_geo_anchors_mut(b, depth + 1, out);
            collect_geo_anchors_mut(c, depth + 1, out);
        }
        PlaneRef::Tangent { face, reference, .. } => {
            collect_geo_anchors_mut(face, depth + 1, out);
            if let Some(reference) = reference {
                collect_geo_anchors_mut(reference, depth + 1, out);
            }
        }
        PlaneRef::AlongPath { path, .. } => collect_geo_anchors_mut(path, depth + 1, out),
        _ => {}
    }
}

fn collect_geo_anchors_mut<'a>(g: &'a mut crate::construct::GeoRef, depth: usize, out: &mut Vec<(&'a mut Option<String>, &'a mut FaceAnchor)>) {
    if depth > 64 {
        return;
    }
    match g {
        crate::construct::GeoRef::Plane { plane } => collect_plane_anchors_mut(plane, depth + 1, out),
        crate::construct::GeoRef::Snap { of, .. } => collect_geo_anchors_mut(of, depth + 1, out),
        _ => {}
    }
}

/// All `(body, origin_feature)` pairs referenced by exact face attachments
/// (`PlaneRef::Face { anchor: Some(..), .. }`) on `feature`.
pub fn feature_face_anchor_targets(feature: &crate::Feature) -> Vec<(String, u64)> {
    use crate::walk::{GeoItem, Walk};

    let mut anchors = Vec::new();
    feature.kind.walk_geometry(&mut |g| match g {
        GeoItem::Plane(p) => collect_plane_anchors(p, 0, &mut anchors),
        GeoItem::Construct(g) => collect_geo_anchors(g, 0, &mut anchors),
        _ => {}
    });
    anchors.into_iter().map(|anchor| (anchor.target.body.clone(), anchor.target.origin_feature)).collect()
}

/// All body names referenced by exact face attachments (`PlaneRef::Face { anchor: Some(..), .. }`)
/// on `feature`.
pub fn feature_face_anchor_bodies(feature: &crate::Feature) -> Vec<String> {
    feature_face_anchor_targets(feature).into_iter().map(|(body, _)| body).collect()
}

/// What the faces of a rebinding become.
#[derive(Clone, Copy)]
enum Become<'a> {
    /// Faces of this base or linked feature.
    Feature(u64),
    /// Faces of the body of this name, each the face of whichever feature made it.
    Body(&'a str),
}

/// The design state after a face rebinding: at hand, or built only if a face needs it.
pub enum After<'a> {
    /// The state, already evaluated.
    Now(&'a ModelState),
    /// How to evaluate it; called at most once, and not at all when no attachment is moved.
    Later(&'a dyn Fn() -> std::sync::Arc<ModelState>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;
    fn fixture() -> (Document, ModelBody, usize, Plane) {
        let mut doc = Document::default();
        let kind: FeatureKind =
            serde_json::from_value(serde_json::json!({"type":"box","corner":[0,0,0],"length":"10","width":"10","height":"10"})).unwrap();
        let id = doc.add_feature(kind, Some("Base")).unwrap();
        let body = ModelBody::new(
            "Base".into(),
            solidcraft_kernel::box_solid(Vec3::default(), Vec3::new(10., 10., 10.)).unwrap().with_box_certificate(id).unwrap(),
            id,
        );
        let index = body
            .body
            .face_sources()
            .unwrap()
            .iter()
            .position(|source| matches!(source, Some(solidcraft_kernel::FaceSource::Box { axis: 2, high: true, .. })))
            .unwrap();
        let canonical = body.body.face_plane(index).unwrap();
        let picked = Plane::new(canonical.origin + canonical.x * 2. + canonical.y * 3., canonical.y, -canonical.x).unwrap();
        (doc, body, index, picked)
    }
    #[test]
    fn exact_anchor_preserves_picked_basis_and_follows_height_without_parallel_rescue() {
        let (doc, body, index, picked) = fixture();
        let anchor = doc.capture_face_anchor(&body, index, &picked, &[], 0, &[]).unwrap();
        let anchor: FaceAnchor = serde_json::from_str(&serde_json::to_string(&anchor).unwrap()).unwrap();
        assert!(anchor.author_frame(&doc, 1).is_err(), "strong author attachment cannot infer a first placement");
        let mut missing_source = anchor.clone();
        missing_source.component = 1;
        assert!(missing_source.validate().is_err(), "strong source attachment needs an explicit path");
        assert!(validate_face_anchor_json(&serde_json::to_value(missing_source).unwrap()).is_err());
        let mut state = ModelState::default();
        state.bodies.push(body);
        let initial = doc.resolve_face_anchor(&anchor, 0, &state).unwrap();
        assert!((initial.origin - picked.origin).len() < 1e-9);
        assert!((initial.x - picked.x).len() < 1e-9);
        state.bodies[0] = ModelBody::new(
            "Base".into(),
            solidcraft_kernel::box_solid(Vec3::default(), Vec3::new(10., 10., 20.))
                .unwrap()
                .with_box_certificate(anchor.target.origin_feature)
                .unwrap(),
            anchor.target.origin_feature,
        );
        let changed = doc.resolve_face_anchor(&anchor, 0, &state).unwrap();
        assert!((changed.origin.z - 20.).abs() < 1e-9);
        assert!((changed.origin.x - initial.origin.x).abs() < 1e-9);
        state.bodies[0] = ModelBody::new(
            "Control".into(),
            solidcraft_kernel::box_solid(Vec3::default(), Vec3::new(10., 10., 30.))
                .unwrap()
                .with_box_certificate(anchor.target.origin_feature)
                .unwrap(),
            anchor.target.origin_feature,
        );
        assert!(doc.resolve_face_anchor(&anchor, 0, &state).is_err());
        state.bodies[0].name = "Base".into();
        state.bodies[0].body = solidcraft_kernel::box_solid(Vec3::default(), Vec3::new(10., 10., 30.))
            .unwrap()
            .with_box_certificate(anchor.target.origin_feature + 1)
            .unwrap();
        assert!(doc.resolve_face_anchor(&anchor, 0, &state).is_err(), "reused name cannot replace the producer");
    }
    #[test]
    fn captured_component_placement_is_rigid_and_legacy_anchors_stay_live() {
        let (mut doc, body, index, picked) = fixture();
        let author = doc.add_component(Some("Part"), 0).unwrap();
        let path = doc.first_path(author);
        let anchor = doc.capture_face_anchor(&body, index, &picked, &[], author, &path).unwrap();
        assert_eq!(anchor.placement, Some(crate::IDENTITY));
        let raw = serde_json::to_value(&anchor).unwrap();
        assert!(validate_face_anchor_json(&raw).is_ok());
        let restored: FaceAnchor = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(restored, anchor);
        for placement in [
            serde_json::json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]),
            serde_json::json!([[2, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]),
            serde_json::json!([[-1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]),
            serde_json::json!([[1, 0, 0, 1], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]),
            serde_json::json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [1e10, 0, 0, 1]]),
        ] {
            let mut invalid = raw.clone();
            invalid["placement"] = placement;
            assert!(validate_face_anchor_json(&invalid).is_err(), "{invalid}");
            if let Ok(invalid) = serde_json::from_value::<FaceAnchor>(invalid) {
                assert!(invalid.validate().is_err());
            }
        }
        let mut legacy = raw;
        legacy.as_object_mut().unwrap().remove("placement");
        assert!(validate_face_anchor_json(&legacy).is_ok());
        let legacy: FaceAnchor = serde_json::from_value(legacy).unwrap();
        doc.occurrences.iter_mut().find(|o| o.component == author).unwrap().transform[3][0] = 40.;
        let mut state = ModelState::default();
        state.bodies.push(body);
        assert!(doc.resolve_face_anchor(&anchor, author, &state).unwrap().origin.dist(picked.origin) < 1e-9);
        assert!(doc.resolve_face_anchor(&legacy, author, &state).unwrap().origin.dist(picked.origin - Vec3::X * 40.) < 1e-9);
        doc.occurrences.clear();
        assert!(doc.resolve_face_anchor(&anchor, author, &state).is_err(), "a captured context still validates its paths");
    }

    #[test]
    fn assembly_anchor_on_own_descendant_stays_live_while_sibling_instance_captures() {
        let (mut doc, mut body, index, picked) = fixture();
        let asm = doc.add_component(Some("Asm"), 0).unwrap();
        let sub = doc.add_component(Some("Sub"), asm).unwrap();
        let pin = doc.add_component(Some("Pin"), sub).unwrap();
        doc.body_components.insert(body.name.clone(), pin);
        body.component = pin;
        let asm_path = doc.first_path(asm);
        let pin_path = doc.first_path(pin);
        assert!(pin_path.starts_with(&asm_path));
        // Sketch in Asm on its own descendant Pin: live placement (placement == None).
        let live = doc.capture_face_anchor(&body, index, &picked, &pin_path, asm, &asm_path).unwrap();
        assert_eq!(live.placement, None, "descendant inside the authoring assembly must stay live");
        // Sketch in Asm:1 on Pin inside a sibling instance Asm:2: captured placement (Some).
        let asm2 = doc.add_occurrence(asm, 0, crate::IDENTITY).unwrap();
        let mut sibling_pin_path = pin_path.clone();
        sibling_pin_path[0] = asm2;
        let captured = doc.capture_face_anchor(&body, index, &picked, &sibling_pin_path, asm, &asm_path).unwrap();
        assert_eq!(captured.placement, Some(crate::IDENTITY), "descendant in another assembly instance must capture placement");
    }

    #[test]
    fn nested_anchor_offset_tracks_source_and_raw_budgets_precede_decode() {
        let (doc, body, index, picked) = fixture();
        let anchor = doc.capture_face_anchor(&body, index, &picked, &[], 0, &[]).unwrap();
        let plane = PlaneRef::Offset {
            base: Box::new(PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: Some(Box::new(anchor.clone())), centred: false }),
            distance: "2".into(),
        };
        let mut state = ModelState::default();
        state.bodies.push(body);
        let (vals, _) = doc.param_values();
        let result = doc.resolve_attached_plane(&vals, &plane, 0, &state, &state).unwrap();
        assert!((result.origin.z - 12.).abs() < 1e-9);
        state.bodies.clear();
        assert!(doc.resolve_attached_plane(&vals, &plane, 0, &state, &state).is_err());
        let mut raw = serde_json::to_value(anchor).unwrap();
        assert!(validate_face_anchor_json(&raw).is_ok());
        raw["path"] = serde_json::json!([1]);
        assert!(validate_face_anchor_json(&raw).is_err());
        raw["path"] = serde_json::json!([]);
        raw["target"]["name"] = Value::String("x".repeat(1_000_000));
        assert!(validate_face_anchor_json(&raw).is_err());
    }
    #[test]
    fn extrude_cap_profile_reordering_never_retargets_an_ordinal_body() {
        use cad_values::Vec2;
        let mut sketch = solidcraft_sketch::Sketch::new();
        for offset in [0., 30.] {
            let points: Vec<_> = [(0., 0.), (10., 0.), (10., 10.), (0., 10.)]
                .iter()
                .map(|(x, y)| sketch.add_point(Vec2::new(x + offset, *y), None).unwrap())
                .collect();
            for edge in 0..4 {
                sketch.add_line_pts(points[edge], points[(edge + 1) % 4], None).unwrap();
            }
        }
        let mut doc = Document::default();
        let source = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let extent: crate::Extent = serde_json::from_value(serde_json::json!({"distance":"10"})).unwrap();
        let producer = doc
            .add_feature(
                FeatureKind::Extrude {
                    thin: None,
                    sketch: crate::SketchId(source),
                    profiles: crate::ProfileSel::Indices { indices: vec![0, 1] },
                    extent,
                    operation: crate::Operation::NewBody,
                    targets: vec![],
                    target_features: Vec::new(),
                },
                None,
            )
            .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let state = model.state();
        assert_eq!(state.bodies.len(), 2);
        let solved = state.sketch(source).unwrap();
        let regions = crate::select_profiles(solved, &crate::ProfileSel::All).unwrap();
        let raw = solidcraft_kernel::extrude(&solved.plane, &regions, 0., 10.).unwrap();
        assert!(
            crate::config::extrude_cap_bindings(solved, &raw, 0, None).is_none(),
            "exhausted certification work must leave the complete producer uncertified"
        );
        let bindings = crate::config::extrude_cap_bindings(solved, &raw, 10_000_000, None).unwrap();
        assert_eq!(bindings.iter().flatten().flatten().count(), 4, "two profiles each retain both exact caps within budget");
        // Sides moved by a Profile Offset are looked up in the list of what each came from, twice for each of
        // the 8 sides and 4 caps' 16 pieces, and a side drawn in several pieces is one comparison with the 8
        // curves for each of them: with every piece listed three times, 24 x (2 x 24 + 3 x 8).
        let pieces: Vec<_> = regions.iter().flat_map(|r| &r.outer.segs).flat_map(|s| [(*s, *s); 3]).collect();
        let roles = crate::lineage::ThinWallRoles { moved: Some(pieces), ..Default::default() };
        assert!(crate::config::extrude_cap_bindings(solved, &raw, 1727, Some(&roles)).is_none(), "the lookups are charged");
        assert_eq!(crate::config::extrude_cap_bindings(solved, &raw, 1728, Some(&roles)), Some(bindings), "the same caps once they are paid for");
        let mut duplicate = raw.clone();
        duplicate.extend(raw);
        let ambiguous = crate::config::extrude_cap_bindings(solved, &duplicate, 10_000_000, None).unwrap();
        assert!(ambiguous.iter().flatten().all(Option::is_none), "duplicated profile identities cannot stamp ambiguous caps");
        let body = &state.bodies[0];
        let index = body
            .body
            .face_sources()
            .unwrap()
            .iter()
            .position(|source| matches!(source, Some(solidcraft_kernel::FaceSource::CertifiedExtrudeCap { high: true, .. })))
            .unwrap();
        let picked = body.body.face_plane(index).unwrap();
        let anchor = doc.capture_face_anchor(body, index, &picked, &[], 0, &[]).unwrap();
        let bounds = body.mesh().bounds();
        let FeatureKind::Extrude { profiles, .. } = &mut doc.feature_mut(producer).unwrap().kind else {
            panic!("fixture must retain its extrude feature")
        };
        *profiles = crate::ProfileSel::Indices { indices: vec![1, 0] };
        model.evaluate(&doc);
        let changed = model.state();
        assert_eq!(changed.bodies.len(), 2);
        if doc.resolve_face_anchor(&anchor, 0, &changed).is_ok() {
            let current = changed.body(&anchor.target.body).unwrap().mesh().bounds();
            assert!((current.min.x - bounds.min.x).abs() < 1e-9, "a same-role cap of the other profile must never replace the source");
        }
    }
    /// A Profile Offset (#36512) changes no certificate: the caps and sides of the moved profile
    /// stand for the curves they were drawn as, so a face a configuration colours, or a sketch on
    /// a cap is attached to, is found again when an offset is added or changed.
    #[test]
    fn a_moved_profile_keeps_the_certificates_of_the_curves_it_was_drawn_as() {
        use cad_values::Vec2;
        let mut sketch = solidcraft_sketch::Sketch::new();
        for square in [[0., 0., 30., 0., 30., 20., 0., 20.], [10., 5., 10., 12., 20., 12., 20., 5.]] {
            let points: Vec<_> = square.chunks(2).map(|p| sketch.add_point(Vec2::new(p[0], p[1]), None).unwrap()).collect();
            for edge in 0..4 {
                sketch.add_line_pts(points[edge], points[(edge + 1) % 4], None).unwrap();
            }
        }
        let certificates = |offset: Option<&str>| {
            let mut doc = Document::default();
            let source =
                doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sketch.clone() }, None).unwrap();
            let mut extent: crate::Extent = serde_json::from_value(serde_json::json!({"distance":"10"})).unwrap();
            extent.profile_offset = offset.map(Into::into);
            let kind = FeatureKind::Extrude {
                thin: None,
                sketch: crate::SketchId(source),
                profiles: crate::ProfileSel::Indices { indices: vec![0] },
                extent,
                operation: crate::Operation::NewBody,
                targets: vec![],
                target_features: Vec::new(),
            };
            doc.add_feature(kind, None).unwrap();
            let mut model = Model::new();
            model.evaluate(&doc);
            let state = model.state();
            let sources = state.bodies[0].body.face_sources().unwrap();
            // Without the planes, which the offset moves the sides' of.
            let mut found: Vec<String> = sources
                .iter()
                .filter_map(|s| match s {
                    Some(solidcraft_kernel::FaceSource::CertifiedExtrudeCap { sketch, high, outer, holes, .. }) => {
                        Some(format!("cap {sketch} {high} {outer:?} {holes:?}"))
                    }
                    Some(solidcraft_kernel::FaceSource::CertifiedExtrudeSide { sketch, curve, .. }) => Some(format!("side {sketch} {curve}")),
                    _ => None,
                })
                .collect();
            found.sort();
            found
        };
        let drawn = certificates(None);
        assert_eq!(drawn.len(), 10, "eight sides and two caps: {drawn:?}");
        for offset in ["0.4 mm", "-1 mm"] {
            assert_eq!(certificates(Some(offset)), drawn, "{offset}");
        }
    }
    #[test]
    fn wrapped_legacy_face_is_reported_as_legacy_without_inferred_upgrade() {
        let (mut doc, _, _, picked) = fixture();
        let id = doc
            .add_feature(
                FeatureKind::Sketch {
                    plane: PlaneRef::Offset {
                        base: Box::new(PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: None, centred: false }),
                        distance: "2".into(),
                    },
                    sketch: solidcraft_sketch::Sketch::new(),
                },
                None,
            )
            .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let FaceAttachmentStatus::Legacy { plane: Some(plane) } = doc.sketch_face_attachment(id, &model) else {
            panic!("wrapped legacy attachment must retain its classification and fixed-plane escape");
        };
        assert!((plane.origin.z - 12.).abs() < 1e-9);
        let FeatureKind::Sketch { plane, .. } = &doc.feature(id).unwrap().kind else { panic!("fixture must retain its sketch feature") };
        assert!(plane_face_anchor(plane).is_none());
    }
    #[test]
    fn warm_root_body_offset_edit_matches_cold_attached_sketch_and_downstream_bounds() {
        use cad_values::Vec2;
        let (mut doc, _, _, _) = fixture();
        let mut warm = Model::new();
        warm.evaluate(&doc);
        let source = warm.state();
        let body = &source.bodies[0];
        let index = body
            .body
            .face_sources()
            .unwrap()
            .iter()
            .position(|source| matches!(source, Some(solidcraft_kernel::FaceSource::Box { axis: 2, high: true, .. })))
            .unwrap();
        let picked = body.body.face_plane(index).unwrap();
        let anchor = doc.capture_face_anchor(body, index, &picked, &[], 0, &[]).unwrap();
        let source_name = body.name.clone();
        let mut sketch = solidcraft_sketch::Sketch::new();
        let points: Vec<_> =
            [(2., 2.), (4., 2.), (4., 4.), (2., 4.)].iter().map(|(x, y)| sketch.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
        for edge in 0..4 {
            sketch.add_line_pts(points[edge], points[(edge + 1) % 4], None).unwrap();
        }
        let sk = doc
            .add_feature(
                FeatureKind::Sketch {
                    plane: PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: Some(Box::new(anchor)), centred: false },
                    sketch,
                },
                None,
            )
            .unwrap();
        let extent = serde_json::from_value(serde_json::json!({"distance":"2"})).unwrap();
        let boss = doc
            .add_feature(
                FeatureKind::Extrude {
                    thin: None,
                    sketch: crate::SketchId(sk),
                    profiles: crate::ProfileSel::All,
                    extent,
                    operation: crate::Operation::NewBody,
                    targets: vec![],
                    target_features: Vec::new(),
                },
                Some("Boss"),
            )
            .unwrap();
        warm.evaluate(&doc);
        let initial = warm.state();
        let before = initial.bodies.iter().find(|body| body.feature == boss).unwrap().mesh().bounds();
        let mut offset = crate::IDENTITY;
        offset[3][0] = 5.;
        offset[3][2] = 3.;
        doc.body_offsets.insert(source_name, offset);
        warm.evaluate(&doc);
        let mut cold = Model::new();
        cold.evaluate(&doc);
        let warm_state = warm.state();
        let cold_state = cold.state();
        let after = warm_state.bodies.iter().find(|body| body.feature == boss).unwrap().mesh().bounds();
        let rebuilt = cold_state.bodies.iter().find(|body| body.feature == boss).unwrap().mesh().bounds();
        assert!(
            (after.min - before.min - Vec3::new(5., 0., 3.)).len() < 1e-7,
            "before={before:?}, warm={after:?}, cold={rebuilt:?}, warm_plane={:?}, cold_plane={:?}",
            warm_state.sketch(sk).map(|sk| sk.plane),
            cold_state.sketch(sk).map(|sk| sk.plane)
        );
        assert!((after.min - rebuilt.min).len() < 1e-7);
        assert!((after.max - rebuilt.max).len() < 1e-7);
        let FaceAttachmentStatus::Healthy { plane, .. } = doc.sketch_face_attachment(sk, &warm) else {
            panic!("offset source must remain attached");
        };
        assert!((plane.origin - warm_state.sketch(sk).unwrap().plane.origin).len() < 1e-9);
        assert!((warm_state.sketch(sk).unwrap().plane.origin - cold_state.sketch(sk).unwrap().plane.origin).len() < 1e-9);
    }
}
