//! Copy and paste of timeline features. Pasted features are independent copies: sketches get
//! their own dimension parameters, feature inputs their own names, and references inside the
//! copied set point at the copies.

use std::collections::BTreeMap;

use cad_values::{Plane, Vec2, Vec3};
use serde_json::Value;
use solidcraft_doc::construct::GeoRef;
use solidcraft_doc::{AxisRef, Feature, FeatureKind, Mat, PART_SCOPE, PlaneRef};
use solidcraft_geom::{PlaneGeom, Vec2Geom, Vec3Geom};

use super::CommandSpec;
use super::component_clone::split_off;
use crate::params::{bad, move3, name_or_id_values};
use crate::schema::timeline_clipboard::{CopyParams, CopyResult, PasteError, PasteParams, PasteResult, Pasted};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const COPY_CONTRACT: TypedContract<CopyParams> = TypedContract::new();
const PASTE_CONTRACT: TypedContract<PasteParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("timeline.copy", "Copy Features", crate::checked!("timeline.copy", copy))
        .icon("copy")
        .noundo()
        .contract(&COPY_CONTRACT)
        .output(output_schema_for::<CopyResult>)
        .params("features: [ids or names] (in timeline order on paste)"),
    CommandSpec::new("timeline.paste", "Paste Features", crate::checked!("timeline.paste", paste))
        .begins_edit()
        .icon("paste")
        .contract(&PASTE_CONTRACT)
        .output(output_schema_for::<PasteResult>)
        .params(
            "translate?: [x,y,z] (moves the copies' geometry); component?: where the copies go (default: the active one), \
         component_path?: its placement (default: the active one, else its only one); the copies go at the marker, each where \
         its original is in the world (copies into their own component keep its coordinates), and in its original's component each \
         changes the bodies its original does (a body copied with it: the copy); body transfers are left out; \
         from_design?: true to paste sketch features from the host's cross-design clipboard snapshot",
        ),
];

/// A command's reply as JSON: they build their replies from the types their output schemas
/// describe, so the two can't drift apart.
fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The `features` of `timeline.copy`: named or numbered, both kinds in one list, 1…1000 of them.
/// The reader the command's contract uses too.
pub(crate) fn copy_keys(p: &Value) -> Result<&[Value]> {
    let cmd = "timeline.copy";
    let keys = name_or_id_values(cmd, p, "features")?;
    if keys.is_empty() || keys.len() > 1000 {
        return Err(bad(cmd, "`features` must list 1…1000 features"));
    }
    Ok(keys)
}

/// A `component_path` of `timeline.paste`: 0 to 64 occurrence ids. The reader both pastes and the
/// command's contract use.
pub(crate) fn component_path_form(v: &Value) -> Option<Vec<u64>> {
    v.as_array().filter(|a| a.len() <= 64).and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
}

/// What `timeline.copy` kept of the features it copied, for a paste that computes beside the window
/// while something else is copied (#43814).
#[derive(Clone, Default)]
pub struct CopiedFeatures {
    features: Vec<solidcraft_doc::Feature>,
    profiles: BTreeMap<u64, CopiedProfile>,
    faces: BTreeMap<u64, CopiedFace>,
    ups: BTreeMap<u64, (u64, solidcraft_doc::Mat)>,
    picks: BTreeMap<u64, BTreeMap<String, MadeIn>>,
    splits: BTreeMap<u64, Vec<(String, String)>>,
    names: BTreeMap<u64, std::collections::BTreeSet<String>>,
    splits_own: std::collections::BTreeSet<u64>,
    doc: Option<std::sync::Arc<solidcraft_doc::Document>>,
}

impl Session {
    /// The features copied last.
    pub fn copied_features(&self) -> CopiedFeatures {
        CopiedFeatures {
            features: self.clipboard.clone(),
            profiles: self.copied_profiles.clone(),
            faces: self.copied_faces.clone(),
            ups: self.clipboard_ups.clone(),
            picks: self.clipboard_picks.clone(),
            splits: self.clipboard_splits.clone(),
            names: self.clipboard_names.clone(),
            splits_own: self.clipboard_splits_own.clone(),
            doc: self.clipboard_doc.clone(),
        }
    }

    /// Make `copied` what `timeline.paste` pastes; what it was before comes back.
    pub fn replace_copied_features(&mut self, copied: CopiedFeatures) -> CopiedFeatures {
        let CopiedFeatures { features, profiles, faces, ups, picks, splits, names, splits_own, doc } = copied;
        CopiedFeatures {
            features: std::mem::replace(&mut self.clipboard, features),
            profiles: std::mem::replace(&mut self.copied_profiles, profiles),
            faces: std::mem::replace(&mut self.copied_faces, faces),
            ups: std::mem::replace(&mut self.clipboard_ups, ups),
            picks: std::mem::replace(&mut self.clipboard_picks, picks),
            splits: std::mem::replace(&mut self.clipboard_splits, splits),
            names: std::mem::replace(&mut self.clipboard_names, names),
            splits_own: std::mem::replace(&mut self.clipboard_splits_own, splits_own),
            doc: std::mem::replace(&mut self.clipboard_doc, doc),
        }
    }
}

fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.copy";
    let keys = copy_keys(p)?;
    let ids = keys.iter().map(|key| super::edit::feature_id(s, Some(key), cmd)).collect::<Result<Vec<_>>>()?;
    // Keep timeline order so sketches come before the features that use them.
    let copied: Vec<solidcraft_doc::Feature> = s.doc.features.iter().filter(|f| ids.contains(&f.id)).cloned().collect();
    let names: Vec<String> = copied.iter().map(|f| f.name.clone()).collect();
    s.copied_profiles = copied_profiles(s, &copied);
    s.copied_faces = copied_faces(s, &copied);
    (s.clipboard_ups, s.clipboard_picks) = body_frames(s, &copied);
    s.clipboard_names = names_on_copied_bodies(s, &copied);
    s.clipboard_splits_own = splits_of_copied_bodies(s, &copied);
    let pieces = |f: &solidcraft_doc::Feature| s.model.result(f.id).map(|r| (f.id, split_off(&r.state, f.id)));
    s.clipboard_splits = copied.iter().filter_map(pieces).filter(|(_, pieces)| !pieces.is_empty()).collect();
    s.clipboard = copied;
    s.clipboard_doc = Some(s.doc.clone());
    s.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of_features(s)));
    reply(cmd, CopyResult { copied: names, param_warnings: Vec::new() })
}

/// What [`Session::copied_profiles`] keeps of `copied`, in the order of the history. Where the
/// history is rolled back before one, its profile is read in a copy of the design, built once, to
/// the last of them.
fn copied_profiles(s: &Session, copied: &[solidcraft_doc::Feature]) -> BTreeMap<u64, CopiedProfile> {
    let turns = |f: &&solidcraft_doc::Feature| f.kind.turning_axis().is_some();
    let built = copied.iter().rfind(turns).and_then(|f| super::edit::built_to(s, f.id));
    let s = built.as_ref().unwrap_or(s);
    let placed = s.design_document();
    copied.iter().filter(turns).map(|f| (f.id, CopiedProfile::of(s, &placed, f))).collect()
}

/// How a revolve or coil sees the profile sketch it turns, and where its component stands.
#[derive(Clone)]
pub(crate) struct CopiedProfile {
    /// The frame of that sketch, or of the one the edges it turns were made from, as the feature sees
    /// it ([`solidcraft_doc::turned_profile_frame`]): at the copy.
    seen: Option<Mat>,
    /// The same at the paste, for edges: what their sketch stands on can have changed its size since,
    /// and the copy has that size where a parameter gives it.
    seen_now: Option<Mat>,
    placed: Mat,
    /// The line it found its axis on, where its copy has to be checked for it
    /// ([`solidcraft_doc::turned_axis_line`]).
    line: Option<(Vec3, Vec3)>,
}

impl CopiedProfile {
    pub(in crate::cmd) fn of(s: &Session, doc: &solidcraft_doc::Document, f: &Feature) -> Self {
        CopiedProfile {
            seen: solidcraft_doc::turned_profile_frame(doc, &s.model.state(), f),
            seen_now: None,
            placed: doc.component_transform(f.component),
            line: solidcraft_doc::turned_axis_line(doc, &s.model.state_before(f.id), f),
        }
    }

    /// The same for a paste of `f` now: an origin axis is where the design has it now, as its
    /// original finds it, or where it was if it is gone. It is left as the paste writes it where a
    /// revolve or coil is pasted without its profile (`profile_left`).
    fn pasted_now(mut self, s: &Session, f: &Feature, profile_left: bool) -> Self {
        // The stated axis of a sketch stays in its plane, so it goes as far as the sketch from the copy.
        if f.kind.turned_sketch().is_none() {
            self.seen_now = solidcraft_doc::turned_profile_frame(&s.design_document(), &s.model.state(), f);
        }
        if profile_left {
            self.line = None;
        } else if let Some(AxisRef::Model { geo: GeoRef::Datum { .. } }) = f.kind.turning_axis() {
            self.line = solidcraft_doc::turned_axis_line(&s.design_document(), &s.model.state(), f).or(self.line);
        }
        self
    }
}

/// A revolve or coil that was pasted, or moved to another component.
pub(in crate::cmd) struct Turned {
    /// The feature as it is now.
    pub id: u64,
    /// What it was before, and how it saw its profile then.
    pub original: FeatureKind,
    pub before: CopiedProfile,
    /// How its own geometry was moved.
    pub moved: Mat,
}

impl Turned {
    /// How the profile has gone that is seen in the frame `seen` now: a sketch on a copied face, and a
    /// body drawn in it, go with the face, which need not go as far as the paste asks. It has gone as
    /// asked when that takes the frame from where it was, at the paste or at the copy, to where it is.
    /// `None` where the profile was not seen before or is not now.
    fn gone(&self, seen: Option<Mat>) -> Option<Mat> {
        let seen = seen?;
        let by = [self.before.seen_now, self.before.seen].into_iter().flatten();
        let mut by = by.filter_map(|was| Some(solidcraft_doc::mat_mul(&seen, &solidcraft_doc::mat_inverse(&was)?)));
        // Within the rounding of the frames.
        let as_asked = |by: &Mat| by.iter().flatten().zip(self.moved.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9);
        let first = by.next()?;
        Some(if as_asked(&first) || by.any(|by| as_asked(&by)) { self.moved } else { first })
    }

    /// `f`, as it is now in `s`, about the axis that keeps the shape it had, its profile gone by
    /// `motion`. An axis that was read as a line of the model ([`solidcraft_doc::turned_axis_line`])
    /// is that line, moved so: an origin axis is stated as it, unless `f` still finds it there, and
    /// an edge or line that now points the other way turns a Form Revolve the other way round.
    fn kept(&self, s: &Session, placed: &solidcraft_doc::Document, f: &Feature, motion: &Mat) -> Option<FeatureKind> {
        let mut now = f.kind.clone();
        let Some((origin, dir)) = self.before.line else {
            now.set_turning_axis(self.original.axis_with_profile(motion, &self.before.placed, &placed.component_transform(f.component))?);
            return Some(now);
        };
        let (origin, dir) = (solidcraft_doc::apply_point(motion, origin), solidcraft_doc::apply_vector(motion, dir));
        let found = solidcraft_doc::turned_axis_line(placed, &s.model.state_before(f.id), f);
        if let Some(AxisRef::Model { geo: GeoRef::Datum { .. } }) = self.original.turning_axis() {
            // A coil without a sketch has only the axis' point to place it along the axis.
            let placed_by_it = matches!(f.kind, FeatureKind::Coil { sketch: None, .. });
            let off = |o: Vec3| if placed_by_it { o.dist(origin) } else { cad_geom::vec_geom::line_point_distance(origin, dir, o) };
            if !found.is_some_and(|(o, d)| off(o) < 1e-9 && d.dist(dir) < 1e-9) {
                now.set_turning_axis(AxisRef::Line { origin: solidcraft_doc::point_expr(origin), dir: solidcraft_doc::Dir(dir) });
            }
        } else {
            // The two directions are as good as equal or opposite.
            let angle = self.original.form_revolve()?.settings.angle;
            now.form_revolve_mut()?.settings.angle = if found?.1.dist(dir) > 1.0 { -angle } else { angle };
        }
        Some(now)
    }
}

/// Move the fixed and stated axes of `turned` as their profiles were really moved, now that the
/// sketches are evaluated where they are. A sketch that is not copied stays. How a copied one goes
/// depends on its plane: over a construction plane that is not copied it goes as far as the paste
/// asks, on a copied face it goes with the face. So does a body made from such a sketch, and the edges
/// of it that a Form Revolve turns; edges of a body made from no sketch go as the paste asks. An axis
/// whose sketch has no result is left as it is. Whether any was moved.
pub(in crate::cmd) fn keep_axes_with_profiles(s: &mut Session, turned: &[Turned]) -> bool {
    let mut any = false;
    // A profile can lie on what one of these makes, so what a pass changes can move it. It only lies
    // on what comes before it: each pass settles one more of them at least, and the last changes none.
    for _ in 0..=turned.len() {
        let changed: Vec<(u64, FeatureKind)> = {
            let (placed, state) = (s.design_document(), s.model.state());
            let kept_now = |t: &Turned| {
                let f = placed.feature(t.id)?;
                let gone = t.gone(solidcraft_doc::turned_profile_frame(&placed, &state, f));
                // Edges of a body made from no sketch, and a coil without one, go as the paste asks.
                let motion = if t.original.turned_sketch().is_none() { gone.unwrap_or(t.moved) } else { gone? };
                t.kept(s, &placed, f, &motion).filter(|kept| *kept != f.kind).map(|kept| (t.id, kept))
            };
            turned.iter().filter_map(kept_now).collect()
        };
        if changed.is_empty() {
            return any;
        }
        for (id, kind) in changed {
            if let Some(f) = s.doc_mut().feature_mut(id) {
                f.kind = kind;
            }
        }
        s.refresh();
        any = true;
    }
    any
}

/// The face a sketch, construction plane or mounting plate is attached to, where its place on the
/// face counts. Of a face that only gives a direction or a limit, the plane is all that is read.
fn attached_plane(kind: &mut FeatureKind) -> Option<&mut PlaneRef> {
    let (FeatureKind::Sketch { plane, .. } | FeatureKind::ConstructionPlane { plane } | FeatureKind::FramePlate { plane, .. }) = kind else {
        return None;
    };
    Some(base_plane(plane)).filter(|plane| matches!(plane, PlaneRef::Face { anchor: Some(_), .. }))
}

/// Where a copied feature is on the face it is attached to, for a face whose own plane is measured from
/// the origin of its body's component. An attachment keeps its place as coordinates in the face's plane,
/// and they are others there once the paste moves the body, or takes it into another component. The plane
/// of any other face (an extrude's, an import's, a sheet metal panel's) goes with its body.
#[derive(Clone)]
pub(crate) struct CopiedFace {
    body: String,
    /// The attachment's origin, x direction and normal, in the coordinates the body was made in.
    place: [Vec3; 3],
    from: MeasuredFrom,
}

#[derive(Clone)]
enum MeasuredFrom {
    /// The side of box `maker` as it was made, for its `inner` wall once it is shelled seen from
    /// within. What moved the box later moved its sides' planes too, copied or not.
    BoxSide { maker: u64, axis: u8, high: bool, inner: bool },
    /// The foot of the component's origin on a face known by its history, a chamfer's or a cut one's.
    History(GoesWith),
}

/// What a copied body goes by when it is pasted.
#[derive(Clone)]
enum GoesWith {
    /// The paste, as its feature's own geometry does.
    Paste { maker: u64 },
    /// The sketch it was made from, which can stay behind or go another way: where its maker saw that
    /// sketch.
    Sketch { sketch: u64, seen: Mat, component: u64 },
    /// Nothing: an import has no place of its own.
    Stays,
}

impl CopiedFace {
    fn of(s: &Session, doc: &solidcraft_doc::Document, f: &Feature) -> Option<Self> {
        use solidcraft_doc::config::FaceCertificate;
        let mut kind = f.kind.clone();
        let on = attached_plane(&mut kind)?;
        let PlaneRef::Face { plane: saved, at, anchor: Some(anchor), .. } = on else { return None };
        let target = &anchor.target;
        let side = match target.certificate.as_ref()? {
            FaceCertificate::Box { axis, high } => Some((target.origin_feature, *axis, *high, false)),
            FaceCertificate::ShellPlanar { source_producer, source, inner } => match source.as_ref() {
                FaceCertificate::Box { axis, high } => Some((*source_producer, *axis, *high, *inner)),
                _ => return None,
            },
            FaceCertificate::Lineage => None,
            _ => return None,
        };
        if let Some((maker, axis, high, inner)) = side {
            let side = box_side(s, maker, axis, high, inner)?;
            let ([x, y], [along, across]) = (anchor.coordinates, anchor.x_axis);
            let place = [side.to_world(Vec2::new(x, y)), side.dir_to_world(Vec2::new(along, across)), side.normal()];
            return Some(CopiedFace { body: target.body.clone(), place, from: MeasuredFrom::BoxSide { maker, axis, high, inner } });
        }
        let state = s.model.state_before(f.id);
        let body = doc.anchored_body(&state, target)?;
        let index = *doc.anchored_face_indices(&state, body, target).ok()?.0.first()?;
        if body.sketch_frame(index).is_some() {
            return None;
        }
        let (plane, _) = doc.resolve_face_anchor_saved(anchor, f.component, &state, Some((saved, *at))).ok()?;
        let to_body = solidcraft_doc::mat_inverse(&anchor.source_to_author(doc, f.component, body).ok()?)?;
        let plane = solidcraft_doc::map_plane(&to_body, &plane)?;
        let with = GoesWith::of(doc, &state, [target.origin_feature, body.feature], &plane)?;
        Some(CopiedFace { body: target.body.clone(), place: [plane.origin, plane.x, plane.normal()], from: MeasuredFrom::History(with) })
    }
}

/// The plane of a side of the box that feature `maker` makes, as it is just made ([`MeasuredFrom::BoxSide`]).
fn box_side(s: &Session, maker: u64, axis: u8, high: bool, inner: bool) -> Option<Plane> {
    use solidcraft_kernel::FaceSource;
    let bodies = &s.model.result(maker)?.state.bodies;
    let side = bodies.iter().filter_map(|b| b.body.face_sources()).flatten().flatten().find_map(|source| match source {
        FaceSource::Box { producer: Some(producer), axis: along, high: end, plane } if (*producer, *along, *end) == (maker, axis, high) => {
            Some(*plane)
        }
        _ => None,
    })?;
    Some(if inner { side.flipped(false) } else { side })
}

impl GoesWith {
    /// Of the features that made the `face` and the body, the first that says it: a chamfer's face goes
    /// where the body goes. An end of a loft goes with the section it is, and not with the other one.
    fn of(doc: &solidcraft_doc::Document, state: &solidcraft_doc::ModelState, makers: [u64; 2], face: &Plane) -> Option<Self> {
        for maker in makers {
            let maker = doc.feature(maker)?;
            if matches!(maker.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. }) {
                return Some(GoesWith::Stays);
            }
            let profile = maker.kind.constructor_profile_sketch().or_else(|| maker.kind.turned_sketch().map(|sketch| sketch.0));
            let drawn_on = |sketch: &&u64| {
                let plane = plane_seen(doc, state, **sketch, maker.component).and_then(|seen| solidcraft_doc::map_plane(&seen, &Plane::XY));
                plane.is_some_and(|plane| {
                    plane.height(face.origin).abs() < 1e-6 && cad_geom::affine::directions_parallel(plane.normal().into(), face.normal().into(), 1e-6)
                })
            };
            let inputs = maker.kind.input_sketches();
            if let Some(sketch) = profile.or_else(|| inputs.iter().find(drawn_on).or(inputs.first()).copied()) {
                let seen = plane_seen(doc, state, sketch, maker.component)?;
                return Some(GoesWith::Sketch { sketch, seen, component: maker.component });
            }
        }
        Some(GoesWith::Paste { maker: makers[1] })
    }
}

/// The frame of `sketch`'s plane in `state`, in the coordinates of `component`.
fn plane_seen(doc: &solidcraft_doc::Document, state: &solidcraft_doc::ModelState, sketch: u64, component: u64) -> Option<Mat> {
    let frame = cad_geom::csg::plane_frame(&state.sketch(sketch)?.plane, 0.0);
    let owner = doc.feature(sketch)?.component;
    if owner == component {
        return Some(frame);
    }
    let into = solidcraft_doc::mat_mul(&solidcraft_doc::mat_inverse(&doc.component_transform(component))?, &doc.component_transform(owner));
    Some(solidcraft_doc::mat_mul(&into, &frame))
}

/// What [`Session::copied_faces`] keeps of `copied`, in the order of the history. Where the history is
/// rolled back before one, its face is read in a copy of the design, built once, to the last of them.
fn copied_faces(s: &Session, copied: &[Feature]) -> BTreeMap<u64, CopiedFace> {
    let attached = |f: &&Feature| match &f.kind {
        FeatureKind::Sketch { plane, .. } | FeatureKind::ConstructionPlane { plane } | FeatureKind::FramePlate { plane, .. } => {
            super::sketch::face::anchor(plane).is_some()
        }
        _ => false,
    };
    let built = copied.iter().rfind(attached).and_then(|f| super::edit::built_to(s, f.id));
    let s = built.as_ref().unwrap_or(s);
    let placed = s.design_document();
    copied.iter().filter(attached).filter_map(|f| Some((f.id, CopiedFace::of(s, &placed, f)?))).collect()
}

/// How far the paste took what it copied.
struct PasteMoves<'a> {
    /// The copied features' own geometry.
    copied_frames: &'a BTreeMap<u64, Mat>,
    /// From each component to the one pasted into.
    frame_change: &'a BTreeMap<u64, Mat>,
    /// The copied features and their copies.
    features: &'a BTreeMap<u64, u64>,
}

impl PasteMoves<'_> {
    /// How a body that goes `with` this has gone. `None` while the copy of its sketch has no result.
    fn of(&self, doc: &solidcraft_doc::Document, state: &solidcraft_doc::ModelState, with: &GoesWith) -> Option<Mat> {
        match with {
            GoesWith::Stays => Some(solidcraft_doc::IDENTITY),
            GoesWith::Paste { maker } => self.copied_frames.get(maker).copied(),
            GoesWith::Sketch { sketch, seen, component } => match self.features.get(sketch) {
                Some(copy) => {
                    let now = plane_seen(doc, state, *copy, doc.feature(*copy)?.component)?;
                    Some(solidcraft_doc::mat_mul(&now, &solidcraft_doc::mat_inverse(seen)?))
                }
                None => Some(self.frame_change.get(component).copied().unwrap_or(solidcraft_doc::IDENTITY)),
            },
        }
    }
}

/// Put each of `attached`, pasted features with where their originals were, at the same place on the
/// copied face, now that the copied bodies are built (#46523). Whether any was changed: what stands on
/// it is evaluated again.
fn keep_places_on_faces(s: &mut Session, attached: &[(u64, CopiedFace)], moves: &PasteMoves) -> bool {
    let changed: Vec<(u64, FeatureKind)> = {
        let (placed, state) = (s.design_document(), s.model.state());
        let kept = |(id, was): &(u64, CopiedFace)| {
            let mut kind = placed.feature(*id)?.kind.clone();
            let anchor = super::sketch::face::anchor_mut(attached_plane(&mut kind)?)?;
            // Left on its original's face.
            if anchor.target.body == was.body {
                return None;
            }
            let (own, gone) = match &was.from {
                MeasuredFrom::BoxSide { maker, axis, high, inner } => {
                    (box_side(s, *moves.features.get(maker)?, *axis, *high, *inner)?, *moves.copied_frames.get(maker)?)
                }
                MeasuredFrom::History(with) => {
                    let before = s.model.state_before(*id);
                    let body = placed.anchored_body(&before, &anchor.target)?;
                    let index = *placed.anchored_face_indices(&before, body, &anchor.target).ok()?.0.first()?;
                    let own = placed.anchor_face_plane(body, index, anchor.target.certificate.as_ref(), false)?;
                    (own, moves.of(&placed, &state, with)?)
                }
            };
            let [origin, x, normal] = was.place;
            // A parameter changed since the copy can have turned the face: it keeps the place it has.
            if !cad_geom::plane_geom::normals_aligned(own.normal(), solidcraft_doc::apply_vector(&gone, normal), 1e-9) {
                return None;
            }
            // Out of its plane the attachment follows the face by itself.
            let origin = solidcraft_doc::apply_point(&gone, origin);
            let (at, along) = (own.to_local(origin), own.dir_to_local(solidcraft_doc::apply_vector(&gone, x)));
            let ([was_x, was_y], [was_along, was_across]) = (anchor.coordinates, anchor.x_axis);
            let stays = at.dist(Vec2::new(was_x, was_y)) < 1e-9 * (1.0 + origin.len()) && along.dist(Vec2::new(was_along, was_across)) < 1e-9;
            if stays && !anchor.moved_frame {
                return None;
            }
            (anchor.coordinates, anchor.x_axis, anchor.moved_frame) = ([at.x, at.y], [along.x, along.y], false);
            anchor.validate().ok()?;
            Some((*id, kind))
        };
        attached.iter().filter_map(kept).collect()
    };
    if changed.is_empty() {
        return false;
    }
    for (id, kind) in changed {
        if let Some(f) = s.doc_mut().feature_mut(id) {
            f.kind = kind;
        }
    }
    s.refresh();
    true
}

/// The feature that made a body, and the way from the frame the body is in back to the one it was
/// made in.
pub(crate) type MadeIn = (u64, Mat);

/// What [`Session::clipboard_ups`] and [`Session::clipboard_picks`] keep of `copied`, in the order of
/// the history: only a Surface Chamfer that chooses by its up has one to turn. Where the history is
/// rolled back before one, its bodies are read in a copy of the design, built once, to the last of them.
fn body_frames(s: &Session, copied: &[solidcraft_doc::Feature]) -> (BTreeMap<u64, MadeIn>, BTreeMap<u64, BTreeMap<String, MadeIn>>) {
    let by_up = |f: &&solidcraft_doc::Feature| f.kind.chamfers_by_up();
    let picks = |f: &&solidcraft_doc::Feature| f.kind.keeps_picks_on_bodies();
    let built = copied.iter().rfind(|f| by_up(f) || picks(f)).and_then(|f| super::edit::built_to(s, f.id));
    let s = built.as_ref().unwrap_or(s);
    let ups = copied.iter().filter(by_up).filter_map(|f| Some((f.id, up_frame(s, f)?))).collect();
    let picked = copied.iter().filter(picks).map(|f| {
        let before = s.model.state_before(f.id);
        let made = |name: &str| Some((name.to_string(), made_in(s, f, before.body(name)?)?));
        (f.id, f.kind.bodies_picked_on().into_iter().filter_map(made).collect())
    });
    (ups, picked.collect())
}

/// What [`Session::clipboard_names`] keeps of `copied`, in the order of the history: the face and
/// edge names of each that lie on bodies the copied features made on their own, read just before
/// it. A copy of the features makes such a body again, and finds its faces under the same names. A
/// pick of a body something else made or changed can find another face on the copy's body, or
/// none. Where the history is rolled back before one, its bodies are read in a copy of the design,
/// built once, to the last of them.
fn names_on_copied_bodies(s: &Session, copied: &[solidcraft_doc::Feature]) -> BTreeMap<u64, std::collections::BTreeSet<String>> {
    let names = |f: &solidcraft_doc::Feature| f.face_names.iter().chain(&f.edge_names).filter(|n| !n.is_empty()).cloned().collect::<Vec<_>>();
    let built = copied.iter().rfind(|f| !names(f).is_empty()).and_then(|f| super::edit::built_to(s, f.id));
    let s = built.as_ref().unwrap_or(s);
    let ids: std::collections::BTreeSet<u64> = copied.iter().map(|f| f.id).collect();
    let on_copies = |f: &solidcraft_doc::Feature| -> std::collections::BTreeSet<String> {
        let held = names(f);
        solidcraft_doc::named_on_copied_bodies(&s.model.state_before(f.id), &held, &ids).into_iter().cloned().collect()
    };
    copied.iter().filter(|f| !names(f).is_empty()).map(|f| (f.id, on_copies(f))).collect()
}

/// What [`Session::clipboard_splits_own`] keeps of `copied`. Only a feature of an older design, which
/// orders the pieces another way, is looked at. One the history is rolled back before is left out.
fn splits_of_copied_bodies(s: &Session, copied: &[solidcraft_doc::Feature]) -> std::collections::BTreeSet<u64> {
    let ids: std::collections::BTreeSet<u64> = copied.iter().map(|f| f.id).collect();
    let own = |f: &&solidcraft_doc::Feature| {
        let Some(result) = s.model.result(f.id).filter(|r| !r.skipped) else { return false };
        let state = &result.state;
        let split = state.split_off(f.id);
        let pieces: Vec<_> = state.bodies.iter().filter(|b| b.feature == f.id || split.contains(&b.name)).collect();
        if pieces.is_empty() {
            return false;
        }
        // The piece that keeps the body's name is ordered with those split off it.
        let mut bodies: std::collections::BTreeSet<&str> =
            pieces.iter().flat_map(|b| std::iter::once(b.name.as_str()).chain(b.split_from.as_deref())).collect();
        if let FeatureKind::Split { body, .. } = &f.kind {
            bodies.insert(body.as_ref());
        }
        // A name each of them answers to: that of its first face by number.
        let faces: Vec<String> = bodies.iter().map(|name| format!("{name}:face:0")).collect();
        solidcraft_doc::named_on_copied_bodies(state, &faces, &ids).len() == faces.len()
    };
    copied.iter().filter(|f| f.shell_piece_order || f.least_face_piece_order).filter(own).map(|f| f.id).collect()
}

/// Whether the face names of the features `copies` maps to their copies sort as those of the copies do.
/// Names are compared as text, where `F10:` comes before `F8:`: an order by the least face name
/// (`Feature::least_face_piece_order`) is the original's only then.
fn sort_alike(copies: &BTreeMap<u64, u64>) -> bool {
    // An id ends a name's part with either.
    [':', '.'].iter().all(|end| {
        let mut pairs: Vec<(String, String)> = copies.iter().map(|(from, to)| (format!("F{from}{end}"), format!("F{to}{end}"))).collect();
        pairs.sort();
        pairs.is_sorted_by(|a, b| a.1 < b.1)
    })
}

/// What [`Session::clipboard_ups`] keeps of `f`, a Surface Chamfer, in `s`, where what it is made on
/// is built.
fn up_frame(s: &Session, f: &solidcraft_doc::Feature) -> Option<MadeIn> {
    let FeatureKind::SurfaceChamfer { a, b, .. } = &f.kind else { return None };
    let before = s.model.state_before(f.id);
    made_in(s, f, before.seam_frame_body(a, b)?)
}

/// Where `body`, which `f` works on, was made. It is read as `f` is copied, as its bodies can be
/// gone or rolled back when it is pasted, and a transfer that took the body out of the frame it was
/// made in is not pasted.
fn made_in(s: &Session, f: &solidcraft_doc::Feature, body: &solidcraft_doc::ModelBody) -> Option<MadeIn> {
    let (carried, _) = solidcraft_doc::carried_between(&s.doc, body.feature, f.id, std::slice::from_ref(&body.name));
    Some((body.feature, solidcraft_doc::mat_inverse(&carried)?))
}

/// Name the pieces that copied joins split off after those of the same targets. A join reads its
/// `split_names` in the order the model has its targets, which can be another one for the copy: a
/// target that was not copied comes before one that was, whichever was made first. `joins` has the
/// pieces' names by join, each with its target, as the copy calls them; `s` is evaluated.
pub(in crate::cmd) fn name_pieces_by_target(s: &mut Session, joins: &[(u64, Vec<(String, String)>)]) {
    for (id, pieces) in joins {
        let Some(result) = s.model.result(*id) else { continue };
        let mut left: Vec<&(String, String)> = pieces.iter().collect();
        let names: Vec<String> = split_off(&result.state, *id)
            .iter()
            .map(|(_, target)| left.iter().position(|(_, of)| of == target).map(|at| left.remove(at).0.clone()).unwrap_or_default())
            .collect();
        let stored = s.doc.feature(*id).map(|f| f.split_names.as_slice()).unwrap_or_default();
        if names.is_empty() || stored.starts_with(&names) {
            continue;
        }
        if let Some(f) = s.doc_mut().feature_mut(*id) {
            f.split_names = names;
        }
        s.refresh();
    }
}

/// Take the names of its picks off each feature of `made` that does not build with them, or is not built
/// (suppressed, so nothing shows whether they are there). The copy's own face or edge can be gone
/// where the original's is not: pasted in place, the copied body joins the original and takes on
/// its faces. Such a pick is found by its point, as every pasted pick was before #43004. A cylinder
/// Emboss keeps its name, the only way it finds its face. Whether any was taken off; `s` is
/// evaluated.
fn picks_by_point_where_lost(s: &mut Session, made: &[Pasted]) -> bool {
    let named = |f: &solidcraft_doc::Feature| {
        !(f.face_names.is_empty() && f.edge_names.is_empty()) && !matches!(f.kind, FeatureKind::Emboss { face: Some(_), .. })
    };
    let mut any = false;
    // All at once, as each evaluation can take seconds. What builds again can take a face from a
    // later feature that had it: another turn, and each takes the names off one more at least.
    loop {
        let lost: Vec<u64> = made
            .iter()
            .map(|pasted| pasted.id)
            .filter(|id| s.doc.feature(*id).is_some_and(named) && !s.model.result(*id).is_some_and(|r| !r.skipped && r.error.is_none()))
            .collect();
        if lost.is_empty() {
            return any;
        }
        for id in lost {
            if let Some(f) = s.doc_mut().feature_mut(id) {
                f.face_names = Vec::new();
                f.edge_names = Vec::new();
                f.old_cap_names = Vec::new();
                f.plain_face_names = false;
                f.piece_face_names = false;
            }
        }
        s.refresh();
        any = true;
    }
}

/// What a pasted feature's exact face attachment follows: the paste's move and the bodies it copies.
struct AnchorPaste<'a> {
    cmd: &'a str,
    m: &'a solidcraft_doc::Mat,
    shift: &'a solidcraft_doc::Mat,
    frame_change: &'a BTreeMap<u64, solidcraft_doc::Mat>,
    sketches: &'a BTreeMap<u64, u64>,
    bodies: &'a BTreeMap<String, String>,
    comp: u64,
    author_path: &'a [u64],
    moved: bool,
}

impl AnchorPaste<'_> {
    /// An attachment to a face the paste copies follows the copy into its placement; one to a face
    /// it leaves behind stays on that face, and is refused when the paste moves.
    fn apply(&self, anchor: &mut solidcraft_doc::FaceAnchor, what: &str, notices: &mut Vec<String>) -> Result<()> {
        let internal = self.bodies.contains_key(&anchor.target.body);
        if !internal && self.moved {
            return Err(bad(
                self.cmd,
                "a moved paste (translated, or into a component placed elsewhere) retains an external exact face attachment; \
                 explicitly convert it to a fixed plane first",
            ));
        }
        if internal {
            let source = solidcraft_doc::mat_mul(self.shift, self.frame_change.get(&anchor.component).unwrap_or(&solidcraft_doc::IDENTITY));
            anchor.reframe_placement(self.m, &source)?;
        } else {
            notices.push(format!("pasted {what} retains external exact face attachment to {}", anchor.target.body));
        }
        anchor.remap_target(self.sketches, self.bodies)?;
        if internal {
            anchor.component = self.comp;
            anchor.path = self.author_path.to_vec();
        }
        anchor.author_path = self.author_path.to_vec();
        Ok(())
    }
}

/// The body names features after the rolled-back marker give their bodies. A copy pasted at the
/// marker goes in before them: named after one of those bodies, it takes that body's place and the
/// later features that name it, and the body is renamed.
pub(in crate::cmd) fn later_body_names(s: &Session) -> std::collections::BTreeSet<String> {
    body_names_from(s, s.doc.marker.unwrap_or(usize::MAX))
}

/// The names the features from place `at` on give their bodies.
pub(in crate::cmd) fn body_names_from(s: &Session, at: usize) -> std::collections::BTreeSet<String> {
    let later = s.doc.features.get(at..).unwrap_or_default();
    later.iter().flat_map(stored_body_names).cloned().collect()
}

/// The names `f` stores for the bodies it makes. A Frame Member keeps the names its lines' bodies
/// are given with the feature's own settings.
pub(in crate::cmd) fn stored_body_names(f: &solidcraft_doc::Feature) -> impl Iterator<Item = &String> {
    let members = match &f.kind {
        FeatureKind::FrameMember { names, .. } => Some(names.values().filter(|n| !n.is_empty())),
        _ => None,
    };
    f.body_names.iter().chain(&f.kept_names).chain(&f.split_names).chain(members.into_iter().flatten())
}

/// The names a new body can't be given: those of later bodies ([`later_body_names`]) and those of
/// bodies that are gone and keep their settings ([`gone_body_names`]).
pub(in crate::cmd) fn taken_body_names(s: &Session) -> std::collections::BTreeSet<String> {
    let mut names = later_body_names(s);
    names.extend(gone_body_names(s));
    names
}

/// The names of bodies that are gone and that the design still keeps something for (#41597, see
/// `browser::move_recorded_body_aside`): a new body of that name would start with their material,
/// mass setting and the rest. A suppressed feature's names are left out: the alternatives of a
/// configuration table share them on purpose.
pub(in crate::cmd) fn gone_body_names(s: &Session) -> std::collections::BTreeSet<String> {
    let recorded = s.doc.recorded_body_names();
    if recorded.is_empty() {
        return Default::default();
    }
    let state = s.model.state();
    let live: std::collections::HashSet<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    let earlier = s.doc.features.iter().take(s.doc.marker.unwrap_or(usize::MAX)).filter(|f| !f.suppressed);
    earlier.flat_map(stored_body_names).filter(|n| recorded.contains(n.as_str()) && !live.contains(n.as_str())).cloned().collect()
}

fn base_plane(mut plane: &mut PlaneRef) -> &mut PlaneRef {
    while let PlaneRef::Offset { base, .. }
    | PlaneRef::Attached { base, .. }
    | PlaneRef::ThroughPoint { base, .. }
    | PlaneRef::AtAngle { base, .. }
    | PlaneRef::Flipped { base, .. } = plane
    {
        plane = base;
    }
    plane
}

/// Origin planes become explicit planes so a translation can move them.
pub(in crate::cmd) fn explicit_planes(plane: &mut PlaneRef) {
    plane.make_origin_explicit();
}

/// The placement slot of a construction plane left behind. It is empty for a live reference.
/// When the plane comes along, its own move already carries the sketch.
pub(in crate::cmd) fn external_plane_placement(plane: &mut PlaneRef, came_along: impl Fn(u64) -> bool) -> Option<&mut Option<solidcraft_doc::Mat>> {
    if let PlaneRef::Construction { feature, placement } = base_plane(plane)
        && !came_along(feature.0)
    {
        return Some(placement);
    }
    None
}

/// The bodies the copy of `f` pasted into component `comp` takes part in (#39383), and those of
/// them that were not copied with it. In its original's component they are the ones `f` had when it
/// was copied: a body copied before it (`bodies`) as its copy, any other as it is, an entry for
/// every body too. In another component they are only those copied with it: with none it takes part
/// in that component's bodies, as a feature made there does. `renames` has the new names of the
/// bodies renamed since the copy: a name alone can be another body's by now.
fn pasted_participants(
    s: &Session,
    f: &Feature,
    comp: u64,
    bodies: &BTreeMap<String, String>,
    renames: &BTreeMap<String, String>,
) -> (Vec<String>, Vec<String>) {
    let state = s.model.state();
    let mut left = Vec::new();
    let taken = f
        .participants
        .iter()
        .filter_map(|name| {
            if name == "*" || name.starts_with(PART_SCOPE) {
                return (f.component == comp).then(|| name.clone());
            }
            let now = renames.get(name).unwrap_or(name);
            // A copied body whose original is gone is in `bodies` by the name it was copied with.
            let copy = bodies.get(now).or_else(|| bodies.get(name).filter(|_| state.body(now).is_none()));
            if copy.is_none() && f.component == comp {
                left.push(now.clone());
                return Some(now.clone());
            }
            copy.cloned()
        })
        .collect();
    (taken, left)
}

/// The construction planes and faces that `f`'s 3D constraints are held to, for its copy (#40172): the
/// copied one when the paste copied it before `f`, else the same one while it is there before the
/// marker. The paste moves the wires by `translate` after `frame`, which takes them to the target's
/// coordinates; one left behind stays where it is.
fn held_planes(
    s: &Session,
    f: &Feature,
    (frame, moved): (&solidcraft_doc::Mat, &solidcraft_doc::Mat),
    translate: Option<Vec3>,
    (sketches, bodies): (&BTreeMap<u64, u64>, &BTreeMap<String, String>),
    renames: &BTreeMap<String, String>,
) -> super::clipboard_foreign::HeldPlanes {
    use solidcraft_sketch::{LinkSource, PlaneOf};
    let FeatureKind::Sketch { sketch, .. } = &f.kind else { return Default::default() };
    let state = s.model.state();
    // A further placement's body (`Block (Part:2)`) is in the placed model only.
    let world = std::cell::OnceCell::new();
    let placed = |name: &str| world.get_or_init(|| s.world_state().ok()).as_ref().and_then(|w| w.body(name));
    let there = |id: u64| s.doc.features.iter().take(s.doc.marker.unwrap_or(usize::MAX)).any(|x| x.id == id);
    let keep = |c: &solidcraft_sketch::WireConstraint| {
        let original = c.kind.model_plane()?;
        let mut plane = original.clone();
        let copied = match &mut plane.source {
            LinkSource::ConstructionPlane { feature } => match sketches.get(feature) {
                Some(copy) => {
                    *feature = *copy;
                    true
                }
                None if there(*feature) => false,
                None => return None,
            },
            LinkSource::Face { body, at } => {
                let now = renames.get(body).unwrap_or(body);
                // A copied body whose original is gone is in `bodies` by the name it was copied with.
                match bodies.get(now).or_else(|| bodies.get(body).filter(|_| state.body(now).is_none())) {
                    Some(copy) => {
                        plane.face_name = plane.face_name.map(|name| solidcraft_doc::remap_topology(&name, sketches, bodies));
                        *at = solidcraft_doc::apply_point(moved, *at);
                        *body = copy.clone();
                        true
                    }
                    None => {
                        *at = solidcraft_doc::apply_point(frame, *at);
                        solidcraft_doc::naming::face_on_body(state.body(now).or_else(|| placed(now))?, plane.face_name.as_ref()?, *at)?;
                        *body = now.clone();
                        false
                    }
                }
            }
            _ => false,
        };
        let shift = match translate.filter(|&t| !copied && t != Vec3::ZERO) {
            None => 0.0,
            Some(by) => {
                // Where the plane is now: it may have moved since the copy.
                let mut at = original.clone();
                let home = s.doc.component_transform(f.component);
                let to_home = match &at.source {
                    LinkSource::Face { body, at: point } => {
                        let target = placed(renames.get(body).unwrap_or(body))?;
                        let point = solidcraft_doc::apply_point(&home, *point);
                        let (face, _) = solidcraft_doc::naming::face_on_body(target, at.face_name.as_ref()?, point)?;
                        at.resolved = target.body.planar_face(face);
                        solidcraft_doc::mat_inverse(&home)?
                    }
                    _ => {
                        let values = s.doc.param_values().0;
                        solidcraft_doc::project::resolve_model_plane(&s.design_document(), &values, &state, &mut at, Some(&(f.component, home)))
                            .ok()?;
                        solidcraft_doc::IDENTITY
                    }
                };
                let (_, normal) = PlaneOf::Model(Box::new(at)).frame()?;
                let normal = solidcraft_doc::apply_vector(&to_home, normal);
                solidcraft_kernel::affine::distance_along([0.0; 3], solidcraft_doc::apply_vector(frame, normal).into(), by.into())
            }
        };
        (plane.resolved, plane.resolved_face) = (None, None);
        Some((c.id.clone(), (plane, shift)))
    };
    sketch.wire_constraints.iter().filter_map(keep).collect()
}

/// `names` in one line, the first five by name.
pub(super) fn short_list(names: &[String]) -> String {
    let shown = names.iter().take(5).map(String::as_str).collect::<Vec<_>>().join(", ");
    if names.len() > 5 { format!("{shown} and {} more", names.len() - 5) } else { shown }
}

fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.paste";
    match p.get("from_design") {
        Some(Value::Bool(true)) => return super::clipboard_foreign::paste(s, p),
        None | Some(Value::Bool(false)) => {}
        _ => return Err(bad(cmd, "`from_design` must be true or false")),
    }
    if s.clipboard.is_empty() {
        return Err(bad(cmd, "nothing copied (timeline.copy first)"));
    }
    let translate = match p.get("translate") {
        Some(v) => Some(move3(v).ok_or_else(|| bad(cmd, "`translate` must be [x, y, z]"))?),
        None => None,
    };
    // A body transfer records which component bodies moved to, but the copies go into the
    // component they are pasted into: a copy of the transfer would move nothing that is there, and
    // it would belong to its destination rather than to the target. It is left out.
    let (transfers, feats): (Vec<_>, Vec<_>) = s.clipboard.iter().cloned().partition(|f| matches!(f.kind, FeatureKind::BodyTransfer { .. }));
    if feats.is_empty() {
        return Err(bad(cmd, "body transfers are not pasted: the copies go into the component they are pasted into"));
    }
    let comp = match p.get("component") {
        None => s.active_component,
        Some(v) => {
            let key = match v {
                Value::Number(n) => n.to_string(),
                Value::String(name) => name.clone(),
                _ => return Err(bad(cmd, "`component` must be a component id or name")),
            };
            s.doc.resolve_component(&key).map_err(|error| bad(cmd, error.to_string()))?.ok_or_else(|| bad(cmd, format!("no component `{key}`")))?
        }
    };
    let given_path = match p.get("component_path") {
        None => None,
        Some(v) => Some(component_path_form(v).ok_or_else(|| bad(cmd, "`component_path` must list 0..64 occurrence ids"))?),
    };
    let mut sketches: BTreeMap<u64, u64> = BTreeMap::new();
    let mut bodies: BTreeMap<String, String> = BTreeMap::new();
    let mut used: std::collections::BTreeSet<String> = s.model.state().bodies.iter().map(|body| body.name.clone()).collect();
    used.extend(taken_body_names(s));
    let mut notices: Vec<String> = transfers.iter().map(|f| format!("{} is a body transfer and was not pasted", f.name)).collect();
    // The placement the copies are authored in: the one named, the active one (into the active
    // component, as before), else the target's only (or active) placement.
    let author_path = match given_path {
        Some(path) => path,
        None if comp == s.active_component => s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(comp)),
        None => super::component::placing::placement_of(s, &s.design_document(), comp, None, "component_path", cmd)?.0,
    };
    solidcraft_doc::EmbossFace::component_frame(&s.design_document(), comp, &author_path)?;
    // A copy from another component goes where its original is in the world: its geometry moves
    // from its component's frame (its first placement, where its bodies have their own names)
    // into the target's. The design's placements: an exploded view shown is left out, or the copy
    // would keep its offset once the view is closed.
    let placed = s.design_document();
    let target_frame = placed.path_transform(comp, &author_path).ok_or_else(|| bad(cmd, "that path is not a placement of the target"))?;
    let to_target = solidcraft_doc::mat_inverse(&target_frame).ok_or_else(|| bad(cmd, "the target's frame is not invertible"))?;
    let frame_change: BTreeMap<u64, solidcraft_doc::Mat> = feats
        .iter()
        .map(|f| f.component)
        .filter(|from| *from != comp)
        .map(|from| {
            let source = placed.path_transform(from, &placed.first_path(from)).unwrap_or(solidcraft_doc::IDENTITY);
            (from, solidcraft_doc::mat_mul(&to_target, &source))
        })
        .collect();
    // What the paste leaves behind is read through the target's first placement, whichever one the
    // copies are authored in.
    let to_first = solidcraft_doc::mat_inverse(&placed.component_transform(comp)).ok_or_else(|| bad(cmd, "the target's frame is not invertible"))?;
    let read_change: BTreeMap<u64, Mat> =
        frame_change.keys().map(|from| (*from, solidcraft_doc::mat_mul(&to_first, &placed.component_transform(*from)))).collect();
    drop(placed);
    let mut shift = solidcraft_doc::IDENTITY;
    if let Some(t) = translate {
        shift[3][0] = t.x;
        shift[3][1] = t.y;
        shift[3][2] = t.z;
    }
    // Whether the copies are placed elsewhere in the design, and not just in another component's frame.
    let elsewhere = shift.iter().zip(&solidcraft_doc::IDENTITY).any(|(row, own)| row.iter().zip(own).any(|(v, o)| (v - o).abs() > 1e-12));
    let world_shift = solidcraft_doc::mat_mul(&target_frame, &solidcraft_doc::mat_mul(&shift, &to_target));
    let copied_frames: BTreeMap<u64, solidcraft_doc::Mat> =
        feats.iter().map(|f| (f.id, solidcraft_doc::mat_mul(&shift, frame_change.get(&f.component).unwrap_or(&solidcraft_doc::IDENTITY)))).collect();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    // The parameters of the originals' dimensions and inputs, by the names their copies have.
    let mut parameters: BTreeMap<String, String> = BTreeMap::new();
    // Every parameter the paste makes for a dimension: two dimensions of a copy can share one
    // original parameter (an offset's instances), and each gets its own.
    let mut fresh_params: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    // Undo takes the counter back but not what was copied, so a deleted source's id can be free here.
    let left_out = s.doc_mut().ids_for_left_out_sources(&feats, true)?;
    let mut made = Vec::new();
    // The pieces the pasted joins are to split off, by join.
    let mut splits: Vec<(u64, Vec<(String, String)>)> = Vec::new();
    let renames = s.clipboard_doc.as_ref().map(|copied| copied.body_renames_to(&s.doc)).unwrap_or_default();
    let mut turned: Vec<Turned> = Vec::new();
    let mut attached: Vec<(u64, CopiedFace)> = Vec::new();
    // The bodies of features deleted since they were copied have their materials and looks in the
    // design as it was then.
    let (now, then) = (s.doc.clone(), s.clipboard_doc.clone());
    let mut looks: Vec<(std::sync::Arc<solidcraft_doc::Document>, Vec<(String, String)>)> = Vec::new();
    for f in feats {
        // A Form that follows its source: whether this paste copies everything it is rebuilt
        // from too (its source, and what a revolve's axis is on), the Form's placement, and its
        // record as the original has it.
        let following = match &f.kind {
            FeatureKind::Form { definition, .. } => definition
                .pipe
                .as_ref()
                .filter(|pipe| pipe.follow_path)
                .map(|pipe| (pipe.inputs_copied(&sketches, &bodies), definition.placement.clone(), pipe.clone())),
            _ => None,
        };
        let mut kind = f.kind.clone();
        kind.remap_refs(&sketches, &names);
        let frame = frame_change.get(&f.component).unwrap_or(&solidcraft_doc::IDENTITY);
        let read_change = read_change.get(&f.component).unwrap_or(&solidcraft_doc::IDENTITY);
        let m = solidcraft_doc::mat_mul(&shift, frame);
        let mut plane_translation = None;
        let moved = m.iter().enumerate().any(|(i, row)| row.iter().enumerate().any(|(j, v)| (v - if i == j { 1.0 } else { 0.0 }).abs() > 1e-12));
        // A Scale's point and directions go with the bodies it scales: with their copies, or
        // nowhere when it is pasted without them.
        let scaled = match &f.kind {
            FeatureKind::Scale { bodies, body_features, .. } => s.model.state_before(f.id).scaled_body_maker(bodies, body_features),
            _ => None,
        };
        // Picks kept on a body (`picks_on_bodies`) go with its copy, and stay on a body not copied.
        let picked_on: BTreeMap<String, Mat> = f
            .kind
            .bodies_picked_on()
            .into_iter()
            .filter_map(|body| {
                let made = s.clipboard_picks.get(&f.id).and_then(|on| on.get(body));
                let with = made.and_then(|(maker, back)| Some(solidcraft_doc::mat_mul(copied_frames.get(maker)?, back)));
                Some((bodies.get(body)?.clone(), with.unwrap_or(m)))
            })
            .collect();
        // An edit pasted without its body acts on the original again: the offset of the paste says
        // where, as a split's second cut beside its first.
        let again = f.kind.edits_in_body_frame() && f.kind.bodies_picked_on().first().is_some_and(|body| !bodies.contains_key(*body));
        // A body made by an earlier copy is the one this copy acts on (#613).
        kind.remap_bodies(&bodies);
        let (participants, left) = pasted_participants(s, &f, comp, &bodies, &renames);
        // A Surface Chamfer's up turns with the copy of the surface whose frame it is in (#38421).
        if let Some((maker, back)) = s.clipboard_ups.get(&f.id)
            && let Some(copied) = copied_frames.get(maker)
        {
            kind.turn_chamfer_up(&solidcraft_doc::mat_mul(copied, back));
        }
        if let FeatureKind::Coil { axis_ref: Some(AxisRef::Model { geo: GeoRef::PlacedEdge { body, .. } }), .. } = &f.kind
            && let FeatureKind::Coil {
                axis_ref: Some(AxisRef::Model { geo: GeoRef::PlacedEdge { path, author_path: author, at, name, .. } }), ..
            } = &mut kind
        {
            if bodies.contains_key(body.as_ref()) {
                let source_frame = s.model.state().body(body.as_ref()).and_then(|source| copied_frames.get(&source.feature)).unwrap_or(&m);
                *at = solidcraft_doc::apply_point(source_frame, *at);
                *name = solidcraft_doc::remap_topology(name, &sketches, &bodies);
                path.clone_from(&author_path);
            }
            author.clone_from(&author_path);
        }
        if let FeatureKind::Sketch { plane, sketch } = &mut kind {
            if let Some(placement) = external_plane_placement(plane, |id| sketches.values().any(|&copy| copy == id)) {
                if comp == 0 && f.component != 0 {
                    *placement = None;
                }
                // Keep the requested translation separate from the captured component placement.
                // It still applies when the sketch enters the root and the placement is released.
                plane_translation = translate.filter(|&t| t != cad_values::Vec3::ZERO);
            }
            // Same-design pasted sketch links keep referring to their original definitions.
            // A copy in the root reads them live, like any root sketch. Only the border of a face
            // that was copied too is read from the copy (below).
            if comp == 0 {
                solidcraft_doc::project::release_link_sketch_placements(sketch, &m, |link| {
                    link.auto_face && matches!(&link.source, solidcraft_sketch::LinkSource::Face { body, .. } if bodies.contains_key(body))
                });
            } else {
                solidcraft_doc::project::reframe_link_sketch_placements(sketch, &m, |_| solidcraft_doc::IDENTITY)?;
            }
            // Construction planes copied earlier in the selection have already been remapped.
            // Their definitions move too, unlike the external sources of sketch links.
            solidcraft_doc::reframe_plane_placements(plane, if plane_translation.is_some() { frame } else { &m }, |id| {
                sketches
                    .iter()
                    .find(|(_, mapped)| **mapped == id)
                    .and_then(|(old, _)| copied_frames.get(old))
                    .copied()
                    .unwrap_or(solidcraft_doc::IDENTITY)
            })?;
        }
        let anchors = AnchorPaste {
            cmd,
            m: &m,
            shift: &shift,
            frame_change: &frame_change,
            sketches: &sketches,
            bodies: &bodies,
            comp,
            author_path: &author_path,
            moved,
        };
        // A trim's face targets are pasted as a sketch's face is: onto the pasted face.
        if let FeatureKind::FrameTrim { to, .. } = &mut kind {
            for target in to {
                if let solidcraft_doc::frame::TrimTarget::Plane { plane } = target
                    && let Some(anchor) = super::sketch::face::anchor_mut(plane)
                {
                    anchors.apply(anchor, "trim", &mut notices)?;
                }
            }
        }
        // So are the ends that end caps and end plates close, a gusset's two supports and the face
        // a mounting plate lies on: the copy goes on the pasted members.
        let (what, planes): (&str, Vec<&mut PlaneRef>) = match &mut kind {
            FeatureKind::FrameEndCap { ends, .. } => ("end cap", ends.iter_mut().map(|end| &mut end.plane).collect()),
            FeatureKind::FrameEndPlate { ends, .. } => ("end plate", ends.iter_mut().map(|end| &mut end.plane).collect()),
            FeatureKind::FrameGusset { supports, .. } => ("gusset", supports.iter_mut().map(|support| &mut support.plane).collect()),
            FeatureKind::FramePlate { plane, .. } => ("mounting plate", vec![plane]),
            _ => ("", Vec::new()),
        };
        for plane in planes {
            if let Some(anchor) = super::sketch::face::anchor_mut(plane) {
                anchors.apply(anchor, what, &mut notices)?;
            }
        }
        // A mirror's plane and a construction plane on a face follow it when its body and the feature
        // that made the face are pasted too. On a face the paste leaves behind they stay where they are.
        if let FeatureKind::Mirror { plane, .. } | FeatureKind::ConstructionPlane { plane } = &mut kind
            && let Some(anchor) = super::sketch::face::anchor_mut(plane)
            && bodies.contains_key(&anchor.target.body)
            && sketches.contains_key(&anchor.target.origin_feature)
        {
            anchors.apply(anchor, "plane", &mut notices)?;
        }
        // So are a joint plate's faces, one per joint: the copy sits on the pasted members.
        if let FeatureKind::FrameJointPlate { joints, .. } = &mut kind {
            for joint in joints {
                if let Some(anchor) = super::sketch::face::anchor_mut(&mut joint.plane) {
                    anchors.apply(anchor, "joint plate", &mut notices)?;
                }
            }
        }
        if let FeatureKind::Sketch { plane, .. } = &mut kind
            && let Some(anchor) = super::sketch::face::anchor_mut(plane)
        {
            anchors.apply(anchor, "sketch", &mut notices)?;
            let target = anchor.target.clone();
            if let FeatureKind::Sketch { sketch, .. } = &mut kind {
                for link in &mut sketch.links {
                    if link.auto_face {
                        if let solidcraft_sketch::LinkSource::Face { body, .. } = &mut link.source
                            && let Some(mapped) = bodies.get(body)
                        {
                            *body = mapped.clone();
                        }
                        link.face_name = Some(target.name.clone());
                    }
                }
            }
        }
        // A construction pick on a sketch or a body this paste copied is on the copy.
        kind.remap_pasted_picks(&sketches, &bodies)?;
        // The bodies it makes, apart from the material a cut that keeps what it removes keeps: those
        // are named in its `kept_names`.
        let bodies_made = |kept: bool| -> Vec<String> {
            s.model
                .result(f.id)
                .map(|result| {
                    result
                        .state
                        .bodies
                        .iter()
                        .filter(|body| body.feature == f.id && body.kept_removed == kept)
                        .map(|body| body.name.clone())
                        .collect()
                })
                .unwrap_or_default()
        };
        let built = bodies_made(false);
        let kept_names: Vec<String> = bodies_made(true)
            .into_iter()
            .map(|shown| {
                let name = solidcraft_doc::copy_name(&shown, |n| used.contains(n));
                used.insert(name.clone());
                bodies.insert(shown, name.clone());
                name
            })
            .collect();
        // Nor are the pieces a join split off its targets among them: they count as made by the
        // feature that made the target, and are named in the join's `split_names`.
        // As they were when the join was copied: that is how the features copied with it name them.
        let mut split: Vec<(String, String)> = Vec::new();
        for (piece, target) in s.clipboard_splits.get(&f.id).into_iter().flatten() {
            // A later join can split off the same piece again.
            let name = bodies.get(piece).cloned().unwrap_or_else(|| solidcraft_doc::copy_name(piece, |n| used.contains(n)));
            used.insert(name.clone());
            for piece in [Some(piece), renames.get(piece)].into_iter().flatten() {
                bodies.insert(piece.clone(), name.clone());
            }
            let target = bodies.get(target).or_else(|| renames.get(target)).unwrap_or(target);
            split.push((name, target.clone()));
        }
        let outputs = if f.body_names.is_empty() { built.clone() } else { f.body_names.clone() };
        // A later feature names a body as the model shows it, and that is not always the name stored
        // on the feature: solids that share a label are stored as `X`, `X`, `X` and shown as `X`,
        // `X (2)`, `X (3)`, and a second import of a file shows `Aa (2)` for the stored `Aa`. The
        // copies are found by the shown names; the stored ones only name the copies.
        let shown = if built.len() == outputs.len() { built } else { outputs.clone() };
        // Each copy is named after the body as shown, numbered: `Aa` → `Aa (2)`, `Aa (2)` → `Aa (2)(2)`.
        // A slot left empty (a joint plate's far plate, not built) names no body: it stays empty.
        let copied_names: Vec<_> = shown
            .iter()
            .map(|shown| {
                if shown.trim().is_empty() {
                    return String::new();
                }
                let name = solidcraft_doc::copy_name(shown, |n| used.contains(n));
                used.insert(name.clone());
                bodies.insert(shown.clone(), name.clone());
                name
            })
            .collect();
        let from = if now.feature(f.id).is_some() { Some(&now) } else { then.as_ref() };
        if let Some(from) = from {
            let pairs = shown.iter().zip(&copied_names).filter(|(_, copy)| !copy.is_empty());
            looks.push((from.clone(), pairs.map(|(original, copy)| (copy.clone(), original.clone())).collect()));
        }
        // The copy finds its faces and edges by its original's names, pointed at the pasted
        // features and bodies, where it picks a body the pasted features made on their own: it then
        // follows its own face through later changes as the original follows its (#43004). Any other
        // pick keeps no name: it is found by its point, where the paste puts it, as a feature pasted
        // alone works where it is moved to (#39383). A cylinder Emboss finds its face only by its
        // name (#1035): it keeps it in any case.
        let emboss = matches!(f.kind, FeatureKind::Emboss { face: Some(_), .. });
        let on_copies = s.clipboard_names.get(&f.id);
        let splits_own = s.clipboard_splits_own.contains(&f.id);
        let pasted_names = |names: &[String]| -> Vec<String> {
            let pasted = |n: &String| {
                if emboss {
                    solidcraft_doc::remap_topology(n, &sketches, &bodies)
                } else if on_copies.is_some_and(|kept| kept.contains(n)) {
                    solidcraft_doc::copied_topology(n, &sketches, &bodies).unwrap_or_default()
                } else {
                    String::new()
                }
            };
            let names: Vec<String> = names.iter().map(pasted).collect();
            if names.iter().all(String::is_empty) { Vec::new() } else { names }
        };
        let (face_names, edge_names) = (pasted_names(&f.face_names), pasted_names(&f.edge_names));
        // The names are read as the original's are.
        let old_cap_names: Vec<String> = if face_names.is_empty() && edge_names.is_empty() {
            Vec::new()
        } else {
            f.old_cap_names.iter().filter_map(|n| solidcraft_doc::copied_topology(n, &sketches, &bodies)).collect()
        };
        let held = held_planes(s, &f, (frame, &m), translate, (&sketches, &bodies), &renames);
        let mut dropped = Vec::new();
        let body_moved = |name: &str| picked_on.get(name).copied();
        let doc = s.doc_mut();
        if let FeatureKind::Sketch { sketch, .. } = &mut kind {
            // Each dimension of the copy gets its own parameter, with the same expression.
            for param in sketch.dimension_params_mut() {
                if let Some(pn) = param.clone() {
                    let (e, u) = doc.param(&pn).map(|x| (x.expr.clone(), x.unit.clone())).unwrap_or_else(|| (pn.clone(), "mm".into()));
                    let fresh = doc.new_model_param(&e, &u)?;
                    parameters.insert(pn, fresh.clone());
                    fresh_params.insert(fresh.clone());
                    *param = Some(fresh);
                }
            }
            let mut taken_driven = std::collections::BTreeSet::new();
            for param in sketch.driven_dimension_params_mut() {
                if let Some(pn) = param.clone() {
                    let mut n = 2usize;
                    let fresh = loop {
                        let cand = format!("{pn}_{n}");
                        let taken = doc.param(&cand).is_some()
                            || doc.text_param(&cand).is_some()
                            || doc.is_driven_param(&cand)
                            || doc.features.iter().any(|x| x.param_names.iter().any(|y| y == &cand))
                            || taken_driven.contains(&cand);
                        if !taken {
                            break cand;
                        }
                        n += 1;
                    };
                    taken_driven.insert(fresh.clone());
                    parameters.insert(pn, fresh.clone());
                    *param = Some(fresh);
                }
            }
            dropped = super::clipboard_foreign::reframe_wires(sketch, doc, &m, &world_shift, held)?;
        }
        if elsewhere || scaled.is_some() || plane_translation.is_some() {
            // Placed elsewhere, a plane on a scan cannot follow the scan where it is.
            doc.fix_scan_points(f.component, &mut kind);
        }
        if let Some(by) = plane_translation {
            kind.transform_geometry(frame);
            if let FeatureKind::Sketch { plane, sketch } = &mut kind {
                // The offset below moves the support. The picks of an attachment move here, as
                // they do with a sketch on any other plane.
                if let PlaneRef::Attached { attachment, .. } = plane {
                    attachment.transform_geometry(&shift);
                }
                let prior = sketch.plane_translation.unwrap_or(cad_values::Vec3::ZERO);
                let delta = cad_values::Vec3::from(cad_geom::affine::translated_point(prior.into(), by.into()));
                if !solidcraft_doc::is_placement(&cad_geom::affine::translation_of(delta.into())) {
                    return Err(bad(cmd, "invalid sketch plane translation"));
                }
                sketch.plane_translation = (delta != cad_values::Vec3::ZERO).then_some(delta);
            }
        } else if let Some(made) = scaled {
            kind.transform_geometry_on_bodies(&m, copied_frames.get(&made).unwrap_or(&solidcraft_doc::IDENTITY));
        } else if moved {
            if let FeatureKind::Sketch { plane, .. } | FeatureKind::ConstructionPlane { plane } = &mut kind {
                explicit_planes(plane);
            }
            if again {
                kind.transform_geometry(&m);
            } else {
                kind.transform_geometry_with_bodies(&m, &body_moved);
            }
        } else if kind.keeps_picks_on_bodies() {
            kind.transform_geometry_with_bodies(&solidcraft_doc::IDENTITY, &body_moved);
        }
        // A Form pipe, extrusion or revolve that follows its source is rebuilt where it reads
        // that source, and then placed. Inputs this paste copied were all moved as the Form is,
        // by `m`. A Form that reads anything a moving paste leaves behind reads all of it as its
        // original does, so the copy keeps its shape: its record is the original's, seen from
        // the target's first placement (its picks and stated axis moved by that change of frame
        // alone, its source and axis named on the originals). A paste that moves nothing moves nothing
        // twice: its Form reads what was copied with it, as any pasted feature does. The
        // placement goes along with the move less what the rebuild already carries, so the cage
        // is not moved twice; one that places nothing, with its inputs copied, stays so.
        if let (Some((copied, placement, original)), FeatureKind::Form { definition, .. }) = (&following, &mut kind) {
            let rebuilt = if *copied { m } else { *read_change };
            let reframed = !solidcraft_doc::is_identity(&rebuilt);
            if !*copied && (moved || reframed) {
                let mut pipe = original.clone();
                if reframed {
                    pipe.transform_geometry(&rebuilt);
                }
                definition.pipe = Some(pipe);
            }
            if moved || reframed {
                definition.placement = placement.moved_after_rebuild(&m, &rebuilt)?;
            }
        }
        // A copy keeps its original's name, numbered: `Sketch1` → `Sketch1 (2)`, past a name that
        // would clash (a sketch's in any letter case).
        let name = solidcraft_doc::copy_name(&f.name, |n| doc.features.iter().any(|x| x.name == n) || doc.name_clash(&kind, n, comp));
        let id = doc.add_feature_in(kind, Some(&name), comp)?;
        if let Some(nf) = doc.feature_mut(id) {
            nf.body_names = copied_names;
            nf.scan_mesh_source = f.scan_mesh_source.clone();
            // The names are copied slot by slot, a lost pick's too (#42077).
            nf.names_by_pick = f.names_by_pick;
            nf.plain_face_names = f.plain_face_names && !face_names.is_empty();
            nf.piece_face_names = f.piece_face_names && !face_names.is_empty();
            nf.face_names = face_names;
            nf.edge_names = edge_names;
            nf.old_cap_names = old_cap_names;
            // The copied features' names mean the sides of the copied sketch as its original has them.
            nf.guessed_side_names = f.guessed_side_names;
            nf.participant_features =
                f.participant_features.iter().map(|fid| solidcraft_doc::FeatureId(sketches.get(&fid.0).copied().unwrap_or(fid.0))).collect();
            nf.participants = participants;
            nf.continuous_pipe_seat = f.continuous_pipe_seat;
            nf.exact_box_pick = false;
            // A copied Tab and Slot keeps its original's plate face history (#26957).
            nf.plate_face_history = f.plate_face_history;
            // A copied Boundary Surface through a curve network names its face as its original does.
            nf.network_face_history = f.network_face_history;
            // A copied Stitch keeps its original's face naming mode (#44858).
            nf.geometry_face_names = f.geometry_face_names;
            // A copied Import of a linked design names its faces after that design's, as its original
            // does: the features pasted with it pick them by those names.
            nf.link_faces = f.link_faces.clone();
            // And by the numbers an update of a linked file kept for them (#39268).
            nf.link_face_numbers = f.link_face_numbers.clone();
            // A copied Import keeps its original's closed-surface-model reading (#35269).
            nf.closed_surface_models = f.closed_surface_models;
            // And its reading of units (#33773).
            nf.complex_unit_factors = f.complex_unit_factors;
            // The copies a copied Pattern or Mirror makes are numbered as its original's are (#39109).
            nf.copy_places = f.copy_places_with(&sketches, &left_out);
            // A copied Frame Member names its faces as its original does (by line), so a face
            // picked on the original's is found on the copy's.
            nf.section_face_order = f.section_face_order;
            nf.section_whole_sides = f.section_whole_sides;
            nf.equal_piece_by_place = f.equal_piece_by_place;
            // It keeps the original's record of which piece keeps a body's name (a cut's, #29302, a
            // join's, #37253, a split's, #39553), or none if it has none, so its pieces are named as
            // the original's: a body pasted with it is made by the copy of its feature. A cut's
            // record names a face the cut itself made. A cut or a join pasted without the feature
            // that made the body works on what the original left of it, and chooses anew.
            sketches.insert(f.id, id);
            let kept =
                |record: &Vec<(u64, String)>| matches!(nf.kind, FeatureKind::Split { .. }) || record.iter().all(|(id, _)| sketches.contains_key(id));
            let anew = f.name_kept_by.as_ref().is_some_and(|record| !kept(record));
            nf.name_kept_by = f.name_kept_by.as_ref().map(|record| {
                let pasted = |(id, piece): &(u64, String)| {
                    (sketches.get(id).copied().unwrap_or(*id), solidcraft_doc::remap_topology(piece, &sketches, &bodies))
                };
                if anew { Vec::new() } else { record.iter().map(pasted).collect() }
            });
            // One that keeps the order of its original's pieces reads their names as that does (#42797).
            nf.numbered_piece_order = f.numbered_piece_order && !anew;
            // In an older design the pieces of a face or a body are counted as the build that saved it
            // counted them, and the copy's features name them by those numbers. A body left behind
            // is cut into other pieces here, which are counted as in a design made now.
            nf.kernel_piece_order = f.kernel_piece_order;
            nf.shell_piece_order = f.shell_piece_order && !anew && splits_own;
            nf.least_face_piece_order = f.least_face_piece_order && !anew && splits_own && sort_alike(&sketches);
            // It keeps its own settings: a cut keeps the material it removes, a join its touching
            // pieces as it did, and a suppressed feature stays suppressed, as a copy from another
            // design and Paste New keep them.
            nf.keep_removed = f.keep_removed;
            nf.kept_names = kept_names;
            nf.split_names = split.iter().map(|(name, _)| name.clone()).collect();
            nf.touching = f.touching;
            nf.material.clone_from(&f.material);
            nf.suppressed = f.suppressed;
            for (old, new) in f.param_names.iter().zip(&nf.param_names).filter(|(old, new)| !old.is_empty() && !new.is_empty()) {
                parameters.insert(old.clone(), new.clone());
            }
        }
        let new_name = doc.feature(id).map(|x| x.name.clone()).unwrap_or_default();
        notices.extend(super::clipboard_foreign::dropped_notice(&new_name, &f.name, &dropped));
        // Moved away from the bodies it is held to, it may lie over others it leaves alone.
        if translate.is_some_and(|t| t != Vec3::ZERO) && !left.is_empty() {
            notices.push(format!("{new_name} changes only the bodies {} does: {}", f.name, short_list(&left)));
        }
        // Picks pasted with it keep their numbers, so the copy counts its pieces as it does (#38805).
        if let Some(nf) = doc.feature_mut(id).filter(|_| !f.piece_axes.is_empty()) {
            nf.piece_axes = f.piece_axes.clone();
            nf.piece_axes.iter_mut().for_each(|kept| kept.remap(&sketches, &bodies));
        }
        // An import has no point or plane of its own for `translate` to move (#44028).
        if translate.is_some_and(|t| t != Vec3::ZERO) && matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. }) {
            notices.push(format!(
                "`translate` doesn't move an import: it was not applied to {new_name}, the copy of {}; move its bodies with Move",
                f.name
            ));
        }
        if !split.is_empty() {
            splits.push((id, split));
        }
        if let Some(before) = s.copied_profiles.get(&f.id) {
            let moved = if matches!(following, Some((false, ..))) { *read_change } else { m };
            let profile_left = following.is_none() && f.kind.turned_sketch().is_some_and(|sketch| !sketches.contains_key(&sketch.0));
            turned.push(Turned { id, original: f.kind.clone(), before: before.clone().pasted_now(s, &f, profile_left), moved });
        }
        // The body can go where the feature on it does not: out of another component, under a sketch here.
        if let Some(face) = s.copied_faces.get(&f.id).filter(|_| elsewhere || !frame_change.is_empty()) {
            attached.push((id, face.clone()));
        }
        names.insert(f.name.clone(), new_name.clone());
        made.push(Pasted { id, name: new_name, from: f.name.clone() });
    }
    // A copy's dimension or input that names an original's dimension or input names the copy's
    // instead, as a copy into a new component does: changing or deleting the original leaves the
    // copy as it was pasted.
    if !parameters.is_empty() {
        let doc = s.doc_mut();
        for p in doc.params.iter_mut().filter(|p| fresh_params.contains(&p.name)) {
            p.expr = solidcraft_doc::clone_expression(&p.expr, &parameters);
        }
        for pasted in &made {
            if let Some(f) = doc.feature_mut(pasted.id) {
                f.kind.clone_expressions(&parameters);
                if let FeatureKind::Sketch { sketch, .. } = &mut f.kind {
                    super::clipboard_foreign::clone_sketch_word_and_pattern_expressions(sketch, &parameters);
                }
            }
        }
    }
    if s.pending_moves.is_empty() {
        for pasted in &made {
            solidcraft_doc::project::capture_missing_sketch_references(s.doc_mut(), pasted.id, Some(target_frame))?;
        }
    } else {
        // Capture from the same pending design placements used to position the pasted geometry.
        let mut placed = s.design_document().into_owned();
        for pasted in &made {
            solidcraft_doc::project::capture_missing_sketch_references(&mut placed, pasted.id, Some(target_frame))?;
            if let (Some(captured), Some(stored)) = (placed.feature(pasted.id), s.doc_mut().feature_mut(pasted.id)) {
                stored.kind = captured.kind.clone();
            }
        }
    }
    // A pasted Endplate Connector is a type of its own: a mark another has goes to the next free one.
    solidcraft_doc::end_plate::fresh_marks(s.doc_mut(), &made.iter().map(|m| m.id).collect::<Vec<_>>());
    for pasted in &made {
        let frame =
            s.doc.feature(pasted.id).and_then(|f| super::features::cross_component_profile_frame_for(s, f.component, &f.kind, &s.model.state()));
        if let Some(f) = s.doc_mut().feature_mut(pasted.id) {
            f.profile_frame = frame;
        }
    }
    for t in &mut turned {
        t.original.clone_expressions(&parameters);
    }
    // A material renamed or deleted since the copy comes back with the frame that was copied with it.
    if let Some(copied) = s.clipboard_doc.clone() {
        let missing = |f: &solidcraft_doc::Feature| f.material.as_ref().and_then(|m| m.named()).is_some_and(|m| s.doc.material_name(m).is_none());
        let steps: Vec<u64> = made.iter().map(|m| m.id).filter(|id| s.doc.feature(*id).is_some_and(missing)).collect();
        super::component_clone::bring_materials(s, &copied, &[], &steps)?;
    }
    s.refresh();
    let moves = PasteMoves { copied_frames: &copied_frames, frame_change: &frame_change, features: &sketches };
    // A profile can be on a face, and a face on what was turned about an axis: each turn settles one
    // more of them at least, and the last changes none.
    for _ in 0..=attached.len() + turned.len() {
        let placed = keep_places_on_faces(s, &attached, &moves);
        if !keep_axes_with_profiles(s, &turned) && !placed {
            break;
        }
    }
    // After that: a pasted revolve has the pieces of its copy only with its axis in place.
    name_pieces_by_target(s, &splits);
    if picks_by_point_where_lost(s, &made) {
        name_pieces_by_target(s, &splits);
    }
    for (from, pasted) in &looks {
        super::features::pasted_bodies_keep_looks(s, from, pasted);
    }
    let errors: Vec<PasteError> = made
        .iter()
        .map(|m| m.id)
        .filter_map(|id| s.model.result(id).and_then(|r| r.error.clone()).map(|error| PasteError { feature: id, error }))
        .collect();
    reply(cmd, PasteResult { pasted: made, errors, notices, param_warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{Value, json};
    use solidcraft_geom::prelude::*;

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: serde_json::Value) -> serde_json::Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    fn volume(s: &mut Session) -> f64 {
        run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
    }

    fn dimensioned_sketch() -> Session {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "base", "expression": "5 mm"}));
        run(&mut s, "parameters.change", json!({"name": "width", "expression": "base * 4"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
        let width = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "width"}))["param"].as_str().unwrap().to_string();
        run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": format!("{width} / 2")}));
        run(&mut s, "sketch.finish", json!({}));
        s
    }

    fn sketch_area(s: &Session, id: u64) -> f64 {
        s.model.state().sketch(id).unwrap().profiles.iter().map(|p| p.area).sum()
    }

    #[test]
    fn pasting_features_rejects_an_ambiguous_destination_component() {
        let mut source = Session::default();
        run(&mut source, "sketch.create", json!({"plane":"XY","name":"Source"}));
        run(&mut source, "sketch.finish", json!({}));
        run(&mut source, "timeline.copy", json!({"features":["Source"]}));
        let mut target = Session::default();
        let mut ids = Vec::new();
        for _ in 0..2 {
            ids.push(run(&mut target, "component.create", json!({"name":"A","activate":false}))["component"].as_u64().unwrap());
        }
        target.clipboard = source.clipboard.clone();
        target.foreign_copy = source.foreign_copy.clone();
        let doc = target.doc.clone();
        let undo = target.undo.len();
        for foreign in [false, true] {
            let error = target.execute("timeline.paste", &json!({"component":"A","from_design":foreign})).unwrap_err().to_string();
            assert!(error.contains("ambiguous component `A`"), "{error}");
            for id in &ids {
                assert!(error.contains(&id.to_string()), "{error}");
            }
            assert_eq!(target.doc, doc);
            assert_eq!(target.undo.len(), undo);
        }
    }

    /// A pasted sketch's name skips a sketch name in another letter case, in its own design and
    /// in another one: two sketches clash in any case, and the paste was refused.
    #[test]
    fn a_pasted_sketch_skips_a_sketch_name_in_another_letter_case() {
        let mut s = Session::default();
        for name in ["Outline", "outline (2)"] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "timeline.copy", json!({"features": ["Outline"]}));
        let r = run(&mut s, "timeline.paste", json!({}));
        assert_eq!(r["pasted"][0]["name"], "Outline (3)");
        let mut target = Session::default();
        run(&mut target, "sketch.create", json!({"plane": "XY", "name": "outline"}));
        run(&mut target, "sketch.finish", json!({}));
        target.foreign_copy = s.foreign_copy.clone();
        let r = run(&mut target, "timeline.paste", json!({"from_design": true}));
        assert_eq!(r["pasted"][0]["name"], "Outline (2)");
    }

    /// A body copy pasted with the history rolled back skips the names of bodies the features
    /// after the marker make: named after one of them, it took that body's place and its later
    /// features, and the body was renamed.
    #[test]
    fn a_body_pasted_with_the_history_rolled_back_skips_the_names_of_later_bodies() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        let later = run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "Cube (2)"}))["feature"].as_u64().unwrap();
        run(&mut s, "timeline.copy", json!({"features": ["Box1"]}));
        run(&mut s, "timeline.paste", json!({}));
        run(&mut s, "solid.move", json!({"bodies": ["Cube (2)", "Cube (3)"], "translate": [0, 0, 50]}));
        run(&mut s, "timeline.rollback", json!({"position": 1}));
        let pasted = run(&mut s, "timeline.paste", json!({}))["pasted"][0]["id"].as_u64().unwrap();
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        let state = s.model.state();
        let body =
            |name: &str| state.body(name).unwrap_or_else(|| panic!("no body {name}: {:?}", state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>()));
        assert_eq!(body("Cube (2)").feature, later, "the body the later box makes keeps its name");
        assert!((body("Cube (2)").mesh().bounds().min.z - 50.0).abs() < 1e-9, "and the move that names it");
        assert!((body("Cube (3)").mesh().bounds().min.z - 50.0).abs() < 1e-9);
        assert_eq!(body("Cube (4)").feature, pasted);
        assert!(body("Cube (4)").mesh().bounds().min.z.abs() < 1e-9);
        drop(state);
        // Bodies copied and pasted (Ctrl+C, Ctrl+V on bodies) skip them too.
        run(&mut s, "timeline.rollback", json!({"position": 1}));
        assert_eq!(run(&mut s, "component.copy_bodies", json!({"bodies": ["Cube"]}))["bodies"], json!(["Cube (5)"]));
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        let state = s.model.state();
        assert_eq!(state.body("Cube (2)").map(|b| b.feature), Some(later));
        assert!(state.body("Cube (2)").is_some_and(|b| (b.mesh().bounds().min.z - 50.0).abs() < 1e-9), "the move still moves it");
        assert!(state.body("Cube (5)").is_some_and(|b| b.mesh().bounds().min.z.abs() < 1e-9));
        drop(state);
        // And so do bodies pasted from another design.
        let mut other = Session::default();
        run(&mut other, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube (2)"}));
        s.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&other, vec!["Cube (2)".into()], Vec::new()).unwrap()));
        run(&mut s, "timeline.rollback", json!({"position": 1}));
        assert_eq!(run(&mut s, "component.paste_from_design", json!({}))["bodies"], json!(["Cube (2)(2)"]));
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        assert_eq!(s.model.state().body("Cube (2)").map(|b| b.feature), Some(later));
        // A Frame Member made later that names its line's body `Frame (2)` keeps that name.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Frame"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rails"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 100], "p1": [700, 500]}));
        run(&mut s, "sketch.finish", json!({}));
        let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
        let member =
            run(&mut s, "frame.member", json!({"sketch": "Rails", "profile": tube, "names": {"l1": "Frame (2)"}}))["feature"].as_u64().unwrap();
        assert_eq!(s.model.state().body("Frame (2)").map(|b| b.feature), Some(member));
        run(&mut s, "timeline.copy", json!({"features": ["Box1"]}));
        run(&mut s, "timeline.rollback", json!({"position": 1}));
        run(&mut s, "timeline.paste", json!({}));
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        let state = s.model.state();
        assert_eq!(state.body("Frame (2)").map(|b| b.feature), Some(member), "{:?}", state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
        assert!(state.body("Frame (3)").is_some_and(|b| b.mesh().bounds().max.x < 11.0));
    }

    /// Two 40 x 40 x 10 plates over each other, `Top` (z 0 to 10) and `Under` (z -20 to -10).
    fn two_plates() -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Top", "name": "TopBox"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, -20], "body_name": "Under", "name": "UnderBox"}));
        s
    }

    /// What each body has lost of the plate's 16000 mm³, in 5 mm holes through 10 mm.
    fn holes_in(s: &Session, name: &str) -> f64 {
        let state = s.model.state();
        let body = state.body(name).unwrap_or_else(|| panic!("no body {name}"));
        let lost = 16000.0 - solidcraft_kernel::measure(&body.body).unwrap().volume;
        (lost / (std::f64::consts::PI * 6.25 * 10.0) * 1e6).round() / 1e6
    }

    /// The hole and the cuts of the tests below, 5 mm wide through both plates at (10, 10): each
    /// made to change `Top` alone, the extrude by having `Under` hidden.
    fn cut_top(s: &mut Session, how: &str) {
        match how {
            "hole" => run(s, "solid.hole", json!({"position": [10, 10, 10], "direction": [0, 0, -1], "diameter": 5, "body": "Top", "name": "Cut"})),
            "cylinder" => run(
                s,
                "solid.cylinder",
                json!({"base": [10, 10, -30], "diameter": 5, "height": 60, "operation": "cut", "targets": ["Top"], "name": "Cut"}),
            ),
            _ => {
                run(s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
                run(s, "sketch.circle.center", json!({"center": [10, 10], "radius": 2.5}));
                run(s, "sketch.finish", json!({}));
                run(s, "browser.visibility", json!({"items": ["Under"], "visible": false}));
                let cut = json!({"sketch": "Round", "distance": 60, "direction": "symmetric", "operation": "cut", "name": "Cut"});
                let made = run(s, "solid.extrude", cut);
                run(s, "browser.visibility", json!({"items": ["Under"], "visible": true}));
                made
            }
        };
        assert_eq!((holes_in(s, "Top"), holes_in(s, "Under")), (1.0, 0.0), "{how}");
    }

    /// #39383: a pasted hole or cut changes the bodies its original changes, and no other.
    #[test]
    fn a_pasted_hole_or_cut_changes_the_bodies_its_original_does() {
        for how in ["hole", "cylinder", "hidden"] {
            let mut s = two_plates();
            cut_top(&mut s, how);
            // The extrude is copied with its sketch, which places it.
            let copied = if how == "hidden" { json!(["Round", "Cut"]) } else { json!(["Cut"]) };
            run(&mut s, "timeline.copy", json!({"features": copied}));
            let reply = run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
            assert_eq!(reply["errors"], json!([]), "{how}");
            assert_eq!((holes_in(&s, "Top"), holes_in(&s, "Under")), (2.0, 0.0), "{how}");
        }
    }

    /// #39383: copied together with the plate it is in, a hole or cut changes the plate's copy
    /// alone, not the original or what lies under it.
    #[test]
    fn a_hole_pasted_with_its_body_changes_the_bodys_copy() {
        for how in ["hole", "cylinder"] {
            let mut s = two_plates();
            cut_top(&mut s, how);
            run(&mut s, "timeline.copy", json!({"features": ["TopBox", "Cut"]}));
            let reply = run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
            assert_eq!((&reply["errors"], &reply["notices"]), (&json!([]), &json!([])), "{how}");
            assert_eq!([holes_in(&s, "Top"), holes_in(&s, "Under"), holes_in(&s, "Top (2)")], [1.0, 0.0, 1.0], "{how}");
        }
    }

    /// #39383: one made to change every body changes every body when pasted.
    #[test]
    fn a_pasted_cut_of_every_body_cuts_every_body() {
        let mut s = two_plates();
        let cut = json!({"base": [10, 10, -30], "diameter": 5, "height": 60, "operation": "cut", "targets": ["*"], "name": "Cut"});
        run(&mut s, "solid.cylinder", cut);
        run(&mut s, "timeline.copy", json!({"features": ["Cut"]}));
        run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
        assert_eq!((holes_in(&s, "Top"), holes_in(&s, "Under")), (2.0, 2.0));
    }

    /// #39383: a body renamed after its hole was copied is still the one the pasted hole changes.
    #[test]
    fn a_hole_pasted_after_its_body_was_renamed_changes_that_body() {
        let mut s = two_plates();
        cut_top(&mut s, "hole");
        run(&mut s, "timeline.copy", json!({"features": ["Cut"]}));
        run(&mut s, "body.rename", json!({"body": "Top", "name": "Lid"}));
        run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
        assert_eq!((holes_in(&s, "Lid"), holes_in(&s, "Under")), (2.0, 0.0));
    }

    /// #39383: the pasted hole is the one that was copied: other bodies given to the original since
    /// are not its own.
    #[test]
    fn a_hole_pasted_after_its_original_was_given_another_body_changes_the_copied_one() {
        let mut s = two_plates();
        cut_top(&mut s, "hole");
        run(&mut s, "timeline.copy", json!({"features": ["Cut"]}));
        let under = json!({"position": [10, 10, 10], "direction": [0, 0, -1], "diameter": 5, "targets": ["Under"]});
        run(&mut s, "timeline.redefine", json!({"feature": "Cut", "command": "solid.hole", "params": under}));
        assert_eq!((holes_in(&s, "Top"), holes_in(&s, "Under")), (0.0, 1.0));
        run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
        assert_eq!((holes_in(&s, "Top"), holes_in(&s, "Under")), (1.0, 1.0));
    }

    /// #39383: a body is the one it was when its hole was copied, not the one that has its name now,
    /// and the original given another body since does not change that.
    #[test]
    fn a_hole_pasted_after_its_bodys_name_went_to_another_changes_the_copied_body() {
        let mut s = two_plates();
        cut_top(&mut s, "hole");
        run(&mut s, "timeline.copy", json!({"features": ["Cut"]}));
        run(&mut s, "body.rename", json!({"body": "Top", "name": "Lid"}));
        run(&mut s, "body.rename", json!({"body": "Under", "name": "Top"}));
        run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
        assert_eq!((holes_in(&s, "Lid"), holes_in(&s, "Top")), (2.0, 0.0), "the name reused");

        let mut s = two_plates();
        cut_top(&mut s, "hole");
        run(&mut s, "timeline.copy", json!({"features": ["Cut"]}));
        run(&mut s, "body.rename", json!({"body": "Top", "name": "Lid"}));
        let under = json!({"position": [10, 10, 10], "direction": [0, 0, -1], "diameter": 5, "targets": ["Under"]});
        run(&mut s, "timeline.redefine", json!({"feature": "Cut", "command": "solid.hole", "params": under}));
        run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
        assert_eq!((holes_in(&s, "Lid"), holes_in(&s, "Under")), (1.0, 1.0), "the original given another body");
    }

    /// #39383: copied with its body, a hole changes that body's copy, also when the body was renamed
    /// or deleted between the copy and the paste.
    #[test]
    fn a_hole_pasted_with_a_body_renamed_since_changes_the_bodys_copy() {
        let mut s = two_plates();
        cut_top(&mut s, "hole");
        run(&mut s, "timeline.copy", json!({"features": ["TopBox", "Cut"]}));
        run(&mut s, "body.rename", json!({"body": "Top", "name": "Lid"}));
        run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
        assert_eq!([holes_in(&s, "Lid"), holes_in(&s, "Under"), holes_in(&s, "Lid (2)")], [1.0, 0.0, 1.0]);

        let mut s = two_plates();
        cut_top(&mut s, "hole");
        run(&mut s, "timeline.copy", json!({"features": ["TopBox", "Cut"]}));
        run(&mut s, "timeline.delete", json!({"features": ["Cut", "TopBox"]}));
        let reply = run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
        assert_eq!(reply["errors"], json!([]));
        let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Under").unwrap();
        assert_eq!((holes_in(&s, &copy), holes_in(&s, "Under")), (1.0, 0.0), "{copy}");
    }

    /// #39383: a hole pasted into another component changes the bodies there, not the ones its
    /// original changes in its own.
    #[test]
    fn a_hole_pasted_into_another_component_changes_that_components_bodies() {
        let mut s = two_plates();
        cut_top(&mut s, "hole");
        run(&mut s, "component.create", json!({"name": "Other", "activate": true}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, -40], "body_name": "Third"}));
        run(&mut s, "timeline.copy", json!({"features": ["Cut"]}));
        let reply = run(&mut s, "timeline.paste", json!({"translate": [20, 20, 0]}));
        assert_eq!((&reply["errors"], &reply["notices"]), (&json!([]), &json!([])));
        assert_eq!([holes_in(&s, "Top"), holes_in(&s, "Under"), holes_in(&s, "Third")], [1.0, 0.0, 1.0]);
    }

    /// A pasted feature keeps its own settings, as Paste New and a paste from another design
    /// keep them: a cut that keeps the material it removes keeps it, a join that keeps touching
    /// pieces one body keeps them so, and a suppressed feature stays suppressed.
    #[test]
    fn a_pasted_feature_keeps_its_kept_material_touching_and_suppression() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "PlateBox", "body_name": "Plate", "length": 40, "width": 10, "height": 10}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [6, 4], "p1": [8, 6]}));
        run(&mut s, "sketch.finish", json!({}));
        let cut = json!({"sketch": "Hole", "distance": 10, "operation": "cut", "targets": ["Plate"], "name": "Core", "keep_removed": true, "body_name": "Slug"});
        run(&mut s, "solid.extrude", cut);
        run(&mut s, "solid.box", json!({"name": "BoxA", "length": 10, "width": 10, "height": 10, "corner": [0, 20, 0], "body_name": "A"}));
        run(&mut s, "solid.box", json!({"name": "BoxB", "length": 10, "width": 10, "height": 10, "corner": [10, 30, 0], "body_name": "B"}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join", "touching": "one_body", "name": "J"}));
        run(&mut s, "solid.box", json!({"name": "Off", "length": 2, "width": 2, "height": 2, "corner": [60, 0, 0], "body_name": "Nub"}));
        run(&mut s, "timeline.suppress", json!({"feature": "Off", "suppressed": true}));
        run(&mut s, "timeline.copy", json!({"features": ["PlateBox", "Hole", "Core", "BoxA", "BoxB", "J", "Off"]}));
        run(&mut s, "timeline.paste", json!({"translate": [0, 0, 50]}));
        let state = s.model.state();
        let volume = |name: &str| state.body(name).map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.volume).unwrap_or(f64::NAN));
        let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
        assert!(volume("Slug (2)").is_some_and(|v| (v - 40.0).abs() < 1e-6), "the copied cut keeps its slug: {names:?}");
        assert!(volume("Plate (2)").is_some_and(|v| (v - 3960.0).abs() < 1e-6), "{names:?}");
        assert!(volume("A (2)").is_some_and(|v| (v - 2000.0).abs() < 1e-6), "the copied join keeps its pieces one body: {names:?}");
        assert_eq!(names.len(), 6, "{names:?}");
        let pasted = |name: &str| s.doc.features.iter().find(|f| f.name == name).unwrap();
        assert!(pasted("Off (2)").suppressed, "a suppressed feature pastes suppressed");
        assert!(pasted("Core (2)").keep_removed);
        assert_eq!(pasted("Core (2)").kept_names, ["Slug (2)"]);
        assert!(pasted("Core (2)").body_names.is_empty(), "{:?}", pasted("Core (2)").body_names);
    }

    #[test]
    fn foreign_sketch_paste_keeps_parameter_graph_snapshot_and_undo() {
        let mut source = dimensioned_sketch();
        run(&mut source, "timeline.copy", json!({"features": ["S"]}));
        let mut target = dimensioned_sketch();
        run(&mut target, "document.units", json!({"units": "in"}));
        run(&mut target, "parameters.change", json!({"name": "base", "expression": "7 mm"}));
        target.foreign_copy = source.foreign_copy.clone();
        run(&mut source, "parameters.change", json!({"name": "base", "expression": "30 mm"}));
        drop(source);
        let before = target.doc.to_json();
        let undo = target.undo.len();
        let result = run(&mut target, "timeline.paste", json!({"from_design": true}));
        let id = result["pasted"][0]["id"].as_u64().unwrap();
        assert_eq!(result["pasted"][0]["name"], "S (2)");
        assert!((sketch_area(&target, id) - 200.).abs() < 1e-6);
        assert_eq!(target.doc.param("base").unwrap().expr, "7 mm");
        assert_eq!(target.doc.param("base_2").unwrap().expr, "5 mm");
        assert_eq!(target.doc.param("width_2").unwrap().expr, "base_2 * 4");
        assert_eq!(target.undo.len(), undo + 1);
        let after = target.doc.to_json();
        run(&mut target, "edit.undo", json!({}));
        assert_eq!(target.doc.to_json(), before);
        run(&mut target, "edit.redo", json!({}));
        assert_eq!(target.doc.to_json(), after);
        let second = run(&mut target, "timeline.paste", json!({"from_design": true}))["pasted"][0]["id"].as_u64().unwrap();
        assert!((sketch_area(&target, second) - 200.).abs() < 1e-6);
        run(&mut target, "parameters.change", json!({"name": "base_2", "expression": "10 mm"}));
        assert!((sketch_area(&target, id) - 800.).abs() < 1e-6);
        assert!((sketch_area(&target, second) - 200.).abs() < 1e-6, "each paste owns its parameters");
        assert!(solidcraft_doc::Document::from_json(&target.doc.to_json()).is_ok());
    }

    #[test]
    fn foreign_sketch_paste_preserves_world_position_in_a_placed_component() {
        use cad_values::Vec3;

        let mut source = dimensioned_sketch();
        let arc = [Vec3::new(1., 0., 0.), Vec3::new(0., 0., 1.), Vec3::new(-1., 0., 0.)];
        for space in [solidcraft_sketch::WireSpace::World, solidcraft_sketch::WireSpace::Component] {
            source.doc_mut().sketch_mut(1).unwrap().add_drawn_arc_in(&arc, space).unwrap();
        }
        source.refresh();
        run(&mut source, "timeline.copy", json!({"features": ["S"]}));
        let mut target = Session::default();
        let made = run(&mut target, "component.create", json!({"name": "Target", "activate": false}));
        let component = made["component"].as_u64().unwrap();
        let occurrence = made["occurrence"].as_u64().unwrap();
        run(&mut target, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
        run(&mut target, "occurrence.move", json!({"occurrence": occurrence, "translate": [100, 20, 30], "axis": [0, 0, 1], "angle": "90 deg"}));
        target.foreign_copy = source.foreign_copy.clone();
        let id = run(&mut target, "timeline.paste", json!({"from_design": true, "component": component, "component_path": [occurrence]}))["pasted"]
            [0]["id"]
            .as_u64()
            .unwrap();
        let original = source.world_state().unwrap().sketch(1).unwrap().plane;
        let pasted = target.world_state().unwrap().sketch(id).unwrap().plane;
        assert!(pasted.origin.dist(original.origin) < 1e-6, "{original:?} vs {pasted:?}");
        assert!(pasted.x.dist(original.x) < 1e-6);
        assert!(pasted.y.dist(original.y) < 1e-6);
        assert!((sketch_area(&target, id) - 200.).abs() < 1e-6);
        assert_eq!(target.doc.feature(id).unwrap().component, component);
        for (original, pasted) in
            source.world_state().unwrap().sketch(1).unwrap().sketch.wires.iter().zip(&target.world_state().unwrap().sketch(id).unwrap().sketch.wires)
        {
            for (a, b) in original.pts.iter().chain(&original.fit).zip(pasted.pts.iter().chain(&pasted.fit)) {
                assert!(a.dist(*b) < 1e-6, "wire {:?}: {a:?} vs {b:?}", original.space);
            }
            let (a, b) = (original.arc.unwrap(), pasted.arc.unwrap());
            assert!(a.center.dist(b.center) < 1e-6);
            assert!(a.normal.dist(b.normal) < 1e-6);
            assert!((a.radius - b.radius).abs() < 1e-6);
        }
        let moved = run(
            &mut target,
            "timeline.paste",
            json!({"from_design": true, "component": component, "component_path": [occurrence], "translate": [2, 3, 4]}),
        )["pasted"][0]["id"]
            .as_u64()
            .unwrap();
        let frame = target.placed_document().path_transform(component, &[occurrence]).unwrap();
        let delta = solidcraft_doc::apply_vector(&frame, Vec3::new(2., 3., 4.));
        for (original, pasted) in source
            .world_state()
            .unwrap()
            .sketch(1)
            .unwrap()
            .sketch
            .wires
            .iter()
            .zip(&target.world_state().unwrap().sketch(moved).unwrap().sketch.wires)
        {
            for (a, b) in original.pts.iter().chain(&original.fit).zip(pasted.pts.iter().chain(&pasted.fit)) {
                assert!((*a + delta).dist(*b) < 1e-6, "translated wire {:?}: {a:?} vs {b:?}", original.space);
            }
        }
    }

    /// A sketch pasted from another design while an exploded view moves the target is where the
    /// original is once the target is shown assembled again.
    #[test]
    fn foreign_sketch_pasted_while_an_exploded_view_is_shown_keeps_its_world_position() {
        let mut source = dimensioned_sketch();
        run(&mut source, "timeline.copy", json!({"features": ["S"]}));
        let mut target = Session::default();
        let made = run(&mut target, "component.create", json!({"name": "Target", "activate": false}));
        let component = made["component"].as_u64().unwrap();
        let occurrence = made["occurrence"].as_u64().unwrap();
        run(&mut target, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
        run(&mut target, "occurrence.move", json!({"occurrence": occurrence, "translate": [100, 20, 30]}));
        run(&mut target, "component.create", json!({"name": "B", "parent": 0, "activate": false}));
        let view =
            run(&mut target, "explode.create", json!({"moves": [{"occurrence": occurrence, "translate": [0, 0, 40]}]}))["view"].as_u64().unwrap();
        run(&mut target, "explode.show", json!({"view": view}));
        target.foreign_copy = source.foreign_copy.clone();
        let id = run(&mut target, "timeline.paste", json!({"from_design": true, "component": component, "component_path": [occurrence]}))["pasted"]
            [0]["id"]
            .as_u64()
            .unwrap();
        run(&mut target, "explode.show", json!({}));
        let original = source.world_state().unwrap().sketch(1).unwrap().plane;
        let pasted = target.world_state().unwrap().sketch(id).unwrap().plane;
        assert!(pasted.origin.dist(original.origin) < 1e-6, "{original:?} vs {pasted:?}");
    }

    #[test]
    fn foreign_sketch_paste_refuses_external_references_and_bad_parameters_atomically() {
        let mut source = dimensioned_sketch();
        let mut target = dimensioned_sketch();
        // The same numeric ID in the target must never become the sketch's missing plane.
        if let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &mut source.doc_mut().feature_mut(1).unwrap().kind {
            *plane = solidcraft_doc::PlaneRef::Construction { feature: 1.into(), placement: None };
        }
        run(&mut source, "timeline.copy", json!({"features": ["S"]}));
        target.foreign_copy = source.foreign_copy.clone();
        let before = target.doc.to_json();
        let undo = target.undo.len();
        let error = target.execute("timeline.paste", &json!({"from_design": true})).unwrap_err().to_string();
        assert!(error.contains("fixed plane"), "{error}");
        assert_eq!(target.doc.to_json(), before);
        assert_eq!(target.undo.len(), undo);
        for params in
            [json!({"from_design":"yes"}), json!({"from_design":true,"translate":"bad"}), json!({"from_design":true,"component_path":["bad"]})]
        {
            assert!(target.execute("timeline.paste", &params).is_err());
            assert_eq!(target.doc.to_json(), before);
        }
    }

    #[test]
    fn foreign_sketch_paste_remaps_links_and_rejects_missing_source_sketches() {
        let mut source = dimensioned_sketch();
        run(&mut source, "sketch.create", json!({"plane":"XY","offset":5,"name":"Projected"}));
        run(&mut source, "sketch.project", json!({"refs":[{"sketch":1,"curve":"l1"}]}));
        run(&mut source, "sketch.finish", json!({}));
        let mut target = dimensioned_sketch();
        run(&mut source, "timeline.copy", json!({"features":["Projected"]}));
        target.foreign_copy = source.foreign_copy.clone();
        let before = target.doc.to_json();
        let err = target.execute("timeline.paste", &json!({"from_design":true})).unwrap_err().to_string();
        assert!(err.contains("external projected geometry"), "{err}");
        assert_eq!(before, target.doc.to_json());
        run(&mut source, "timeline.copy", json!({"features":["S","Projected"]}));
        target.foreign_copy = source.foreign_copy.clone();
        let result = run(&mut target, "timeline.paste", json!({"from_design":true}));
        let first = result["pasted"][0]["id"].as_u64().unwrap();
        let second = result["pasted"][1]["id"].as_u64().unwrap();
        let copied = target.doc.sketch(second).unwrap();
        assert!(matches!(copied.links[0].source, solidcraft_sketch::LinkSource::SketchCurve { sketch, .. } if sketch == first));
        assert!(target.model.result(second).unwrap().error.is_none());
    }

    #[test]
    fn foreign_sketch_paste_keeps_plane_input_units_and_text_parameters() {
        let mut source = Session::default();
        run(&mut source, "document.units", json!({"units":"in"}));
        run(&mut source, "parameters.add", json!({"name":"height","expression":"2","unit":""}));
        run(&mut source, "parameters.add", json!({"name":"Label","expression":"ABC","unit":"text"}));
        run(&mut source, "sketch.create", json!({"plane":"XY","offset":"height","name":"Text"}));
        run(&mut source, "sketch.text", json!({"text_expression":"Label + '-X'","at":[0,0],"height":"5 mm"}));
        run(&mut source, "sketch.finish", json!({}));
        run(&mut source, "timeline.copy", json!({"features":["Text"]}));
        let mut target = Session::default();
        run(&mut target, "parameters.add", json!({"name":"Label","expression":"other","unit":"text"}));
        run(&mut target, "parameters.add", json!({"name":"d1","expression":"reserved","unit":"text"}));
        target.foreign_copy = source.foreign_copy.clone();
        let id = run(&mut target, "timeline.paste", json!({"from_design":true}))["pasted"][0]["id"].as_u64().unwrap();
        assert!((target.model.state().sketch(id).unwrap().plane.origin.z - 50.8).abs() < 1e-9);
        assert_eq!(target.doc.text_param("Label").unwrap().text, "other");
        assert_eq!(target.doc.text_param("Label_2").unwrap().text, "ABC");
        assert_eq!(target.doc.text_param("d1").unwrap().text, "reserved");
        assert!(target.doc.param("d1").is_none());
        let state = target.model.state();
        let text = &state.sketch(id).unwrap().sketch.links[0].source;
        assert!(matches!(text, solidcraft_sketch::LinkSource::Text { text, .. } if text == "ABC-X"));
        assert!(solidcraft_doc::Document::from_json(&target.doc.to_json()).is_ok());
    }

    /// A plane offset typed as a formula (`=height`, #4681) in an inch design keeps its size when
    /// pasted into a millimetre one: the inch is written after the expression, without the `=`.
    #[test]
    fn foreign_sketch_paste_keeps_the_unit_of_an_offset_typed_as_a_formula() {
        let mut source = Session::default();
        run(&mut source, "document.units", json!({"units":"in"}));
        run(&mut source, "parameters.add", json!({"name":"height","expression":"2","unit":""}));
        run(&mut source, "sketch.create", json!({"plane":"XY","offset":"=height","name":"Raised"}));
        run(&mut source, "sketch.line", json!({"points":[[0,0],[10,0]]}));
        run(&mut source, "sketch.finish", json!({}));
        run(&mut source, "timeline.copy", json!({"features":["Raised"]}));
        let mut target = Session { foreign_copy: source.foreign_copy.clone(), ..Default::default() };
        let id = run(&mut target, "timeline.paste", json!({"from_design":true}))["pasted"][0]["id"].as_u64().unwrap();
        assert!((target.model.state().sketch(id).unwrap().plane.origin.z - 50.8).abs() < 1e-9);
    }

    /// Where the 3D points placed by expressions are, in the order they were placed.
    fn placed_3d_points(s: &Session) -> Vec<[f64; 3]> {
        let state = s.model.state();
        let sketch = s.doc.features.iter().find(|f| f.name == "Path").unwrap().id;
        let sketch = &state.sketch(sketch).unwrap().sketch;
        sketch
            .wire_constraints
            .iter()
            .filter_map(|c| match &c.kind {
                solidcraft_sketch::WireConstraintKind::Fix { p, .. } => sketch.wire_point_at(p),
                _ => None,
            })
            .map(|at| [at.x, at.y, at.z])
            .collect()
    }

    #[test]
    fn three_d_points_placed_by_expressions_keep_their_place_in_another_unit() {
        // `a` has no unit and `b + 1` adds a plain number: both read in the design's unit.
        for (from, to, one) in [("in", "mm", 25.4), ("mm", "in", 1.0)] {
            let mut source = Session::default();
            run(&mut source, "document.units", json!({"units": from}));
            run(&mut source, "parameters.add", json!({"name":"a","expression":"2","unit":""}));
            run(&mut source, "parameters.add", json!({"name":"b","expression":format!("1 {from}"),"unit":from}));
            let part = run(&mut source, "component.create", json!({"name":"Part"}))["component"].as_u64().unwrap();
            run(&mut source, "sketch.create", json!({"plane":"XY","name":"Path"}));
            run(&mut source, "sketch.options", json!({"sketch_3d":true}));
            run(&mut source, "sketch.line3d", json!({"points":[["a",0,0],[0,"b + 1",5]]}));
            run(&mut source, "sketch.finish", json!({}));
            let want = vec![[2.0 * one, 0.0, 0.0], [0.0, 2.0 * one, 5.0]];
            let near = |s: &Session, how: &str| {
                let got = placed_3d_points(s);
                let same = got.len() == want.len() && got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9);
                assert!(same, "{how} from {from} to {to}: {got:?}, want {want:?}");
            };

            run(&mut source, "timeline.copy", json!({"features":["Path"]}));
            let mut target = Session { foreign_copy: source.foreign_copy.clone(), ..Default::default() };
            run(&mut target, "document.units", json!({"units": to}));
            run(&mut target, "timeline.paste", json!({"from_design":true}));
            near(&target, "sketch paste");

            let occurrence = source.doc.occurrence_of(part).unwrap().id;
            let copy = crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occurrence]]).unwrap();
            let mut target = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Default::default() };
            run(&mut target, "document.units", json!({"units": to}));
            run(&mut target, "component.paste_from_design", json!({}));
            near(&target, "component paste");

            run(&mut source, "document.units", json!({"units": to}));
            near(&source, "change of units");
        }
    }

    #[test]
    fn foreign_sketch_paste_copies_equation_parameters_but_not_the_local_variable() {
        let mut source = Session::default();
        run(&mut source, "parameters.add", json!({"name":"height","expression":"3 mm"}));
        run(&mut source, "sketch.create", json!({"plane":"XY","name":"Curve"}));
        run(&mut source, "sketch.equation_curve", json!({"x":"t","y":"height + t * t","start":-2,"end":2}));
        run(&mut source, "sketch.finish", json!({}));
        run(&mut source, "timeline.copy", json!({"features":["Curve"]}));
        let mut target = Session::default();
        run(&mut target, "parameters.add", json!({"name":"height","expression":"99 mm"}));
        target.foreign_copy = source.foreign_copy.clone();
        let id = run(&mut target, "timeline.paste", json!({"from_design":true}))["pasted"][0]["id"].as_u64().unwrap();
        let state = target.model.state();
        let sketch = &state.sketch(id).unwrap().sketch;
        let equation = &sketch.equations[0];
        assert_eq!(equation.x.as_deref(), Some("t"));
        assert_eq!(equation.y, "height_2 + t * t");
        let curve = sketch.curves.iter().find(|c| c.id == equation.curve).unwrap();
        for point in curve.kind.point_ids() {
            let p = sketch.points[point].pos;
            assert!((p.y - 3. - p.x * p.x).abs() < 1e-8, "{p:?}");
        }
        assert!(target.doc.param("t").is_none());
    }

    #[test]
    fn foreign_sketch_paste_copies_a_range_parameter_named_as_the_variable() {
        let mut source = Session::default();
        run(&mut source, "parameters.add", json!({"name":"t","expression":"2"}));
        run(&mut source, "sketch.create", json!({"plane":"XY","name":"Curve"}));
        run(&mut source, "sketch.equation_curve", json!({"x":"t","y":"t * t","start":0,"end":"t"}));
        run(&mut source, "sketch.finish", json!({}));
        run(&mut source, "timeline.copy", json!({"features":["Curve"]}));
        let mut target = Session::default();
        run(&mut target, "parameters.add", json!({"name":"t","expression":"9"}));
        target.foreign_copy = source.foreign_copy.clone();
        let id = run(&mut target, "timeline.paste", json!({"from_design":true}))["pasted"][0]["id"].as_u64().unwrap();
        let state = target.model.state();
        let equation = &state.sketch(id).unwrap().sketch.equations[0];
        assert_eq!((equation.x.as_deref(), equation.y.as_str(), equation.end.as_str()), (Some("t"), "t * t", "t_2"));
    }

    /// Features pasted into a component placed elsewhere (offset and turned) are carried into its
    /// frame: the pasted body sits where the original is in the world, in that component, and the
    /// pasted sketch is named after the original.
    #[test]
    fn features_pasted_into_a_component_placed_elsewhere_stay_where_they_were() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5, "body_name": "Block"}));
        let made = run(&mut s, "component.create", json!({"name": "A", "activate": false}));
        let (a, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        run(&mut s, "timeline.copy", json!({"features": ["S", "Extrude1"]}));
        let r = run(&mut s, "timeline.paste", json!({"component": a, "component_path": [at]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        assert_eq!(r["pasted"][0]["name"], "S (2)");
        let world = s.world_state().unwrap();
        let (original, copy) = (world.body("Block").unwrap().mesh().bounds(), world.body("Block (2)").unwrap().mesh().bounds());
        assert!(copy.min.dist(original.min) < 1e-6 && copy.max.dist(original.max) < 1e-6, "{original:?} vs {copy:?}");
        let state = s.model.state();
        assert_eq!(s.doc.model_body_component(state.body("Block (2)").unwrap()), a);
    }

    /// An exploded view shown while pasting is display only: once the design is shown assembled
    /// again, the copy is where the original is, as it is without the view.
    #[test]
    fn features_pasted_while_an_exploded_view_is_shown_stay_where_they_were() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5, "body_name": "Block"}));
        let made = run(&mut s, "component.create", json!({"name": "A", "activate": false}));
        let (a, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        // An exploded view needs two placements: B stays put.
        run(&mut s, "component.create", json!({"name": "B", "parent": 0, "activate": false}));
        let view = run(&mut s, "explode.create", json!({"moves": [{"occurrence": at, "translate": [0, 50, 0]}]}))["view"].as_u64().unwrap();
        run(&mut s, "explode.show", json!({"view": view}));
        run(&mut s, "timeline.copy", json!({"features": ["S", "Extrude1"]}));
        let r = run(&mut s, "timeline.paste", json!({"component": a, "component_path": [at]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        run(&mut s, "explode.show", json!({}));
        let world = s.world_state().unwrap();
        let (original, copy) = (world.body("Block").unwrap().mesh().bounds(), world.body("Block (2)").unwrap().mesh().bounds());
        assert!(copy.min.dist(original.min) < 1e-6 && copy.max.dist(original.max) < 1e-6, "{original:?} vs {copy:?}");
    }

    /// A sketch attached to a face of a body that isn't copied with it can't be carried into a
    /// component placed elsewhere: the paste is refused, saying to make its plane fixed first.
    #[test]
    fn a_face_attached_sketch_is_not_moved_into_a_component_placed_elsewhere() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 20]}, "name": "OnTop"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [6, 6]}));
        run(&mut s, "sketch.finish", json!({}));
        let made = run(&mut s, "component.create", json!({"name": "A", "activate": false}));
        let (a, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 0, 0]}));
        run(&mut s, "timeline.copy", json!({"features": ["OnTop"]}));
        let err = s.execute("timeline.paste", &json!({"component": a, "component_path": [at]})).unwrap_err().to_string();
        assert!(err.contains("fixed plane"), "{err}");
        assert!(s.doc.find_feature("OnTop (2)").is_none(), "nothing was pasted");
    }

    #[test]
    fn copy_paste_sketch_and_extrude() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "10 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 10}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5}));
        assert!((volume(&mut s) - 500.0).abs() < 1e-6);
        run(&mut s, "timeline.copy", json!({"features": ["S", "Extrude1"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [30, 0, 0]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], 2);
        assert!((volume(&mut s) - 1000.0).abs() < 1e-6);
        // The copy's dimensions are its own, still driven by the user parameter.
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
        assert!((volume(&mut s) - 2000.0).abs() < 1e-6);
        let pasted_extrude = r["pasted"][1]["name"].as_str().unwrap_or_default().to_string();
        let d = s.doc.find_feature(&pasted_extrude).and_then(|f| f.param_names.first().cloned()).unwrap_or_default();
        run(&mut s, "parameters.change", json!({"name": d, "expression": "10"}));
        assert!((volume(&mut s) - 3000.0).abs() < 1e-6, "only the copy got thicker");
        assert!(s.execute("timeline.paste", &json!({"translate": "x"})).is_err());
        let mut t = Session::default();
        assert!(t.execute("timeline.paste", &json!({})).is_err());
    }

    /// A pasted dimension or feature input that names a dimension of the copied features names the
    /// copy's own: changing or deleting the original leaves the copy as it was pasted.
    #[test]
    fn pasted_expressions_name_the_pasted_dimensions() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "p1", "b": "origin"}));
        let side = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 10}))["param"].as_str().unwrap().to_string();
        run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": format!("{side} / 2")}));
        run(&mut s, "sketch.finish", json!({}));
        let depth = run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": side, "name": "E"}))["feature"].as_u64().unwrap();
        let depth = s.doc.feature(depth).and_then(|f| f.param_names.first().cloned()).unwrap();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
        run(&mut s, "sketch.circle.center", json!({"center": [50, 50], "radius": 1}));
        run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "value": format!("{depth} / 5")}));
        // A pattern's count is an expression outside the feature's inputs.
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["c1"], "center": [50, 60], "count": format!("{depth} / (5 mm)")}));
        // Two offset rings share one offset parameter; each copy's follows the copy.
        run(&mut s, "sketch.offset", json!({"curves": ["c1"], "distance": format!("{depth} / 10"), "side": [50, 55], "instances": 2}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "timeline.copy", json!({"features": ["S", "E", "T"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [30, 0, 0]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let pasted: Vec<u64> = (0..3).map(|k| r["pasted"][k]["id"].as_u64().unwrap()).collect();
        let copy = |s: &Session| (sketch_area(s, pasted[0]), sketch_area(s, pasted[2]));
        let before = copy(&s);
        assert!((before.0 - 50.0).abs() < 1e-6, "{before:?}");
        let copied_volume = volume(&mut s) / 2.0;
        assert!((copied_volume - 500.0).abs() < 1e-6, "{copied_volume}");
        // The original grows; the copy keeps its 10 × 5 × 10 block and its circle.
        run(&mut s, "parameters.change", json!({"name": side, "expression": "20 mm"}));
        assert_eq!(copy(&s), before, "the copy's dimensions follow the copy");
        assert!((volume(&mut s) - (20.0 * 10.0 * 20.0 + 500.0)).abs() < 1e-6, "the copy's depth follows the copy");
        for id in &pasted {
            let f = s.doc.feature(*id).unwrap();
            let mut exprs: Vec<String> = f.kind.expressions().into_iter().map(|e| e.to_string()).collect();
            if let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &f.kind {
                exprs.extend(sketch.dimension_params().into_iter().filter_map(|n| s.doc.param(n).map(|p| p.expr.clone())));
            }
            let named: Vec<String> = exprs.iter().flat_map(|e| solidcraft_doc::expr::references(e)).collect();
            assert!(!named.contains(&side) && !named.contains(&depth), "{}: {named:?}", f.name);
        }
    }

    #[test]
    fn paste_at_a_marker_inside_a_timeline_folder_joins_the_folder() {
        let mut s = Session::default();
        for (name, body, x) in [("First", "FirstBody", 0), ("Second", "SecondBody", 20), ("Source", "SourceBody", 40)] {
            run(
                &mut s,
                "solid.box",
                json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new_body", "name": name, "body_name": body}),
            );
        }
        let made = run(&mut s, "timeline.group", json!({"name": "Pair", "features": ["First", "Second"]}));
        let group = solidcraft_doc::ids::ObjectId::from_json(&made["group"]).unwrap();
        run(&mut s, "timeline.copy", json!({"features": ["Source"]}));
        run(&mut s, "timeline.roll_to", json!({"position": 1}));

        let pasted = run(&mut s, "timeline.paste", json!({}))["pasted"][0]["id"].as_u64().unwrap();
        let folder = s.doc.timeline_groups.iter().find(|folder| folder.id == group).unwrap();
        let first = s.doc.find_feature("First").unwrap().id;
        let second = s.doc.find_feature("Second").unwrap().id;
        assert_eq!(folder.features, vec![first, pasted, second]);
        assert!(solidcraft_doc::Document::from_json(&s.doc.to_json()).is_ok(), "pasting inside a folder must leave a reopenable design");
    }

    /// A STEP file of three boxes at x = 0, 30 and 60. With `shared` the three solids carry one
    /// label (`X`), as the parts of many assembly files do; otherwise each has its own.
    fn three_box_step(tag: &str, shared: bool) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("solidcraft-paste-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        for (i, label) in ["Aa", "Bb", "Cc"].iter().enumerate() {
            let corner = [30.0 * i as f64, 0.0, 0.0];
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new_body", "body_name": label}));
        }
        let path = dir.join("Three.step");
        run(&mut s, "file.export", json!({"path": path.to_string_lossy()}));
        if shared {
            let mut text = std::fs::read_to_string(&path).unwrap();
            for label in ["Aa", "Bb", "Cc"] {
                assert!(text.contains(&format!("MANIFOLD_SOLID_BREP('{label}'")), "the file names its solids: {label}");
                text = text.replace(&format!("MANIFOLD_SOLID_BREP('{label}'"), "MANIFOLD_SOLID_BREP('X'");
            }
            std::fs::write(&path, text).unwrap();
        }
        path
    }

    /// An OBJ file of three 10 mm cubes at x = 0, 30 and 60, every object called `X`.
    fn three_cube_obj(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("solidcraft-paste-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let corners = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]];
        let faces =
            [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [3, 7, 6], [3, 6, 2], [0, 4, 7], [0, 7, 3], [1, 2, 6], [1, 6, 5]];
        let mut text = String::new();
        for i in 0..3 {
            text += "o X\n";
            for c in corners {
                text += &format!("v {} {} {}\n", 30 * i + 10 * c[0], 10 * c[1], 10 * c[2]);
            }
            for f in faces {
                text += &format!("f {} {} {}\n", 8 * i + f[0] + 1, 8 * i + f[1] + 1, 8 * i + f[2] + 1);
            }
        }
        let path = dir.join("Three.obj");
        std::fs::write(&path, text).unwrap();
        path
    }

    fn body_names(s: &Session) -> Vec<String> {
        s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
    }

    /// Where every body is: the lowest corner of its bounding box, rounded, in model order.
    fn corners(s: &mut Session) -> Vec<Vec<f64>> {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().cloned().unwrap_or_default();
        bodies
            .iter()
            .map(|b| b["bbox"]["min"].as_array().map(|a| a.iter().filter_map(|v| v.as_f64().map(f64::round)).collect()).unwrap_or_default())
            .collect()
    }

    /// Lifts the first of the three bodies of the import by 20 and the second by 50 (two features),
    /// copies the import with both and pastes them: the copies must be lifted, the originals once.
    fn paste_import_with_two_lifts(s: &mut Session, import: &Value, bodies: [&str; 3]) {
        run(s, "solid.move", json!({"bodies": [bodies[0]], "translate": [0, 0, 20], "name": "Lift first"}));
        run(s, "solid.move", json!({"bodies": [bodies[1]], "translate": [0, 0, 50], "name": "Lift second"}));
        run(s, "timeline.copy", json!({"features": [import, "Lift first", "Lift second"]}));
        let r = run(s, "timeline.paste", json!({}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
    }

    const LIFTED: [[f64; 3]; 3] = [[0.0, 0.0, 20.0], [30.0, 0.0, 50.0], [60.0, 0.0, 0.0]];

    /// An imported plate 20 x 10 x 4, joined with its mirror image across YZ into a block 40 long,
    /// and a 1 mm round of the mirrored half's top end edge, copied together and pasted 50 along y:
    /// the copy rounds its own mirrored half's edge, named after the copied Import and Mirror
    /// (`F3:face:0|F3:face:4@F4.1`). It found it by its point alone, and found no edge there. Each
    /// block, by hand: 40 · 10 · 4 − (1 − π/4) · 1² · 10 = 1600 − 2.146018366 = 1597.853981634.
    #[test]
    fn a_round_on_the_mirror_image_of_an_import_is_pasted_with_them() {
        let dir = std::env::temp_dir().join(format!("solidcraft-paste-mirrored-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Plate.step");
        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"length": 20, "width": 10, "height": 4, "body_name": "Plate"}));
        run(&mut source, "file.export", json!({"path": path.to_string_lossy()}));
        let mut s = Session::default();
        let import = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}))["feature"].clone();
        run(&mut s, "component.activate", json!({"component": "Plate"}));
        run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ", "combine": true, "name": "Mirror"}));
        run(&mut s, "solid.fillet", json!({"edges": [[-20, 5, 4]], "radius": 1, "name": "Round"}));
        run(&mut s, "timeline.copy", json!({"features": [import, "Mirror", "Round"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [0, 50, 0]}));
        assert_eq!(r["errors"], json!([]), "{r}");
        for body in ["Plate", "Plate (2)"] {
            let got = measures(&mut s, body)["volume_mm3"].as_f64().unwrap_or(f64::NAN);
            assert!((got - 1_597.853_981_634).abs() < 1e-6, "{body}: {got}, not 1597.853981634");
        }
    }

    /// An import has no point or plane for `translate` to move, and the reply says so (#44028). Without `translate`, or with a zero one, it says nothing.
    #[test]
    fn a_translated_paste_of_an_import_says_it_was_not_moved() {
        let path = three_box_step("notice", false);
        let mut s = Session::default();
        let import = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}))["feature"].clone();
        run(&mut s, "timeline.copy", json!({"features": [import]}));
        for p in [json!({}), json!({"translate": [0, 0, 0]})] {
            let r = run(&mut s, "timeline.paste", p);
            assert_eq!(r["notices"], json!([]), "{r}");
        }
        let r = run(&mut s, "timeline.paste", json!({"translate": [0, 50, 0]}));
        let notices = r["notices"].as_array().unwrap();
        assert_eq!(notices.len(), 1, "{r}");
        let notice = notices[0].as_str().unwrap();
        let copy = r["pasted"][0]["name"].as_str().unwrap();
        let original = r["pasted"][0]["from"].as_str().unwrap();
        assert!(notice.starts_with("`translate` doesn't move an import"), "{notice}");
        assert!(notice.contains(&format!("applied to {copy}, the copy of {original}")) && notice.ends_with("with Move"), "{notice}");
    }

    /// A control: three solids with labels of their own. The pasted features act on the pasted bodies.
    #[test]
    fn pasting_an_import_moves_the_copies_of_the_bodies_its_features_named() {
        let path = three_box_step("distinct", false);
        let mut s = Session::default();
        let import = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}))["feature"].clone();
        assert_eq!(body_names(&s), ["Aa", "Bb", "Cc"]);
        paste_import_with_two_lifts(&mut s, &import, ["Aa", "Bb", "Cc"]);
        assert_eq!(body_names(&s), ["Aa", "Bb", "Cc", "Aa (2)", "Bb (2)", "Cc (2)"]);
        let at: Vec<Vec<f64>> = LIFTED.iter().chain(&LIFTED).map(|c| c.to_vec()).collect();
        assert_eq!(corners(&mut s), at);
    }

    /// Solids of a STEP file that share one label are built as `X`, `X (2)`, `X (3)`, and the features
    /// made on them name them so. The pasted features act on the copies of those bodies, each on its
    /// own: `X (2)` is not left on the original, and `X` does not go to the last copy.
    #[test]
    fn pasting_an_import_with_one_label_on_all_solids_moves_the_copy_of_each_body() {
        let path = three_box_step("shared", true);
        let mut s = Session::default();
        let import = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}))["feature"].clone();
        assert_eq!(body_names(&s), ["X", "X (2)", "X (3)"]);
        paste_import_with_two_lifts(&mut s, &import, ["X", "X (2)", "X (3)"]);
        let names = body_names(&s);
        assert_eq!(names.len(), 6, "{names:?}");
        let at: Vec<Vec<f64>> = LIFTED.iter().chain(&LIFTED).map(|c| c.to_vec()).collect();
        assert_eq!(corners(&mut s), at, "{names:?}");
        // The copies keep their names and their places when the design is saved and opened again.
        let design = path.with_file_name("Three.solidcraft");
        run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
        let mut r = Session::default();
        run(&mut r, "doc.open", json!({"path": design.to_string_lossy()}));
        assert_eq!(body_names(&r), names);
        assert_eq!(corners(&mut r), at);
    }

    /// The same for the objects of an OBJ file (3MF and STL files give the same kind of import).
    #[test]
    fn pasting_a_mesh_import_with_one_label_on_all_objects_moves_the_copy_of_each_body() {
        let path = three_cube_obj("shared-obj");
        let mut s = Session::default();
        let import = run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}))["feature"].clone();
        assert_eq!(body_names(&s), ["X", "X (2)", "X (3)"]);
        paste_import_with_two_lifts(&mut s, &import, ["X", "X (2)", "X (3)"]);
        let at: Vec<Vec<f64>> = LIFTED.iter().chain(&LIFTED).map(|c| c.to_vec()).collect();
        assert_eq!(corners(&mut s), at, "{:?}", body_names(&s));
    }

    /// No shared label is needed: a second import of the same file builds `Aa (2)`, `Bb (2)`, `Cc (2)`
    /// from the labels `Aa`, `Bb`, `Cc`, and the features made on those bodies name them so.
    #[test]
    fn pasting_a_second_import_of_a_file_moves_the_copies_of_its_bodies() {
        let path = three_box_step("twice", false);
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let second = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}))["feature"].clone();
        assert_eq!(body_names(&s), ["Aa", "Bb", "Cc", "Aa (2)", "Bb (2)", "Cc (2)"]);
        paste_import_with_two_lifts(&mut s, &second, ["Aa (2)", "Bb (2)", "Cc (2)"]);
        // Each import is a component of its own (#1386), shown after the pasted copies: the first
        // import's bodies stay where they were, the second's and their copies are lifted.
        let plain = [[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [60.0, 0.0, 0.0]];
        let at: Vec<Vec<f64>> = LIFTED.iter().chain(&plain).chain(&LIFTED).map(|c| c.to_vec()).collect();
        assert_eq!(corners(&mut s), at, "{:?}", body_names(&s));
        let m = run(&mut s, "inspect.measure", json!({}));
        let names: Vec<&str> = m["bodies"].as_array().unwrap().iter().filter_map(|b| b["name"].as_str()).collect();
        assert_eq!(names, ["Aa (2)(2)", "Bb (2)(2)", "Cc (2)(2)", "Aa", "Bb", "Cc", "Aa (2)", "Bb (2)", "Cc (2)"]);
    }

    /// A cylinder Emboss finds its face by the persistent name it recorded when it was made. The
    /// pasted Emboss keeps that name, moved onto the pasted cylinder, so the copy gets its own
    /// badge, with or without a translate (#1035).
    #[test]
    fn pasted_cylinder_emboss_badges_the_pasted_cylinder() {
        for translate in [Some(json!([50, 0, 0])), None] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"radius": "10 mm", "height": "20 mm", "body_name": "Sleeve", "name": "Tube"}));
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Badge"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, 5], "p1": [2, 10]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.emboss", json!({"sketch": "Badge", "face": [0, 10, 7.5], "depth": 1, "targets": ["Sleeve"], "name": "Mark"}));
            let one = volume(&mut s);
            let plain = std::f64::consts::PI * 100.0 * 20.0;
            assert!(one > plain + 1.0, "the badge adds material: {one}");
            run(&mut s, "timeline.copy", json!({"features": ["Tube", "Badge", "Mark"]}));
            let p = translate.clone().map_or(json!({}), |t| json!({"translate": t}));
            let r = run(&mut s, "timeline.paste", p);
            assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{translate:?}: {r}");
            let mark = s.doc.find_feature(r["pasted"][2]["name"].as_str().unwrap_or_default()).cloned().unwrap();
            let tube = r["pasted"][0]["id"].as_u64().unwrap();
            assert!(mark.face_names.first().is_some_and(|n| n.starts_with(&format!("F{tube}:"))), "{:?}", mark.face_names);
            assert!((volume(&mut s) - 2.0 * one).abs() < 1e-6, "{translate:?}: both cylinders carry a badge");
            if translate.is_some() {
                let m = run(&mut s, "inspect.measure", json!({"bodies": ["Sleeve (2)"]}));
                let body = &m["bodies"][0];
                let x = body["center_of_mass"][0].as_f64().unwrap_or(f64::NAN);
                let y = body["bbox"]["max"][1].as_f64().unwrap_or(f64::NAN);
                assert!((x - 50.0).abs() < 1e-3 && (y - 11.0).abs() < 1e-6, "the copy's badge sits on the moved cylinder: {m}");
            }
        }
    }

    #[test]
    fn pasted_fillet_rounds_the_copied_body_it_names() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "operation": "new", "body_name": "Block", "name": "Block"}));
        run(&mut s, "solid.fillet", json!({"body": "Block", "radius": 2, "edges": [[20, 0, 10], [20, 20, 10]], "name": "Round"}));
        let one = volume(&mut s);
        assert!(one < 8000.0 - 1.0, "the fillet removes material: {one}");
        run(&mut s, "timeline.copy", json!({"features": ["S", "Block", "Round"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [0, 40, 0]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let round = r["pasted"][2]["name"].as_str().unwrap_or_default().to_string();
        let def = run(&mut s, "timeline.inspect", json!({"feature": round}));
        assert_eq!(def["definition"]["body"], "Block (2)", "{def}");
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 2, "{m}");
        assert!((volume(&mut s) - 2.0 * one).abs() < 1e-6, "both blocks are rounded: {m}");
    }

    /// One body's measures (bounding box, volume).
    fn measures(s: &mut Session, body: &str) -> serde_json::Value {
        run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0].clone()
    }

    /// The part of #43004: a plate 50 x 10 x 2 (`Plate`) and ribs 5 x 10 x 10 on it at x = `p` and
    /// `p` + 10 (`Rib1`, `Rib2`), `p` = 20, all of body `Part`, and `change` made on the first rib.
    fn ribbed_plate(change: &Value) -> Session {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "p", "expression": "20 mm"}));
        run(&mut s, "solid.box", json!({"length": 50, "width": 10, "height": 2, "name": "Plate", "body_name": "Part"}));
        for (name, x) in [("Rib1", "p"), ("Rib2", "p + 10 mm")] {
            let rib = json!({"length": 5, "width": 10, "height": 10, "corner": [x, 0, 2], "operation": "join", "targets": ["Part"], "name": name});
            run(&mut s, "solid.box", rib);
        }
        run(&mut s, change["command"].as_str().unwrap(), change["params"].clone());
        s
    }

    /// Where the centre of mass of `body` is along x.
    fn mass_x(s: &mut Session, body: &str) -> f64 {
        measures(s, body)["center_of_mass"][0].as_f64().unwrap_or(f64::NAN)
    }

    /// #43004: features pasted with the body their face or edge is on follow that face or edge of the
    /// copy when a parameter moves the faces, as their originals do; also when the parameter changed
    /// before the copy, so that the copied picks lie where the faces were. They found it by its
    /// point alone, and took whichever face was there then: the second rib's. The x of the centres
    /// of mass by hand, from the plate's 1000 mm³ at x 25 and each rib's 500 at its middle:
    /// - Offset Face of the first rib's side by 2 makes it 7 thick: (25000 + 700 (p + 3.5) +
    ///   500 (p + 12.5)) / 2200, 57700 / 2200 = 26.227272727 at p = 20 and 45700 / 2200 =
    ///   20.772727273 at p = 10 (21.6818 with the second rib thickened instead);
    /// - a 2 mm round of the first rib's top outer edge takes (1 − π/4) · 2² · 10 = 8.5841 mm³ off,
    ///   whose middle is 2 (5/6 − π/4) / (1 − π/4) = 0.4467 inside the edge along x: (25000 +
    ///   500 (p + 2.5) + 500 (p + 12.5) − 8.5841 (p + 5 − 0.4467)) / 1991.4159, 26.257313844 at
    ///   p = 20 and 21.278866533 at p = 10 (21.2358 with the second rib rounded instead).
    #[test]
    fn features_pasted_with_their_body_follow_its_faces_when_a_parameter_moves_them() {
        // The x of the centres of mass at p = 20 and at p = 10, from the closed forms above.
        let changes: [(Value, [f64; 2]); 2] = [
            (
                json!({"command": "solid.offset_face", "params": {"faces": [[25, 5, 8]], "distance": 2, "name": "Change"}}),
                [26.227_272_727, 20.772_727_273],
            ),
            (json!({"command": "solid.fillet", "params": {"edges": [[25, 5, 12]], "radius": 2, "name": "Change"}}), [26.257_313_844, 21.278_866_533]),
        ];
        for (change, [at_20, at_10]) in changes {
            for before in [false, true] {
                let what = format!("{}, p changed before the copy: {before}", change["command"]);
                let mut s = ribbed_plate(&change);
                if before {
                    run(&mut s, "parameters.change", json!({"name": "p", "expression": "10 mm"}));
                }
                run(&mut s, "timeline.copy", json!({"features": ["Plate", "Rib1", "Rib2", "Change"]}));
                let r = run(&mut s, "timeline.paste", json!({"translate": [0, 50, 0]}));
                assert_eq!(r["errors"], json!([]), "{what}: {r}");
                if !before {
                    let got = mass_x(&mut s, "Part (2)");
                    assert!((got - at_20).abs() < 1e-6, "{what}: {got}, not {at_20}");
                    run(&mut s, "parameters.change", json!({"name": "p", "expression": "10 mm"}));
                }
                let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
                for (when, s) in [("pasted", &mut s), ("saved and opened again", &mut reopened)] {
                    for body in ["Part", "Part (2)"] {
                        let got = mass_x(s, body);
                        assert!((got - at_10).abs() < 1e-6, "{what}, {when}: {body} at {got}, not {at_10}");
                    }
                }
            }
        }
    }

    /// Past the naming limit, 400 bodies deep, the faces of a body whose last feature gives no
    /// history are named by their numbers (`Part:face:6`). Pasted with the features that made the
    /// body, a pick of such a face follows the copy's face, as one named by history does (#43004).
    /// 400 small boxes, then the part, a 4 x 4 x 0.5 badge embossed on the plate at x 46 (an Emboss
    /// gives no history) and the Offset Face of the first rib's side. At p = 10, by hand:
    /// (25000 + 700 · 13.5 + 500 · 22.5 + 8 · 46) / 2208 = 46068 / 2208 = 20.864130435
    /// (48068 / 2208 = 21.769927536 with the second rib thickened instead).
    #[test]
    fn a_face_picked_by_its_number_follows_the_pasted_body() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "p", "expression": "20 mm"}));
        for i in 0..400 {
            let fill = json!({"length": 1, "width": 1, "height": 1, "corner": [1000 + 3 * i, 0, 0], "body_name": format!("Fill{i}")});
            run(&mut s, "solid.box", fill);
        }
        run(&mut s, "solid.box", json!({"length": 50, "width": 10, "height": 2, "name": "Plate", "body_name": "Part"}));
        for (name, x) in [("Rib1", "p"), ("Rib2", "p + 10 mm")] {
            let rib = json!({"length": 5, "width": 10, "height": 10, "corner": [x, 0, 2], "operation": "join", "targets": ["Part"], "name": name});
            run(&mut s, "solid.box", rib);
        }
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Mark"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [44, 3], "p1": [48, 7]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.emboss", json!({"sketch": "Mark", "face": [46, 5, 2], "depth": 0.5, "targets": ["Part"], "name": "Badge"}));
        run(&mut s, "solid.offset_face", json!({"faces": [[25, 5, 8]], "distance": 2, "name": "Change"}));
        let picked = s.doc.find_feature("Change").unwrap().face_names.clone();
        assert!(!picked.is_empty() && picked.iter().all(|n| n.starts_with("Part:face:")), "{picked:?}");
        run(&mut s, "timeline.copy", json!({"features": ["Plate", "Rib1", "Rib2", "Mark", "Badge", "Change"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [0, 50, 0]}));
        assert_eq!(r["errors"], json!([]), "{r}");
        let copy = s.doc.find_feature(r["pasted"][5]["name"].as_str().unwrap()).unwrap();
        assert!(!copy.face_names.is_empty() && copy.face_names.iter().all(|n| n.starts_with("Part (2):face:")), "{:?}", copy.face_names);
        run(&mut s, "parameters.change", json!({"name": "p", "expression": "10 mm"}));
        for body in ["Part", "Part (2)"] {
            let got = mass_x(&mut s, body);
            assert!((got - 20.864_130_435).abs() < 1e-6, "{body} at {got}, not 20.864130435");
        }
    }

    /// `s` as an older build saved it: its features count the pieces of a face in the kernel's order, and
    /// those of a body by their least face name or, `by_shell`, in the kernel's order too.
    fn as_older(s: &Session, by_shell: bool) -> Session {
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        for f in &mut doc.features {
            (f.kernel_piece_order, f.least_face_piece_order, f.shell_piece_order) = (true, true, by_shell);
            f.name_kept_by = None;
        }
        Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap())
    }

    /// Everything in `s`, pasted 200 along y with nothing failing.
    fn paste_all_aside(s: &mut Session) {
        let names: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
        run(s, "timeline.copy", json!({"features": names}));
        let r = run(s, "timeline.paste", json!({"translate": [0, 200, 0]}));
        assert_eq!(r["errors"], json!([]), "{r}");
    }

    /// The bodies of `s` past `from` along y and before `from` + 100, as volume and centre with `from`
    /// taken off y, in order.
    fn bodies_past(s: &mut Session, from: f64) -> Vec<[f64; 4]> {
        let all = run(s, "inspect.measure", json!({}))["bodies"].as_array().cloned().unwrap_or_default();
        let number = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
        let mut out: Vec<[f64; 4]> = all
            .iter()
            .map(|b| (number(&b["volume_mm3"]), &b["center_of_mass"]))
            .map(|(volume, c)| [volume, number(&c[0]), number(&c[1]) - from, number(&c[2])])
            .filter(|b| (-50.0..50.0).contains(&b[2]))
            .collect();
        out.sort_by(|a, b| a[0].total_cmp(&b[0]));
        out
    }

    /// Whether `got` is `want` to a millionth.
    fn alike(got: &[[f64; 4]], want: &[[f64; 4]]) -> bool {
        got.len() == want.len() && got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6)
    }

    /// A disc of radius 20 whose top a groove along x splits into two pieces of one name, told apart by
    /// their number alone, and an Offset Face of the piece at y > 0. An older design counts them the
    /// other way round (`#1`, by place `#2`); its copy counts them as it does, or it offsets the
    /// piece at y < 0 (#43004).
    #[test]
    fn an_older_designs_copy_counts_the_pieces_of_a_face_as_the_original_does() {
        for older in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "body_name": "Disc"}));
            let groove = json!({"axis": [1, 0, 0], "base": [-25, 0, 10], "radius": 3, "height": 60, "operation": "cut"});
            run(&mut s, "solid.cylinder", groove);
            if older {
                s = as_older(&s, false);
            }
            run(&mut s, "solid.offset_face", json!({"faces": [[0, 11, 10]], "distance": 1, "name": "Raise"}));
            let named = s.doc.find_feature("Raise").unwrap().face_names.clone();
            assert!(named[0].ends_with(if older { "#1" } else { "#2" }), "the two counts differ here: {named:?}");
            paste_all_aside(&mut s);
            let (original, copy) = (bodies_past(&mut s, 0.0), bodies_past(&mut s, 200.0));
            assert!(original.len() == 1 && original[0][2] > 0.4, "{original:?}");
            assert!(alike(&copy, &original), "older {older}: {copy:?}, not {original:?}");
        }
    }

    /// A bar 100 x 10 x 10 cut into pieces 20, 35 and 30 long, middles at x 10, 42.5 and 85, one of
    /// which is moved up by 50. An older design gives the pieces their names in another order than one
    /// made now; its copy gives them in the same, or it moves another piece than the original.
    #[test]
    fn an_older_designs_copy_names_the_pieces_of_a_body_as_the_original_does() {
        let mut bar = Session::default();
        run(&mut bar, "solid.box", json!({"length": 100, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Bar"}));
        run(&mut bar, "sketch.create", json!({"plane": "XY", "name": "Slots"}));
        for [from, to] in [[20, 25], [60, 70]] {
            run(&mut bar, "sketch.rectangle.two_point", json!({"p0": [from, -5], "p1": [to, 15]}));
        }
        run(&mut bar, "sketch.finish", json!({}));
        run(&mut bar, "solid.extrude", json!({"sketch": "Slots", "profiles": "all", "distance": 10, "operation": "cut"}));
        let middles =
            |s: &mut Session| ["Bar", "Bar (1)", "Bar (2)"].map(|b| measures(s, b)["center_of_mass"][0].as_f64().unwrap_or(f64::NAN).round());
        let now = middles(&mut bar);
        for by_shell in [false, true] {
            let mut old = as_older(&bar, by_shell);
            let order = middles(&mut old);
            assert_ne!(order, now, "the two orders differ here, by shell {by_shell}");
            for (name, middle) in ["Bar", "Bar (1)", "Bar (2)"].into_iter().zip(order) {
                let mut s = as_older(&bar, by_shell);
                run(&mut s, "solid.move", json!({"bodies": [name], "translate": [0, 0, 50]}));
                paste_all_aside(&mut s);
                let up = |x: f64| if (x - middle).abs() < 1.0 { 55.0 } else { 5.0 };
                let want = [[2000.0, 10.0, 5.0, up(10.0)], [3000.0, 85.0, 5.0, up(85.0)], [3500.0, 42.5, 5.0, up(42.5)]];
                for from in [0.0, 200.0] {
                    let got = bodies_past(&mut s, from);
                    assert!(alike(&got, &want), "{name} by shell {by_shell}, from {from}: {got:?}, not {want:?}");
                }
            }
        }
    }

    /// The same bar with six features in front of it is `F8` and its cut `F10`, which sorts first as
    /// text, where on the copy (`F13`, `F15`) the bar does. By the least face name the copy would then
    /// order the pieces another way than the original: it orders them as in a design made now, which
    /// here is the original's order.
    #[test]
    fn a_copy_whose_numbers_sort_another_way_keeps_the_pieces_of_the_original() {
        let mut bar = Session::default();
        for i in 0..6 {
            run(&mut bar, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [300 + 10 * i, 0, 0], "body_name": format!("Peg{i}")}));
        }
        run(&mut bar, "sketch.create", json!({"plane": "XY", "name": "Section"}));
        run(&mut bar, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 10]}));
        run(&mut bar, "sketch.finish", json!({}));
        run(&mut bar, "solid.extrude", json!({"sketch": "Section", "profiles": "all", "distance": 10, "body_name": "Bar", "name": "Long"}));
        run(&mut bar, "sketch.create", json!({"plane": "XY", "name": "Slots"}));
        for [from, to] in [[20, 25], [60, 70]] {
            run(&mut bar, "sketch.rectangle.two_point", json!({"p0": [from, -5], "p1": [to, 15]}));
        }
        run(&mut bar, "sketch.finish", json!({}));
        run(&mut bar, "solid.extrude", json!({"sketch": "Slots", "profiles": "all", "distance": 10, "operation": "cut", "name": "Cut"}));
        assert_eq!(["Long", "Cut"].map(|n| bar.doc.find_feature(n).unwrap().id), [8, 10]);
        for name in ["Bar", "Bar (1)", "Bar (2)"] {
            let mut s = as_older(&bar, false);
            let middle = measures(&mut s, name)["center_of_mass"][0].as_f64().unwrap_or(f64::NAN);
            run(&mut s, "solid.move", json!({"bodies": [name], "translate": [0, 0, 50], "name": "Up"}));
            run(&mut s, "timeline.copy", json!({"features": ["Section", "Long", "Slots", "Cut", "Up"]}));
            let r = run(&mut s, "timeline.paste", json!({"translate": [0, 200, 0]}));
            assert_eq!(r["errors"], json!([]), "{r}");
            let up = |x: f64| if (x - middle).abs() < 1.0 { 55.0 } else { 5.0 };
            let want = [[2000.0, 10.0, 5.0, up(10.0)], [3000.0, 85.0, 5.0, up(85.0)], [3500.0, 42.5, 5.0, up(42.5)]];
            for from in [0.0, 200.0] {
                let got: Vec<_> = bodies_past(&mut s, from).into_iter().filter(|b| b[1] < 200.0).collect();
                assert!(alike(&got, &want), "{name}, from {from}: {got:?}, not {want:?}");
            }
        }
    }

    /// An older design's order of the pieces is the copy's only where the copy makes all of them, the
    /// one that keeps the body's name too. A bar with a boss on its middle is cut in three: with the
    /// boss, the copy's cut and split keep the order; without the boss, or without the bar, the
    /// pieces have other faces than the original's, and are ordered as in a design made now.
    #[test]
    fn an_older_designs_order_of_pieces_is_copied_only_with_all_that_made_them() {
        for by_split in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 100, "width": 10, "height": 10, "body_name": "Bar", "name": "Long"}));
            let boss = json!({"length": 4, "width": 4, "height": 4, "corner": [40, 3, 10], "operation": "join", "name": "Boss"});
            run(&mut s, "solid.box", boss);
            if by_split {
                let plane = json!({"origin": [60, 0, 0], "normal": [1, 0, 0]});
                run(&mut s, "solid.split_body", json!({"body": "Bar", "plane": plane, "name": "Cut"}));
            } else {
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slots"}));
                for [from, to] in [[20, 25], [60, 70]] {
                    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [from, -5], "p1": [to, 15]}));
                }
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"sketch": "Slots", "profiles": "all", "distance": 20, "operation": "cut", "name": "Cut"}));
            }
            assert_eq!(s.model.state().bodies.len(), if by_split { 2 } else { 3 });
            for (with, kept) in [(&["Long", "Boss"][..], true), (&["Long"], false), (&["Boss"], false), (&[], false)] {
                let mut s = as_older(&s, true);
                let slots = (!by_split).then_some("Slots");
                let names: Vec<&str> = with.iter().copied().chain(slots).chain(["Cut"]).collect();
                run(&mut s, "timeline.copy", json!({"features": names}));
                let r = run(&mut s, "timeline.paste", json!({"translate": [3, 0, 0]}));
                let id = r["pasted"].as_array().unwrap().iter().find(|p| p["from"] == "Cut").unwrap()["id"].as_u64().unwrap();
                let copy = s.doc.feature(id).unwrap();
                assert!(copy.kernel_piece_order);
                assert_eq!(copy.shell_piece_order, kept, "split {by_split}, copied {names:?}");
                assert!(kept || !copy.least_face_piece_order, "split {by_split}, copied {names:?}");
            }
        }
    }

    /// Pasted in place, a box 40 x 20 x 5 with a boss (radius 4, 6 high) joins the original, and the
    /// edges its two copied 0.5 mm Fillets name are edges of the original's box: the copy's own box
    /// has none left. Both Fillets find theirs by its point. By hand: 40 · 20 · 5 + π · 4² · 6 −
    /// 2 · (1 − π/4) · 0.5² · 40 = 4000 + 301.592894745 − 4.292036732 = 4297.300858013.
    #[test]
    fn fillets_pasted_in_place_with_a_body_that_joins_the_original_round_their_edges() {
        for older in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Part"}));
            run(&mut s, "solid.cylinder", json!({"base": [10, 10, 5], "radius": 4, "height": 6, "operation": "join"}));
            if older {
                s = as_older(&s, true);
            }
            run(&mut s, "solid.fillet", json!({"edges": [[18, 0, 5]], "radius": 0.5, "name": "Front"}));
            run(&mut s, "solid.fillet", json!({"edges": [[18, 20, 5]], "radius": 0.5, "name": "Back"}));
            assert!((volume(&mut s) - 4_297.300_858_013).abs() < 1e-6);
            let names: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
            run(&mut s, "timeline.copy", json!({"features": names}));
            let r = run(&mut s, "timeline.paste", json!({}));
            assert_eq!(r["errors"], json!([]), "older {older}: {r}");
            let got = volume(&mut s);
            assert!((got - 4_297.300_858_013).abs() < 1e-6, "older {older}: {got}, not 4297.300858013");
        }
    }

    /// An inserted design's faces are named after those of its own file. Copied with an Offset Face and
    /// a Fillet, and pasted, the copy's faces have the same names, so both find theirs: each copy is
    /// 41 x 20 x 5 less a 0.5 mm round of its 41 mm edge, 4100 − (1 − π/4) · 0.5² · 41 = 4097.800331175.
    #[test]
    fn features_on_an_inserted_design_are_pasted_with_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-paste-inserted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Part.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Part"}));
        run(&mut part, "file.save_as", json!({"path": path}));
        for older in [false, true] {
            let mut s = Session::default();
            run(&mut s, "component.insert_design", json!({"path": path}));
            if older {
                s = as_older(&s, true);
            }
            run(&mut s, "solid.offset_face", json!({"faces": [[40, 10, 2.5]], "distance": 1, "name": "Longer"}));
            run(&mut s, "solid.fillet", json!({"edges": [[18, 0, 5]], "radius": 0.5, "name": "Round"}));
            assert!(!s.doc.find_feature("Round").unwrap().edge_names[0].is_empty());
            let names: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
            run(&mut s, "timeline.copy", json!({"features": names}));
            let r = run(&mut s, "timeline.paste", json!({}));
            assert_eq!(r["errors"], json!([]), "older {older}: {r}");
            let all = run(&mut s, "inspect.measure", json!({}))["bodies"].as_array().cloned().unwrap();
            assert_eq!(all.len(), 2, "older {older}: {all:?}");
            for body in &all {
                let got = body["volume_mm3"].as_f64().unwrap_or(f64::NAN);
                assert!((got - 4_097.800_331_175).abs() < 1e-6, "older {older}: {got}, not 4097.800331175");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A feature pasted with no body, or with a body something it leaves behind made or changed,
    /// keeps no face or edge names: the copy picks where the paste puts its points, as before #43004.
    /// An Offset Face of the first rib's side pasted alone 10 along x offsets the second rib's side,
    /// which makes both ribs 7 thick: (25000 + 700 · 23.5 + 700 · 33.5) / 2400 = 64900 / 2400 =
    /// 27.041666667. A round of the first rib's top outer edge pasted with the ribs but not the
    /// plate, 12 lower, rounds the edge where the moved pick lands: where the lower first rib meets
    /// the plate's underside, which it fills as much as the other round takes off, 2000 + 1000 mm³
    /// in all. The top edge's name finds no edge on the lower rib, whose top is against the plate.
    #[test]
    fn a_feature_pasted_without_the_body_it_picks_finds_its_picks_by_their_points() {
        let offset = json!({"command": "solid.offset_face", "params": {"faces": [[25, 5, 8]], "distance": 2, "name": "Change"}});
        let mut s = ribbed_plate(&offset);
        run(&mut s, "timeline.copy", json!({"features": ["Change"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [10, 0, 0]}));
        assert_eq!(r["errors"], json!([]), "{r}");
        let copy = s.doc.find_feature(r["pasted"][0]["name"].as_str().unwrap()).unwrap();
        assert!(copy.face_names.is_empty(), "{:?}", copy.face_names);
        let got = mass_x(&mut s, "Part");
        assert!((got - 27.041_666_667).abs() < 1e-6, "{got}");

        let round = json!({"command": "solid.fillet", "params": {"edges": [[25, 5, 12]], "radius": 2, "name": "Change"}});
        let mut s = ribbed_plate(&round);
        run(&mut s, "timeline.copy", json!({"features": ["Rib1", "Rib2", "Change"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [0, 0, -12]}));
        assert_eq!(r["errors"], json!([]), "{r}");
        let copy = s.doc.find_feature(r["pasted"][2]["name"].as_str().unwrap()).unwrap();
        assert!(copy.edge_names.is_empty(), "{:?}", copy.edge_names);
        let part = measures(&mut s, "Part");
        assert!((part["volume_mm3"].as_f64().unwrap() - 3000.0).abs() < 1e-6, "{part}");
        assert!((part["bbox"]["min"][2].as_f64().unwrap() + 10.0).abs() < 1e-6, "{part}");
    }

    /// Pasting with a translate moves an extrude's `to` and `from` picks with it: the pasted posts
    /// run to the pasted roof and from the pasted shelf, not to and from the originals.
    #[test]
    fn a_pasted_extrude_runs_to_and_from_the_pasted_faces() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 2, "corner": [0, 0, 20], "name": "Roof", "body_name": "Roof"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 2, "corner": [0, 0, 10], "name": "Shelf", "body_name": "Shelf"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5, "to": [7, 7, 20], "operation": "new", "name": "Up", "body_name": "Up"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [25, 25], "p1": [30, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "T", "distance": 5, "from": [27, 27, 12], "operation": "new", "name": "On", "body_name": "On"}),
        );
        run(&mut s, "timeline.copy", json!({"features": ["Roof", "Shelf", "S", "Up", "T", "On"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [100, 0, 10]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let up = measures(&mut s, "Up (2)");
        assert!((up["bbox"]["min"][2].as_f64().unwrap_or(0.0) - 10.0).abs() < 1e-6, "{up}");
        assert!((up["bbox"]["max"][2].as_f64().unwrap_or(0.0) - 30.0).abs() < 1e-6, "it ends on the pasted roof: {up}");
        let on = measures(&mut s, "On (2)");
        assert!((on["bbox"]["min"][2].as_f64().unwrap_or(0.0) - 22.0).abs() < 1e-6, "it starts on the pasted shelf: {on}");
        assert!((on["bbox"]["max"][2].as_f64().unwrap_or(0.0) - 27.0).abs() < 1e-6, "{on}");
    }

    /// Pasting with a translate moves a hole's `to` pick with it: the pasted through hole still goes
    /// through, rather than stopping at the original's depth.
    #[test]
    fn a_pasted_hole_drills_to_the_moved_point() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "name": "Block", "body_name": "Block"}));
        run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 10, "to": [30, 30, -2], "name": "Drill"}));
        run(&mut s, "timeline.copy", json!({"features": ["Block", "Drill"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [60, 0, -6]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let (block, copy) = (measures(&mut s, "Block"), measures(&mut s, "Block (2)"));
        let v = |m: &serde_json::Value| m["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        assert!((v(&block) - (16000.0 - std::f64::consts::PI * 25.0 * 10.0)).abs() < 1.0, "a through hole: {block}");
        assert!((v(&copy) - v(&block)).abs() < 1e-6, "the pasted hole goes through too: {copy}");
    }

    /// Pasting with a translate moves a revolve's `to` pick with it: the pasted turn ends at the same
    /// angle about its moved axis.
    #[test]
    fn a_pasted_revolve_turns_to_the_moved_point() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 5], [10, 5]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "y", "to": [0, 12, 2], "name": "Turn", "body_name": "Arc"}));
        run(&mut s, "timeline.copy", json!({"features": ["S", "Turn"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [50, 0, 0]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let (arc, copy) = (measures(&mut s, "Arc"), measures(&mut s, "Arc (2)"));
        let v = |m: &serde_json::Value| m["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        // A quarter turn of a 5 × 5 section whose centre is 12.5 from the axis.
        let quarter = 25.0 * std::f64::consts::FRAC_PI_2 * 12.5;
        assert!((v(&arc) - quarter).abs() < quarter * 1e-3, "{arc}");
        assert!((v(&copy) - v(&arc)).abs() < 1e-6, "the pasted arc turns a quarter too: {copy}");
    }

    /// The bounds in the world of the body `feature` makes.
    fn feature_bounds(s: &Session, feature: u64) -> [f64; 6] {
        let state = s.world_state().unwrap();
        let b = state.bodies.iter().find(|b| b.feature == feature).unwrap().body.exact_bounds().unwrap();
        [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
    }

    fn assert_moved(from: [f64; 6], to: [f64; 6], by: [f64; 3], what: &str) {
        for (k, (a, b)) in from.iter().zip(to).enumerate() {
            assert!((b - a - by[k % 3]).abs() < 1e-4, "{what}: {from:?} moved by {by:?} is not {to:?}");
        }
    }

    /// Copies `features` and pastes them, none failing. The pasted ids, in order.
    fn copy_paste(s: &mut Session, features: &[&str], paste: Value) -> Vec<u64> {
        run(s, "timeline.copy", json!({"features": features}));
        let r = run(s, "timeline.paste", paste);
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        r["pasted"].as_array().unwrap().iter().map(|p| p["id"].as_u64().unwrap()).collect()
    }

    /// The features that turn sketch `Profile` about an axis, with what else each needs.
    const TURNED: [(&str, fn() -> Value); 4] = [
        ("solid.revolve", || json!({"sketch": "Profile", "name": "Turn"})),
        ("surface.revolve", || json!({"sketch": "Profile", "name": "Turn"})),
        ("solid.coil", || json!({"sketch": "Profile", "name": "Turn", "pitch": 15, "revolutions": 2})),
        ("form.revolve", || json!({"sketch": "Profile", "segments": 12})),
    ];

    /// Runs `command`, and finishes the Form it starts when it is a Form Revolve. The feature.
    fn turn(s: &mut Session, command: &str, mut params: Value) -> u64 {
        if command != "form.revolve" {
            return run(s, command, params)["feature"].as_u64().unwrap();
        }
        if let Some(sketch) = params["sketch"].as_str() {
            params["sketch"] = json!(s.doc.find_feature(sketch).unwrap().id);
        }
        run(s, command, params);
        run(s, "form.prototype.commit", json!({"name": "Turn", "tolerance": 0.01}))["feature"].as_u64().unwrap()
    }

    /// A 10 mm square 10 mm beside the origin, drawn on `plane` and turned about `axis`.
    fn turned_profile(s: &mut Session, plane: &str, command: &str, params: Value, axis: Value) -> u64 {
        run(s, "sketch.create", json!({"plane": plane, "name": "Profile"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
        run(s, "sketch.finish", json!({}));
        let mut params = params;
        params["axis"] = axis;
        turn(s, command, params)
    }

    /// A revolve or coil about a line of another sketch, pasted with that sketch, turns about the
    /// copy's line: it is the same shape where the paste puts it, and a change of the original's
    /// line leaves it as it is (#36963).
    #[test]
    fn a_pasted_revolve_turns_about_the_pasted_sketchs_line() {
        for (command, params) in TURNED {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Axis"}));
            run(&mut s, "sketch.line", json!({"points": [[-5, -5], [-5, 5]], "ids": ["middle"], "construction": true}));
            run(&mut s, "sketch.constraint.vertical", json!({"line": "middle"}));
            let beside = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "middle.start"], "type": "horizontal", "value": 5}));
            let beside = beside["param"].as_str().unwrap().to_string();
            run(&mut s, "sketch.finish", json!({}));
            let turn = turned_profile(&mut s, "XY", command, params(), json!({"sketch": "Axis", "curve": "middle"}));
            let first = feature_bounds(&s, turn);
            let moved = copy_paste(&mut s, &["Axis", "Profile", "Turn"], json!({"translate": [100, 0, 0]}))[2];
            let in_place = copy_paste(&mut s, &["Axis", "Profile", "Turn"], json!({}))[2];
            assert_moved(first, feature_bounds(&s, moved), [100.0, 0.0, 0.0], command);
            assert_moved(first, feature_bounds(&s, in_place), [0.0; 3], command);
            run(&mut s, "parameters.change", json!({"name": beside, "expression": "10 mm"}));
            assert!((feature_bounds(&s, turn)[0] - first[0] + 10.0).abs() < 1e-4, "{command}: the original follows its line");
            assert_moved(first, feature_bounds(&s, moved), [100.0, 0.0, 0.0], command);
            assert_moved(first, feature_bounds(&s, in_place), [0.0; 3], command);
        }
    }

    /// A revolve or coil about X, Y or Z goes with its pasted profile: moved, it keeps its shape,
    /// and in a component that stands turned and away it stays where the original is, with its
    /// profile or alone (#36963).
    #[test]
    fn a_pasted_revolve_about_a_fixed_axis_keeps_its_shape() {
        for (command, params) in TURNED {
            let mut s = Session::default();
            let turn = turned_profile(&mut s, "XZ", command, params(), json!({"type": "world", "axis": "Z"}));
            let first = feature_bounds(&s, turn);
            let made = run(&mut s, "component.create", json!({"name": "A", "activate": false}));
            let (a, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
            run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
            let into = json!({"component": a, "component_path": [at]});
            let mut into_moved = into.clone();
            into_moved["translate"] = json!([0, 30, 0]);
            for (features, paste, by) in [
                (&["Profile", "Turn"][..], json!({"translate": [30, 0, 0]}), [30.0, 0.0, 0.0]),
                (&["Profile", "Turn"][..], json!({"translate": [0, 100, 0]}), [0.0, 100.0, 0.0]),
                (&["Profile", "Turn"][..], into.clone(), [0.0; 3]),
                // 30 mm along the component's Y, which points along the world's -X.
                (&["Profile", "Turn"][..], into_moved, [-30.0, 0.0, 0.0]),
                (&["Turn"][..], into, [0.0; 3]),
            ] {
                let what = format!("{command} {features:?} {paste}");
                let pasted = copy_paste(&mut s, features, paste);
                assert_moved(first, feature_bounds(&s, *pasted.last().unwrap()), by, &what);
            }
        }
    }

    /// Copied while the history is rolled back before it, a revolve or coil about a fixed axis goes
    /// with its pasted profile all the same.
    #[test]
    fn a_fixed_axis_copied_while_rolled_back_goes_with_the_pasted_profile() {
        for (command, params) in TURNED {
            let mut s = Session::default();
            let turn = turned_profile(&mut s, "XZ", command, params(), json!({"type": "world", "axis": "Z"}));
            let first = feature_bounds(&s, turn);
            run(&mut s, "timeline.rollback", json!({"position": 0}));
            run(&mut s, "timeline.copy", json!({"features": ["Profile", "Turn"]}));
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
            let r = run(&mut s, "timeline.paste", json!({"translate": [100, 0, 0]}));
            assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{command}: {r}");
            assert_moved(first, feature_bounds(&s, r["pasted"][1]["id"].as_u64().unwrap()), [100.0, 0.0, 0.0], command);
        }
    }

    /// A fixed axis goes only where the profile goes. A profile the paste leaves behind stays, and
    /// so does the axis; one pasted without its plane moves as the paste asks, and the axis with it.
    /// A paste along the axis keeps it as the fixed axis it is.
    #[test]
    fn a_fixed_axis_stays_with_a_profile_the_paste_does_not_move() {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 0, "name": "Shelf"}));
        let turn = turned_profile(&mut s, "Shelf", "solid.revolve", json!({"sketch": "Profile", "name": "Turn"}), json!("Y"));
        let first = feature_bounds(&s, turn);
        for (features, by) in
            [(&["Turn"][..], [0.0; 3]), (&["Profile", "Turn"][..], [30.0, 0.0, 0.0]), (&["Shelf", "Profile", "Turn"][..], [30.0, 0.0, 0.0])]
        {
            let pasted = copy_paste(&mut s, features, json!({"translate": [30, 0, 0]}));
            assert_moved(first, feature_bounds(&s, *pasted.last().unwrap()), by, &format!("{features:?}"));
        }
        let slid = *copy_paste(&mut s, &["Shelf", "Profile", "Turn"], json!({"translate": [0, 30, 0]})).last().unwrap();
        assert_moved(first, feature_bounds(&s, slid), [0.0, 30.0, 0.0], "along the axis");
        let kind = &s.doc.feature(slid).unwrap().kind;
        assert!(
            matches!(kind, solidcraft_doc::FeatureKind::Revolve { axis: solidcraft_doc::AxisRef::World { axis }, .. } if axis == "Y"),
            "{kind:?}"
        );
    }

    /// A 1 mm circle 15 mm beside the Y axis, drawn on `plane` and turned about `axis`.
    fn turned_circle(s: &mut Session, plane: Value, command: &str, params: Value, axis: &Value) -> u64 {
        run(s, "sketch.create", json!({"plane": plane, "name": "Profile"}));
        run(s, "sketch.circle.center", json!({"center": [15, 5], "radius": 1, "id": "round"}));
        run(s, "sketch.finish", json!({}));
        let mut params = params;
        params["axis"] = axis.clone();
        turn(s, command, params)
    }

    /// A sketch on a face of a copied body stays at its place on the face, and the axis goes exactly as
    /// far, whether it is fixed or a stated line.
    #[test]
    fn a_pasted_axis_goes_as_far_as_a_sketch_on_a_copied_face() {
        let solid = ("solid.revolve", json!({"sketch": "Profile", "operation": "new", "name": "Turn"}));
        for (command, params) in [solid, ("form.revolve", json!({"sketch": "Profile", "curves": ["round"], "segments": 12}))] {
            for axis in [json!("Y"), json!({"origin": [0, 0, 0], "dir": [0, 1, 0]})] {
                for translate in [[100, 0, 0], [0, 0, 50], [100, 0, 50]] {
                    let by = translate.map(f64::from);
                    let mut s = Session::default();
                    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "name": "Base", "body_name": "Plate"}));
                    let turn = turned_circle(&mut s, json!({"face": [15, 5, 0]}), command, params.clone(), &axis);
                    let first = feature_bounds(&s, turn);
                    let pasted = copy_paste(&mut s, &["Base", "Profile", "Turn"], json!({"translate": translate}));
                    assert_moved(first, feature_bounds(&s, pasted[2]), by, &format!("{command} about {axis} pasted by {translate:?}"));
                }
            }
        }
    }

    /// So does the axis of a sketch on a plane held through a copied point, over a plane that is not
    /// copied.
    #[test]
    fn a_pasted_axis_goes_as_far_as_a_plane_through_a_copied_point() {
        for (command, params) in TURNED {
            for (translate, by) in [([40, 0, 0], [0.0; 3]), ([40, 0, 20], [0.0, 0.0, 20.0])] {
                let mut s = Session::default();
                run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 0, "name": "Shelf"}));
                run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Points"}));
                run(&mut s, "sketch.point", json!({"point": [0, 0]}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "construct.plane.offset", json!({"base": "Shelf", "through": {"sketch": "Points", "point": "p1"}, "name": "Up"}));
                let turn = turned_circle(&mut s, json!("Up"), command, params(), &json!({"type": "world", "axis": "Y"}));
                let first = feature_bounds(&s, turn);
                let pasted = copy_paste(&mut s, &["Points", "Up", "Profile", "Turn"], json!({"translate": translate}));
                assert_moved(first, feature_bounds(&s, pasted[3]), by, &format!("{command} pasted by {translate:?}"));
            }
        }
    }

    /// Pasted with its body into a component that stands turned and away, a sketch on a face stays where
    /// it was in the world, as the body does. So does its axis.
    #[test]
    fn a_pasted_axis_goes_with_a_sketch_on_a_copied_face_into_a_turned_component() {
        for axis in [json!("Y"), json!({"origin": [0, 0, 0], "dir": [0, 1, 0]})] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "name": "Base", "body_name": "Plate"}));
            let params = json!({"sketch": "Profile", "operation": "new", "name": "Turn"});
            let turn = turned_circle(&mut s, json!({"face": [15, 5, 0]}), "solid.revolve", params, &axis);
            let first = feature_bounds(&s, turn);
            let made = run(&mut s, "component.create", json!({"name": "A", "activate": false}));
            let (a, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
            run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
            let pasted = copy_paste(&mut s, &["Base", "Profile", "Turn"], json!({"component": a, "component_path": [at]}));
            assert_moved(first, feature_bounds(&s, pasted[2]), [0.0; 3], &axis.to_string());
        }
    }

    /// Name, and volume, area and bounds, of each body in the world.
    fn measured(s: &mut Session) -> BTreeMap<String, Vec<f64>> {
        let m = run(s, "inspect.measure", json!({}));
        let of = |b: &Value| {
            let bounds = ["min", "max"].into_iter().flat_map(|end| b["bbox"][end].as_array().unwrap());
            let all = [&b["volume_mm3"], &b["area_mm2"]].into_iter().chain(bounds).map(|v| v.as_f64().unwrap()).collect();
            (b["name"].as_str().unwrap().to_string(), all)
        };
        m["bodies"].as_array().unwrap().iter().map(of).collect()
    }

    /// Each body of `before` has a copy of the same size in `s`, moved by `by`.
    fn assert_copied(s: &mut Session, before: &BTreeMap<String, Vec<f64>>, by: [i32; 3], what: &str) {
        let after = measured(s);
        assert_eq!(after.len(), 2 * before.len(), "{what}: {after:?}");
        for (name, was) in before {
            let there = after.get(&format!("{name} (2)")).unwrap_or_else(|| panic!("{what}: no copy of {name} in {after:?}"));
            let want: Vec<f64> = was.iter().enumerate().map(|(k, v)| if k < 2 { *v } else { v + f64::from(by[(k - 2) % 3]) }).collect();
            assert!(there.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-4), "{what}: {name} is {there:?}, not {want:?}");
        }
    }

    /// A circle of radius `r` about `at`, drawn on the face at `face`, and its extrude.
    fn round_on_face(s: &mut Session, name: &str, face: [f64; 3], (at, r): ([f64; 2], f64), distance: i32, operation: &str) {
        run(s, "sketch.create", json!({"plane": {"face": face}, "name": name}));
        run(s, "sketch.circle.center", json!({"center": at, "radius": r}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": name, "distance": distance, "operation": operation}));
    }

    /// A block of 40 x 30 x 10 mm, a box or an extruded rectangle, with features on its own faces.
    fn block_with(case: &str) -> Session {
        let mut s = Session::default();
        if case.starts_with("extruded") {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "body_name": "Block"}));
        } else {
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        }
        let (top, ring) = ([20.0, 15.0, 10.0], ([10.0, 10.0], 4.0));
        if case.ends_with("chamfer") {
            // Its slope lies in x + z = 46, measured from where that is nearest the origin, (23, 0, 23),
            // along y and up the slope: (38, 15, 8) is the middle of the slope.
            run(&mut s, "solid.chamfer", json!({"edges": [[40, 15, 10]], "distance": 4}));
            round_on_face(&mut s, "Ring", [38.0, 15.0, 8.0], ([15.0, -450_f64.sqrt()], 1.0), 3, "join");
        } else if case.ends_with("shell") {
            // On the floor inside: its plane is the bottom's, seen from above.
            run(&mut s, "solid.shell", json!({"faces": [top], "thickness": 2}));
            round_on_face(&mut s, "Ring", [20.0, 15.0, 2.0], ([10.0, 10.0], 4.0), 6, "join");
        } else if case.ends_with("hole") {
            run(&mut s, "sketch.create", json!({"plane": {"face": top}, "name": "Spot"}));
            run(&mut s, "sketch.point", json!({"point": [10, 10], "id": "c"}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.hole", json!({"sketch": "Spot", "points": ["c"], "diameter": 8, "depth": 6}));
        } else if case.ends_with("pocket") {
            round_on_face(&mut s, "Ring", top, ring, -6, "cut");
        } else if case.ends_with("side") {
            round_on_face(&mut s, "Ring", [40.0, 15.0, 5.0], ([12.0, 5.0], 3.0), 6, "join");
        } else {
            round_on_face(&mut s, "Ring", top, ring, 6, "join");
        }
        if case.ends_with("two bosses") {
            round_on_face(&mut s, "Pin", [10.0, 10.0, 16.0], ([10.0, 10.0], 2.0), 5, "join");
        }
        s
    }

    /// What is drawn on a face of a copied part is at the same place on the pasted part, whatever the
    /// face: in a component that stands elsewhere or turned, where the copy lies on the original, and
    /// moved by the paste (#46523). A boss stood beside the box, and a pocket missed it.
    #[test]
    fn what_is_on_a_copied_face_is_at_its_place_on_the_pasted_part() {
        let boxes = ["box, boss", "box, pocket", "box, hole", "box, side", "box, two bosses", "box, chamfer", "box, shell"];
        let cases = boxes.into_iter().chain(["extruded, boss", "extruded, side", "extruded, chamfer", "extruded, shell"]);
        for case in cases {
            let mut s = block_with(case);
            let before = measured(&mut s);
            let round = |r: f64, h: f64| std::f64::consts::PI * r * r * h;
            let volume = match case.split_once(", ").unwrap().1 {
                "pocket" | "hole" => 12_000.0 - round(4.0, 6.0),
                "side" => 12_000.0 + round(3.0, 6.0),
                "two bosses" => 12_000.0 + round(4.0, 6.0) + round(2.0, 5.0),
                "chamfer" => 12_000.0 - 240.0 + round(1.0, 3.0),
                "shell" => 12_000.0 - 36.0 * 26.0 * 8.0 + round(4.0, 6.0),
                _ => 12_000.0 + round(4.0, 6.0),
            };
            assert!(before.len() == 1 && (before["Block"][0] - volume).abs() < 1e-4, "{case}: {before:?}, not {volume} mm3");
            for (axis, angle) in [([0, 0, 1], 0), ([0, 0, 1], 90), ([1, 1, 1], 50)] {
                let mut s = block_with(case);
                let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
                let (component, at) = turned_component(&mut s, [60, 20, 5], axis, angle);
                run(&mut s, "timeline.copy", json!({"features": features}));
                let r = run(&mut s, "timeline.paste", json!({"component": component, "component_path": [at]}));
                assert_eq!(r["errors"], json!([]), "{case}, {angle} degrees: {r}");
                assert_copied(&mut s, &before, [0; 3], &format!("{case}, {angle} degrees about {axis:?}"));
            }
            let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
            run(&mut s, "timeline.copy", json!({"features": features}));
            let r = run(&mut s, "timeline.paste", json!({"translate": [100, 7, 3]}));
            assert_eq!(r["errors"], json!([]), "{case}: {r}");
            assert_copied(&mut s, &before, [100, 7, 3], &format!("{case}, translated"));
            // The place is the copy's own: a second paste of it is right too.
            let copies: Vec<&Value> = r["pasted"].as_array().unwrap().iter().map(|p| &p["id"]).collect();
            run(&mut s, "timeline.copy", json!({"features": copies}));
            run(&mut s, "timeline.paste", json!({"translate": [100, 7, 3]}));
            let all = measured(&mut s);
            let third = all.iter().find(|(name, _)| !["Block", "Block (2)"].contains(&name.as_str())).unwrap().1;
            assert!(third.iter().zip(&all["Block"]).take(2).all(|(a, b)| (a - b).abs() < 1e-4), "{case}, again: {all:?}");
        }
    }

    /// What a copied feature stood on can be gone from the copy: with the Move that took the block 15 mm
    /// along x left out, the boss stays at its place on the face, as it did before (#46523).
    #[test]
    fn a_boss_on_a_moved_block_keeps_its_place_on_a_copy_without_the_move() {
        for case in ["box", "extruded"] {
            let mut s = Session::default();
            if case == "box" {
                run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
            } else {
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
                run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "body_name": "Block"}));
            }
            let moved = run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [15, 0, 0]}))["feature"].as_u64().unwrap();
            round_on_face(&mut s, "Ring", [35.0, 15.0, 10.0], ([30.0, 10.0], 4.0), 6, "join");
            let before = measured(&mut s);
            let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).filter(|id| *id != moved).collect();
            for (translate, by) in [([0, 0, 50], [-15, 0, 50]), ([100, 7, 3], [85, 7, 3])] {
                run(&mut s, "timeline.copy", json!({"features": features}));
                let r = run(&mut s, "timeline.paste", json!({"translate": translate}));
                assert_eq!(r["errors"], json!([]), "{case}: {r}");
                assert_copied(&mut s, &before, by, &format!("{case} by {translate:?}"));
                run(&mut s, "edit.undo", json!({}));
            }
        }
    }

    /// What is on the end of a loft goes with the sketch of that end, and stays with it where the paste
    /// leaves that sketch behind, whether the other end's is copied or not.
    #[test]
    fn a_boss_on_the_end_of_a_loft_goes_with_that_ends_sketch() {
        for (sections, by) in [(&[][..], 0.0), (&["Low"][..], 0.0), (&["High"][..], 50.0), (&["Low", "High"][..], 50.0)] {
            let mut s = Session::default();
            for (name, offset) in [("Low", 0), ("High", 20)] {
                run(&mut s, "sketch.create", json!({"plane": "XY", "offset": offset, "name": name}));
                run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [40, 30]}));
                run(&mut s, "sketch.finish", json!({}));
            }
            run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "name": "Loft", "body_name": "Block"}));
            round_on_face(&mut s, "Ring", [25.0, 20.0, 20.0], ([25.0, 20.0], 4.0), 6, "join");
            let ring = s.doc.find_feature("Ring").unwrap().id;
            let boss = s.doc.features.last().unwrap().name.clone();
            let features: Vec<&str> = sections.iter().copied().chain(["Loft", "Ring", boss.as_str()]).collect();
            let pasted = copy_paste(&mut s, &features, json!({"translate": [50, 0, 0]}));
            let origin = |id: u64| s.model.state().sketch(id).unwrap().plane.origin;
            let (was, now) = (origin(ring), origin(pasted[sections.len() + 1]));
            let want = was + cad_values::Vec3::new(by, 0.0, 0.0);
            assert!(now.dist(want) < 1e-6, "with {sections:?} copied: {now:?}, not {want:?}");
        }
    }

    /// So it is where the part is copied out of a component that stands elsewhere, to the top level,
    /// whether what is on its face was drawn in the component or at the top level.
    #[test]
    fn what_is_on_a_face_of_a_placed_part_is_at_its_place_at_the_top_level() {
        for drawn_inside in [true, false] {
            let mut s = Session::default();
            let (component, at) = turned_component(&mut s, [60, 20, 5], [0, 0, 1], 90);
            run(&mut s, "component.activate", json!({"component": component}));
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
            if !drawn_inside {
                run(&mut s, "component.activate", json!({"component": 0}));
            }
            let to_world = s.doc.path_transform(component, &[at]).unwrap();
            let on_top = solidcraft_doc::apply_point(&to_world, cad_values::Vec3::new(20.0, 15.0, 10.0));
            run(&mut s, "sketch.create", json!({"plane": {"face": [on_top.x, on_top.y, on_top.z]}, "name": "Ring"}));
            run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 4}));
            run(&mut s, "sketch.finish", json!({}));
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "Ring", "distance": 6, "operation": if drawn_inside { "join" } else { "new" }, "body_name": "Boss"}),
            );
            run(&mut s, "component.activate", json!({"component": 0}));
            let before = measured(&mut s);
            let own = |f: &&solidcraft_doc::Feature| !matches!(f.kind, solidcraft_doc::FeatureKind::CapturePosition { .. });
            let features: Vec<u64> = s.doc.features.iter().filter(own).map(|f| f.id).collect();
            run(&mut s, "timeline.copy", json!({"features": features}));
            let r = run(&mut s, "timeline.paste", json!({"component": 0}));
            assert_eq!(r["errors"], json!([]), "{r}");
            assert_copied(&mut s, &before, [0; 3], &format!("out of a component, drawn inside: {drawn_inside}"));
        }
    }

    /// Copied while the history is rolled back before it, or pasted once its original is deleted, a
    /// sketch on a copied face is at its place there all the same.
    #[test]
    fn a_sketch_on_a_face_copied_while_rolled_back_or_deleted_since_keeps_its_place() {
        for deleted in [false, true] {
            let mut s = block_with("box, boss");
            let before = measured(&mut s);
            let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
            if !deleted {
                run(&mut s, "timeline.rollback", json!({"position": 0}));
            }
            run(&mut s, "timeline.copy", json!({"features": features}));
            if deleted {
                run(&mut s, "timeline.delete", json!({"features": features}));
            } else {
                run(&mut s, "timeline.rollback", json!({"position": "end"}));
            }
            let r = run(&mut s, "timeline.paste", json!({"translate": [100, 0, 0]}));
            assert_eq!(r["errors"], json!([]), "{r}");
            let there = s.doc.features.iter().rev().find_map(|f| s.model.state().bodies.iter().find(|b| b.feature == f.id).map(|b| b.name.clone()));
            let (there, want) = (&measured(&mut s)[&there.unwrap()], &before["Block"]);
            for (k, (a, b)) in there.iter().zip(want).enumerate() {
                let by = if k == 2 || k == 5 { 100.0 } else { 0.0 };
                assert!((a - b - by).abs() < 1e-4, "deleted {deleted}: {there:?} is not {want:?} 100 mm along x");
            }
        }
    }

    /// An import does not go with `translate`, and what is drawn on its copy stays on it, a boss on that
    /// boss too.
    #[test]
    fn what_is_on_a_face_of_a_pasted_import_stays_on_it() {
        let path = three_box_step("faces", false);
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        round_on_face(&mut s, "Ring", [5.0, 5.0, 10.0], ([5.0, 5.0], 3.0), 6, "join");
        round_on_face(&mut s, "Pin", [5.0, 5.0, 16.0], ([5.0, 5.0], 1.0), 4, "join");
        let before = measured(&mut s);
        let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
        run(&mut s, "timeline.copy", json!({"features": features}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [0, 50, 0]}));
        assert_eq!(r["errors"], json!([]), "{r}");
        assert_copied(&mut s, &before, [0; 3], "an import");
    }

    /// A coil with no sketch has only its axis to place it: a fixed one goes with the paste.
    #[test]
    fn a_pasted_coil_without_a_sketch_goes_with_the_paste() {
        for (origin, by) in [false, true].into_iter().flat_map(|origin| [[100, 0, 0], [0, 0, 50]].map(|by| (origin, by))) {
            let mut s = Session::default();
            let holder = run(&mut s, "component.create", json!({"name": "Holder", "activate": false}))["occurrence"].clone();
            let axis = if origin { json!(format!("o:{holder}/origin/Z")) } else { json!({"type": "world", "axis": "Z"}) };
            let coil = json!({"axis": axis, "diameter": 20, "section_size": 2, "pitch": 5, "revolutions": 2, "name": "Spring"});
            let spring = run(&mut s, "solid.coil", coil)["feature"].as_u64().unwrap();
            let first = feature_bounds(&s, spring);
            let pasted = copy_paste(&mut s, &["Spring"], json!({"translate": by}))[0];
            assert_moved(first, feature_bounds(&s, pasted), by.map(f64::from), &format!("a coil without a sketch, origin axis {origin}"));
        }
    }

    /// A quarter ring's end face lies on its axis, so a sketch on that face is where it belongs only
    /// once the axis is: the second revolve follows the first.
    #[test]
    fn a_pasted_revolve_on_the_end_face_of_another_follows_it() {
        let mut s = Session::default();
        let quarter = json!({"sketch": "Profile", "name": "Quarter", "angle": "90 deg"});
        let quarter = turned_profile(&mut s, "XY", "solid.revolve", quarter, json!("Y"));
        run(&mut s, "sketch.create", json!({"plane": {"face": [0, 5, 15]}, "name": "Second"}));
        run(&mut s, "sketch.circle.center", json!({"center": [15, 5], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
        let turn = run(&mut s, "solid.revolve", json!({"sketch": "Second", "axis": "Y", "operation": "new", "name": "Turn"}));
        let first = [feature_bounds(&s, quarter), feature_bounds(&s, turn["feature"].as_u64().unwrap())];
        let pasted = copy_paste(&mut s, &["Profile", "Quarter", "Second", "Turn"], json!({"translate": [100, 0, 0]}));
        assert_moved(first[0], feature_bounds(&s, pasted[1]), [100.0, 0.0, 0.0], "the quarter ring");
        assert_moved(first[1], feature_bounds(&s, pasted[3]), [100.0, 0.0, 0.0], "the ring on its end face");
    }

    /// Pasted with a move but without its profile, a revolve or coil keeps its shape: the profile
    /// stays, and so does a stated line (#37100), or the line an earlier paste made of a fixed axis.
    /// A Form is placed by the move on its own.
    #[test]
    fn a_revolve_pasted_without_its_profile_keeps_its_axis() {
        for (command, params) in TURNED {
            let mut s = Session::default();
            let turn = turned_profile(&mut s, "XY", command, params(), json!({"type": "line", "origin": [0, 0, 0], "dir": [0, 1, 0]}));
            let first = feature_bounds(&s, turn);
            let own = if command == "form.revolve" { 100.0 } else { 0.0 };
            let alone = copy_paste(&mut s, &["Turn"], json!({"translate": [100, 0, 0]}))[0];
            assert_moved(first, feature_bounds(&s, alone), [own, 0.0, 0.0], &format!("{command} about a stated line"));

            let mut s = Session::default();
            let turn = turned_profile(&mut s, "XY", command, params(), json!({"type": "world", "axis": "Y"}));
            let first = feature_bounds(&s, turn);
            let moved = copy_paste(&mut s, &["Profile", "Turn"], json!({"translate": [100, 0, 0]}))[1];
            let name = s.doc.feature(moved).unwrap().name.clone();
            let again = copy_paste(&mut s, &[name.as_str()], json!({"translate": [100, 0, 0]}))[0];
            assert_moved(first, feature_bounds(&s, again), [100.0 + own, 0.0, 0.0], &format!("{command} copied again"));
        }
    }

    /// A component standing away and turned `angle` degrees about `axis`. Its id and occurrence.
    fn turned_component(s: &mut Session, translate: [i32; 3], axis: [i32; 3], angle: u32) -> (u64, u64) {
        let made = run(s, "component.create", json!({"name": "Turned", "activate": false}));
        let (component, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        let angle = format!("{angle} deg");
        let stand = json!({"occurrence": at, "translate": translate, "axis": axis, "angle": angle, "capture": true, "move_grounded": true});
        run(s, "occurrence.move", stand);
        (component, at)
    }

    /// The second placement of the component placed by `at`, standing elsewhere and turned another way.
    fn placed_again(s: &mut Session, at: u64, translate: [i32; 3], axis: [i32; 3], angle: u32) -> u64 {
        let second = run(s, "occurrence.copy", json!({"occurrence": at}))["occurrence"].as_u64().unwrap();
        let angle = format!("{angle} deg");
        run(s, "occurrence.move", json!({"occurrence": second, "translate": translate, "axis": axis, "angle": angle, "move_grounded": true}));
        second
    }

    /// The square of [`turned_profile`] on XZ, turned 90 degrees about the design's Z by `command`
    /// of [`TURNED`], and what its axis is on: `case` says how the axis is given.
    fn quarter(s: &mut Session, command: &str, case: &str) -> (u64, Option<&'static str>) {
        use solidcraft_doc::AxisRef;
        run(s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 10]}, "name": "Pole"}));
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Axes"}));
        run(s, "sketch.line", json!({"points": [[0, 0], [0, 30]], "ids": ["middle"], "construction": true}));
        run(s, "sketch.finish", json!({}));
        let (axis, on) = match case {
            "origin axis" => {
                let holder = run(s, "component.create", json!({"name": "Holder", "activate": false}))["occurrence"].clone();
                (json!(format!("o:{holder}/origin/Z")), None)
            }
            "stated line" => (json!({"origin": [0, 0, 0], "dir": [0, 0, 1]}), None),
            "sketch line" => (json!({"sketch": "Axes", "curve": "middle"}), Some("Axes")),
            "construction axis" | "construction axis as geometry" => (json!("Pole"), Some("Pole")),
            "edge" | "placed edge" => {
                let block = json!({"length": 5, "width": 5, "height": 20, "corner": [-5, -5, 0], "name": "Block", "body_name": "Block"});
                let id = run(s, "solid.box", block)["feature"].clone();
                let placed = json!({"type": "placed_edge", "body": "Block", "path": [], "at": [0, 0, 10], "name": format!("F{id}:+x|F{id}:+y")});
                (if case == "edge" { json!({"edge": [0, 0, 10]}) } else { placed }, Some("Block"))
            }
            _ => (json!({"type": "world", "axis": "Z"}), None),
        };
        let mut params = TURNED.iter().find(|(name, _)| *name == command).unwrap().1();
        if command == "solid.coil" {
            params["revolutions"] = json!(0.25);
        } else {
            params["angle"] = if command == "form.revolve" { json!(90) } else { json!("90 deg") };
        }
        if command != "form.revolve" {
            params["operation"] = json!("new");
        }
        let turn = turned_profile(s, "XZ", command, params, axis);
        if case == "construction axis as geometry" {
            let feature = s.doc.find_feature("Pole").unwrap().id.into();
            s.doc_mut().feature_mut(turn).unwrap().kind.set_turning_axis(AxisRef::Model { geo: super::GeoRef::Axis { feature } });
            s.refresh();
        }
        (turn, on)
    }

    /// The sketch, construction axis or body `feature` turns about, by the feature that makes it.
    fn axis_owner(s: &Session, feature: u64) -> Option<u64> {
        use solidcraft_doc::AxisRef;
        match s.doc.feature(feature)?.kind.turning_axis()? {
            AxisRef::SketchLine { sketch, .. } => *sketch,
            AxisRef::Construction { feature } | AxisRef::Model { geo: super::GeoRef::Axis { feature } } => Some(feature.0),
            // `F7:+x|F7:+y`
            AxisRef::Model { geo: super::GeoRef::Edge { name: Some(name), .. } | super::GeoRef::PlacedEdge { name, .. } } => {
                name.trim_start_matches('F').split(':').next()?.parse().ok()
            }
            _ => None,
        }
    }

    fn on_origin_axis(s: &Session, feature: u64) -> bool {
        use solidcraft_doc::AxisRef;
        matches!(s.doc.feature(feature).unwrap().kind.turning_axis(), Some(AxisRef::Model { geo: super::GeoRef::Datum { .. } }))
    }

    /// A revolve or coil goes as the paste moves its profile whichever way its axis is given, and
    /// turns the same way round: with its profile and what the axis is on, alone, and, where it is
    /// not moved, with what the axis is on but not the profile. Without its profile it reads the
    /// originals, where they are, and only a Form's placement moves it, then also with what its axis
    /// is on. An origin axis keeps its name where the copy finds it in place, or slid along
    /// itself. Moved into a component, it stays where it is; one about the edge of one placement
    /// is refused there.
    #[test]
    fn a_pasted_revolve_goes_with_its_axis_whichever_way_it_is_given() {
        let cases =
            ["fixed axis", "origin axis", "stated line", "sketch line", "construction axis", "construction axis as geometry", "edge", "placed edge"];
        for (command, case) in TURNED.iter().flat_map(|(command, _)| cases.map(|case| (*command, case))) {
            // Only a coil's command keeps the edge of one placement.
            if case == "placed edge" && command != "solid.coil" {
                continue;
            }
            let mut s = Session::default();
            let (turn, on) = quarter(&mut s, command, case);
            let first = feature_bounds(&s, turn);
            // A shift along the line the component is turned about is the same in the world.
            let (component, at) = turned_component(&mut s, [100, 20, 30], [1, 1, 1], 37);
            let into = json!({"component": component, "component_path": [at]});
            let into_moved = json!({"component": component, "component_path": [at], "translate": [5, 5, 5]});
            let all: Vec<&str> = on.into_iter().chain(["Profile", "Turn"]).collect();
            let left: Vec<&str> = on.into_iter().chain(["Turn"]).collect();
            let own = |by: [f64; 3]| if command == "form.revolve" { by } else { [0.0; 3] };
            for (features, paste, by) in [
                (&all, json!({"translate": [30, 0, 0]}), [30.0, 0.0, 0.0]),
                (&all, json!({"translate": [0, 100, 0]}), [0.0, 100.0, 0.0]),
                (&all, json!({"translate": [0, 0, 50]}), [0.0, 0.0, 50.0]),
                (&all, into.clone(), [0.0; 3]),
                (&all, into_moved.clone(), [5.0; 3]),
                (&vec!["Turn"], into.clone(), [0.0; 3]),
                (&vec!["Turn"], json!({"translate": [0, 7, 0]}), own([0.0, 7.0, 0.0])),
                (&left, json!({"translate": [15, 0, 0]}), own([15.0, 0.0, 0.0])),
                (&left, into.clone(), [0.0; 3]),
                (&left, into_moved, own([5.0; 3])),
            ] {
                if features == &left && paste != into && on.is_some() && command != "form.revolve" {
                    continue;
                }
                let what = format!("{command} about {case}, {features:?} {paste}");
                let pasted = copy_paste(&mut s, features, paste.clone());
                let copy = *pasted.last().unwrap();
                assert_moved(first, feature_bounds(&s, copy), by, &what);
                if let Some(on) = on {
                    let original = s.doc.find_feature(on).unwrap().id;
                    let on_copy = features.len() == 3 || features.len() == 2 && paste == into && command != "form.revolve";
                    assert_eq!(axis_owner(&s, copy), Some(if on_copy { pasted[0] } else { original }), "{what}");
                }
                let stays = paste == into || paste == json!({"translate": [0, 0, 50]}) || !features.contains(&"Profile");
                assert_eq!(on_origin_axis(&s, copy), case == "origin axis" && stays, "{what}");
            }
            let mut s = Session::default();
            let (turn, _) = quarter(&mut s, command, case);
            let (component, _) = turned_component(&mut s, [100, 20, 30], [1, 1, 1], 37);
            let into = json!({"features": all, "component": component});
            if case == "placed edge" {
                let refused = s.execute("component.move_features", &into).expect_err("the edge of one placement").to_string();
                assert!(refused.contains("moving would break Turn"), "{refused}");
                continue;
            }
            run(&mut s, "component.move_features", into);
            assert_moved(first, feature_bounds(&s, turn), [0.0; 3], &format!("{command} about {case} moved into the component"));
        }
    }

    /// Whether the body `feature` makes stands in `first`, to 1e-4 mm, in the first or, `second`,
    /// in the second placement of its component.
    fn stands_in(s: &Session, feature: u64, second: bool, first: [f64; 6]) -> bool {
        let state = s.world_state().unwrap();
        let bounds = state.bodies.iter().filter(|b| b.feature == feature).map(|b| b.body.exact_bounds().unwrap());
        let bounds: Vec<_> = bounds.map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]).collect();
        assert_eq!(bounds.len(), 2, "{bounds:?}");
        bounds[usize::from(second)].iter().zip(first).all(|(a, b)| (a - b).abs() < 1e-4)
    }

    /// Pasted with its profile into the second placement of a component, a revolve or coil is seen
    /// there where the original is. An origin axis is found through the first placement, so the copy
    /// turns about the line it was. Pasted alone it reads the profile and its axis through the first
    /// placement, whichever one it is pasted into, and is seen there where the original is: only a
    /// Form has a placement of its own, which puts it into the one it is pasted into.
    #[test]
    fn a_revolve_is_pasted_into_a_second_placement() {
        for (command, _) in TURNED {
            for case in ["origin axis", "fixed axis", "edge", "placed edge"] {
                if case == "placed edge" && command != "solid.coil" {
                    continue;
                }
                let mut s = Session::default();
                let (turn, on) = quarter(&mut s, command, case);
                let first = feature_bounds(&s, turn);
                let (component, at) = turned_component(&mut s, [100, 20, 30], [1, 1, 1], 37);
                let second = placed_again(&mut s, at, [-40, 60, 10], [0, 0, 1], 90);
                let mut paste = |features: &[&str], at: u64| {
                    let copy = *copy_paste(&mut s, features, json!({"component": component, "component_path": [at]})).last().unwrap();
                    let there = at == second && (features.contains(&"Profile") || command == "form.revolve");
                    assert!(stands_in(&s, copy, there, first), "{command} about {case} {features:?} into {at}");
                    s.doc.feature(copy).unwrap().kind.turning_axis().cloned()
                };
                let all: Vec<&str> = on.into_iter().chain(["Profile", "Turn"]).collect();
                let stated = matches!(paste(&all, second), Some(solidcraft_doc::AxisRef::Line { .. }));
                assert!(stated || case != "origin axis", "{command}");
                if case != "placed edge" {
                    let alone = [paste(&["Turn"], at), paste(&["Turn"], second)];
                    assert!(alone[0] == alone[1] || command != "form.revolve", "{case}: {alone:?}");
                }
            }
        }
    }

    /// Pasted with what its axis is on but without its profile, a revolve turns about the copy where
    /// the paste puts that. In the active second placement of a component, 100 mm along X, the
    /// profile is read through that placement, so the copy stands in it where the original is: made
    /// in that component, or in the design and moved along its axis. So does one moved along its
    /// axis once the original of its axis is deleted.
    #[test]
    fn a_revolve_pasted_without_its_profile_turns_about_the_copied_axis() {
        for command in ["solid.revolve", "surface.revolve"] {
            for (case, axis) in [("sketch line", json!({"sketch": "Axes", "curve": "middle"})), ("construction axis", json!("Pole"))] {
                for inside in [true, false] {
                    let mut s = Session::default();
                    let (mut turn, on) = quarter(&mut s, command, case);
                    let (component, at) = turned_component(&mut s, [0; 3], [1, 0, 0], 0);
                    if inside {
                        run(&mut s, "component.activate", json!({"component": component, "occurrence": at}));
                        let params = json!({"sketch": "Profile", "axis": axis, "angle": "90 deg", "operation": "new", "name": "Inside"});
                        turn = run(&mut s, command, params)["feature"].as_u64().unwrap();
                    }
                    let first = feature_bounds(&s, turn);
                    let second = placed_again(&mut s, at, [100, 0, 0], [1, 0, 0], 0);
                    run(&mut s, "component.activate", json!({"component": component, "occurrence": second}));
                    let (name, paste) = if inside { ("Inside", json!({})) } else { ("Turn", json!({"translate": [0, 0, 50]})) };
                    let copy = copy_paste(&mut s, &[on.unwrap(), name], paste)[1];
                    assert!(stands_in(&s, copy, true, first), "{command} about {case}, {name}");
                }
            }
            let mut s = Session::default();
            let (turn, _) = quarter(&mut s, command, "sketch line");
            let first = feature_bounds(&s, turn);
            run(&mut s, "timeline.copy", json!({"features": ["Axes", "Turn"]}));
            run(&mut s, "timeline.delete", json!({"feature": "Axes"}));
            let r = run(&mut s, "timeline.paste", json!({"translate": [0, 0, 50]}));
            assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
            assert_moved(first, feature_bounds(&s, r["pasted"][1]["id"].as_u64().unwrap()), [0.0; 3], command);
        }
    }

    /// A 20 mm cube, `Support`, and its upright edge at x = 20, y = 0 turned 90 degrees by a Form
    /// Revolve about the upright edge at x = y = 0, Z or the Z axis of the component Holder: a
    /// quarter of the sleeve of radius 20 about the design's Z, x, y and z in 0..20.
    fn quarter_of_edge(s: &mut Session, case: &str) -> u64 {
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Support", "body_name": "Support"}));
        let axis = match case {
            "edge" => json!({"edge": [0, 0, 10]}),
            "origin axis" => json!(format!("o:{}/origin/Z", run(s, "component.create", json!({"name": "Holder", "activate": false}))["occurrence"])),
            _ => json!("Z"),
        };
        let mesh = s.model.state().body("Support").unwrap().mesh();
        let on = |p: &solidcraft_kernel::api::Vec3| (p.x - 20.0).abs() < 1e-8 && p.y.abs() < 1e-8;
        let edge = mesh.edges.iter().position(|e| e.first().is_some_and(on) && e.last().is_some_and(on)).unwrap();
        let form = turn(s, "form.revolve", json!({"body": "Support", "edges": [edge], "axis": axis, "angle": 90, "segments": 2, "around": 4}));
        assert_moved([0.0, 0.0, 0.0, 20.0, 20.0, 20.0], feature_bounds(s, form).map(|v| (v * 10.0).round() / 10.0), [0.0; 3], case);
        form
    }

    /// A Form Revolve of a body's edges pasted into the second placement of a component that stands
    /// at the origin, the second 100 mm along X and turned over about X, is seen in the second where
    /// the original is, with the body and alone, reading it through the first. It turned about an
    /// axis 100 mm away, or the other way round.
    #[test]
    fn a_form_revolve_of_edges_is_pasted_into_a_second_placement() {
        for case in ["edge", "fixed axis", "origin axis"] {
            for features in [&["Turn"][..], &["Support", "Turn"][..]] {
                let mut s = Session::default();
                let form = quarter_of_edge(&mut s, case);
                let first = feature_bounds(&s, form);
                let (component, at) = turned_component(&mut s, [0; 3], [1, 0, 0], 0);
                let second = placed_again(&mut s, at, [100, 0, 0], [1, 0, 0], 180);
                let copy = *copy_paste(&mut s, features, json!({"component": component, "component_path": [second]})).last().unwrap();
                assert!(stands_in(&s, copy, true, first), "{case} {features:?}");
            }
        }
    }

    /// A Form Revolve of a body's edges pasted beside its original goes as the paste moves it, with
    /// the body and alone, also about an origin axis, which stays where it is.
    #[test]
    fn a_form_revolve_of_edges_pasted_beside_its_original_goes_along() {
        for case in ["edge", "fixed axis", "origin axis"] {
            for features in [&["Turn"][..], &["Support", "Turn"][..]] {
                let mut s = Session::default();
                let form = quarter_of_edge(&mut s, case);
                let first = feature_bounds(&s, form);
                for by in [[30.0, 0.0, 0.0], [0.0, 100.0, 0.0], [0.0, 0.0, 50.0]] {
                    let copy = *copy_paste(&mut s, features, json!({"translate": by})).last().unwrap();
                    assert_moved(first, feature_bounds(&s, copy), by, &format!("{case} {features:?}"));
                }
            }
        }
    }

    /// A 40 x 10 x 10 mm plate, `Base`, `Boss` on its top face, x in 10..20, y in 2..8 and z in
    /// 10..15, drawn in `Outline`, and Boss's upright edge at x = 20, y = 2 turned 90 degrees about
    /// the design's Z by a Form Revolve: a quarter of the sleeve of radius sqrt(20^2 + 2^2) = 20.1,
    /// which a cage of so few faces meets within 0.1 mm. About `line below`, along X at y = 2,
    /// z = -10, a quarter of the ring between the radii 20 and 25. The features of Boss and the Form.
    fn quarter_of_boss_edge(s: &mut Session, case: &str) -> (u64, u64) {
        run(s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "name": "Base", "body_name": "Plate"}));
        run(s, "sketch.create", json!({"plane": {"face": [15, 5, 10]}, "name": "Outline"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [10, 2], "p1": [20, 8]}));
        run(s, "sketch.finish", json!({}));
        let boss = json!({"sketch": "Outline", "distance": 5, "operation": "new", "name": "Boss", "body_name": "Boss"});
        let boss = run(s, "solid.extrude", boss)["feature"].as_u64().unwrap();
        assert_moved([10.0, 2.0, 10.0, 20.0, 8.0, 15.0], feature_bounds(s, boss), [0.0; 3], "Boss");
        let axis = match case {
            "origin axis" => json!(format!("o:{}/origin/Z", run(s, "component.create", json!({"name": "Holder", "activate": false}))["occurrence"])),
            "stated line" => json!({"origin": [0, 0, 0], "dir": [0, 0, 1]}),
            "line below" => json!({"origin": [0, 2, -10], "dir": [1, 0, 0]}),
            _ => json!("Z"),
        };
        let mesh = s.model.state().body("Boss").unwrap().mesh();
        let on = |p: &solidcraft_kernel::api::Vec3| (p.x - 20.0).abs() < 1e-8 && (p.y - 2.0).abs() < 1e-8;
        let edge = mesh.edges.iter().position(|e| e.first().is_some_and(on) && e.last().is_some_and(on)).unwrap();
        let form = turn(s, "form.revolve", json!({"body": "Boss", "edges": [edge], "axis": axis, "angle": 90, "segments": 2, "around": 4}));
        let want = if case == "line below" { [20.0, -23.0, -10.0, 20.0, 2.0, 15.0] } else { [-2.0, 2.0, 10.0, 20.1, 20.1, 15.0] };
        let near = feature_bounds(s, form).iter().zip(want).all(|(got, want)| (got - want).abs() < 0.11);
        assert!(near, "{case}: {:?}", feature_bounds(s, form));
        (boss, form)
    }

    /// The bounds in the world of the body `feature` makes, in the placement `nth` of its component.
    fn placed_bounds(s: &Session, feature: u64, nth: usize) -> [f64; 6] {
        let state = s.world_state().unwrap();
        let b = state.bodies.iter().filter(|b| b.feature == feature).nth(nth).unwrap().body.exact_bounds().unwrap();
        [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
    }

    /// A body drawn on a face of a copied body goes with the face. The axis of a Form Revolve of its
    /// edges goes as far as the edges do: the quarter keeps its radius and its place beside the body.
    /// Alone, only the Form's placement moves it.
    #[test]
    fn a_pasted_axis_goes_as_far_as_the_edges_of_a_body_on_a_copied_face() {
        let all = ["Base", "Outline", "Boss", "Turn"];
        let mut wrong = Vec::new();
        for case in ["fixed axis", "origin axis", "stated line"] {
            for (features, translate, by) in [
                (&all[..], [100, 0, 0], [100.0, 0.0, 0.0]),
                (&all[..], [0, 0, 50], [0.0, 0.0, 50.0]),
                (&all[..], [100, 0, 50], [100.0, 0.0, 50.0]),
                (&all[3..], [100, 0, 0], [100.0, 0.0, 0.0]),
            ] {
                let mut s = Session::default();
                let (boss, form) = quarter_of_boss_edge(&mut s, case);
                let first = [boss, form].map(|f| feature_bounds(&s, f));
                let pasted = copy_paste(&mut s, features, json!({"translate": translate}));
                if let [_, _, boss, _] = pasted[..] {
                    assert_moved(first[0], feature_bounds(&s, boss), by, "Boss");
                }
                let there = feature_bounds(&s, *pasted.last().unwrap());
                if (0..6).any(|k| (there[k] - first[1][k] - by[k % 3]).abs() > 1e-4) {
                    wrong.push(format!("{case} {features:?} by {translate:?}: {:.1?} pasted as {there:.1?}", first[1]));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Pasted into a component that stands turned and away, into its second placement, or into one
    /// turned over, a body drawn on a face goes as far as the paste asks, and no further. The Form
    /// Revolve of its edge stays beside it there.
    #[test]
    fn a_form_revolve_of_edges_on_a_copied_face_stays_beside_its_body_in_a_component() {
        let mut wrong = Vec::new();
        for case in ["fixed axis", "origin axis", "stated line"] {
            for (place, axis, angle) in [("turned", [1, 1, 1], 37), ("second", [1, 1, 1], 37), ("over", [1, 0, 0], 180)] {
                for translate in [[0, 0, 0], [5, 7, 9]] {
                    let mut s = Session::default();
                    let made = quarter_of_boss_edge(&mut s, case);
                    let first = [made.0, made.1].map(|f| feature_bounds(&s, f));
                    let (component, mut at) = turned_component(&mut s, [100, 20, 30], axis, angle);
                    let second = place == "second";
                    if second {
                        at = placed_again(&mut s, at, [-40, 60, 10], [0, 0, 1], 90);
                    }
                    let paste = json!({"component": component, "component_path": [at], "translate": translate});
                    let pasted = copy_paste(&mut s, &["Base", "Outline", "Boss", "Turn"], paste);
                    let [boss, form] = [pasted[2], pasted[3]].map(|f| placed_bounds(&s, f, usize::from(second)));
                    // How far Boss went in the world: it keeps its size, so it was not turned.
                    let by = [0, 1, 2].map(|k| boss[k] - first[0][k]);
                    assert_moved(first[0], boss, by, "Boss");
                    let length = |v: [f64; 3]| v.iter().map(|c| c * c).sum::<f64>().sqrt();
                    let asked = length(translate.map(f64::from));
                    assert!((length(by) - asked).abs() < 1e-4, "{place}: Boss went by {by:?}, {asked} mm were asked");
                    if (0..6).any(|k| (form[k] - first[1][k] - by[k % 3]).abs() > 1e-4) {
                        wrong.push(format!("{case} {place} {translate:?}: Boss by {by:.1?}, {:.1?} pasted as {form:.1?}", first[1]));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The edges can stand elsewhere at the paste than at the copy, because the cube they are on was
    /// changed, not moved. The axis goes by the move alone, 100 mm along X: about Z the copy has the
    /// radius its own cube gives it, 30 mm where the length is a parameter that was changed, 20 mm
    /// where another length was typed for the original only.
    #[test]
    fn a_form_revolve_of_edges_changed_after_the_copy_keeps_its_axis() {
        for (parameter, radius) in [(true, 30.0), (false, 20.0)] {
            let mut s = Session::default();
            let form = quarter_of_edge(&mut s, "fixed axis");
            run(&mut s, "parameters.add", json!({"name": "side", "expression": "20 mm"}));
            run(&mut s, "timeline.edit", json!({"feature": "Support", "set": {"length": "side"}}));
            run(&mut s, "timeline.copy", json!({"features": ["Support", "Turn"]}));
            if parameter {
                run(&mut s, "parameters.change", json!({"name": "side", "expression": "30 mm"}));
            } else {
                run(&mut s, "timeline.edit", json!({"feature": "Support", "set": {"length": 30}}));
            }
            assert!((feature_bounds(&s, form)[3] - 30.0).abs() < 0.1, "the original follows its cube");
            let r = run(&mut s, "timeline.paste", json!({"translate": [100, 0, 0]}));
            assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
            let there = feature_bounds(&s, r["pasted"][1]["id"].as_u64().unwrap());
            let near = there.iter().zip([100.0, 0.0, 0.0, 100.0 + radius, radius, 20.0]).all(|(got, want)| (got - want).abs() < 0.1);
            assert!(near, "parameter {parameter}: {there:?}");
        }
    }

    /// Neither does an edge that is shorter on the copy, or was on the original, move the axis: a 20 mm
    /// cube, made as a box or from a sketch, and its upright edge at x = 20, y = 0 turned 90 degrees
    /// about the line along X at z = -10. With the top 2 mm of the edge chamfered off after the turn,
    /// the copy pasted alone reads the short edge, z in 0..18; chamfered off before it, the copy pasted
    /// with the cube but not the chamfer reads the whole one. The quarter ring reaches from the radius
    /// 10 to 28 or 30.
    #[test]
    fn a_form_revolve_of_an_edge_that_is_cut_short_keeps_its_axis() {
        let mut wrong = Vec::new();
        for (drawn, chamfered_first) in [(false, false), (false, true), (true, false), (true, true)] {
            for by in [[0.0; 3], [30.0, 0.0, 0.0], [0.0, 40.0, 50.0]] {
                let mut s = Session::default();
                if drawn {
                    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
                    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
                    run(&mut s, "sketch.finish", json!({}));
                    let cube = json!({"sketch": "Square", "distance": 20, "operation": "new", "name": "Support", "body_name": "Support"});
                    run(&mut s, "solid.extrude", cube);
                } else {
                    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Support", "body_name": "Support"}));
                }
                let chamfer = json!({"body": "Support", "edges": [[20, 10, 20]], "distance": 2, "name": "Chamfer"});
                if chamfered_first {
                    run(&mut s, "solid.chamfer", chamfer.clone());
                }
                let mesh = s.model.state().body("Support").unwrap().mesh();
                let on = |p: &solidcraft_kernel::api::Vec3| (p.x - 20.0).abs() < 1e-8 && p.y.abs() < 1e-8;
                let edge = mesh.edges.iter().position(|e| e.first().is_some_and(on) && e.last().is_some_and(on)).unwrap();
                let below = json!({"origin": [0, 0, -10], "dir": [1, 0, 0]});
                turn(&mut s, "form.revolve", json!({"body": "Support", "edges": [edge], "axis": below, "angle": 90, "segments": 2, "around": 4}));
                if !chamfered_first {
                    run(&mut s, "solid.chamfer", chamfer);
                }
                let features = match (chamfered_first, drawn) {
                    (false, _) => &["Turn"][..],
                    (true, false) => &["Support", "Turn"][..],
                    (true, true) => &["Square", "Support", "Turn"][..],
                };
                let copy = *copy_paste(&mut s, features, json!({"translate": by})).last().unwrap();
                let there = feature_bounds(&s, copy);
                let top = if chamfered_first { 20.0 } else { 18.0 };
                let want = [20.0, -10.0 - top, -10.0, 20.0, 0.0, top];
                if (0..6).any(|k| (there[k] - want[k] - by[k % 3]).abs() > 0.1) {
                    wrong.push(format!("drawn {drawn}, {features:?} by {by:?}: {there:.2?}, not {want:?} moved so"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// With the originals deleted before the length of the cube changes, there is only the copy to go
    /// by: about Z the pasted edge stands 30 mm from an axis 100 mm along X.
    #[test]
    fn a_form_revolve_of_edges_changed_after_its_original_is_deleted_keeps_its_axis() {
        let mut s = Session::default();
        quarter_of_edge(&mut s, "fixed axis");
        run(&mut s, "parameters.add", json!({"name": "side", "expression": "20 mm"}));
        run(&mut s, "timeline.edit", json!({"feature": "Support", "set": {"length": "side"}}));
        run(&mut s, "timeline.copy", json!({"features": ["Support", "Turn"]}));
        run(&mut s, "timeline.delete", json!({"feature": "Turn"}));
        run(&mut s, "timeline.delete", json!({"feature": "Support"}));
        run(&mut s, "parameters.change", json!({"name": "side", "expression": "30 mm"}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [100, 0, 0]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let there = feature_bounds(&s, r["pasted"][1]["id"].as_u64().unwrap());
        let near = there.iter().zip([100.0, 0.0, 0.0, 130.0, 30.0, 20.0]).all(|(got, want)| (got - want).abs() < 0.15);
        assert!(near, "{there:?}");
    }

    /// A plate that is made thicker between the copy and the paste, 10 to 15 mm, lifts the sketch of the
    /// body on it. That is no move either: about the line along X at y = 2, z = -10 the copy's axis goes as the
    /// paste moves the plate, whether its thickness is a parameter, which the copy has too, or was typed
    /// for the original only.
    #[test]
    fn a_form_revolve_of_edges_on_a_plate_made_thicker_after_the_copy_keeps_its_axis() {
        let mut wrong = Vec::new();
        for (parameter, translate, thick) in [(true, [0, 0, 50], 15.0), (true, [100, 0, 50], 15.0), (false, [0, 0, 50], 10.0)] {
            let mut s = Session::default();
            quarter_of_boss_edge(&mut s, "line below");
            run(&mut s, "parameters.add", json!({"name": "thick", "expression": "10 mm"}));
            run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "thick"}}));
            run(&mut s, "timeline.copy", json!({"features": ["Base", "Outline", "Boss", "Turn"]}));
            if parameter {
                run(&mut s, "parameters.change", json!({"name": "thick", "expression": "15 mm"}));
            } else {
                run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": 15}}));
            }
            let r = run(&mut s, "timeline.paste", json!({"translate": translate}));
            assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
            let there = feature_bounds(&s, r["pasted"][3]["id"].as_u64().unwrap());
            // Boss is 5 mm high, and the pasted axis at z = 40. Its edge at x = 20 goes along x as the plate does.
            let x = 20.0 + f64::from(translate[0]);
            let want = [x, -(thick + 13.0), 40.0, x, 2.0, thick + 55.0];
            if there.iter().zip(want).any(|(got, want)| (got - want).abs() > 0.15) {
                wrong.push(format!("parameter {parameter} by {translate:?}: {there:.2?}, not {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// An origin axis that moves between the copy and the paste is where it is when pasted, as the
    /// original finds it: with Holder 5 mm along -X, the square 10 to 20 mm beside Z is 15 to 25 mm
    /// from the axis, and the quarter reaches from x -5 to 20, in place and 30 mm along X.
    #[test]
    fn an_origin_axis_moved_after_the_copy_is_pasted_where_it_is() {
        for (command, _) in TURNED {
            let mut s = Session::default();
            let (turn, _) = quarter(&mut s, command, "origin axis");
            run(&mut s, "timeline.copy", json!({"features": ["Profile", "Turn"]}));
            let holder = s.doc.occurrences[0].id;
            run(&mut s, "occurrence.move", json!({"occurrence": holder, "translate": [-5, 0, 0], "capture": true, "move_grounded": true}));
            let first = feature_bounds(&s, turn);
            assert!((first[0] + 5.0).abs() < 0.1 && (first[3] - 20.0).abs() < 0.1, "{command}: {first:?}");
            for (paste, by) in [(json!({}), [0.0; 3]), (json!({"translate": [30, 0, 0]}), [30.0, 0.0, 0.0])] {
                let r = run(&mut s, "timeline.paste", paste);
                assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{command}: {r}");
                assert_moved(first, feature_bounds(&s, r["pasted"][1]["id"].as_u64().unwrap()), by, command);
            }
        }
    }

    /// The outer bottom edge of a ring about an origin axis, rounded, is found on the pasted ring,
    /// which turns about a stated line.
    #[test]
    fn a_round_on_a_ring_about_an_origin_axis_is_pasted_with_it() {
        let mut s = Session::default();
        let holder = run(&mut s, "component.create", json!({"name": "Holder", "activate": false}))["occurrence"].clone();
        let axis = json!(format!("o:{holder}/origin/Z"));
        turned_profile(&mut s, "XZ", "solid.revolve", json!({"sketch": "Profile", "name": "Turn", "body_name": "Ring"}), axis);
        run(&mut s, "solid.fillet", json!({"body": "Ring", "radius": 2, "edges": [[0, 20, 0]], "name": "Round"}));
        let volume = |s: &Session, name: &str| solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().volume;
        let first = volume(&s, "Ring");
        copy_paste(&mut s, &["Profile", "Turn", "Round"], json!({"translate": [30, 0, 0]}));
        let copy = volume(&s, "Ring (2)");
        // The ring alone has pi * (20^2 - 10^2) * 10 mm3; the round takes some off both.
        assert!(first < 9424.7 - 50.0 && (first - copy).abs() < 1e-6 * first, "{first} {copy}");
    }

    /// Paste New of a component copies the sketch or construction axis its revolve or coil turns
    /// about, and the copy turns about that.
    #[test]
    fn a_revolve_pasted_new_turns_about_the_copied_axis() {
        for (command, _) in TURNED {
            for case in ["fixed axis", "sketch line", "construction axis", "construction axis as geometry"] {
                // A coil's X, Y or Z is the design's, not its component's: Paste New refuses a move.
                if command == "solid.coil" && case == "fixed axis" {
                    continue;
                }
                let mut s = Session::default();
                let made = run(&mut s, "component.create", json!({"name": "Part"}));
                let (turn, on) = quarter(&mut s, command, case);
                run(&mut s, "component.activate", json!({"component": 0}));
                let paste = json!({"component": made["component"], "occurrence": made["occurrence"], "translate": [0, 80, 0]});
                let part = run(&mut s, "component.paste_new", paste)["component"].as_u64().unwrap();
                let copy = s.doc.features.iter().find(|f| f.component == part && f.kind.turned_sketch().is_some()).unwrap().id;
                let what = format!("{command} about {case}");
                assert_moved(feature_bounds(&s, turn), feature_bounds(&s, copy), [0.0, 80.0, 0.0], &what);
                let owner = axis_owner(&s, copy).and_then(|id| s.doc.feature(id)).map(|f| f.component);
                assert_eq!(owner, on.map(|_| part), "{what}");
            }
        }
    }

    /// A Form Revolve of CAD edges turns right-handed about its axis, and an edge points along its
    /// largest positive component in the frame it is read in. Pasted or moved into a component
    /// turned over about X, the edge up Z points the other way, and the copy still turns its own
    /// way: a quarter of the cube's upright edge about another stands in y 0..20, not -20..0. A
    /// profile drawn in a sketch turns toward the sketch's normal, whichever way the edge points.
    #[test]
    fn a_form_revolve_about_an_edge_turns_its_own_way_in_a_component_turned_over() {
        for (drawn, features) in [(false, &["Support", "Turn"][..]), (false, &["Turn"][..]), (true, &["Support", "Profile", "Turn"][..])] {
            let mut s = Session::default();
            let form = if drawn {
                run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Support", "body_name": "Support"}));
                let params = json!({"sketch": "Profile", "segments": 12, "angle": 90});
                turned_profile(&mut s, "XZ", "form.revolve", params, json!({"edge": [0, 0, 10]}))
            } else {
                quarter_of_edge(&mut s, "edge")
            };
            let first = feature_bounds(&s, form);
            let (component, at) = turned_component(&mut s, [100, 0, 0], [1, 0, 0], 180);
            let pasted = copy_paste(&mut s, features, json!({"component": component, "component_path": [at]}));
            assert_moved(first, feature_bounds(&s, *pasted.last().unwrap()), [0.0; 3], &format!("{features:?} pasted"));
            run(&mut s, "component.move_features", json!({"features": features, "component": component}));
            assert_moved(first, feature_bounds(&s, form), [0.0; 3], &format!("{features:?} moved"));
        }
    }

    /// The original can be gone, or changed, by the time its copy is pasted.
    #[test]
    fn a_revolve_pasted_after_its_original_is_deleted_keeps_its_shape() {
        let mut s = Session::default();
        let turn = turned_profile(&mut s, "XY", "solid.revolve", json!({"sketch": "Profile", "name": "Turn"}), json!("Y"));
        let first = feature_bounds(&s, turn);
        run(&mut s, "timeline.copy", json!({"features": ["Profile", "Turn"]}));
        run(&mut s, "timeline.delete", json!({"feature": "Turn"}));
        run(&mut s, "timeline.delete", json!({"feature": "Profile"}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [60, 0, 0]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        assert_moved(first, feature_bounds(&s, r["pasted"][1]["id"].as_u64().unwrap()), [60.0, 0.0, 0.0], "its original deleted");
    }

    /// A pasted coil that joins a body made by an earlier copy joins that copy, not the original.
    #[test]
    fn a_pasted_coil_joins_the_pasted_body() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 5, "name": "Base", "body_name": "Plate"}));
        run(
            &mut s,
            "solid.coil",
            json!({"diameter": 16, "pitch": 6, "revolutions": 3, "section_size": 2, "base": [15, 15, 5], "operation": "join", "targets": ["Plate"], "name": "Spring"}),
        );
        run(&mut s, "timeline.copy", json!({"features": ["Base", "Spring"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [50, 0, 0]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let spring = r["pasted"][1]["name"].as_str().unwrap_or_default().to_string();
        let def = run(&mut s, "timeline.inspect", json!({"feature": spring}));
        assert_eq!(def["definition"]["targets"], json!(["Plate (2)"]), "{def}");
        let st = s.world_state().unwrap();
        let v = |name: &str| solidcraft_kernel::measure(&st.body(name).unwrap().body).unwrap().volume;
        // A spring on the wrong plate is hundreds of mm³ off. The two plates are measured apart
        // (one moved 50 mm), which the boolean and the measure each round in their own way:
        // a few 1e-6 mm³ on 5000.
        assert!((v("Plate") - v("Plate (2)")).abs() < 1e-8 * v("Plate"), "each plate carries one spring: {} vs {}", v("Plate"), v("Plate (2)"));
    }

    #[test]
    fn a_pasted_coil_follows_the_pasted_edge_into_a_component() {
        let mut s = Session::default();
        let base = run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"name":"Base","body_name":"Block"}));
        let name = format!("F{}:-x|F{}:-y", base["feature"], base["feature"]);
        run(
            &mut s,
            "solid.coil",
            json!({"axis":{"type":"placed_edge","body":"Block","path":[],"at":[0,0,5],"name":name},
                   "diameter":20,"pitch":6,"revolutions":2,"section_size":2,"body_name":"Spring","name":"Wind"}),
        );
        let component = run(&mut s, "component.create", json!({"name":"Copy Part","activate":false}));
        run(&mut s, "timeline.copy", json!({"features":["Base","Wind"]}));
        let pasted = run(&mut s, "timeline.paste", json!({"translate":[50,0,0],"component":component["component"]}));
        assert_eq!(pasted["errors"].as_array().map(Vec::len), Some(0), "{pasted}");
        let state = s.world_state().unwrap();
        let bounds = |name: &str| state.body(name).unwrap().body.exact_bounds().unwrap();
        assert!((bounds("Spring (2)").min.x - bounds("Spring").min.x - 50.).abs() < 1e-6);
    }

    /// A pasted Form Revolve of a CAD edge about another turns the pasted body's edge about the
    /// pasted body's other edge: both are named on the pasted body, picked where they were moved
    /// to, and the pasted sleeve stands beside the first. The profile edge kept the original's
    /// name, which the pasted body does not have, and the paste failed; and the Form's placement
    /// moved the sleeve, rebuilt where its moved edges are, a second time.
    #[test]
    fn a_pasted_form_revolve_turns_about_the_pasted_edge() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Cube", "body_name": "Support"}));
        let mesh = s.model.state().body("Support").unwrap().mesh();
        let on = |p: &solidcraft_kernel::api::Vec3| (p.x - 20.0).abs() < 1e-8 && p.y.abs() < 1e-8;
        let profile = mesh.edges.iter().position(|edge| edge.first().is_some_and(on) && edge.last().is_some_and(on)).unwrap();
        // The cube's upright edge at x = 20, y = 0 about its upright edge at x = y = 0: a sleeve
        // of radius 20 about that edge, 20 mm high.
        run(&mut s, "form.revolve", json!({"body": "Support", "edges": [profile], "axis": {"edge": [0, 0, 10]}, "segments": 2}));
        run(&mut s, "form.prototype.commit", json!({"name": "Sleeve", "tolerance": 0.01}));
        run(&mut s, "timeline.copy", json!({"features": ["Cube", "Sleeve"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [50, 0, 0]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let id = |k: usize| r["pasted"][k]["id"].as_u64().unwrap();
        // The profile edge and the axis name the pasted cube's edges, picked where they now are.
        let def = run(&mut s, "timeline.inspect", json!({"feature": id(1)}));
        let pipe = &def["definition"]["definition"]["pipe"];
        assert_eq!(pipe["source"]["edges"], json!([{"name": format!("F{0}:+x|F{0}:-y", id(0)), "pick": [70.0, 0.0, 10.0]}]), "{pipe}");
        let axis = &pipe["generator"]["revolve"]["axis"]["geo"];
        assert_eq!(axis["name"], format!("F{0}:-x|F{0}:-y", id(0)), "{axis}");
        assert_eq!(axis["at"], json!([50.0, 0.0, 10.0]), "{axis}");
        let state = s.world_state().unwrap();
        let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).unwrap().body.exact_bounds().unwrap();
        let (first, pasted) = (bounds(s.doc.find_feature("Sleeve").unwrap().id), bounds(id(1)));
        assert!((first.min.x + 20.0).abs() < 0.1 && (pasted.min.x - 30.0).abs() < 0.1, "{first:?} {pasted:?}");
        assert!((pasted.min.x - first.min.x - 50.0).abs() < 1e-6 && (pasted.max.y - first.max.y).abs() < 1e-6, "{first:?} {pasted:?}");
        // The sleeve pasted alone turns the first cube's edges, which stay, and its placement
        // moves it: 30 mm up, once.
        run(&mut s, "timeline.copy", json!({"features": ["Sleeve"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [0, 0, 30]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let state = s.world_state().unwrap();
        let alone = state.bodies.iter().find(|b| b.feature == r["pasted"][0]["id"].as_u64().unwrap()).unwrap().body.exact_bounds().unwrap();
        assert!((alone.min.z - 30.0).abs() < 1e-6 && (alone.max.z - 50.0).abs() < 1e-6 && (alone.min.x - first.min.x).abs() < 1e-6, "{alone:?}");
    }

    /// A Form pipe, extrusion or revolve of a sketch is rebuilt from that sketch where it reads it
    /// and then placed. Pasted with its sketch 100 mm along Y, it is moved once, not twice. Pasted
    /// with its sketch, or alone, into a component standing away and turned 37 degrees about a
    /// slanted axis, it stays where the original is in the world: with its sketch it is rebuilt in
    /// the turned copy, alone it reads the first sketch in that component's frame. A pipe rebuilt
    /// in the turned frame comes out turned slightly about its own path (its bounds then differ
    /// by some hundredths of a millimetre), so a move of one is refused and left out here; extrusions
    /// and revolves are exact. A Form with no
    /// placement of its own pasted with its sketch still has none, to the bit; one placed a quarter
    /// turn about Y and 5 mm along X goes along with it. Moved into that component, an extrusion or
    /// revolve stays where it is too.
    #[test]
    fn pasted_form_pipes_extrusions_and_revolves_are_moved_once() {
        use solidcraft_doc::FeatureKind;
        use solidcraft_kernel::api::Vec3;
        let line = [("sketch.line", json!({"points": [[10, 0], [20, 20]]}))];
        let rectangle = [("sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 20]}))];
        let beside_axis = [rectangle[0].clone(), ("sketch.line", json!({"points": [[0, 0], [0, 30]], "ids": ["axis"], "construction": true}))];
        let placements = [
            solidcraft_doc::forms::Placement::default(),
            solidcraft_doc::forms::Placement { origin: Vec3::new(5.0, 0.0, 0.0), axes: [Vec3::Z, Vec3::Y, -Vec3::X] },
        ];
        for (command, draw, request) in [
            ("form.pipe", &line[..], json!({"diameter": 4})),
            ("form.extrude", &rectangle[..], json!({"distance": 20})),
            ("form.revolve", &beside_axis[..], json!({"axis": "axis"})),
        ] {
            for placement in &placements {
                let what = format!("{command} placed at {:?}", placement.origin);
                let mut s = Session::default();
                run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
                for (drawing, at) in draw {
                    run(&mut s, drawing, at.clone());
                }
                run(&mut s, "sketch.finish", json!({}));
                let mut request = request.clone();
                request["sketch"] = json!(s.doc.find_feature("Section").unwrap().id);
                run(&mut s, command, request);
                let form = run(&mut s, "form.prototype.commit", json!({"name": "Form", "tolerance": 0.01}))["feature"].as_u64().unwrap();
                if let Some(FeatureKind::Form { definition, .. }) = s.doc_mut().feature_mut(form).map(|f| &mut f.kind) {
                    definition.placement = placement.clone();
                }
                s.refresh();
                let made = run(&mut s, "component.create", json!({"name": "Turned", "activate": false}));
                let (turned, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
                run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
                run(
                    &mut s,
                    "occurrence.move",
                    json!({"occurrence": at, "translate": [100, 20, 30], "axis": [1, 1, 1], "angle": "37 deg", "capture": true}),
                );
                let mut pasted = Vec::new();
                for (features, into) in [
                    (json!(["Section", "Form"]), json!({"translate": [0, 100, 0]})),
                    (json!(["Section", "Form"]), json!({"component": turned, "component_path": [at]})),
                    (json!(["Form"]), json!({"component": turned, "component_path": [at]})),
                ] {
                    run(&mut s, "timeline.copy", json!({"features": features}));
                    let r = run(&mut s, "timeline.paste", into);
                    assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{what}: {r}");
                    pasted.push(r["pasted"].as_array().unwrap().last().unwrap()["id"].as_u64().unwrap());
                }
                let state = s.world_state().unwrap();
                let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).unwrap().body.exact_bounds().unwrap();
                let first = bounds(form);
                let along = bounds(pasted[0]);
                let shift = Vec3::new(0.0, 100.0, 0.0);
                assert!(along.min.dist(first.min + shift) < 1e-6 && along.max.dist(first.max + shift) < 1e-6, "{what}: {first:?} {along:?}");
                for (copy, how) in [(pasted[1], "with its sketch"), (pasted[2], "alone")] {
                    let there = bounds(copy);
                    let off = if command == "form.pipe" { 0.1 } else { 1e-6 };
                    assert!(there.min.dist(first.min) < off && there.max.dist(first.max) < off, "{what} {how}: {first:?} {there:?}");
                }
                if placement.is_identity()
                    && let Some(FeatureKind::Form { definition, .. }) = s.doc.feature(pasted[1]).map(|f| &f.kind)
                {
                    assert!(definition.placement.is_identity(), "{what}: {:?}", definition.placement);
                }
                if command != "form.pipe" {
                    run(&mut s, "component.move_features", json!({"features": ["Section", "Form"], "component": turned}));
                    let state = s.world_state().unwrap();
                    let there = state.bodies.iter().find(|b| b.feature == form).unwrap().body.exact_bounds().unwrap();
                    assert!(there.min.dist(first.min) < 1e-6 && there.max.dist(first.max) < 1e-6, "{what} moved: {first:?} {there:?}");
                }
            }
        }
    }

    /// A Form pipe or extrusion pasted without its sketch into the second placement of a component is
    /// seen there where the original is: it reads the sketch through the first placement, and its own
    /// placement takes it from there into the second, which stands 90 degrees turned against it.
    #[test]
    fn a_form_pipe_or_extrusion_is_pasted_alone_into_a_second_placement() {
        for (command, draw, points, mut request) in [
            ("form.pipe", "sketch.line", json!({"points": [[10, 0], [20, 20]]}), json!({"diameter": 4})),
            ("form.extrude", "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 20]}), json!({"distance": 20})),
        ] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
            run(&mut s, draw, points);
            run(&mut s, "sketch.finish", json!({}));
            request["sketch"] = json!(s.doc.find_feature("Section").unwrap().id);
            run(&mut s, command, request);
            let form = run(&mut s, "form.prototype.commit", json!({"name": "Form", "tolerance": 0.01}))["feature"].as_u64().unwrap();
            let first = feature_bounds(&s, form);
            let (component, at) = turned_component(&mut s, [100, 20, 30], [0, 0, 1], 0);
            let second = placed_again(&mut s, at, [-40, 60, 10], [0, 0, 1], 90);
            let copy = copy_paste(&mut s, &["Form"], json!({"component": component, "component_path": [second]}))[0];
            assert!(stands_in(&s, copy, true, first), "{command}: {:?} is not {first:?}", placed_bounds(&s, copy, 1));
        }
    }

    /// A Form Revolve pasted without some of what it is rebuilt from reads all of it as its
    /// original does, and is moved once, by the paste's shift, wherever that shift points. The
    /// rectangle from 10 to 20 mm beside the vertical of the XZ plane, 20 mm down Z, turned a
    /// whole turn about Z (stated as a direction alone) is the ring x, y in -20..20, z in -20..0;
    /// the rectangle 10 mm wide about that vertical turned about the upright edge of a 20 mm
    /// cube at x = 20, y = 0 the ring 15 to 25 mm round that edge; the cube's upright edge at
    /// x = 20, y = 0 turned about its edge at x = y = 0, or about Z, a sleeve of radius 20, 20 mm high. Pasted
    /// alone 5 mm back along X, the stated axis was moved with the record and the cage again by
    /// the placement (radii 15 to 25); pasted along Y, out of the sketch plane, the moved axis
    /// was not in it. A Form pasted with its sketch but not the cube its axis is on, or with the
    /// cube but not its sketch, reads the sketch and the cube it read before, and keeps its
    /// shape. Its record is its original's: the pastes go into the same component.
    #[test]
    fn a_pasted_form_revolve_that_reads_what_the_paste_leaves_behind_moves_once() {
        use solidcraft_kernel::api::Vec3;
        let (stated, edge) = (json!({"dir": [0, 0, 1]}), json!({"edge": [20, 0, 10]}));
        let (alone, with_sketch, with_cube) = (&["Form"][..], &["Section", "Form"][..], &["Cube", "Form"][..]);
        let about_z = [[-20.0, -20.0, -20.0], [20.0, 20.0, 0.0]];
        let round_edge = [[-5.0, -25.0, -20.0], [45.0, 25.0, 0.0]];
        let sleeve = [[-20.0, -20.0, 0.0], [20.0, 20.0, 20.0]];
        for (beside, axis, copied, shift, want) in [
            (Some([10, 20]), &stated, alone, [-5.0, 0.0, 0.0], about_z),
            (Some([10, 20]), &stated, alone, [0.0, 5.0, 0.0], about_z),
            (Some([-5, 5]), &edge, alone, [-5.0, 0.0, 0.0], round_edge),
            (Some([-5, 5]), &edge, alone, [0.0, 7.0, 0.0], round_edge),
            (Some([-5, 5]), &edge, with_sketch, [0.0, 7.0, 0.0], round_edge),
            (Some([-5, 5]), &edge, with_cube, [-5.0, 0.0, 0.0], round_edge),
            (None, &json!({"edge": [0, 0, 10]}), alone, [5.0, 7.0, 0.0], sleeve),
            (None, &json!("Z"), alone, [5.0, 7.0, 0.0], sleeve),
        ] {
            let what = format!("{beside:?} about {axis}, {copied:?} pasted by {shift:?}");
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Cube", "body_name": "Support"}));
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
            if let Some([from, to]) = beside {
                run(&mut s, "sketch.rectangle.two_point", json!({"p0": [from, 0], "p1": [to, 20]}));
            }
            run(&mut s, "sketch.finish", json!({}));
            let request = match beside {
                Some(_) => json!({"sketch": s.doc.find_feature("Section").unwrap().id, "axis": axis, "segments": 12}),
                None => {
                    let mesh = s.model.state().body("Support").unwrap().mesh();
                    let on = |p: &Vec3| (p.x - 20.0).abs() < 1e-8 && p.y.abs() < 1e-8;
                    let profile = mesh.edges.iter().position(|e| e.first().is_some_and(on) && e.last().is_some_and(on)).unwrap();
                    json!({"body": "Support", "edges": [profile], "axis": axis, "segments": 2})
                }
            };
            run(&mut s, "form.revolve", request);
            let form = run(&mut s, "form.prototype.commit", json!({"name": "Form", "tolerance": 0.01}))["feature"].as_u64().unwrap();
            run(&mut s, "timeline.copy", json!({"features": copied}));
            let r = run(&mut s, "timeline.paste", json!({"translate": shift}));
            assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{what}: {r}");
            let pasted = r["pasted"].as_array().unwrap().last().unwrap()["id"].as_u64().unwrap();
            let state = s.world_state().unwrap();
            let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).unwrap().body.exact_bounds().unwrap();
            let (first, there) = (bounds(form), bounds(pasted));
            let moved = Vec3::new(shift[0], shift[1], shift[2]);
            let near = |got: Vec3, want: [f64; 3]| got.dist(Vec3::new(want[0], want[1], want[2])) < 0.1;
            assert!(near(first.min, want[0]) && near(first.max, want[1]), "{what}: {first:?}");
            assert!(there.min.dist(first.min + moved) < 1e-6 && there.max.dist(first.max + moved) < 1e-6, "{what}: {first:?} {there:?}");
            let pipe = |s: &mut Session, feature: u64| {
                let inspected = run(s, "timeline.inspect", json!({"feature": feature}));
                inspected["definition"]["definition"]["pipe"].clone()
            };
            assert_eq!(pipe(&mut s, pasted), pipe(&mut s, form), "{what}");
        }
    }

    /// A paste that moves nothing moves nothing twice: a Form pasted in place with its section,
    /// the cube its axis is on left behind, reads the pasted section as any pasted feature
    /// reads what was copied with it, and its ring is where the first one is (the rectangle
    /// 10 mm wide about the vertical of the XZ plane, 20 mm down Z, turned about the cube's
    /// upright edge at x = 20, y = 0: 15 to 25 mm round it).
    #[test]
    fn a_form_pasted_in_place_reads_the_section_pasted_with_it() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Cube", "body_name": "Support"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, 0], "p1": [5, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        let section = s.doc.find_feature("Section").unwrap().id;
        run(&mut s, "form.revolve", json!({"sketch": section, "axis": {"edge": [20, 0, 10]}, "segments": 12}));
        let form = run(&mut s, "form.prototype.commit", json!({"name": "Form", "tolerance": 0.01}))["feature"].as_u64().unwrap();
        run(&mut s, "timeline.copy", json!({"features": ["Section", "Form"]}));
        let r = run(&mut s, "timeline.paste", json!({}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let id = |k: usize| r["pasted"][k]["id"].as_u64().unwrap();
        let def = run(&mut s, "timeline.inspect", json!({"feature": id(1)}));
        assert_eq!(def["definition"]["definition"]["pipe"]["source"]["sketch"], json!(id(0)), "{def}");
        let state = s.world_state().unwrap();
        let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).unwrap().body.exact_bounds().unwrap();
        let (first, there) = (bounds(form), bounds(id(1)));
        let near = |got: solidcraft_kernel::api::Vec3, want: [f64; 3]| [got.x, got.y, got.z].iter().zip(want).all(|(g, w)| (g - w).abs() < 0.1);
        assert!(near(first.min, [-5.0, -25.0, -20.0]) && near(first.max, [45.0, 25.0, 0.0]), "{first:?}");
        assert!(there.min.dist(first.min) < 1e-6 && there.max.dist(first.max) < 1e-6, "{first:?} {there:?}");
    }

    /// A Form pasted into another component, without some of what it is rebuilt from, reads all
    /// of it as its original does, from the target's frame: the stated axis and the picks of its
    /// record are carried by the frame change, and the copy lands moved by the paste's shift
    /// alone. "Shifted" stands 100 mm along X, so its frame sees the first component's points
    /// 100 mm back: a stated origin [0, 0, 0] is [-100, 0, 0] there, an edge picked at x = 20 is
    /// picked at x = -80; a shift is the same shift in the world. "Turned" is also turned 37
    /// degrees about [1, 1, 1], which a shift along [1, 1, 1] does not change. The rectangle 10
    /// to 20 mm beside the vertical of the XZ plane, 20 mm down Z, about Z is the ring x, y in
    /// -20..20, z in -20..0; the cube's upright edge at x = 20, y = 0 about Z, whether stated by
    /// the construction axis Pole or by a line of another sketch, the sleeve of radius 20, 20 mm
    /// high; the loop round the cube's top extruded 5 mm the 20 by 20 lid.
    #[test]
    fn a_form_pasted_into_a_component_reads_what_the_paste_leaves_behind_from_there() {
        use solidcraft_kernel::api::Vec3;
        // The record's points as the frame of "Shifted" sees them.
        fn shifted(value: &Value) -> Value {
            match value {
                Value::Object(fields) => Value::Object(
                    fields
                        .iter()
                        .map(|(key, field)| match (key.as_str(), field.as_array().map(Vec::as_slice)) {
                            ("pick" | "origin", Some([x, y, z])) => (key.clone(), json!([x.as_f64().unwrap() - 100.0, y, z])),
                            _ => (key.clone(), shifted(field)),
                        })
                        .collect(),
                ),
                Value::Array(items) => Value::Array(items.iter().map(shifted).collect()),
                other => other.clone(),
            }
        }
        let about_z = Some([[-20.0, -20.0, -20.0], [20.0, 20.0, 0.0]]);
        let sleeve = Some([[-20.0, -20.0, 0.0], [20.0, 20.0, 20.0]]);
        let (alone, with_cube) = (&["Form"][..], &["Cube", "Form"][..]);
        for (case, copied, into, shift, want) in [
            ("stated", alone, "Shifted", [0.0, 7.0, 0.0], about_z),
            ("stated", alone, "Turned", [0.0, 0.0, 0.0], about_z),
            ("stated", alone, "Turned", [5.0, 5.0, 5.0], about_z),
            ("pole", with_cube, "Shifted", [0.0, 7.0, 0.0], sleeve),
            ("foreign line", with_cube, "Shifted", [0.0, 7.0, 0.0], sleeve),
            // Which way the lid goes from the top is the extrusion's; its box across is not.
            ("lid", alone, "Shifted", [0.0, 7.0, 0.0], None),
        ] {
            let what = format!("{case}, {copied:?} into {into} by {shift:?}");
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Cube", "body_name": "Support"}));
            run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 10]}, "name": "Pole"}));
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Axes"}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 30]], "ids": ["axis"], "construction": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 20]}));
            run(&mut s, "sketch.finish", json!({}));
            let mesh = s.model.state().body("Support").unwrap().mesh();
            let ends = |edge: &[Vec3], on: &dyn Fn(&Vec3) -> bool| edge.first().is_some_and(on) && edge.last().is_some_and(on);
            let upright = mesh.edges.iter().position(|e| ends(e, &|p| (p.x - 20.0).abs() < 1e-8 && p.y.abs() < 1e-8)).unwrap();
            let lid: Vec<usize> = (0..mesh.edges.len()).filter(|&i| ends(&mesh.edges[i], &|p| (p.z - 20.0).abs() < 1e-8)).collect();
            let (section, axes) = (s.doc.find_feature("Section").unwrap().id, s.doc.find_feature("Axes").unwrap().id);
            let (command, request) = match case {
                "stated" => ("form.revolve", json!({"sketch": section, "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "segments": 12})),
                "pole" => ("form.revolve", json!({"body": "Support", "edges": [upright], "axis": "Pole", "segments": 2})),
                "foreign line" => {
                    ("form.revolve", json!({"body": "Support", "edges": [upright], "axis": {"sketch": axes, "curve": "axis"}, "segments": 2}))
                }
                _ => ("form.extrude", json!({"body": "Support", "edges": lid, "distance": 5, "segments": 8, "layers": 1})),
            };
            run(&mut s, command, request);
            let form = run(&mut s, "form.prototype.commit", json!({"name": "Form", "tolerance": 0.01}))["feature"].as_u64().unwrap();
            let mut target = None;
            for (name, mut motion) in [
                ("Shifted", json!({"translate": [100, 0, 0]})),
                ("Turned", json!({"translate": [100, 20, 30], "axis": [1, 1, 1], "angle": "37 deg"})),
            ] {
                let made = run(&mut s, "component.create", json!({"name": name, "activate": false}));
                let at = made["occurrence"].as_u64().unwrap();
                run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
                motion["occurrence"] = json!(at);
                run(&mut s, "occurrence.move", motion);
                if name == into {
                    target = Some((made["component"].as_u64().unwrap(), at));
                }
            }
            let (component, at) = target.unwrap();
            run(&mut s, "timeline.copy", json!({"features": copied}));
            let r = run(&mut s, "timeline.paste", json!({"component": component, "component_path": [at], "translate": shift}));
            assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{what}: {r}");
            let pasted = r["pasted"].as_array().unwrap().last().unwrap()["id"].as_u64().unwrap();
            let state = s.world_state().unwrap();
            let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).unwrap().body.exact_bounds().unwrap();
            let (first, there) = (bounds(form), bounds(pasted));
            let near = |got: Vec3, want: [f64; 3], axes: usize| [got.x, got.y, got.z].iter().zip(want).take(axes).all(|(g, w)| (g - w).abs() < 0.1);
            let [low, high] = want.unwrap_or([[0.0, 0.0, 0.0], [20.0, 20.0, 0.0]]);
            let axes = if want.is_some() { 3 } else { 2 };
            assert!(near(first.min, low, axes) && near(first.max, high, axes), "{what}: {first:?}");
            let moved = Vec3::new(shift[0], shift[1], shift[2]);
            assert!(there.min.dist(first.min + moved) < 1e-6 && there.max.dist(first.max + moved) < 1e-6, "{what}: {first:?} {there:?}");
            if into == "Shifted" {
                let pipe = |s: &mut Session, feature: u64| {
                    let inspected = run(s, "timeline.inspect", json!({"feature": feature}));
                    inspected["definition"]["definition"]["pipe"].clone()
                };
                assert_eq!(pipe(&mut s, pasted), shifted(&pipe(&mut s, form)), "{what}");
            }
        }
    }

    /// One construction feature's point, or its axis's origin and direction, as evaluated.
    fn construct_at(s: &Session, id: u64) -> (cad_values::Vec3, cad_values::Vec3) {
        use solidcraft_doc::construct::ConstructGeom;
        match s.model.state().construct.iter().find(|c| c.feature == id).map(|c| c.geom.clone()) {
            Some(ConstructGeom::Point(p)) => (p, cad_values::Vec3::new(0.0, 0.0, 0.0)),
            Some(ConstructGeom::Axis { origin, dir }) => (origin, dir),
            other => panic!("feature {id} is no point or axis: {other:?}"),
        }
    }

    /// A construction point or axis pasted with the sketch or the body it is built on is built on
    /// the copy: it moves with the paste, and deleting the original leaves it standing.
    #[test]
    fn pasted_construction_is_built_on_the_pasted_sketch_and_body() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "construct.point.vertex", json!({"point": {"sketch": "S", "point": "p3"}, "name": "Corner"}));
        run(&mut s, "construct.axis.edge", json!({"edge": {"sketch": "S", "curve": "l1"}, "name": "Hinge"}));
        run(&mut s, "solid.cylinder", json!({"radius": "10 mm", "height": "20 mm", "body_name": "Sleeve", "name": "Tube"}));
        run(&mut s, "construct.point.center", json!({"of": {"edge": [10, 0, 20]}, "name": "Mid"}));
        run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [10, 0, 10]}, "name": "Spin"}));
        run(&mut s, "timeline.copy", json!({"features": ["S", "Corner", "Hinge", "Tube", "Mid", "Spin"]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [50, 0, 30]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let id = |k: usize| r["pasted"][k]["id"].as_u64().unwrap();
        let near = |a: cad_values::Vec3, b: [f64; 3]| a.dist(cad_values::Vec3::new(b[0], b[1], b[2])) < 1e-6;
        let check = |s: &Session| {
            let (corner, _) = construct_at(s, id(1));
            assert!(near(corner, [60.0, 10.0, 30.0]), "the corner of the pasted sketch: {corner:?}");
            let (hinge, along) = construct_at(s, id(2));
            assert!(
                hinge.y.abs() < 1e-6 && (hinge.z - 30.0).abs() < 1e-6 && along.y.abs() < 1e-9 && along.z.abs() < 1e-9,
                "the pasted sketch's edge: {hinge:?} {along:?}"
            );
            let (mid, _) = construct_at(s, id(4));
            assert!(near(mid, [50.0, 0.0, 50.0]), "the centre of the pasted cylinder's rim: {mid:?}");
            let (spin, _) = construct_at(s, id(5));
            assert!((spin.x - 50.0).abs() < 1e-6 && spin.y.abs() < 1e-6, "the pasted cylinder's axis: {spin:?}");
        };
        check(&s);
        // The originals go; the copies stay as they were.
        let originals: Vec<Value> = ["S", "Tube"].iter().map(|n| json!({"type": "feature", "id": s.doc.find_feature(n).unwrap().id})).collect();
        run(&mut s, "selection.delete", json!({"items": originals}));
        for k in [1, 2, 4, 5] {
            assert!(s.model.result(id(k)).and_then(|r| r.error.clone()).is_none(), "{:?}", s.model.result(id(k)).and_then(|r| r.error.clone()));
        }
        check(&s);
    }

    /// A copied body transfer is left out of a paste: the copies go into the component they are
    /// pasted into. A pasted transfer belonged to that component and not to its destination, and
    /// the saved design no longer loaded.
    #[test]
    fn a_copied_body_transfer_is_left_out_of_the_paste() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base", "body_name": "Block"}));
        let a = run(&mut s, "component.create", json!({"name": "A", "activate": false}))["component"].as_u64().unwrap_or_default();
        run(&mut s, "component.move_bodies", json!({"bodies": ["Block"], "component": "A"}));
        let transfer = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::BodyTransfer { .. })).map(|f| f.name.clone());
        let transfer = transfer.unwrap_or_default();
        run(&mut s, "timeline.copy", json!({"features": ["Base", transfer]}));
        let r = run(&mut s, "timeline.paste", json!({"translate": [20, 0, 0]}));
        assert_eq!(r["pasted"].as_array().map(Vec::len), Some(1), "{r}");
        assert_eq!(r["notices"], json!([format!("{transfer} is a body transfer and was not pasted")]), "{r}");
        let state = s.model.state();
        assert_eq!(state.body("Block").map(|b| s.doc.model_body_component(b)), Some(a));
        assert_eq!(state.body("Block (2)").map(|b| s.doc.model_body_component(b)), Some(0), "the copy is in the root, where it was pasted");
        if let Err(e) = solidcraft_doc::Document::from_json(&s.doc.to_json()) {
            panic!("the design loads back: {e}");
        }
        run(&mut s, "timeline.copy", json!({"features": [transfer]}));
        let err = s.execute("timeline.paste", &json!({})).map(|v| v.to_string()).unwrap_or_else(|e| e.to_string());
        assert!(err.contains("body transfers are not pasted"), "{err}");
    }
}
