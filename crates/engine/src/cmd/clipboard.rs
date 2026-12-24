//! Copy and paste of timeline features. Pasted features are independent copies: sketches get
//! their own dimension parameters, feature inputs their own names, and references inside the
//! copied set point at the copies.

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::construct::GeoRef;
use solidcraft_doc::{AxisRef, FeatureKind, PlaneRef};

use super::CommandSpec;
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
         its original is in the world (copies into their own component keep its coordinates); body transfers are left out; \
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

fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.copy";
    let keys = copy_keys(p)?;
    let ids = keys.iter().map(|key| super::edit::feature_id(s, Some(key), cmd)).collect::<Result<Vec<_>>>()?;
    // Keep timeline order so sketches come before the features that use them.
    let copied: Vec<solidcraft_doc::Feature> = s.doc.features.iter().filter(|f| ids.contains(&f.id)).cloned().collect();
    let names: Vec<String> = copied.iter().map(|f| f.name.clone()).collect();
    s.clipboard_ups = up_frames(s, &copied);
    s.clipboard = copied;
    s.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of_features(s)));
    reply(cmd, CopyResult { copied: names, param_warnings: Vec::new() })
}

/// What [`Session::clipboard_ups`] keeps of `copied`, in the order of the history: only a Surface
/// Chamfer by two sizes has an up to turn. Where the history is rolled back before one, its
/// surfaces are read in a copy of the design, built once, to the last of them.
fn up_frames(s: &Session, copied: &[solidcraft_doc::Feature]) -> std::collections::BTreeMap<u64, (u64, solidcraft_doc::Mat)> {
    let two_sided = |f: &&solidcraft_doc::Feature| matches!(&f.kind, FeatureKind::SurfaceChamfer { distance2, angle, .. } if distance2.is_some() || angle.is_some());
    let built = copied.iter().rfind(two_sided).and_then(|f| super::edit::built_to(s, f.id));
    let s = built.as_ref().unwrap_or(s);
    copied.iter().filter(two_sided).filter_map(|f| Some((f.id, up_frame(s, f)?))).collect()
}

/// What [`Session::clipboard_ups`] keeps of `f`, a Surface Chamfer, in `s`, where what it is made on
/// is built. It is read as `f` is copied, as its surfaces can be gone or rolled back when it is
/// pasted, and a transfer that took the surface out of the frame it was made in is not pasted.
fn up_frame(s: &Session, f: &solidcraft_doc::Feature) -> Option<(u64, solidcraft_doc::Mat)> {
    let FeatureKind::SurfaceChamfer { a, b, .. } = &f.kind else { return None };
    let before = s.model.state_before(f.id);
    let body = before.seam_frame_body(a, b)?;
    let (carried, _) = solidcraft_doc::carried_between(&s.doc, body.feature, f.id, std::slice::from_ref(&body.name));
    Some((body.feature, solidcraft_doc::mat_inverse(&carried)?))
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
    let later = s.doc.marker.and_then(|marker| s.doc.features.get(marker..)).unwrap_or_default();
    let mut names: std::collections::BTreeSet<String> = later.iter().flat_map(|f| f.body_names.iter().chain(&f.kept_names).cloned()).collect();
    // A Frame Member keeps the names its lines' bodies are given with the feature's own settings.
    for f in later {
        if let FeatureKind::FrameMember { names: given, .. } = &f.kind {
            names.extend(given.values().filter(|n| !n.is_empty()).cloned());
        }
    }
    names
}

/// Origin planes become explicit planes so a translation can move them.
pub(in crate::cmd) fn explicit_planes(p: &mut PlaneRef) {
    match p {
        PlaneRef::Origin { name } => {
            if let Some(plane) = cad_values::Plane::named(name) {
                *p = PlaneRef::Custom { plane };
            }
        }
        PlaneRef::Offset { base, .. } | PlaneRef::ThroughPoint { base, .. } | PlaneRef::AtAngle { base, .. } | PlaneRef::Flipped { base, .. } => {
            explicit_planes(base)
        }
        _ => {}
    }
}

/// Whether the copy of `pipe`, the record of the Form Revolve `original` that follows its
/// source, carried into the target by `carried`, would turn the other way round than its
/// original. A profile drawn in a sketch plane turns toward the plane's normal, which the paste
/// carries with it; one of CAD edges or 3D curves turns right-handed about its axis. An edge, a
/// face or a sketch curve of the model gives that axis along its largest positive component in
/// the frame it is read in (`model_axis_in`), so a change of frame that takes that component
/// negative turns the copy's axis round, and its turn with it. An origin axis, an edge of one
/// occurrence and a construction axis keep the way they point. What cannot be read stays as
/// it is, for the copy to report.
fn turns_over(s: &Session, original: &solidcraft_doc::Feature, pipe: &solidcraft_doc::forms::Pipe, carried: &solidcraft_doc::Mat) -> bool {
    let Some(AxisRef::Model { geo }) = pipe.axis() else { return false };
    if matches!(geo, GeoRef::Datum { .. } | GeoRef::PlacedEdge { .. } | GeoRef::Axis { .. }) || solidcraft_doc::is_identity(carried) {
        return false;
    }
    let before = s.model.state_before(original.id);
    let Ok(state) = solidcraft_doc::state_in_frame(&s.doc, &before, original.component) else { return false };
    if let solidcraft_doc::forms::PipeSource::Sketch { sketch, curves } = &pipe.source
        && state.sketch(sketch.0).is_some_and(|solved| curves.iter().all(|id| solved.sketch.curve_index(id).is_some()))
    {
        return false;
    }
    let Ok((_, direction)) = solidcraft_doc::construct::model_axis_in(Some(s.doc.as_ref()), &state, geo, original.component) else { return false };
    let moved = solidcraft_doc::apply_vector(carried, direction);
    solidcraft_kernel::affine::unit_axis_direction(moved.into(), solidcraft_geom::EPS)
        .is_some_and(|read| solidcraft_kernel::form_maths::component_along(moved, read.into()) < 0.0)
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
    used.extend(later_body_names(s));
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
    drop(placed);
    let mut shift = solidcraft_doc::IDENTITY;
    if let Some(t) = translate {
        shift[3][0] = t.x;
        shift[3][1] = t.y;
        shift[3][2] = t.z;
    }
    let world_shift = solidcraft_doc::mat_mul(&target_frame, &solidcraft_doc::mat_mul(&shift, &to_target));
    let copied_frames: BTreeMap<u64, solidcraft_doc::Mat> =
        feats.iter().map(|f| (f.id, solidcraft_doc::mat_mul(&shift, frame_change.get(&f.component).unwrap_or(&solidcraft_doc::IDENTITY)))).collect();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    // The parameters of the originals' dimensions and inputs, by the names their copies have.
    let mut parameters: BTreeMap<String, String> = BTreeMap::new();
    // Every parameter the paste makes for a dimension: two dimensions of a copy can share one
    // original parameter (an offset's instances), and each gets its own.
    let mut fresh_params: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut made = Vec::new();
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
        // The change of frame into the target, and the paste's move after it.
        let reframe = frame_change.get(&f.component).copied().unwrap_or(solidcraft_doc::IDENTITY);
        let m = solidcraft_doc::mat_mul(&shift, &reframe);
        let moved = m.iter().enumerate().any(|(i, row)| row.iter().enumerate().any(|(j, v)| (v - if i == j { 1.0 } else { 0.0 }).abs() > 1e-12));
        // A Scale's point and directions go with the bodies it scales: with their copies, or
        // nowhere when it is pasted without them.
        let scaled = match &f.kind {
            FeatureKind::Scale { bodies, body_features, .. } => s.model.state_before(f.id).scaled_body_maker(bodies, body_features),
            _ => None,
        };
        // A body made by an earlier copy is the one this copy acts on (#613).
        kind.remap_bodies(&bodies);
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
            solidcraft_doc::reframe_plane_placements(plane, &m, |id| {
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
        // A Revolve, a Surface Revolve, and a Form Revolve that follows its source, turns about
        // its axis moved as its profile is: by `m` when this paste copied what the profile is
        // read from, else only seen from the target's frame, as the original profile is.
        let (turned_about, profile_copied) = match (&f.kind, &following) {
            (FeatureKind::Revolve { sketch, axis, .. } | FeatureKind::SurfaceRevolve { sketch, axis, .. }, _) => {
                (Some(axis), sketches.contains_key(&sketch.0))
            }
            (_, Some((copied, _, pipe))) => (pipe.axis(), *copied),
            _ => (None, false),
        };
        let carried = if profile_copied { m } else { reframe };
        let fixed_axis = match turned_about {
            // One on a sketch, a construction axis or a body (its curve, edge or face, or a snap
            // point of one) while the paste left the profile behind and moved: what this paste
            // copied of it moved and the profile did not, so a Revolve reads the original, seen
            // from the target's frame, as a Form does (below). An edge on one occurrence is
            // placed by the paste as it is.
            Some(
                axis @ (AxisRef::SketchLine { sketch: Some(_), .. }
                | AxisRef::Construction { .. }
                | AxisRef::Model {
                    geo: GeoRef::Axis { .. } | GeoRef::SketchCurve { .. } | GeoRef::Edge { .. } | GeoRef::Face { .. } | GeoRef::Snap { .. },
                }),
            ) if following.is_none() && !profile_copied && moved => {
                let mut original = axis.clone();
                original.transform_geometry(&reframe);
                Some(original)
            }
            // One fixed in its component (X, Y or Z, an origin axis, a line stated in numbers),
            // stated as the line it is, which the move then carries. X, Y, Z and an origin axis
            // that nothing moves keep their names. So does an origin axis that only changes frame
            // into the target's first placement: found through that component, it is where it was.
            Some(axis) => {
                let design = s.design_document();
                let kept = solidcraft_doc::is_identity(&carried);
                let origin_kept = matches!(axis, AxisRef::Model { geo: GeoRef::Datum { .. } })
                    && (!profile_copied || solidcraft_doc::is_identity(&shift))
                    && author_path == design.first_path(comp);
                let named = kept || origin_kept;
                (!named || matches!(axis, AxisRef::Line { .. })).then(|| axis.fixed_line(&design, f.component)).flatten().map(|mut line| {
                    if !kept {
                        line.transform_geometry(&carried);
                    }
                    line
                })
            }
            None => None,
        };
        let turned_over = following.as_ref().is_some_and(|(_, _, pipe)| turns_over(s, &f, pipe, &carried));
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
            super::clipboard_foreign::reframe_wires(sketch, doc, &m, &world_shift)?;
        }
        if moved && let FeatureKind::Sketch { plane, .. } | FeatureKind::ConstructionPlane { plane } = &mut kind {
            explicit_planes(plane);
        }
        if let Some(made) = scaled {
            kind.transform_geometry_on_bodies(&m, copied_frames.get(&made).unwrap_or(&solidcraft_doc::IDENTITY));
        } else if moved {
            kind.transform_geometry(&m);
        }
        // A Form pipe, extrusion or revolve that follows its source is rebuilt where it reads
        // that source, and then placed. Inputs this paste copied were all moved as the Form is,
        // by `m`. A Form that reads anything a moving paste leaves behind reads all of it as its
        // original does, so the copy keeps its shape: its record is the original's, seen from
        // the target's frame (its picks and stated axis moved by the frame change alone, its
        // source and axis named on the originals). A paste that moves nothing moves nothing
        // twice: its Form reads what was copied with it, as any pasted feature does. The
        // placement goes along with the move less what the rebuild already carries, so the cage
        // is not moved twice; one that places nothing, with its inputs copied, stays so.
        if let (Some((copied, placement, original)), FeatureKind::Form { definition, .. }) = (&following, &mut kind) {
            let rebuilt = carried;
            let reframed = !solidcraft_doc::is_identity(&rebuilt);
            if !*copied && (moved || reframed) {
                let mut pipe = original.clone();
                if reframed {
                    pipe.transform_geometry(&rebuilt);
                }
                definition.pipe = Some(pipe);
            }
            if moved || reframed {
                definition.placement = if *copied && placement.is_identity() {
                    placement.clone()
                } else {
                    let back = solidcraft_doc::mat_inverse(&rebuilt).ok_or_else(|| bad(cmd, "the paste's move cannot be inverted"))?;
                    solidcraft_doc::forms::Placement::from_matrix(&solidcraft_doc::mat_mul(&solidcraft_doc::mat_mul(&m, &placement.matrix()), &back))?
                };
            }
            // Where the copy reads its edge axis the other way round, it turns the other way, so
            // it sweeps the side its original does.
            if turned_over
                && let Some(solidcraft_doc::forms::Generator::Revolve(revolve)) =
                    definition.pipe.as_deref_mut().and_then(|pipe| pipe.generator.as_mut())
            {
                revolve.settings.angle = -revolve.settings.angle;
            }
        }
        if let Some(line) = fixed_axis
            && let Some(axis) = kind.turn_axis_mut()
        {
            *axis = line;
        }
        // A cylinder Emboss finds its face only by the persistent name recorded when it was made
        // (#1035): the copy keeps that name, pointed at the pasted features and bodies.
        let face_names: Vec<String> = if matches!(kind, FeatureKind::Emboss { face: Some(_), .. }) {
            f.face_names.iter().map(|n| solidcraft_doc::remap_topology(n, &sketches, &bodies)).collect()
        } else {
            Vec::new()
        };
        // A copy keeps its original's name, numbered: `Sketch1` → `Sketch1 (2)`, past a name that
        // would clash (a sketch's in any letter case).
        let name = solidcraft_doc::copy_name(&f.name, |n| doc.features.iter().any(|x| x.name == n) || doc.name_clash(&kind, n, comp));
        let id = doc.add_feature_in(kind, Some(&name), comp)?;
        if let Some(nf) = doc.feature_mut(id) {
            nf.body_names = copied_names;
            nf.face_names = face_names;
            nf.plain_face_names = false;
            nf.piece_face_names = false;
            // A copied Tab and Slot keeps its original's plate face history (#26957).
            nf.plate_face_history = f.plate_face_history;
            // A copied Import keeps its original's closed-surface-model reading (#35269).
            nf.closed_surface_models = f.closed_surface_models;
            // A copied Frame Member names its faces as its original does (by line), so a face
            // picked on the original's is found on the copy's.
            nf.section_face_order = f.section_face_order;
            // A pasted cut or join chooses anew which piece keeps a body's name (#29302): the
            // original's record names faces after the original.
            nf.name_kept_by = solidcraft_doc::records_kept_piece(nf).then(Vec::new);
            // It keeps its own settings: a cut keeps the material it removes, a join its touching
            // pieces as it did, and a suppressed feature stays suppressed, as a copy from another
            // design and Paste New keep them.
            nf.keep_removed = f.keep_removed;
            nf.kept_names = kept_names;
            nf.touching = f.touching;
            nf.suppressed = f.suppressed;
            for (old, new) in f.param_names.iter().zip(&nf.param_names).filter(|(old, new)| !old.is_empty() && !new.is_empty()) {
                parameters.insert(old.clone(), new.clone());
            }
        }
        let new_name = doc.feature(id).map(|x| x.name.clone()).unwrap_or_default();
        sketches.insert(f.id, id);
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
    s.refresh();
    let errors: Vec<PasteError> = made
        .iter()
        .map(|m| m.id)
        .filter_map(|id| s.model.result(id).and_then(|r| r.error.clone()).map(|error| PasteError { feature: id, error }))
        .collect();
    reply(cmd, PasteResult { pasted: made, errors, notices, param_warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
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
    /// by some hundredths of a millimetre); extrusions and revolves are exact. A Form with no
    /// placement of its own pasted with its sketch still has none, to the bit; one placed a quarter
    /// turn about Y and 5 mm along X goes along with it.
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
                run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 20, 30], "axis": [1, 1, 1], "angle": "37 deg"}));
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
            }
        }
    }

    /// A Form Revolve pasted without some of what it is rebuilt from reads all of it as its
    /// original does, and is moved once, by the paste's shift, wherever that shift points. The
    /// rectangle from 10 to 20 mm beside the vertical of the XZ plane, 20 mm down Z, turned a
    /// whole turn about Z (stated as a direction alone) is the ring x, y in -20..20, z in -20..0;
    /// the rectangle 10 mm wide about that vertical turned about the upright edge of a 20 mm
    /// cube at x = 20, y = 0 the ring 15 to 25 mm round that edge; the cube's upright edge at
    /// x = 20, y = 0 turned about its edge at x = y = 0 a sleeve of radius 20, 20 mm high. Pasted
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

    /// The rectangle 10 to 20 mm beside the vertical of the XZ plane (`Section`) turned `angle`
    /// degrees about Z by `tool`, a solid Revolve, a Surface Revolve or a Form Revolve of 12
    /// segments, named `Ring`: a whole turn is the ring x, y in -20..20. The axis is given as
    /// `case` says: named Z, stated as the line through the origin along Z, as the Z axis of the
    /// component Holder (which stands where the design's origin is), as the line of the sketch
    /// `Axes` on Z, as the construction axis `Pole` on Z named as one, or as Pole held as model
    /// geometry, or as the upright edge at x = y = 0 of the 5 mm box `Block` beside Z. Returns
    /// the feature and what its axis is on, to copy with it.
    fn ring_about(s: &mut Session, tool: &str, case: &str, angle: u32) -> (u64, Vec<&'static str>) {
        use solidcraft_doc::AxisRef;
        use solidcraft_doc::construct::GeoRef;
        let holder = (case == "origin axis").then(|| run(s, "component.create", json!({"name": "Holder", "activate": false}))["occurrence"].clone());
        run(s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 10]}, "name": "Pole"}));
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Axes"}));
        run(s, "sketch.line", json!({"points": [[0, 0], [0, 30]], "ids": ["axis"], "construction": true}));
        run(s, "sketch.finish", json!({}));
        if case == "edge of a copied body" {
            run(
                s,
                "solid.box",
                json!({"length": 5, "width": 5, "height": 20, "corner": [-5, -5, 0], "operation": "new", "name": "Block", "body_name": "Block"}),
            );
        }
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 20]}));
        run(s, "sketch.finish", json!({}));
        let id = |s: &Session, name: &str| s.doc.find_feature(name).unwrap().id;
        let (pole, axes, section) = (id(s, "Pole"), id(s, "Axes"), id(s, "Section"));
        let (axis, with) = match case {
            "stated" => (json!({"origin": [0, 0, 0], "dir": [0, 0, 1]}), vec![]),
            "origin axis" => (json!(format!("o:{}/origin/Z", holder.unwrap())), vec![]),
            "line of a sketch" => (json!({"sketch": axes, "curve": "axis"}), vec!["Axes"]),
            "construction axis" | "construction axis as geometry" => (json!("Pole"), vec!["Pole"]),
            "edge of a copied body" => (json!({"edge": [0, 0, 10]}), vec!["Block"]),
            _ => (json!("Z"), vec![]),
        };
        let turn = format!("{angle} deg");
        let ring = match tool {
            "Revolve" => {
                run(s, "solid.revolve", json!({"sketch": section, "axis": axis, "angle": turn, "name": "Ring", "body_name": "Ring"}));
                id(s, "Ring")
            }
            "Surface Revolve" => {
                run(s, "surface.revolve", json!({"sketch": section, "axis": axis, "angle": turn, "name": "Ring", "body_name": "Ring"}));
                id(s, "Ring")
            }
            _ => {
                run(s, "form.revolve", json!({"sketch": section, "axis": axis, "angle": angle, "segments": 12}));
                run(s, "form.prototype.commit", json!({"name": "Ring", "tolerance": 0.01}))["feature"].as_u64().unwrap()
            }
        };
        if case == "construction axis as geometry" {
            *s.doc_mut().feature_mut(ring).and_then(|f| f.kind.turn_axis_mut()).unwrap() =
                AxisRef::Model { geo: GeoRef::Axis { feature: pole.into() } };
            s.refresh();
        }
        (ring, with)
    }

    /// The axis a Revolve, a Surface Revolve or a Form Revolve turns about.
    fn axis_of(s: &Session, feature: u64) -> Option<solidcraft_doc::AxisRef> {
        s.doc.feature(feature).and_then(|f| f.kind.turn_axis().cloned())
    }

    /// The feature a Revolve's or Form Revolve's axis is on, by its id: the sketch of a line of
    /// another sketch, or a construction axis named as one or held as model geometry.
    fn axis_on(s: &Session, feature: u64) -> Option<u64> {
        use solidcraft_doc::AxisRef;
        use solidcraft_doc::construct::GeoRef;
        match axis_of(s, feature) {
            Some(AxisRef::SketchLine { sketch: Some(owner), .. }) => Some(owner),
            Some(AxisRef::Construction { feature } | AxisRef::Model { geo: GeoRef::Axis { feature } }) => Some(feature.0),
            _ => None,
        }
    }

    /// A Revolve, a Surface Revolve and a Form Revolve pasted with their section and what their
    /// axis is on are the ring moved as the paste moves them, whichever way the axis is given
    /// ([`ring_about`]): 30 mm along X, in the section's plane; 100 mm along Y, out of it; into a
    /// component standing away and turned 37 degrees about [1, 1, 1], where they stay where the
    /// first ring is, and into it 5 mm along each of its axes, which is [5, 5, 5] in the world
    /// too, as the turn is about that line. Their axis is then on the pasted sketch or
    /// construction axis. A quarter turn is pasted into that component too, so a turn the wrong
    /// way would show. Pasted alone into that component they stay where they are; pasted alone
    /// 7 mm along Y, or 15 mm along X or 7 mm along Y with only what their axis is on, a Form Revolve's
    /// placement moves it, and a Revolve, which reads the section that stays, stays, about the
    /// original sketch or axis. Z, which nothing moves there, is still named Z, and an origin axis
    /// that only changes frame is still the origin axis. Z and the origin axis stayed where they
    /// were while the section moved: the ring along X came out wider and along Y the axis was out
    /// of the section's plane; the line of a copied sketch and a copied axis held as model
    /// geometry were left on the originals; a Revolve's stated line moved without its section.
    #[test]
    fn a_pasted_revolve_carries_its_axis_whichever_way_it_is_given() {
        use solidcraft_doc::AxisRef;
        use solidcraft_doc::construct::GeoRef;
        use solidcraft_kernel::api::Vec3;
        let mut wrong = Vec::new();
        let whole = ["Z", "stated", "origin axis", "line of a sketch", "construction axis", "construction axis as geometry"].map(|case| (case, 360));
        let quarter = ["Z", "origin axis", "line of a sketch"].map(|case| (case, 90));
        for tool in ["Revolve", "Surface Revolve", "Form Revolve"] {
            for (case, angle) in whole.into_iter().chain(quarter) {
                let mut s = Session::default();
                let (ring, with) = ring_about(&mut s, tool, case, angle);
                let made = run(&mut s, "component.create", json!({"name": "Turned", "activate": false}));
                let (turned, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
                run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
                run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 20, 30], "axis": [1, 1, 1], "angle": "37 deg"}));
                let into_turned = json!({"component": turned, "component_path": [at]});
                let into_turned_along = json!({"component": turned, "component_path": [at], "translate": [5, 5, 5]});
                let copied: Vec<&str> = with.iter().copied().chain(["Section", "Ring"]).collect();
                let on_axis: Vec<&str> = with.iter().copied().chain(["Ring"]).collect();
                let placed = |shift: [f64; 3]| if tool == "Form Revolve" { shift } else { [0.0; 3] };
                let mut pastes = vec![(&copied[..], into_turned.clone(), [0.0; 3]), (&copied[..], into_turned_along, [5.0, 5.0, 5.0])];
                if angle == 360 {
                    pastes.extend([
                        (&copied[..], json!({"translate": [30, 0, 0]}), [30.0, 0.0, 0.0]),
                        (&copied[..], json!({"translate": [0, 100, 0]}), [0.0, 100.0, 0.0]),
                        (&["Ring"][..], into_turned.clone(), [0.0; 3]),
                        (&["Ring"][..], json!({"translate": [0, 7, 0]}), placed([0.0, 7.0, 0.0])),
                    ]);
                    if !with.is_empty() {
                        pastes.push((&on_axis[..], json!({"translate": [15, 0, 0]}), placed([15.0, 0.0, 0.0])));
                        pastes.push((&on_axis[..], json!({"translate": [0, 7, 0]}), placed([0.0, 7.0, 0.0])));
                    }
                }
                for (features, into, shift) in pastes {
                    let what = format!("{tool} about {case} ({angle} deg), {features:?} pasted by {into}");
                    // Pasted alone in its component, nothing moves its axis; into the turned
                    // component without a shift, an origin axis only changes frame.
                    let unmoved = features.len() == 1 && into.get("translate").is_some();
                    let reframed = into.get("component").is_some() && into.get("translate").is_none();
                    run(&mut s, "timeline.copy", json!({"features": features}));
                    let r = run(&mut s, "timeline.paste", into);
                    if r["errors"].as_array().map(Vec::len) != Some(0) {
                        wrong.push(format!("{what}: {}", r["errors"]));
                        continue;
                    }
                    let pasted: Vec<u64> = r["pasted"].as_array().unwrap().iter().map(|p| p["id"].as_u64().unwrap()).collect();
                    let last = *pasted.last().unwrap();
                    let state = s.world_state().unwrap();
                    let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).and_then(|b| b.body.exact_bounds().ok());
                    let (Some(first), Some(there)) = (bounds(ring), bounds(last)) else {
                        wrong.push(format!("{what}: no body"));
                        continue;
                    };
                    let near = |got: Vec3, want: [f64; 2]| (got.x - want[0]).abs() < 0.1 && (got.y - want[1]).abs() < 0.1;
                    assert!(angle != 360 || (near(first.min, [-20.0, -20.0]) && near(first.max, [20.0, 20.0])), "{what}: {first:?}");
                    let moved = Vec3::new(shift[0], shift[1], shift[2]);
                    if there.min.dist(first.min + moved) > 1e-6 || there.max.dist(first.max + moved) > 1e-6 {
                        wrong.push(format!("{what}: {first:?} {there:?}"));
                    }
                    // With its section it turns about the pasted sketch or axis; without it, about
                    // the original.
                    let on =
                        if features.len() == 3 { pasted.first().copied() } else { with.first().map(|name| s.doc.find_feature(name).unwrap().id) };
                    if !with.is_empty() && features.len() > 1 && axis_on(&s, last) != on {
                        wrong.push(format!("{what}: the axis is on {:?}, not on {on:?}", axis_on(&s, last)));
                    }
                    let axis = axis_of(&s, last);
                    if case == "Z" && unmoved && !matches!(&axis, Some(AxisRef::World { axis }) if axis == "Z") {
                        wrong.push(format!("{what}: Z is now {axis:?}"));
                    }
                    if case == "origin axis" && reframed && !matches!(&axis, Some(AxisRef::Model { geo: GeoRef::Datum { .. } })) {
                        wrong.push(format!("{what}: the origin axis is now {axis:?}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A ring turned about the Z axis of the component Holder, its outer bottom edge rounded, pasted
    /// 30 mm along X with its section and the round: the pasted round finds the pasted ring's
    /// edge, which the paste turns about a stated line now. A Revolve about an origin axis names
    /// its faces by their place in the body (`F3:face:2`), one about a line by the curves they
    /// sweep, so the round's edge, named on the first ring, has to be found again by its place.
    /// The same about a stated line keeps its names.
    #[test]
    fn a_round_on_a_ring_about_an_origin_axis_is_pasted_with_it() {
        for case in ["origin axis", "stated"] {
            let mut s = Session::default();
            ring_about(&mut s, "Revolve", case, 360);
            run(&mut s, "solid.fillet", json!({"body": "Ring", "radius": 2, "edges": [[0, 20, 0]], "name": "Round"}));
            let one = measures(&mut s, "Ring")["volume_mm3"].as_f64().unwrap();
            run(&mut s, "timeline.copy", json!({"features": ["Section", "Ring", "Round"]}));
            let r = run(&mut s, "timeline.paste", json!({"translate": [30, 0, 0]}));
            assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{case}: {r}");
            let axis = axis_of(&s, r["pasted"][1]["id"].as_u64().unwrap());
            assert!(matches!(axis, Some(solidcraft_doc::AxisRef::Line { .. })), "{case}: {axis:?}");
            let two = measures(&mut s, "Ring (2)")["volume_mm3"].as_f64().unwrap();
            assert!((one - two).abs() < 1e-6 * one, "{case}: {one} {two}");
        }
    }

    /// A Revolve, a Surface Revolve and a Form Revolve about the upright edge of the box `Block`
    /// at x = y = 0 ([`ring_about`]), pasted 30 mm along X with the box but not the section:
    /// the solid and surface Revolve turn about the original edge where the section stays, the
    /// Form, read from the originals, is placed 30 mm along. Pasted with the section too, all
    /// three move 30 mm. The copied edge moved 30 mm from the section and the solid and surface
    /// Revolve's copy was refused or another ring.
    #[test]
    fn a_revolve_about_an_edge_pasted_with_the_body_but_not_the_section_keeps_its_axis() {
        use solidcraft_kernel::api::Vec3;
        let mut wrong = Vec::new();
        for tool in ["Revolve", "Surface Revolve", "Form Revolve"] {
            let mut s = Session::default();
            let (ring, _) = ring_about(&mut s, tool, "edge of a copied body", 360);
            let first_axis = axis_of(&s, ring);
            if !matches!(&first_axis, Some(solidcraft_doc::AxisRef::Model { geo: solidcraft_doc::construct::GeoRef::Edge { .. } })) {
                wrong.push(format!("{tool}: the axis is {first_axis:?}, not an edge"));
            }
            let along = if tool == "Form Revolve" { 30.0 } else { 0.0 };
            for (features, shift) in [(&["Block", "Ring"][..], along), (&["Block", "Section", "Ring"][..], 30.0)] {
                let what = format!("{tool}, {features:?}");
                run(&mut s, "timeline.copy", json!({"features": features}));
                let r = run(&mut s, "timeline.paste", json!({"translate": [30, 0, 0]}));
                if r["errors"].as_array().map(Vec::len) != Some(0) {
                    wrong.push(format!("{what}: {}", r["errors"]));
                    continue;
                }
                let last = r["pasted"].as_array().unwrap().last().unwrap()["id"].as_u64().unwrap();
                if features.len() == 2 && tool != "Form Revolve" && axis_of(&s, last) != first_axis {
                    wrong.push(format!("{what}: the axis is {:?}, not the original {first_axis:?}", axis_of(&s, last)));
                }
                let state = s.world_state().unwrap();
                let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).and_then(|b| b.body.exact_bounds().ok());
                let (Some(first), Some(there)) = (bounds(ring), bounds(last)) else {
                    wrong.push(format!("{what}: no body"));
                    continue;
                };
                let moved = Vec3::new(shift, 0.0, 0.0);
                if there.min.dist(first.min + moved) > 1e-6 || there.max.dist(first.max + moved) > 1e-6 {
                    wrong.push(format!("{what}: {first:?} {there:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A Form Revolve of CAD edges turns right-handed about its edge axis, which an edge gives
    /// along its largest positive component in the frame the Form reads it in. A quarter turn of
    /// the upright edge at x = 20, y = 0 of the 20 mm cube `Support` about its upright edge at
    /// x = y = 0, which points up, goes from +X to +Y: the sheet stands in x, y and z 0..20.
    /// Pasted with the cube, and alone, into a component standing 100 mm along X and turned half
    /// a turn about X, the copy stays where the first sheet is. There the edge reads as pointing
    /// down, along -Z; up again, the copy turned from +X towards the component's +Y, which is the
    /// world's -Y, and stood in y -20..0. A profile drawn in a sketch keeps its turn as it is.
    #[test]
    fn a_form_revolve_of_edges_about_an_edge_pasted_into_a_component_turned_over_turns_its_own_way() {
        use solidcraft_kernel::api::Vec3;
        let mut wrong = Vec::new();
        for features in [&["Support", "Quarter"][..], &["Quarter"][..]] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Support", "body_name": "Support", "operation": "new"}));
            let mesh = s.model.state().body("Support").unwrap().mesh();
            let on = |p: &Vec3| (p.x - 20.0).abs() < 1e-8 && p.y.abs() < 1e-8;
            let profile = mesh.edges.iter().position(|edge| edge.first().is_some_and(on) && edge.last().is_some_and(on)).unwrap();
            let request = json!({"body": "Support", "edges": [profile], "axis": {"edge": [0, 0, 10]}, "angle": 90, "segments": 2, "around": 4});
            run(&mut s, "form.revolve", request);
            let quarter = run(&mut s, "form.prototype.commit", json!({"name": "Quarter", "tolerance": 0.01}))["feature"].as_u64().unwrap();
            let made = run(&mut s, "component.create", json!({"name": "Turned", "activate": false}));
            let (turned, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
            run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 0, 0], "axis": [1, 0, 0], "angle": "180 deg"}));
            run(&mut s, "timeline.copy", json!({"features": features}));
            let r = run(&mut s, "timeline.paste", json!({"component": turned, "component_path": [at]}));
            let what = format!("{features:?}");
            if r["errors"].as_array().map(Vec::len) != Some(0) {
                wrong.push(format!("{what}: {}", r["errors"]));
                continue;
            }
            let last = r["pasted"].as_array().unwrap().last().unwrap()["id"].as_u64().unwrap();
            let state = s.world_state().unwrap();
            let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).and_then(|b| b.body.exact_bounds().ok());
            let (Some(first), Some(there)) = (bounds(quarter), bounds(last)) else {
                wrong.push(format!("{what}: no body"));
                continue;
            };
            // Finished to 0.01 mm; the two ways the quarter can turn lie 20 mm apart.
            let near = |got: Vec3, want: [f64; 3]| (got.x - want[0]).abs() < 0.1 && (got.y - want[1]).abs() < 0.1 && (got.z - want[2]).abs() < 0.1;
            assert!(near(first.min, [0.0, 0.0, 0.0]) && near(first.max, [20.0, 20.0, 20.0]), "{what}: {first:?}");
            if there.min.dist(first.min) > 1e-6 || there.max.dist(first.max) > 1e-6 {
                wrong.push(format!("{what}: {first:?} {there:?}"));
            }
        }
        // A profile drawn in a sketch turns toward the sketch's normal, which the paste turns
        // over with it, whichever way the edge reads: a quarter of the ring about the edge of
        // `Block` pasted so with the box and its section stays where the first quarter is too.
        let mut s = Session::default();
        let (ring, with) = ring_about(&mut s, "Form Revolve", "edge of a copied body", 90);
        let made = run(&mut s, "component.create", json!({"name": "Turned", "activate": false}));
        let (turned, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 0, 0], "axis": [1, 0, 0], "angle": "180 deg"}));
        let features: Vec<&str> = with.into_iter().chain(["Section", "Ring"]).collect();
        run(&mut s, "timeline.copy", json!({"features": features}));
        let r = run(&mut s, "timeline.paste", json!({"component": turned, "component_path": [at]}));
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(0), "{r}");
        let last = r["pasted"].as_array().unwrap().last().unwrap()["id"].as_u64().unwrap();
        let state = s.world_state().unwrap();
        let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).and_then(|b| b.body.exact_bounds().ok());
        let (first, there) = (bounds(ring).unwrap(), bounds(last).unwrap());
        if there.min.dist(first.min) > 1e-6 || there.max.dist(first.max) > 1e-6 {
            wrong.push(format!("drawn in a sketch: {first:?} {there:?}"));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A ring about the Z axis of the component Holder, pasted with its section, without a shift,
    /// into the second placement of a component standing away and turned: the origin axis, found
    /// through the component's first placement, would be elsewhere, so the copy's axis is the
    /// line it is, and the copy seen in that second placement is where the first ring is. Kept
    /// as the origin axis, the copy was refused or another ring.
    #[test]
    fn an_origin_axis_pasted_into_a_second_placement_is_its_line() {
        let mut wrong = Vec::new();
        for tool in ["Revolve", "Surface Revolve", "Form Revolve"] {
            let mut s = Session::default();
            let (ring, _) = ring_about(&mut s, tool, "origin axis", 360);
            let made = run(&mut s, "component.create", json!({"name": "Turned", "activate": false}));
            let (turned, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
            run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [100, 20, 30], "axis": [1, 1, 1], "angle": "37 deg"}));
            let second = run(&mut s, "occurrence.copy", json!({"occurrence": at}))["occurrence"].as_u64().unwrap();
            run(&mut s, "occurrence.ground", json!({"occurrence": second, "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [-40, 60, 10], "axis": [0, 0, 1], "angle": "90 deg"}));
            run(&mut s, "timeline.copy", json!({"features": ["Section", "Ring"]}));
            let r = run(&mut s, "timeline.paste", json!({"component": turned, "component_path": [second]}));
            if r["errors"].as_array().map(Vec::len) != Some(0) {
                wrong.push(format!("{tool}: {}", r["errors"]));
                continue;
            }
            let last = r["pasted"].as_array().unwrap().last().unwrap()["id"].as_u64().unwrap();
            let axis = axis_of(&s, last);
            if !matches!(axis, Some(solidcraft_doc::AxisRef::Line { .. })) {
                wrong.push(format!("{tool}: the axis is {axis:?}"));
            }
            let state = s.world_state().unwrap();
            let first = state.bodies.iter().find(|b| b.feature == ring).and_then(|b| b.body.exact_bounds().ok()).unwrap();
            let copies: Vec<_> = state.bodies.iter().filter(|b| b.feature == last).filter_map(|b| b.body.exact_bounds().ok()).collect();
            if !copies.iter().any(|there| there.min.dist(first.min) < 1e-6 && there.max.dist(first.max) < 1e-6) {
                wrong.push(format!("{tool}: {first:?} {copies:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A component holding a Revolve, a Surface Revolve or a Form Revolve, pasted new 80 mm along Y with what its
    /// axis is on (a line of another sketch of it, its construction axis named as one or held as
    /// model geometry, [`ring_about`]), holds the ring moved so, turned about the copy's sketch or
    /// axis. The line's sketch and the axis held as geometry stayed the original component's, and
    /// the copy's ring turned about them where they are.
    #[test]
    fn a_revolve_pasted_new_turns_about_the_copied_sketch_or_axis() {
        use solidcraft_kernel::api::Vec3;
        let mut wrong = Vec::new();
        for tool in ["Revolve", "Surface Revolve", "Form Revolve"] {
            for case in ["Z", "line of a sketch", "construction axis", "construction axis as geometry"] {
                let what = format!("{tool} about {case}");
                let mut s = Session::default();
                let made = run(&mut s, "component.create", json!({"name": "Part"}));
                let (part, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
                let (ring, _) = ring_about(&mut s, tool, case, 360);
                run(&mut s, "component.activate", json!({"component": 0}));
                let copy = run(&mut s, "component.paste_new", json!({"component": part, "occurrence": at, "translate": [0, 80, 0]}))["component"]
                    .as_u64()
                    .unwrap();
                let tool_of = |id: u64| s.doc.feature(id).map(|f| std::mem::discriminant(&f.kind));
                let Some(copied) = s.doc.features.iter().find(|f| f.component == copy && tool_of(f.id) == tool_of(ring)).map(|f| f.id) else {
                    let names: Vec<_> = s.doc.features.iter().map(|f| (f.component, f.name.clone())).collect();
                    wrong.push(format!("{what}: no copy of the ring in {copy}: {names:?}"));
                    continue;
                };
                let state = s.world_state().unwrap();
                let bounds = |feature: u64| state.bodies.iter().find(|b| b.feature == feature).and_then(|b| b.body.exact_bounds().ok());
                let (Some(first), Some(there)) = (bounds(ring), bounds(copied)) else {
                    wrong.push(format!("{what}: no body"));
                    continue;
                };
                let moved = Vec3::new(0.0, 80.0, 0.0);
                if there.min.dist(first.min + moved) > 1e-6 || there.max.dist(first.max + moved) > 1e-6 {
                    wrong.push(format!("{what}: {first:?} {there:?}"));
                }
                let on = axis_on(&s, copied);
                if case != "Z" && on.and_then(|on| s.doc.feature(on)).map(|f| f.component) != Some(copy) {
                    wrong.push(format!("{what}: the copy's axis is on {on:?}, not on the copy's"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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
