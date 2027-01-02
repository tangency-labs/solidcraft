//! Mirror Components (#8400): occurrences placed again as their mirror image across a plane,
//! as the same part or as a new opposite-hand part, following their source
//! (`solidcraft_doc::occurrence_mirror`).

use serde_json::{Value, json};
use solidcraft_doc::occurrence_mirror::{self, OccurrenceMirror};
use solidcraft_doc::{BodyName, Document, FeatureKind, PlaneRef};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Plane, Vec3};

use crate::params::{bad, string_list};
use crate::schema::component::{MirrorComponentsResult, MirroredOccurrence};
use crate::{EngineError, Result, Session};

const CMD: &str = "component.mirror";
const AXES: [&str; 3] = ["X", "Y", "Z"];

/// What a mirror makes of a component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MirrorAs {
    /// Another occurrence of the same component.
    Instance,
    /// A new component, the source's bodies mirrored.
    OppositeHand,
}

/// `as`, read as the handler reads it.
pub(crate) fn mirror_as_form(v: &Value) -> std::result::Result<MirrorAs, String> {
    match v.as_str().map(|s| s.trim().to_ascii_lowercase()) {
        Some(s) if s == "instance" => Ok(MirrorAs::Instance),
        Some(s) if s == "opposite_hand" || s == "opposite" => Ok(MirrorAs::OppositeHand),
        _ => Err(format!("`as` must be instance or opposite_hand, not {v}")),
    }
}

/// `symmetry`, read as the handler reads it: `None` for auto, else the part's own axis.
pub(crate) fn mirror_symmetry_form(v: &Value) -> std::result::Result<Option<usize>, String> {
    match v.as_str().map(|s| s.trim().to_ascii_uppercase()) {
        Some(s) if s == "AUTO" => Ok(None),
        Some(s) if AXES.contains(&s.as_str()) => Ok(AXES.iter().position(|a| *a == s)),
        _ => Err(format!("`symmetry` must be auto, X, Y or Z, not {v}")),
    }
}

/// `component.mirror`: the plane is in world coordinates.
pub(super) fn mirror_components(s: &mut Session, p: &Value) -> Result<Value> {
    mirror(s, p, CMD, 0)
}

/// Mirror the components `p` lists across its plane, which is in the frame of component `frame`
/// (`solid.mirror` takes it in the active component's).
pub(crate) fn mirror(s: &mut Session, p: &Value, cmd: &str, frame: u64) -> Result<Value> {
    let kind = match p.get("as").filter(|v| !v.is_null()) {
        Some(v) => mirror_as_form(v).map_err(|e| bad(cmd, e))?,
        None => MirrorAs::Instance,
    };
    let symmetry = match p.get("symmetry").filter(|v| !v.is_null()) {
        Some(v) => mirror_symmetry_form(v).map_err(|e| bad(cmd, e))?,
        None => None,
    };
    let follow = super::optional_flag(p, "follow", true, cmd)?;
    let names = string_list(cmd, p, "components")?;
    if names.is_empty() || names.len() > 1000 {
        return Err(bad(cmd, "`components` must list 1…1000 component or occurrence names"));
    }
    let mut sources: Vec<u64> = Vec::new();
    for n in &names {
        let id =
            source_occurrence(s, n).map_err(|e| bad(cmd, e.to_string()))?.ok_or_else(|| bad(cmd, format!("no component or occurrence `{n}`")))?;
        if s.doc.inactive_pattern_occurrences().contains(&id) {
            return Err(bad(
                cmd,
                format!("`{n}` is not placed now: its pattern is suppressed or rolled back, or the active configuration suppresses it"),
            ));
        }
        if !sources.contains(&id) {
            sources.push(id);
        }
    }
    // A picked face too, as the Mirror window sends it, read as Mirror of bodies reads it.
    let placements = s.doc.placements();
    for id in &sources {
        let name = s.doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.name.clone()).unwrap_or_default();
        let mut at = placements.iter().filter(|(_, path, _)| path.last() == Some(id));
        let first = at.next();
        // An occurrence id says which part, not which copy of the subassembly holding it.
        if at.next().is_some() {
            return Err(bad(cmd, format!("{name} is inside a component placed more than once: mirror that component instead")));
        }
        if let Some((_, path, _)) = first {
            super::super::features::shown_as_placed(s, [(name, path.as_slice())], cmd)?;
        }
    }
    let plane = super::super::features::mirror_plane(s, p, cmd)?;
    if p.get("plane").is_some_and(|v| v.get("face").is_some()) {
        super::super::sketch::face::capture_positions(s, &plane)?;
    }
    let frame = match &plane {
        PlaneRef::Construction { feature, placement: None } => s.doc.feature(feature.0).map_or(0, |f| f.component),
        // A picked face is kept in the active component's frame.
        PlaneRef::Face { .. } => s.active_component,
        _ => frame,
    };
    let st = s.model.state();
    let world = occurrence_mirror::world_plane(&s.doc, Some(&st), &plane, frame).map_err(|e| bad(cmd, e.to_string()))?;
    let mut mirrored = Vec::new();
    let mut warnings = Vec::new();
    for source in sources {
        let Some(src) = s.doc.occurrences.iter().find(|o| o.id == source).cloned() else { continue };
        let part = s.doc.components.iter().find(|c| c.id == src.component).map(|c| c.name.clone()).unwrap_or_default();
        let shape = occurrence_mirror::component_shape(&s.doc, &st, src.component);
        if shape.is_empty() {
            return Err(bad(cmd, format!("{} has nothing to mirror", src.name)));
        }
        // The part's own axes, the one most square to the mirror plane first.
        let placed = solidcraft_doc::joints::occurrence_world(&s.doc, source);
        let normal = world.normal();
        let mut order = [0usize, 1, 2];
        let along = |k: usize| {
            let axis = solidcraft_doc::apply_vector(&placed, [Vec3::X, Vec3::Y, Vec3::Z].get(k).copied().unwrap_or(Vec3::Z));
            solidcraft_kernel::affine::distance_along([0.0; 3], normal.into(), axis.into()).abs()
        };
        order.sort_by(|a, b| along(*b).total_cmp(&along(*a)));
        let axis = match (symmetry, kind) {
            (Some(axis), _) => axis,
            (None, MirrorAs::OppositeHand) => order.first().copied().unwrap_or(0),
            (None, MirrorAs::Instance) => order
                .into_iter()
                .find(|k| occurrence_mirror::mid_plane(&shape, *k).is_some_and(|pl| occurrence_mirror::symmetric_about(&shape, &pl)))
                .ok_or_else(|| {
                    bad(
                        cmd,
                        format!(
                            "{part} is not symmetric about its own X, Y or Z mid-plane, so another placement of it cannot show its mirror image: \
                             choose Opposite Hand (as: opposite_hand) for a new opposite-hand part, or give symmetry: X, Y or Z to place it anyway"
                        ),
                    )
                })?,
        };
        let mid = occurrence_mirror::mid_plane(&shape, axis).ok_or_else(|| bad(cmd, format!("{} has nothing to mirror", src.name)))?;
        let local = occurrence_mirror::reflection(&mid);
        let (component, feature) = match kind {
            MirrorAs::Instance => (src.component, None),
            MirrorAs::OppositeHand => opposite_hand(s, &st, src.component, src.parent, &part, mid, cmd)?,
        };
        let given = |id: u64| s.doc.components.iter().any(|c| c.id == id && c.physical_override.is_some());
        if given(src.component) && !given(component) {
            warnings.push(no_mirrored_override(&s.doc, component));
        }
        let occurrence = match kind {
            MirrorAs::Instance => s.doc_mut().add_occurrence(component, src.parent, solidcraft_doc::IDENTITY)?,
            MirrorAs::OppositeHand => s.doc.occurrence_of(component).map(|o| o.id).ok_or_else(|| bad(cmd, "the new part has no occurrence"))?,
        };
        let relation = OccurrenceMirror { occurrence, source, plane: plane.clone(), frame, local };
        let transform = occurrence_mirror::mirrored_transform(&s.doc, Some(&st), &relation).map_err(|e| bad(cmd, e.to_string()))?;
        let doc = s.doc_mut();
        if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == occurrence) {
            o.transform = transform;
            o.grounded = false;
        }
        if follow {
            if doc.assembly.mirrors.len() >= occurrence_mirror::MAX_MIRRORS {
                return Err(bad(cmd, "the design has too many mirrored occurrences"));
            }
            doc.assembly.mirrors.push(relation);
        }
        let name = s.doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.name.clone()).unwrap_or_default();
        mirrored.push(MirroredOccurrence {
            source,
            occurrence,
            name,
            component,
            kind: if kind == MirrorAs::Instance { "instance" } else { "opposite_hand" }.into(),
            symmetry: AXES.get(axis).copied().unwrap_or("X").into(),
            follows: follow,
            feature,
        });
    }
    s.refresh();
    if let Some(e) = mirrored.iter().filter_map(|m| m.feature).find_map(|f| s.model.result(f).and_then(|r| r.error.clone())) {
        return Err(EngineError::Other(e));
    }
    // A new opposite-hand part looks like its source and keeps its print faces, as a mirrored body does.
    for feature in mirrored.iter().filter_map(|m| m.feature) {
        let Some(FeatureKind::Mirror { bodies, .. }) = s.doc.feature(feature).map(|f| &f.kind) else { continue };
        let sources: Vec<String> = bodies.iter().map(|b| b.0.clone()).collect();
        let reply = json!({"feature": feature});
        super::super::print_face::copies_keep_print_faces(s, &reply, &sources);
        super::super::features::copies_keep_looks(s, &reply, &sources)?;
    }
    // An image of a part a Combine used up a body of is a copy of the part of its own.
    let made: Vec<u64> = mirrored.iter().filter(|m| m.feature.is_none()).map(|m| m.occurrence).collect();
    let apart = super::super::features::place_used_parts_apart(s, cmd, &made, None)?;
    if !apart.is_empty() {
        for m in &mut mirrored {
            m.occurrence = super::super::features::PlacedApart::now(&apart, m.occurrence);
            if let Some(o) = s.doc.occurrences.iter().find(|o| o.id == m.occurrence) {
                (m.component, m.name) = (o.component, o.name.clone());
            }
            m.follows &= s.doc.assembly.mirrors.iter().any(|r| r.occurrence == m.occurrence);
        }
    }
    let independent = apart.into_iter().map(|a| a.said).collect();
    // The welds between the parts mirrored together are mirrored with them (#24180 W59).
    let path = |id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| [s.doc.first_path(o.parent), vec![id]].concat());
    let copies: Vec<(Vec<u64>, Vec<u64>)> = mirrored.iter().filter_map(|m| Some((path(m.source)?, path(m.occurrence)?))).collect();
    let bodies = super::super::weld_along::copied_bodies(s, &copies, Some(occurrence_mirror::reflection(&world)));
    let along = super::super::weld_along::carry(s, &bodies);
    let reply = MirrorComponentsResult {
        occurrences: mirrored.iter().map(|m| m.occurrence).collect(),
        mirrored,
        independent,
        warnings,
        welds: along.welds,
        weld_notes: along.notes,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Why opposite-hand part `component` has no mass override though its source has one
/// ([`occurrence_mirror::mirrored_override`]).
pub(in crate::cmd) fn no_mirrored_override(doc: &Document, component: u64) -> String {
    let part = doc.components.iter().find(|c| c.id == component).map(|c| c.name.as_str()).unwrap_or_default();
    format!(
        "{part} has no mass override: mirrored, its centre of mass would be more than {} mm from its origin, the most a design holds",
        solidcraft_doc::format::MAX_REAL
    )
}

/// The occurrence a name means: an occurrence by name or id, else a component's first one. A
/// component name several components share is refused with their ids, as other component
/// commands refuse it ([`solidcraft_doc::Document::resolve_component`]).
fn source_occurrence(s: &Session, key: &str) -> solidcraft_doc::Result<Option<u64>> {
    let key = key.trim();
    if key.is_empty() || key == "0" || key.eq_ignore_ascii_case("root") {
        return Ok(None);
    }
    if let Some(o) = s.doc.occurrences.iter().find(|o| o.name == key || o.id.to_string() == key) {
        return Ok(Some(o.id));
    }
    Ok(s.doc.resolve_component(key)?.filter(|c| *c != 0).and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id))
}

/// A new component `<part> (mirror)` in `parent`, holding a Mirror feature of `component`'s own
/// bodies in plane `mid` of its own frame, and the mirror image of its mass override: its feature's
/// id with the new component's.
fn opposite_hand(
    s: &mut Session,
    st: &solidcraft_doc::ModelState,
    component: u64,
    parent: u64,
    part: &str,
    mid: Plane,
    cmd: &str,
) -> Result<(u64, Option<u64>)> {
    if s.doc.occurrences.iter().any(|o| o.parent == component) {
        return Err(bad(cmd, format!("{part} holds other components: mirror those, or place it as an instance (as: instance)")));
    }
    let owners = s.doc.model_body_components(st);
    let bodies: Vec<BodyName> = st.bodies.iter().zip(&owners).filter(|(_, c)| **c == component).map(|(b, _)| BodyName(b.name.clone())).collect();
    if bodies.is_empty() {
        return Err(bad(cmd, format!("{part} has no bodies to mirror")));
    }
    let mut name = format!("{part} (mirror)");
    for k in 2..10_000 {
        if !s.doc.components.iter().any(|c| c.name == name) {
            break;
        }
        name = format!("{part} (mirror {k})");
    }
    let given = s.doc.components.iter().find(|c| c.id == component).and_then(|c| c.physical_override);
    let id = s.doc_mut().add_component(Some(&name), parent)?;
    if let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id) {
        c.physical_override = given.and_then(|o| occurrence_mirror::mirrored_override(&o, &occurrence_mirror::reflection(&mid)));
    }
    let kind = FeatureKind::Mirror { features: Vec::new(), plane: PlaneRef::Custom { plane: mid }, bodies, combine: false, placements: Vec::new() };
    let doc = s.doc_mut();
    let feature = doc.add_feature(kind, None)?;
    if let Some(f) = doc.feature_mut(feature) {
        f.component = id;
    }
    doc.name_feature_inputs(feature);
    Ok((id, Some(feature)))
}

/// Place every occurrence the design keeps at a mirror image where its source and plane put it
/// now, and drop the mirrors whose occurrence or source is gone. Run after the joints are solved,
/// so a mirror follows a source a joint moved. A mirror of a mirrored occurrence reads where
/// the pass before placed its source, so the passes repeat until nothing moves: a chain of
/// mirrors settles in as many passes as it is long.
pub(crate) fn follow(s: &mut Session) {
    place(s, true);
}

/// [`follow`] for a drive's trial placements: the mirrored occurrences move with their sources,
/// and the model is not rebuilt, as the drive moves the other parts without rebuilding it. So a
/// study exported, traced, plotted, checked for collisions or previewed places a mirrored part
/// where playing the study does.
pub(crate) fn follow_in_drive(s: &mut Session) {
    place(s, false);
}

fn place(s: &mut Session, rebuild: bool) {
    for _ in 0..=s.doc.assembly.mirrors.len().min(occurrence_mirror::MAX_MIRRORS) {
        if s.doc.assembly.mirrors.is_empty() {
            return;
        }
        let st = s.model.state();
        let (moves, _, gone) = occurrence_mirror::follow(&s.doc, Some(&st));
        if moves.is_empty() && gone.is_empty() {
            return;
        }
        let doc = s.doc_mut();
        for k in gone.into_iter().rev() {
            if k < doc.assembly.mirrors.len() {
                doc.assembly.mirrors.remove(k);
            }
        }
        for (id, t) in &moves {
            if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == *id) {
                o.transform = *t;
            }
        }
        // A feature that reads where a part is placed sees the new placements.
        if rebuild && !moves.is_empty() {
            s.model.evaluate(&s.doc);
        }
    }
}

/// The source a following mirror places occurrence `id` by, as a refusal to move it on its own.
pub(crate) fn placed_by_mirror(s: &Session, id: u64, cmd: &str) -> Result<()> {
    let Some(m) = s.doc.assembly.mirrors.iter().find(|m| m.occurrence == id) else { return Ok(()) };
    let name = |id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_default();
    Err(bad(cmd, format!("{} is placed as the mirror image of {}: move {} instead", name(id), name(m.source), name(m.source))))
}
