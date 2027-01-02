//! Sketch projection: Project, Intersect and Include 3D Geometry bring model edges, faces,
//! bodies, other sketches and the origin into the active sketch as linked reference geometry
//! (fixed, drawn purple, updated when the upstream geometry changes). Break Link turns them into
//! normal geometry.

use cad_values::{Plane, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::project::resolve_at;
use solidcraft_doc::{Document, FeatureKind};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{ConstraintKind, Link, LinkKind, LinkPlacement, LinkSource, Sketch, SurfaceDirection};

use super::sketch_store;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, bool_, direction3, str_, vec3};
use crate::schema::sketch_project::{
    AutoProjectParams, AutoProjectResult, FitCurvesParams, FitSectionResult, Include3dParams, IntersectParams, IntersectionCurveParams,
    IsoCurveParams, LinkMade, MAX_REFS, MAX_TARGET_FACES, ProjectParams, ProjectResult, ProjectToSurfaceParams, ProjectToSurfaceResult,
    ProjectedLink, SketchBreakLinkParams, SketchBreakLinkResult, SketchLinkResult, SkippedCurve, SpunProfileParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

macro_rules! occurrence_doc {
    () => {
        "; strict_occurrence_references?: bool (default false: keep ordinary links for ambiguous sketch sources and other placements of the receiving component; true requires a path for repeated sketch sources and refuses other placements of the receiving component or parts inside them)"
    };
}

macro_rules! refs_doc {
    () => {
        "refs: [{edge: [x,y,z], body?} | {face: [x,y,z], body?} (its edge loops) | {body: name} (silhouette) | {vertex: [x,y,z], body?} | {sketch, curve} | {sketch, point} | {point: name} (a construction point) | \"origin\" | {axis: X|Y|Z|name} | {plane: XY|XZ|YZ|name}]; to project a copy other than a component's first placement, give the model ref path: [occurrence ids from the root] or name the copy's body (body: \"Block (Part:2)\"), otherwise the point is looked for at the first placement"
    };
}

const PROJECT_CONTRACT: TypedContract<ProjectParams> = TypedContract::new();
const INTERSECT_CONTRACT: TypedContract<IntersectParams> = TypedContract::new();
const INCLUDE_3D_CONTRACT: TypedContract<Include3dParams> = TypedContract::new();
const PROJECT_TO_SURFACE_CONTRACT: TypedContract<ProjectToSurfaceParams> = TypedContract::new();
const INTERSECTION_CURVE_CONTRACT: TypedContract<IntersectionCurveParams> = TypedContract::new();
const SPUN_PROFILE_CONTRACT: TypedContract<SpunProfileParams> = TypedContract::new();
const ISO_CURVE_CONTRACT: TypedContract<IsoCurveParams> = TypedContract::new();
const FIT_SECTION_CONTRACT: TypedContract<FitCurvesParams> = TypedContract::new();
const BREAK_LINK_CONTRACT: TypedContract<SketchBreakLinkParams> = TypedContract::new();
const AUTO_PROJECT_CONTRACT: TypedContract<AutoProjectParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sketch.project", "Project", crate::checked!("sketch.project", project_cmd)).at("SKETCH", "REFERENCE").icon("project").key("P").enabled(in_sketch).contract(&PROJECT_CONTRACT).output(output_schema_for::<ProjectResult>).params(
        concat!(refs_doc!(), "; projection_link?: bool (default true); construction?: bool (default the session's preference, off: the created curves are construction geometry)", occurrence_doc!(), sketch_target_doc!(), created_doc!()),
    ),
    CommandSpec::new("sketch.intersect", "Intersect", crate::checked!("sketch.intersect", intersect_cmd)).at("SKETCH", "REFERENCE").icon("intersect").enabled(in_sketch).contract(&INTERSECT_CONTRACT).output(output_schema_for::<ProjectResult>).params(
        concat!("refs: [{body}, {face: [x,y,z], body?}, {edge: [x,y,z], body?}, {sketch, curve}, {plane}, {axis}]: section curves (or points) with the sketch plane (a plane gives the line where it crosses it; an axis is projected onto it, as sketch.project does); projection_link?: bool (default true); construction?: bool (default the session's preference, off: the created curves are construction geometry)", occurrence_doc!(), created_doc!()),
    ),
    CommandSpec::new("sketch.include_3d", "Include 3D Geometry", crate::checked!("sketch.include_3d", include_cmd))
        .at("SKETCH", "REFERENCE")
        .icon("include")
        .enabled(in_sketch)
        .contract(&INCLUDE_3D_CONTRACT).output(output_schema_for::<ProjectResult>).params(concat!("refs: like Project (edges, faces, vertices, sketch curves and points); references off the sketch plane stay in 3D space as linked 3D geometry; construction?: bool (default the session's preference, off: the created curves are construction geometry)", occurrence_doc!(), created_doc!())),
    CommandSpec::new("sketch.project_to_surface", "Project To Surface", crate::checked!("sketch.project_to_surface", project_to_surface))
        .at("SKETCH", "REFERENCE")
        .icon("project_surface")
        .enabled(in_sketch)
        .contract(&PROJECT_TO_SURFACE_CONTRACT).output(output_schema_for::<ProjectToSurfaceResult>).params(concat!("curves: [{sketch, curve}…] (curves of other sketches, a sketch's curves or its 3D curves), face: [x,y,z] point on the target face, body?, direction?: sketch|curve|face_normal|x|y|z (default sketch: along the active sketch's normal; curve: along the normal of the sketch each curve is drawn in, refused for a 3D curve; face_normal: each point to its nearest point on the face's surface, square to it, onto a solid's or a surface's face; x, y, z: parallel to that axis of the design, onto a solid's face): projected onto the face, as linked 3D curves; a curve that misses the face is left out and listed in `skipped` (refused only when none lands)", created_doc!())),
    CommandSpec::new("sketch.intersection_curve", "Intersection Curve", crate::checked!("sketch.intersection_curve", intersection_curve))
        .at("SKETCH", "REFERENCE")
        .icon("intersection_curve")
        .enabled(in_sketch)
        .contract(&INTERSECTION_CURVE_CONTRACT).output(output_schema_for::<SketchLinkResult>).params(concat!("a, b: {body} | {face: [x,y,z], body?} | {sketch, curve} (a curve of another sketch, standing in for its extrusion along that sketch's normal): where they meet, as linked 3D curves", created_doc!())),
    CommandSpec::new("sketch.spun_profile", "Spun Profile", crate::checked!("sketch.spun_profile", spun_profile))
        .at("SKETCH", "REFERENCE")
        .icon("spun")
        .enabled(in_sketch)
        .contract(&SPUN_PROFILE_CONTRACT).output(output_schema_for::<SketchLinkResult>).params(concat!("body: name, axis: a line of the active sketch (curve id) | X|Y|Z: the body's outline revolved about the axis, in the sketch plane", created_doc!())),
    CommandSpec::new("sketch.isoparametric_curve", "Isoparametric Curve", crate::checked!("sketch.isoparametric_curve", iso_curve))
        .at("SKETCH", "REFERENCE")
        .icon("iso_curve")
        .enabled(in_sketch)
        .contract(&ISO_CURVE_CONTRACT).output(output_schema_for::<SketchLinkResult>).params(concat!("face: [x,y,z] point on the face (the curve passes through it), body?, direction?: u|v|[x,y,z] (default u): linked 3D curve", created_doc!())),
    CommandSpec::new("sketch.fit_curves_to_section", "Fit Curves to Mesh Section", crate::checked!("sketch.fit_curves_to_section", fit_section))
        .at("SKETCH", "REFERENCE")
        .icon("fit_section")
        .enabled(in_sketch)
        .contract(&FIT_SECTION_CONTRACT).output(output_schema_for::<FitSectionResult>).params(concat!("body: name (a mesh or solid body): its section with the sketch plane, fitted with lines and arcs, as normal (unlinked) geometry", created_doc!())),
    CommandSpec::new("sketch.break_link", "Break Link", crate::checked!("sketch.break_link", break_link)).icon("sketch_break")
        .enabled(in_sketch)
        .contract(&BREAK_LINK_CONTRACT).output(output_schema_for::<SketchBreakLinkResult>).params("link?: link id (j1) | entities?: [curve or point ids]: linked geometry becomes normal sketch geometry"),
    CommandSpec::new("sketch.auto_project", "Auto-Project Edges on Reference", crate::checked!("sketch.auto_project", auto_project)).icon("project")
        .noundo()
        .contract(&AUTO_PROJECT_CONTRACT).output(output_schema_for::<AutoProjectResult>).params("value?: bool (default toggles): project a face's edges when a sketch is created on it"),
];

/// What a reference says in its JSON, before the design is asked what it names (`source` goes on
/// from here, and so does the contract of the commands that take references).
pub(crate) enum RefForm<'a> {
    /// Text: `origin`, an axis letter or a body name, which the design decides.
    Name(&'a str),
    /// `{edge: [x,y,z], body?}`.
    Edge { body: String, at: Vec3 },
    /// `{face: [x,y,z], body?}`.
    Face { body: String, at: Vec3 },
    /// `{vertex: [x,y,z], body?}`.
    Vertex { body: String, at: Vec3 },
    /// `{sketch, curve}` or `{sketch, point}`: the sketch as the lookup reads it (an id or a name)
    /// and the `curve` or `point` given. With neither, the handler refuses it once the sketch is
    /// found.
    Sketch { key: String, curve: Option<&'a str>, point: Option<&'a str> },
    /// `{body: name}`.
    Body(&'a str),
    /// `{feature: id or name}`: every live body of an upstream feature.
    Feature(String),
    /// `{point: name}`: a construction point (#12075).
    Point(&'a str),
    /// `{axis: X|Y|Z|name}`.
    Axis(&'a str),
    /// `{plane: XY|XZ|YZ|name}`.
    Plane(&'a str),
    /// `{origin: …}`.
    Origin,
}

/// The form of one reference, or the message (without the command's name) for what no design
/// could make sense of. The forms are tried in this order, the first that fits wins: an edge, face
/// or vertex whose value is not a point is passed over, not refused.
pub(crate) fn ref_form(v: &Value) -> std::result::Result<RefForm<'_>, String> {
    if let Some(name) = v.as_str() {
        return Ok(RefForm::Name(name));
    }
    let body = || str_(v, "body").unwrap_or("").to_string();
    if let Some(at) = v.get("edge").and_then(vec3) {
        return Ok(RefForm::Edge { body: body(), at });
    }
    if let Some(at) = v.get("face").and_then(vec3) {
        return Ok(RefForm::Face { body: body(), at });
    }
    if let Some(at) = v.get("vertex").and_then(vec3) {
        return Ok(RefForm::Vertex { body: body(), at });
    }
    if let Some(sk) = v.get("sketch") {
        let key = match sk {
            Value::Number(n) => n.to_string(),
            Value::String(x) => x.clone(),
            _ => return Err("`sketch` must be an id or a name".into()),
        };
        return Ok(RefForm::Sketch { key, curve: str_(v, "curve"), point: str_(v, "point") });
    }
    if let Some(p) = str_(v, "point") {
        return Ok(RefForm::Point(p));
    }
    if let Some(b) = str_(v, "body") {
        return Ok(RefForm::Body(b));
    }
    if let Some(feat) = v.get("feature") {
        let key = match feat {
            Value::Number(n) => n.to_string(),
            Value::String(x) => x.clone(),
            _ => return Err("`feature` must be an id or a name".into()),
        };
        return Ok(RefForm::Feature(key));
    }
    if let Some(a) = str_(v, "axis") {
        return Ok(RefForm::Axis(a));
    }
    if let Some(p) = str_(v, "plane") {
        return Ok(RefForm::Plane(p));
    }
    if v.get("origin").is_some() {
        return Ok(RefForm::Origin);
    }
    Err(format!("cannot project {v}"))
}

/// The body an edge point without one means, in `st`, the model as the sketch projects from it
/// (bodies where they are placed): the one body with an edge there, found on the exact curves
/// within Fillet's reach and grouped as Fillet groups them. A point on edges of two bodies is
/// refused, naming them, as Fillet refuses it, so the sketch never silently follows the first
/// body (#20504). No body with an edge there: none, and the design decides as before.
pub(super) fn edge_owner(st: &solidcraft_doc::ModelState, at: Vec3) -> Result<String> {
    let mut near: Vec<(f64, &str)> = Vec::new();
    for b in &st.bodies {
        if let Some(d) = edge_distance(b, at) {
            near.push((d, b.name.as_str()));
        }
    }
    let d_min = near.iter().map(|(d, _)| *d).fold(f64::INFINITY, f64::min);
    let mut names: Vec<String> = Vec::new();
    for (_, name) in near.iter().filter(|(d, _)| *d <= 2.0 * d_min + 1e-3) {
        if !names.iter().any(|n| n == name) {
            names.push((*name).to_string());
        }
    }
    match names.as_slice() {
        [] => Ok(String::new()),
        [one] => Ok(one.clone()),
        _ => Err(EngineError::Other(format!(
            "[{}, {}, {}] lies on edges of {} bodies, {}: name the one to project with `body`",
            at.x,
            at.y,
            at.z,
            names.len(),
            super::features::and_list(&names, super::features::NAMED_BODIES)
        ))),
    }
}

/// Parse one reference.
pub(super) fn source(s: &Session, v: &Value, cmd: &str) -> Result<LinkSource> {
    source_into(s, v, cmd, sketch_store::active(s))
}

/// [`source`] for a link into sketch `target` (the sketch being edited, an annotation plane, or
/// none): a sketch's geometry can't be brought into that same sketch, or into one before it in the
/// timeline. An annotation plane is evaluated after the timeline, so any sketch's geometry may go
/// onto one, even while another sketch is open.
fn source_into(s: &Session, v: &Value, cmd: &str, target: Option<u64>) -> Result<LinkSource> {
    match ref_form(v).map_err(|why| bad(cmd, why))? {
        RefForm::Name(name) => match name.to_ascii_lowercase().as_str() {
            "origin" => Ok(LinkSource::Origin),
            "x" | "y" | "z" => Ok(LinkSource::Axis { name: name.to_ascii_uppercase() }),
            _ if s.model.state().body(name).is_some() || world_body(s, name, None).is_some() => Ok(LinkSource::Body { body: name.to_string() }),
            _ => Err(bad(cmd, format!("unknown reference `{name}`"))),
        },
        RefForm::Edge { body, at } => Ok(LinkSource::Edge { body, at }),
        RefForm::Face { body, at } => Ok(LinkSource::Face { body, at }),
        RefForm::Vertex { body, at } => Ok(LinkSource::Vertex { body, at }),
        RefForm::Sketch { key, curve, point } => {
            let f = super::features::sketch_or_feature(s, &key, cmd)?.ok_or_else(|| bad(cmd, format!("no sketch `{key}`")))?;
            if !matches!(f.kind, FeatureKind::Sketch { .. }) {
                return Err(bad(cmd, format!("`{key}` is not a sketch")));
            }
            if Some(f.id) == target {
                return Err(bad(cmd, "a sketch cannot project its own geometry"));
            }
            if let Some(target) = target
                && let (Some(source_index), Some(target_index)) = (s.doc.feature_index(f.id), s.doc.feature_index(target))
                && source_index > target_index
            {
                return Err(bad(
                    cmd,
                    format!(
                        "sketch `{}` comes after this sketch in the timeline, so its geometry cannot be used here. \
                         Move the source sketch earlier if its dependencies allow, or use a sketch after it.",
                        f.name
                    ),
                ));
            }
            if let Some(c) = curve {
                return Ok(LinkSource::SketchCurve { sketch: f.id, curve: c.to_string() });
            }
            if let Some(p) = point {
                return Ok(LinkSource::SketchPoint { sketch: f.id, point: p.to_string() });
            }
            Err(bad(cmd, "a sketch reference needs `curve` or `point`"))
        }
        RefForm::Body(b) => Ok(LinkSource::Body { body: b.to_string() }),
        RefForm::Feature(key) => {
            let f = if let Ok(id) = key.parse::<u64>() {
                s.doc.feature(id)
            } else {
                let owner = target.and_then(|t| s.doc.feature(t)).map_or(s.active_component, |f| f.component);
                let in_owner: Vec<_> = s.doc.features.iter().filter(|f| f.component == owner && f.name == key).collect();
                match in_owner.as_slice() {
                    [only] => Some(*only),
                    _ if in_owner.len() > 1 => return Err(bad(cmd, format!("feature name `{key}` is ambiguous; pass its numeric id"))),
                    _ => {
                        let all: Vec<_> = s.doc.features.iter().filter(|f| f.name == key).collect();
                        match all.as_slice() {
                            [only] => Some(*only),
                            [] => None,
                            _ => return Err(bad(cmd, format!("feature name `{key}` is ambiguous across components; pass its numeric id"))),
                        }
                    }
                }
            }
            .ok_or_else(|| bad(cmd, format!("no feature `{key}`")))?;
            if !f.kind.can_supply_bodies() {
                return Err(bad(cmd, format!("feature `{}` does not supply bodies", f.name)));
            }
            if Some(f.id) == target {
                return Err(bad(cmd, "a sketch cannot project its own geometry"));
            }
            if let Some(target) = target
                && let (Some(source_index), Some(target_index)) = (s.doc.feature_index(f.id), s.doc.feature_index(target))
                && source_index > target_index
            {
                return Err(bad(cmd, format!("feature `{}` comes after this sketch in the timeline, so its bodies cannot be used here.", f.name)));
            }
            Ok(LinkSource::FeatureBodies { feature: f.id })
        }
        RefForm::Point(p) => point_source(s, p, cmd),
        RefForm::Axis(a) => axis_source(s, a, cmd),
        RefForm::Plane(p) => plane_source(s, p, cmd),
        RefForm::Origin => Ok(LinkSource::Origin),
    }
}

/// A projected plane: an origin plane by its name, a construction plane by its id, which its id
/// or its name finds here once (#28953). Anything else as given, for the projection to refuse.
fn plane_source(s: &Session, p: &str, cmd: &str) -> Result<LinkSource> {
    if cad_values::Plane::named(p).is_some() {
        return Ok(LinkSource::Plane { name: p.to_string() });
    }
    match super::construct::construction_feature(s, p, "construction plane", cmd)? {
        Some(f) if matches!(f.kind, FeatureKind::ConstructionPlane { .. }) => Ok(LinkSource::ConstructionPlane { feature: f.id }),
        _ => Ok(LinkSource::Plane { name: p.to_string() }),
    }
}

/// A construction point by its id or name (#12075), kept by its id (#28953).
fn point_source(s: &Session, name: &str, cmd: &str) -> Result<LinkSource> {
    match super::construct::construction_feature(s, name, "construction point", cmd)? {
        Some(f) if matches!(f.kind, FeatureKind::ConstructionPoint { .. }) => Ok(LinkSource::ConstructionPoint { feature: f.id }),
        _ => Err(bad(cmd, format!("unknown point `{name}`: the name of a construction point"))),
    }
}

/// An origin axis (`X`, `Y` or `Z`, in any case), a construction axis by its name (#9324), or the
/// origin axis of a component by its Browser key (`o:2/origin/Z`, #15086).
fn axis_source(s: &Session, name: &str, cmd: &str) -> Result<LinkSource> {
    if ["X", "Y", "Z"].iter().any(|axis| name.eq_ignore_ascii_case(axis)) {
        return Ok(LinkSource::Axis { name: name.to_ascii_uppercase() });
    }
    // A construction axis of that name comes before a component's origin axis of the same key.
    match super::construct::construction_feature(s, name, "construction axis", cmd)? {
        Some(f) if matches!(f.kind, FeatureKind::ConstructionAxis { .. }) => Ok(LinkSource::ConstructionAxis { feature: f.id }),
        _ if s.origin_axis(name).is_some() => Ok(LinkSource::Axis { name: name.to_string() }),
        _ => Err(bad(cmd, format!("unknown axis `{name}`: X, Y, Z or the name of a construction axis"))),
    }
}

/// Whether `component` has exactly one reachable placement path from the root (`0`).
/// Walks ancestor occurrences instead of enumerating every placement in the design (#24011).
/// Counts the paths [`Document::placements`] gives: active occurrences only (not the copies of
/// a component pattern the timeline has rolled back or suppressed), down to paths of
/// `MAX_PLACEMENT_DEPTH + 1` occurrences.
pub(super) fn is_singly_placed(doc: &Document, component: u64) -> bool {
    fn count(doc: &Document, inactive: &std::collections::BTreeSet<u64>, c: u64, depth: usize, seen: &mut Vec<u64>, steps: &mut usize) -> usize {
        if c == 0 {
            return 1;
        }
        if depth > solidcraft_doc::MAX_PLACEMENT_DEPTH || seen.contains(&c) {
            return 0;
        }
        if *steps >= 10_000 {
            return 2;
        }
        *steps += 1;
        seen.push(c);
        let mut total = 0usize;
        for o in &doc.occurrences {
            if o.component == c && !inactive.contains(&o.id) {
                total += count(doc, inactive, o.parent, depth + 1, seen, steps);
                if total >= 2 {
                    break;
                }
            }
        }
        seen.pop();
        total
    }
    component != 0 && count(doc, &doc.inactive_pattern_occurrences(), component, 0, &mut Vec::new(), &mut 0) == 1
}

/// A body as the world shows it, by its world name ("Body1", "Body1 (A:2)"), or by its own name
/// at the occurrence `path`: its own name, its component, its occurrence path and the transform
/// from its frame to the world (with uncaptured moves, as the viewport shows it).
struct WorldBody {
    own: String,
    component: u64,
    path: Vec<u64>,
    frame: solidcraft_doc::Mat,
}

fn world_body(s: &Session, name: &str, path: Option<&[u64]>) -> Option<WorldBody> {
    let state = s.model.state();
    if path.is_none() && s.doc.occurrences.is_empty() {
        return None;
    }
    let doc = s.placed_document();
    // Fast path for a body's first placement (the common case when naming an existing body):
    // avoids expanding world names and transforms for every body in the assembly (#24011).
    // Uses `path_transform` / `path_placement` so posed flexible subassemblies keep their
    // displayed frame, matching `body_frames_with_source`.
    if path.is_none()
        && let Some(b) = state.body(name)
    {
        let component = doc.model_body_component(b);
        let first = doc.first_path(component);
        if doc.world_body_name(&state, &b.name, component, &first) == name
            && let Some(placement) = doc.path_transform(component, &first)
        {
            let frame = doc.placed_body_frame(b, &placement);
            return Some(WorldBody { own: b.definition_name().to_string(), component, path: first, frame });
        }
    }
    if let Some(target_path) = path
        && let Some((component, placement)) = doc.path_placement(target_path)
        && let Some(b) = state.bodies.iter().find(|b| b.definition_name() == name && doc.model_body_component(b) == component)
    {
        let frame = doc.placed_body_frame(b, &placement);
        return Some(WorldBody { own: b.definition_name().to_string(), component, path: target_path.to_vec(), frame });
    }
    doc.body_frames_with_source(&state)
        .into_iter()
        .find(|(world, own, _, at, _)| match path {
            Some(path) => at == path && (world == name || own == name),
            None => world == name,
        })
        .map(|(_, own, component, path, frame)| WorldBody { own, component, path, frame })
}

/// The world name of the further placement ("Body1 (Pack:2)") whose body has a vertex at
/// `world`, a point picked without a body (#33715). `None` when a body as the sketch reads it
/// without a name (a first placement, or the root's) has a vertex there, or none does: the pick
/// then goes on as before.
fn vertex_owner(s: &Session, id: u64, world: Vec3) -> Option<String> {
    further_owner(s, id, world, |b, p| solidcraft_doc::naming::vertex_near(b, p).map(|(_, d)| d))
}

/// [`vertex_owner`] for a point on an edge: the further placement whose body has the nearest
/// edge through `world`, on the exact curves within Fillet's reach (#33715).
fn edge_owner_placed(s: &Session, id: u64, world: Vec3) -> Option<String> {
    further_owner(s, id, world, edge_distance)
}

/// How far `at` is from the nearest edge of `b` (in its own frame), on the exact curves, when
/// that is within Fillet's reach ([`super::features::edge_reach`]); `None` for a mesh body or
/// one with no edge that near. What [`edge_owner`] and [`edge_owner_placed`] rank bodies by.
fn edge_distance(b: &solidcraft_doc::ModelBody, at: Vec3) -> Option<f64> {
    if b.body.is_mesh() {
        return None;
    }
    let reach = super::features::edge_reach(b.body.size());
    let bb = b.body.exact_bounds().ok()?;
    let off = |lo: f64, v: f64, hi: f64| v < lo - reach || v > hi + reach;
    if off(bb.min.x, at.x, bb.max.x) || off(bb.min.y, at.y, bb.max.y) || off(bb.min.z, at.z, bb.max.z) {
        return None;
    }
    let d = (0..b.body.edge_count()).filter_map(|i| super::features::edge_foot(&b.body, i, at).map(|(d, _)| d)).fold(f64::INFINITY, f64::min);
    (d <= reach).then_some(d)
}

/// The world name of the further placement whose body is the one nearest `world` by `near` (a
/// distance in the body's own frame, `None` when it has nothing there), among the bodies sketch
/// `id` reads: the model before it, as [`resolve_new_placed`] reads it, also while the sketch is
/// edited with the timeline left in place. `None` when that is a body the sketch reads without a
/// name, when more than one body is as near, or when none is.
fn further_owner(s: &Session, id: u64, world: Vec3, near: impl Fn(&solidcraft_doc::ModelBody, Vec3) -> Option<f64>) -> Option<String> {
    if s.doc.occurrences.is_empty() {
        return None;
    }
    let state = s.model.state_before(id);
    let placed = s.placed_document();
    let mut hits: Vec<(f64, String)> = Vec::new();
    for (name, own, component, _, frame) in placed.body_frames_with_source(&state) {
        let Some(b) = state.bodies.iter().find(|b| b.definition_name() == own && placed.model_body_component(b) == component) else { continue };
        let Some(inverse) = solidcraft_doc::mat_inverse(&frame) else { continue };
        if let Some(d) = near(b, solidcraft_doc::apply_point(&inverse, world)) {
            hits.push((d, name));
        }
    }
    // Grouped as `edge_owner` groups them: more than one body there is left to the design to
    // decide (or refuse) as before.
    let d_min = hits.iter().map(|(d, _)| *d).fold(f64::INFINITY, f64::min);
    let mut there = hits.into_iter().filter(|(d, _)| *d <= 2.0 * d_min + 1e-3).map(|(_, name)| name);
    let name = there.next()?;
    if there.any(|other| other != name) || state.body(&name).is_some() {
        return None;
    }
    Some(name)
}

/// Which frame a point given to [`pick`] was taken into out of the world: `frames` takes
/// Project's and Repair Link's picks into the sketch's component frame (the active placement
/// when that component is active); a snap while drawing, and a constraint's or dimension's
/// operand, into the frame the sketch's links resolve in ([`world_to_sketch`], a face sketch's
/// captured author placement).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PickedIn {
    Component,
    Sketch,
}

/// A point picked for sketch `id`, given in the frame `from` says, back in the world.
fn picked_world(s: &Session, doc: &Document, id: u64, at: Vec3, from: PickedIn) -> Vec3 {
    if !crate::frames::placed(s) {
        return at;
    }
    let frame = match from {
        // No frame (its placement gone): [`world_to_sketch`] left the point in the world.
        PickedIn::Sketch => match sketch_frame(s, &placed_candidate(s, doc), id) {
            Some((_, frame)) => frame,
            None => return at,
        },
        PickedIn::Component => {
            let receiver = doc.sketch_component(id);
            if receiver == s.active_component { s.active_component_frame() } else { s.placed_document().component_transform(receiver) }
        }
    };
    solidcraft_doc::apply_point(&frame, at)
}

/// An occurrence path parameter: 0..64 occurrence ids from the root.
fn path_param(v: &Value, cmd: &str) -> Result<Vec<u64>> {
    let path: Vec<u64> = v
        .as_array()
        .filter(|a| a.len() <= solidcraft_sketch::MAX_PLACEMENT_PATH)
        .and_then(|a| a.iter().map(Value::as_u64).collect())
        .ok_or_else(|| bad(cmd, "`path` must list up to 64 occurrence ids"))?;
    LinkPlacement { source: path.clone(), ..Default::default() }.validate().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(path)
}

/// The face a sketch is attached to, if any.
fn attachment(doc: &Document, id: u64) -> Option<&solidcraft_doc::FaceAnchor> {
    doc.feature(id).and_then(|feature| match &feature.kind {
        FeatureKind::Sketch { plane, .. } => super::sketch::face::anchor(plane),
        _ => None,
    })
}

/// The placement of sketch `id`'s component that links from other components are made in:
/// the one the sketch's links already use, else its attached face's, else the active
/// placement when its component is active, else its first placement (empty for the root).
pub(super) fn author_path(s: &Session, doc: &Document, id: u64, sk: &Sketch) -> Result<Vec<u64>> {
    let comp = doc.sketch_component(id);
    let mut used = sk.links.iter().filter_map(|l| l.placement.as_ref().map(|p| &p.author));
    if let Some(first) = used.next() {
        if used.any(|other| other != first) {
            return Err(EngineError::Other("the sketch's links were made in different placements of its component".into()));
        }
        return Ok(first.clone());
    }
    if comp == 0 {
        return Ok(Vec::new());
    }
    if let Some(anchor) = attachment(doc, id).filter(|a| !a.author_path.is_empty()) {
        return Ok(anchor.author_path.clone());
    }
    if comp == s.active_component
        && let Some(path) = &s.active_occurrence_path
        && s.occurrence_placement(path).is_ok_and(|p| p.component == comp)
    {
        return Ok(path.clone());
    }
    Ok(doc.first_path(comp))
}

/// The placement of sketch `id`'s component in whose frame points given in `from` are. A body of the
/// component picked at that placement is the one the sketch reads by the body's own name, with the
/// point as it is given (#45591). `None` for a sketch on a face of another placement of its own
/// component: it reads the body that face is on, by its own name, at that other placement.
fn picked_through(s: &Session, doc: &Document, id: u64, from: PickedIn) -> Option<Vec<u64>> {
    let component = doc.sketch_component(id);
    let anchor = attachment(doc, id);
    if anchor.is_some_and(|a| a.component == component && a.path != a.author_path) {
        return None;
    }
    match (from, anchor) {
        (PickedIn::Sketch, Some(anchor)) => Some(anchor.author_path.clone()),
        _ if component == s.active_component => Some(s.feature_path(component)),
        _ => Some(doc.first_path(component)),
    }
}

/// `src`, picked for the sketch being edited, with the bodies of the sketch's own part by their own
/// names (`Bar`) where they are named by the placement it is edited through (`Bar (Part:2)`, #45591).
/// The sketch is one for every placement of the part and is evaluated in the first one's frame, where
/// a body kept by the other name is that placement's, away from the part. A body picked at any other
/// placement keeps its name (#9957).
pub(super) fn own_part_source(s: &Session, mut src: LinkSource) -> LinkSource {
    let Some(id) = sketch_store::active(s) else { return src };
    let Some(through) = picked_through(s, &s.doc, id, PickedIn::Component) else { return src };
    let component = s.doc.sketch_component(id);
    let state = s.model.state();
    let own: std::collections::HashMap<String, String> = src
        .bodies()
        .into_iter()
        .filter(|name| !name.is_empty() && state.body(name).is_none())
        .filter_map(|name| {
            let found = world_body(s, name, None)?;
            (found.component == component && found.path == through).then(|| (name.to_string(), found.own))
        })
        .collect();
    rename_link_body(&mut src, &own);
    src
}

/// A pick in the sketch's frame (as `frames` put it there), in the picked body's own frame.
fn body_point(s: &Session, receiver: u64, found: &WorldBody, at: Vec3, cmd: &str) -> Result<Vec3> {
    let placed = s.placed_document();
    let sketch_frame = owner_frame(s, &placed, receiver);
    let inverse = solidcraft_doc::mat_inverse(&found.frame).ok_or_else(|| bad(cmd, "the body's placement is singular"))?;
    let picked = if crate::frames::placed(s) { solidcraft_doc::apply_point(&sketch_frame, at) } else { at };
    Ok(solidcraft_doc::apply_point(&inverse, picked))
}

/// An in-place edit can show a body or a new edge on it that the sketch cannot read.
/// Refuse the pick before link resolution can substitute a nearby earlier body or edge.
fn projection_body(s: &Session, id: u64, src: &LinkSource, name: &str, path: Option<&[u64]>, cmd: &str) -> Result<Option<WorldBody>> {
    let later = || bad(cmd, "This geometry comes after the sketch in the timeline. Choose earlier geometry or use a later sketch.");
    // Coordinate-only snaps must not silently bind to a nearby, different vertex on an
    // earlier body. A coincident vertex that already existed remains a valid source.
    if name.is_empty()
        && let LinkSource::Vertex { at, .. } = src
    {
        if s.sketch_restore_marker().is_none() && s.doc.features.last().is_some_and(|f| f.id != id) {
            let doc = placed_candidate(s, &s.doc);
            let has_vertex = |state: &solidcraft_doc::ModelState| -> Result<bool> {
                let framed = state_for_sketch(s, &doc, id, state, &[])?;
                Ok(framed.bodies.iter().any(|b| solidcraft_doc::naming::vertex_index_at(b, *at).is_some()))
            };
            if !has_vertex(&s.model.state_before(id))? && has_vertex(&s.model.state())? {
                return Err(later());
            }
        }
        return Ok(None);
    }
    let found = world_body(s, name, path);
    if s.doc.features.last().is_some_and(|feature| feature.id == id) {
        return Ok(found);
    }
    let own = found.as_ref().map_or(name, |b| b.own.as_str());
    let shown = s.model.state();
    let Some(now) = shown.body(own) else { return Ok(found) };
    let before = s.model.state_before(id);
    let Some(then) = before.body(own) else { return Err(later()) };
    if !then.body.same_shape(&now.body) && !then.body.is_mesh() && !now.body.is_mesh() {
        let at = match src {
            LinkSource::Edge { at, .. }
            | LinkSource::Face { at, .. }
            | LinkSource::Vertex { at, .. }
            | LinkSource::OnSurface { at, .. }
            | LinkSource::Iso { at, .. } => *at,
            _ => return Ok(found),
        };
        let point = match &found {
            Some(body) => body_point(s, s.doc.sketch_component(id), body, at, cmd)?,
            None => at,
        };
        let has_pick = |b: &solidcraft_doc::ModelBody| {
            let reach = solidcraft_doc::pick_reach(b);
            match src {
                LinkSource::Edge { .. } => solidcraft_kernel::comb_edge_near(&b.body, point).ok().flatten().is_some_and(|(d, _)| d <= reach),
                LinkSource::Face { .. } | LinkSource::OnSurface { .. } | LinkSource::Iso { .. } => b.body.face_at(point, reach).is_some(),
                LinkSource::Vertex { .. } => solidcraft_doc::naming::vertex_index_at(b, point).is_some(),
                _ => false,
            }
        };
        if !has_pick(then) && has_pick(now) {
            return Err(later());
        }
    }
    Ok(found)
}

/// Reference tools and named point snaps can construct links without going through `pick`.
fn check_link_source(s: &Session, id: u64, src: &LinkSource, cmd: &str) -> Result<()> {
    if let LinkSource::Intersection { a, b } = src {
        check_link_source(s, id, a, cmd)?;
        return check_link_source(s, id, b, cmd);
    }
    for name in src.bodies().into_iter().filter(|name| !name.is_empty()) {
        projection_body(s, id, src, name, None, cmd)?;
    }
    Ok(())
}

/// Named picks go through `body_point`, which expects the owner's frame. A face sketch
/// can remain attached to a different placement when the active occurrence changes.
fn check_vertex_snap(s: &Session, id: u64, body: &str, point: Vec3, cmd: &str) -> Result<()> {
    if s.sketch_restore_marker().is_some() || s.doc.features.last().is_some_and(|f| f.id == id) {
        return Ok(());
    }
    let frame = if !body.is_empty() && crate::frames::placed(s) {
        solidcraft_doc::mat_inverse(&owner_frame(s, &s.placed_document(), s.doc.sketch_component(id)))
    } else {
        world_to_sketch(s, &s.doc, id)
    };
    let at = frame.map_or(point, |frame| solidcraft_doc::apply_point(&frame, point));
    let src = LinkSource::Vertex { body: body.into(), at };
    projection_body(s, id, &src, body, None, cmd)?;
    Ok(())
}

impl Session {
    /// Whether snapping to a visible vertex can create a projection into the open sketch.
    /// Only an in-place edit can expose later bodies to the drawing tools.
    pub fn can_link_sketch_vertex(&self, body: &str, point: Vec3) -> bool {
        let Some(id) = self.active_sketch else { return true };
        check_vertex_snap(self, id, body, point, "sketch.project").is_ok()
    }
}

/// What a reference picked for sketch `id` reads: the source, and for geometry of another
/// component the exact placement it is read from (its `path`, or the instance its world body
/// name names: "Body1 (A:2)"), with picked points moved into that body's own frame. A part
/// placed only once keeps the ordinary link path, including uncaptured source moves. Geometry
/// of the sketch's own component at its own placement is also an ordinary link, and names the body
/// by its own name at the placement it was picked through ([`picked_through`]). Another placement
/// of the sketch's own component, or a part inside one, is refused only with `strict`: the sketch
/// would shape every copy of the part from one copy's position. Otherwise main's source and ordinary
/// placement are kept. Unambiguous references to another component still follow the picked copy.
pub(super) fn pick(
    s: &Session,
    doc: &Document,
    id: u64,
    sk: &Sketch,
    v: &Value,
    cmd: &str,
    strict: bool,
    from: PickedIn,
) -> Result<(LinkSource, Option<LinkPlacement>)> {
    let explicit = v.get("path").map(|p| path_param(p, cmd)).transpose()?;
    let mut src = source_into(s, v, cmd, Some(id))?;
    let legacy = src.clone();
    // A vertex or edge picked without a body is the one there, on whichever placement it is (#33715).
    if explicit.is_none() {
        let owner = match &src {
            LinkSource::Vertex { body, at } if body.is_empty() => vertex_owner(s, id, picked_world(s, doc, id, *at, from)),
            LinkSource::Edge { body, at } if body.is_empty() => edge_owner_placed(s, id, picked_world(s, doc, id, *at, from)),
            _ => None,
        };
        if let (Some(owner), LinkSource::Vertex { body, .. } | LinkSource::Edge { body, .. }) = (owner, &mut src) {
            *body = owner;
        }
    }
    let receiver = doc.sketch_component(id);
    let inside_other = |path: &[u64], author: &[u64]| {
        let inside = path.iter().any(|o| doc.occurrences.iter().any(|x| x.id == *o && x.component == receiver));
        inside && !path.starts_with(author)
    };
    let through = picked_through(s, doc, id, from);
    match &mut src {
        LinkSource::Edge { body, at } | LinkSource::Face { body, at } | LinkSource::Vertex { body, at } => {
            let Some(found) = projection_body(s, id, &legacy, body, explicit.as_deref(), cmd)? else {
                return match explicit {
                    Some(_) => Err(bad(cmd, format!("no body `{body}` at that placement"))),
                    None => Ok((src, None)),
                };
            };
            let author = author_path(s, doc, id, sk)?;
            *body = found.own.clone();
            if found.component == receiver {
                return if through.as_ref() == Some(&found.path) {
                    Ok((src, None))
                } else if found.path == author || !strict {
                    Ok((legacy, None))
                } else {
                    Err(bad(cmd, "a sketch cannot read another placement of its own component"))
                };
            }
            if inside_other(&found.path, &author) {
                return if strict {
                    Err(bad(cmd, "a sketch cannot read geometry inside another placement of its own component"))
                } else {
                    Ok((legacy, None))
                };
            }
            // Preserve main's refresh of a singly placed part, including pending moves.
            // The root has no occurrence to move and retains its explicit root identity.
            if is_singly_placed(doc, found.component) {
                return Ok((src, None));
            }
            // The pick is in the frame `from` names: back in the world, then into the body's own.
            let inverse = solidcraft_doc::mat_inverse(&found.frame).ok_or_else(|| bad(cmd, "the body's placement is singular"))?;
            *at = solidcraft_doc::apply_point(&inverse, picked_world(s, doc, id, *at, from));
            Ok((src, Some(LinkPlacement { source: found.path, author, seen: None })))
        }
        LinkSource::Body { body } => {
            let Some(found) = projection_body(s, id, &legacy, body, explicit.as_deref(), cmd)? else {
                return match explicit {
                    Some(_) => Err(bad(cmd, format!("no body `{body}` at that placement"))),
                    None => Ok((src, None)),
                };
            };
            let author = author_path(s, doc, id, sk)?;
            *body = found.own.clone();
            if found.component == receiver {
                return if through.as_ref() == Some(&found.path) {
                    Ok((src, None))
                } else if found.path == author || !strict {
                    Ok((legacy, None))
                } else {
                    Err(bad(cmd, "a sketch cannot read another placement of its own component"))
                };
            }
            if inside_other(&found.path, &author) {
                return if strict {
                    Err(bad(cmd, "a sketch cannot read geometry inside another placement of its own component"))
                } else {
                    Ok((legacy, None))
                };
            }
            if is_singly_placed(doc, found.component) {
                return Ok((src, None));
            }
            Ok((src, Some(LinkPlacement { source: found.path, author, seen: None })))
        }
        LinkSource::FeatureBodies { feature } => {
            if explicit.is_some() {
                return Err(bad(cmd, "a `path` cannot be given for a feature reference"));
            }
            let comp = doc.feature(*feature).map(|f| f.component).unwrap_or(0);
            if comp != receiver && comp != 0 && !is_singly_placed(doc, comp) {
                return Err(bad(cmd, "a feature of a component placed more than once cannot be projected dynamically; pick a placed body instead"));
            }
            Ok((src, None))
        }
        LinkSource::SketchCurve { sketch, .. } | LinkSource::SketchPoint { sketch, .. } => {
            let comp = doc.feature(*sketch).map(|f| f.component).unwrap_or(0);
            let author = author_path(s, doc, id, sk)?;
            if comp == receiver {
                return match explicit {
                    Some(path) if strict && path != author => Err(bad(cmd, "a sketch cannot read another placement of its own component")),
                    _ => Ok((src, None)),
                };
            }
            let all: Vec<Vec<u64>> = doc.placements().into_iter().filter(|(c, ..)| *c == comp).map(|(_, path, _)| path).collect();
            if let Some(path) = &explicit
                && !doc.path_placement(path).is_some_and(|(c, _)| c == comp)
            {
                return Err(bad(cmd, "`path` is not a placement of that sketch's component"));
            }
            // A sketch of a component placed once is linked as main links it (#17980): the frame
            // it had relative to the sketch's component when the link was made is kept, so
            // assembly motion leaves the projection where it was. Only a sketch of a component
            // placed more than once needs the placement it is read from.
            let path = match (explicit, all.as_slice()) {
                (_, [_]) => return Ok((src, None)),
                (Some(path), _) => path,
                (None, []) => return Err(bad(cmd, "that sketch's component is not placed")),
                (None, _) if !strict => return Ok((src, None)),
                (None, _) => return Err(bad(cmd, "that sketch's component is placed more than once: give the placement's `path`")),
            };
            if inside_other(&path, &author) {
                return if strict {
                    Err(bad(cmd, "a sketch cannot read geometry inside another placement of its own component"))
                } else {
                    Ok((legacy, None))
                };
            }
            Ok((src, Some(LinkPlacement { source: path, author, seen: None })))
        }
        _ => match explicit {
            Some(_) => Err(bad(cmd, "`path` applies to body and sketch references")),
            None => Ok((src, None)),
        },
    }
}

/// The plane of a sketch feature, resolved against `st`: the model before the sketch as its
/// component sees it, which is what evaluation resolves it against. A construction plane built
/// from the model (through a sketch line, three points, between two faces…) exists only there.
/// Resolve sketch `id`'s plane using already-evaluated parameter values.
fn sketch_plane_with(
    doc: &Document,
    vals: &std::collections::BTreeMap<String, solidcraft_doc::expr::Value>,
    id: u64,
    st: &solidcraft_doc::ModelState,
) -> Result<Plane> {
    match doc.feature(id).map(|f| (f, &f.kind)) {
        Some((f, FeatureKind::Sketch { plane, sketch })) => {
            let component = doc.sketch_component(id);
            Ok(doc.resolve_sketch_plane_in(vals, plane, sketch, component, Some(&doc.state_to_build(st, f)))?)
        }
        _ => match doc.annotations.plane(id) {
            // An annotation plane is evaluated after the timeline: `st` is the whole model.
            Some(plane) if doc.feature(id).is_none() => Ok(doc.annotation_sketch_plane(vals, st, plane)?),
            _ => Err(EngineError::Other(format!("feature {id} is not a sketch"))),
        },
    }
}

/// Whether resolving sketch `id`'s plane reads parameter values.
fn sketch_plane_needs_params(doc: &Document, id: u64) -> bool {
    match doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Sketch { plane, .. }) => !matches!(
            plane,
            solidcraft_doc::PlaneRef::Origin { .. }
                | solidcraft_doc::PlaneRef::Custom { .. }
                | solidcraft_doc::PlaneRef::Datum { .. }
                | solidcraft_doc::PlaneRef::Face { .. }
        ),
        _ => true,
    }
}

/// Whether resolving `src` can read parameter values (e.g. a construction feature's offset).
fn link_source_needs_params(src: &LinkSource) -> bool {
    !matches!(
        src,
        LinkSource::Edge { .. }
            | LinkSource::Face { .. }
            | LinkSource::Body { .. }
            | LinkSource::Vertex { .. }
            | LinkSource::OnSurface { .. }
            | LinkSource::Iso { .. }
            | LinkSource::Helix { .. }
            | LinkSource::Spun { .. }
            | LinkSource::Origin
    )
}

/// Whether `src` only reads explicitly named bodies (or `Origin`), so unrelated placed components
/// do not need to be transformed into the sketch's frame.
fn link_source_bodies_only(src: &LinkSource) -> bool {
    match src {
        LinkSource::Edge { body, .. } | LinkSource::Face { body, .. } | LinkSource::Body { body } | LinkSource::Vertex { body, .. } => {
            !body.is_empty()
        }
        LinkSource::Origin => true,
        _ => false,
    }
}

fn sketch_plane(doc: &Document, id: u64, st: &solidcraft_doc::ModelState) -> Result<Plane> {
    let vals = if sketch_plane_needs_params(doc, id) { doc.evaluation_values() } else { std::collections::BTreeMap::new() };
    sketch_plane_with(doc, &vals, id, st)
}

/// The model before sketch `id` in the frame its links and its plane are resolved in: the
/// attached face's frame for a sketch on a face, else its component's. The further placements
/// `named` names (`Block (Part:2)`) are in it too, where they are (#9957).
pub(super) fn state_for_sketch<'a>(
    s: &Session,
    doc: &Document,
    id: u64,
    st: &'a solidcraft_doc::ModelState,
    named: &[&str],
) -> std::result::Result<std::borrow::Cow<'a, solidcraft_doc::ModelState>, solidcraft_doc::DocError> {
    state_for_sketch_scoped(s, doc, id, st, named, false)
}

fn state_for_sketch_scoped<'a>(
    s: &Session,
    doc: &Document,
    id: u64,
    st: &'a solidcraft_doc::ModelState,
    named: &[&str],
    bodies_only: bool,
) -> std::result::Result<std::borrow::Cow<'a, solidcraft_doc::ModelState>, solidcraft_doc::DocError> {
    let comp = doc.sketch_component(id);
    let (attachment, pure_anchor) = match doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Sketch { plane, .. }) => {
            (super::sketch::face::anchor(plane), matches!(plane, solidcraft_doc::PlaneRef::Face { anchor: Some(_), .. }))
        }
        _ => (None, false),
    };
    let (framed, frame) = match attachment {
        Some(anchor) if bodies_only && pure_anchor && named.iter().all(|n| !n.is_empty() && st.body(n).is_some()) => {
            (solidcraft_doc::state_for_face_anchor_bodies(doc, st, anchor, comp, named)?, anchor.author_frame(doc, comp)?)
        }
        Some(anchor) => (solidcraft_doc::state_in_face_anchor_frame(doc, st, anchor, comp)?, anchor.author_frame(doc, comp)?),
        None => {
            let frame = owner_frame(s, doc, comp);
            (solidcraft_doc::state_in_frame_at(doc, st, comp, frame)?, frame)
        }
    };
    Ok(solidcraft_doc::with_placed_copies(doc, st, framed, &frame, named))
}

/// The placed bodies of a design (`Document::body_frames_with_source`): world name, definition
/// name, component, occurrence path and frame.
pub(super) type PlacedBodies = Vec<(String, String, u64, Vec<u64>, solidcraft_doc::Mat)>;

/// Sketch links and 3D constraints' faces, combine tools, Split Body's other surface bodies and a
/// Bounding Solid's bodies keep a further placement's body by the name the world gives it
/// (`Block (Part:2)`, #9957), which a rename of the body or of its component changes: each
/// reference naming one of
/// `before` (the placed bodies before the rename) now names what that body is called in `doc`.
/// `renamed` is the body renamed (old name, new name), if one was.
pub(super) fn follow_placed_renames(doc: &mut Document, st: &solidcraft_doc::ModelState, before: &PlacedBodies, renamed: Option<(&str, &str)>) {
    apply_placed_renames(doc, st, before, |own| match renamed {
        Some((old, new)) if own == old => Some(new),
        _ => None,
    });
}

/// Batch variant of [`follow_placed_renames`] operating on a [`Session`] after model refresh so
/// `WorldNames` sees the post-batch body set. Only mutates `s.doc` and returns `true` when at
/// least one placed reference changed.
pub(super) fn follow_placed_renames_batch_session(
    s: &mut Session,
    st: &solidcraft_doc::ModelState,
    before: &PlacedBodies,
    renamed: &std::collections::BTreeMap<String, String>,
) -> bool {
    if renamed.is_empty() {
        return false;
    }
    let renames = collect_placed_renames(&s.doc, st, before, |own| renamed.get(own).map(String::as_str));
    if renames.is_empty() {
        return false;
    }
    apply_placed_rename_map(s.doc_mut(), &renames)
}

fn collect_placed_renames<'r>(
    doc: &Document,
    st: &solidcraft_doc::ModelState,
    before: &PlacedBodies,
    resolve_source: impl Fn(&str) -> Option<&'r str>,
) -> std::collections::HashMap<String, String> {
    let names = solidcraft_doc::WorldNames::new(doc, st);
    before
        .iter()
        .filter(|(world, own, ..)| world != own)
        .filter_map(|(world, own, component, path, _)| {
            let source = resolve_source(own.as_str()).unwrap_or(own.as_str());
            let now = names.name(source, *component, path);
            (now != *world).then(|| (world.clone(), now))
        })
        .collect()
}

fn apply_placed_renames<'r>(
    doc: &mut Document,
    st: &solidcraft_doc::ModelState,
    before: &PlacedBodies,
    resolve_source: impl Fn(&str) -> Option<&'r str>,
) {
    let renames = collect_placed_renames(doc, st, before, resolve_source);
    if !renames.is_empty() {
        apply_placed_rename_map(doc, &renames);
    }
}

fn apply_placed_rename_map(doc: &mut Document, renames: &std::collections::HashMap<String, String>) -> bool {
    let mut changed = false;
    for f in &mut doc.features {
        changed |= rename_placed(f, renames);
    }
    changed
}

/// Each placed body `f` names that `renames` has is called what it gives. Returns whether any was.
pub(super) fn rename_placed(f: &mut solidcraft_doc::Feature, renames: &std::collections::HashMap<String, String>) -> bool {
    let mut changed = false;
    match &mut f.kind {
        FeatureKind::Sketch { sketch, .. } => {
            for link in &mut sketch.links {
                if rename_link_body(&mut link.source, renames) {
                    changed = true;
                }
            }
            // So do the model faces its 3D constraints hold points to (#9957).
            for constraint in &mut sketch.wire_constraints {
                if let Some(solidcraft_sketch::PlaneOf::Model(plane)) = constraint.kind.plane_mut()
                    && rename_link_body(&mut plane.source, renames)
                {
                    changed = true;
                }
            }
        }
        // So do a combine's tools (#20040), a Split Body's other surface bodies and the bodies
        // a Bounding Solid is around (#44514).
        FeatureKind::Combine { tools, .. } | FeatureKind::Split { tool_bodies: tools, .. } | FeatureKind::BoundingSolid { bodies: tools, .. } => {
            for tool in tools {
                if let Some(new) = renames.get(tool.0.as_str()) {
                    tool.0.clone_from(new);
                    changed = true;
                }
            }
        }
        _ => {}
    }
    changed
}

/// Each body `source` reads that `renames` names is called what it gives. Returns whether any was.
pub(super) fn rename_link_body(source: &mut LinkSource, renames: &std::collections::HashMap<String, String>) -> bool {
    match source {
        LinkSource::Edge { body, .. }
        | LinkSource::Face { body, .. }
        | LinkSource::Body { body }
        | LinkSource::Vertex { body, .. }
        | LinkSource::OnSurface { body, .. }
        | LinkSource::Iso { body, .. }
        | LinkSource::Helix { body, .. }
        | LinkSource::Spun { body, .. } => {
            if let Some(new) = renames.get(body.as_str()) {
                body.clone_from(new);
                true
            } else {
                false
            }
        }
        LinkSource::Intersection { a, b } => rename_link_body(a, renames) | rename_link_body(b, renames),
        LinkSource::FaceOffset { body, from, .. } => {
            let mut changed = false;
            if let Some(new) = renames.get(body.as_str()) {
                body.clone_from(new);
                changed = true;
            }
            changed | rename_link_body(from, renames)
        }
        _ => false,
    }
}

/// What a 3D constraint of sketch `id` is resolved against (#10616): the parameter values, the
/// model before the sketch in the frame its links resolve in, and the sketch's plane.
pub(super) fn wire_context(
    s: &Session,
    id: u64,
    named: &[&str],
) -> Option<(std::collections::BTreeMap<String, solidcraft_doc::expr::Value>, solidcraft_doc::ModelState, Plane, (u64, solidcraft_doc::Mat))> {
    let doc = placed_candidate(s, &s.doc);
    let vals = doc.evaluation_values();
    let before = s.model.state_before(id);
    let mut bodies = super::sketch_store::read(&doc, id).ok()?.linked_bodies();
    bodies.extend_from_slice(named);
    let st = state_for_sketch(s, &doc, id, &before, &bodies).ok()?.into_owned();
    let plane = sketch_plane(&doc, id, &st).ok()?;
    Some((vals, st, plane, sketch_frame(s, &doc, id)?))
}

/// Keep candidate feature edits while overlaying uncommitted occurrence placements.
pub(super) fn placed_candidate<'a>(s: &Session, doc: &'a Document) -> std::borrow::Cow<'a, Document> {
    if s.pending_moves.is_empty() {
        return std::borrow::Cow::Borrowed(doc);
    }
    let mut placed = doc.clone();
    for o in &mut placed.occurrences {
        if let Some(m) = s.pending_moves.get(&o.id) {
            o.transform = *m;
        }
    }
    std::borrow::Cow::Owned(placed)
}

/// The frame a sketch of `comp` reads the model in: the active placement of the active component, and
/// the first of any other.
pub(super) fn owner_frame(s: &Session, doc: &Document, comp: u64) -> solidcraft_doc::Mat {
    if comp == s.active_component { s.active_component_frame() } else { doc.component_transform(comp) }
}

/// The author component and its placement used by [`state_for_sketch`], including a face
/// attachment's explicit author path. `None` when that placement is gone.
fn sketch_frame(s: &Session, doc: &Document, id: u64) -> Option<(u64, solidcraft_doc::Mat)> {
    let comp = doc.sketch_component(id);
    let attachment = doc.feature(id).and_then(|feature| match &feature.kind {
        FeatureKind::Sketch { plane, .. } => super::sketch::face::anchor(plane),
        _ => None,
    });
    match attachment {
        Some(anchor) => anchor.author_frame(doc, comp).ok().map(|frame| (comp, frame)),
        None => Some((comp, owner_frame(s, doc, comp))),
    }
}

fn has_pierces(sk: &Sketch) -> bool {
    sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Pierce { .. }))
}

/// Whether [`refresh`] reads the model for `sk`: it has links, 3D curves or Pierce constraints.
pub(super) fn refresh_reads_model(sk: &Sketch) -> bool {
    !sk.links.is_empty() || !sk.wires.is_empty() || has_pierces(sk)
}

/// Re-resolve the links of a sketch being edited (`sk`, a copy of the stored sketch `id`)
/// against the model before it, so edits see current reference geometry. Returns warnings.
///
/// When a link moved, the rest of the sketch follows it as the evaluation solves it, keeping
/// the stored sides and turns, so the edit goes on from the sketch the model shows. Left where
/// it was stored beside a line that has moved past it, a dimensioned point would give the
/// edit's solve the other side to keep. A sketch that does not solve that way keeps its stored
/// geometry, with the links moved.
///
/// A dimension on an annotation plane stays until it is deleted: one whose geometry the model
/// doesn't have now is kept with that geometry as it was ([`Sketch::keep_dimensions`]).
pub(super) fn refresh(s: &Session, doc: &Document, id: u64, sk: &mut Sketch) -> Vec<String> {
    refresh_for_edit(s, doc, id, sk, &mut Vec::new())
}

/// [`refresh`], saying in `lost` what [`refresh_detail`] does.
pub(super) fn refresh_for_edit(s: &Session, doc: &Document, id: u64, sk: &mut Sketch, lost: &mut Vec<solidcraft_doc::LostProjection>) -> Vec<String> {
    let saved = sketch_store::is_annotation(s, id).then(|| sk.clone());
    let warnings = refresh_detail(s, doc, id, sk, lost);
    if let Some(saved) = saved {
        sk.keep_dimensions(&saved);
    }
    warnings
}

/// [`refresh`] of what the model has now, without a dimension whose geometry it doesn't have, also
/// saying in `lost` which links the sketch fails for because the name of their face, edge or vertex
/// finds nothing any more (the sketch is then not solved further, and the warning says so).
pub(super) fn refresh_detail(s: &Session, doc: &Document, id: u64, sk: &mut Sketch, lost: &mut Vec<solidcraft_doc::LostProjection>) -> Vec<String> {
    // A 3D sketch's curves may be held to its 2D geometry and to model planes (#10616): their
    // places are refreshed with the links.
    // So are the curves its Pierce constraints read.
    let pierces = has_pierces(sk);
    if !refresh_reads_model(sk) {
        return Vec::new();
    }
    #[cfg(test)]
    refresh_count::record();
    // Links to an exact placement read the captured placements, as evaluation does; the rest
    // read the model where the viewport shows it, uncaptured moves too.
    let captured = doc;
    let doc = placed_candidate(s, doc);
    let needs_params = sketch_plane_needs_params(&doc, id)
        || !sk.text_word_exprs().is_empty()
        || !sk.constraints.is_empty()
        || !sk.wires.is_empty()
        || !sk.wire_constraints.is_empty()
        || !sk.equations.is_empty()
        || !sk.patterns.is_empty()
        || sk.points.iter().any(|p| p.exprs.is_some())
        || sk.links.iter().any(|l| link_source_needs_params(&l.source));
    let vals = if needs_params { doc.evaluation_values() } else { std::collections::BTreeMap::new() };
    // A text's outlines are rebuilt from its numbers: the ones its expressions give come first
    // (an expression that cannot be evaluated leaves the text as it was).
    let _ = doc.apply_text_values(&vals, sk);
    let raw = s.model.state_before(id);
    let attachment = attachment(&doc, id);
    let named = sk.linked_bodies();
    let bodies_only = !pierces
        && sk.wires.is_empty()
        && sk.wire_constraints.is_empty()
        && sk.links.iter().all(|l| (l.placement.is_some() && l.sketch_placements.is_empty()) || link_source_bodies_only(&l.source));
    let Ok(st) = state_for_sketch_scoped(s, &doc, id, &raw, &named, bodies_only) else {
        return vec!["lost face attachment; reattach explicitly".into()];
    };
    let Ok(plane) = sketch_plane_with(&doc, &vals, id, &st) else { return Vec::new() };
    let frame = sketch_frame(s, &doc, id);
    let placed = solidcraft_doc::project::Placed { raw: &raw, component: doc.sketch_component(id) };
    let saved = sketch_store::is_annotation(s, id).then(|| sk.clone());
    // A curve on a face of a body that is not where the design has it is read where it is shown, and
    // built where the design has it: it keeps the face it was made on, with the point it had there,
    // and gets no name for one it was drawn on without ([`curve_face_name`]).
    // So does each side of an intersection curve ([`side_names`]).
    let live = || sk.links.iter().filter(|l| !l.frozen);
    let bodies: std::collections::BTreeSet<&str> = live().flat_map(|l| bodies_by_face(&l.source)).collect();
    // A face saved without its body can be found on another one while anything is shown elsewhere.
    let elsewhere = bodies.contains("") && built_and_drawn(s, captured, &doc, id).is_some();
    let apart = |body: &str| if body.is_empty() { elsewhere } else { shown_apart(s, captured, &doc, id, body) };
    let bodies: std::collections::BTreeSet<String> = bodies.into_iter().filter(|body| apart(body)).map(str::to_string).collect();
    let apart: Vec<solidcraft_sketch::Link> =
        live().filter(|l| bodies_by_face(&l.source).into_iter().any(|body| bodies.contains(body))).cloned().collect();
    let refreshed = solidcraft_doc::project::refresh_sketch_links(captured, &vals, placed, &st, &plane, sk, attachment, frame.as_ref(), Some(id));
    for was in apart {
        let Some(l) = sk.links.iter_mut().find(|l| l.id == was.id) else { continue };
        if was.source.sides().is_some() {
            put_sides_back(l, &was, &bodies);
        } else if was.kept_face().is_some() {
            (l.source, l.face_name, l.face_name_at) = (was.source, was.face_name, was.face_name_at);
        } else {
            l.keep_face(None);
        }
    }
    if let Some(saved) = saved {
        // The reading drops a dimension on an edge that is another kind of curve now, as the rim of a
        // hole with a slot cut into it. By the name of its edge it is still found.
        sk.keep_dimensions(&saved);
        // A placed copy has a name of its own in the frame of the sketch, and a projection of an exact
        // placement names the body as it is in its component.
        let name_now = solidcraft_doc::project::saved_name_now;
        sk.find_kept_dimensions(|link, name| name_now(&st, link, name).or_else(|| name_now(&raw, link, name)));
    }
    // The links that are still found have moved, and with one lost no solve follows.
    solidcraft_sketch::keep_driven_angles_inside(sk);
    // A link whose named face or edge is gone fails the sketch when it is evaluated; while it is
    // edited, that is what the refresh says.
    let warnings = match refreshed {
        Ok(warnings) => warnings,
        Err(e) => {
            if let solidcraft_doc::DocError::LostProjections { links, .. } = &e {
                lost.extend(links.iter().cloned());
            }
            return vec![e.in_feature(&doc.feature(id).map(|f| f.name.clone()).unwrap_or_default()).to_string()];
        }
    };
    if let Ok(stored) = sketch_store::read(&doc, id)
        && sk.positions_in(stored).is_some()
    {
        let mut solved = sk.clone();
        let follows = solved.refresh_offsets().is_ok()
            && doc.solve_sketch(&vals, &mut solved, &stored.driving_values(), Some(stored)).is_ok_and(|report| report.keeps_orientation());
        if follows {
            *sk = solved;
        }
    }
    warnings
}

/// Refreshes of a sketch's links run on this thread by [`refresh`].
#[cfg(test)]
pub(super) mod refresh_count {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<usize> = const { Cell::new(0) };
    }

    pub fn record() {
        COUNT.with(|c| c.set(c.get() + 1));
    }

    /// The count since the last call.
    pub fn take() -> usize {
        COUNT.with(|c| c.replace(0))
    }
}

/// Resolve an axis as a mirror line: the axis's projection into the sketch plane, kept linked and
/// fixed. Any axis a sketch can project is taken (`X`, `Y` or `Z`, a construction axis by name, or
/// a component's origin axis by its Browser key, #29270), where it stands in the sketch's frame. An
/// axis perpendicular to the plane projects to a point, not a line, and is refused.
pub(super) fn origin_axis_line(s: &Session, p: &Value, line: &Value, cmd: &str) -> Result<(LinkSource, Vec<solidcraft_sketch::LinkGeom>)> {
    let id = sketch_store::target(s, p, cmd)?;
    let doc = placed_candidate(s, &s.doc);
    let st = s.model.state_before(id);
    let st = state_for_sketch(s, &doc, id, &st, &[])?;
    let plane = sketch_plane(&doc, id, &st)?;
    let src = source(s, line, cmd)?;
    if !matches!(src, LinkSource::Axis { .. } | LinkSource::ConstructionAxis { .. }) {
        return Err(bad(cmd, "the mirror line must be a straight sketch curve or an axis"));
    }
    let vals = doc.evaluation_values();
    // In the sketch's frame, as every projection resolves (a sketch of a placed part).
    let frame = sketch_frame(s, &doc, id);
    let r = resolve_at(&doc, &vals, &st, &plane, LinkKind::Project, &src, frame.as_ref())?;
    if !r.geom.iter().any(|g| matches!(g, solidcraft_sketch::LinkGeom::Line(..))) {
        return Err(bad(cmd, "the axis is perpendicular to the sketch plane, so it has no line in it"));
    }
    Ok((r.source, r.geom))
}

/// A reference resolved for sketch `id` before it becomes a link: what it gives and the
/// persistent face and edge names it keeps.
pub(super) struct NewLink {
    pub resolved: solidcraft_doc::project::Resolved,
    pub face_name: Option<String>,
    pub edge_name: Option<String>,
    /// The transform from the source's frame into the sketch's it was read with.
    pub seen: solidcraft_doc::Mat,
}

/// Resolve a reference to an exact placement of another component for sketch `id`, against
/// the captured placements in `doc`.
pub(super) fn resolve_new_placed(
    s: &Session,
    doc: &Document,
    id: u64,
    kind: LinkKind,
    src: &LinkSource,
    placement: &LinkPlacement,
) -> Result<NewLink> {
    resolve_new_placed_fit(s, doc, id, kind, src, placement, true)
}

fn resolve_new_placed_fit(
    s: &Session,
    doc: &Document,
    id: u64,
    kind: LinkKind,
    src: &LinkSource,
    placement: &LinkPlacement,
    scan_fit: bool,
) -> Result<NewLink> {
    let vals =
        if sketch_plane_needs_params(doc, id) || link_source_needs_params(src) { doc.evaluation_values() } else { std::collections::BTreeMap::new() };
    let raw = s.model.state_before(id);
    let shown = placed_candidate(s, doc);
    let framed = state_for_sketch_scoped(s, &shown, id, &raw, &[], true)?;
    let plane = sketch_plane_with(&shown, &vals, id, &framed)?;
    let placed = solidcraft_doc::project::Placed { raw: &raw, component: doc.sketch_component(id) };
    let (r, relative) = solidcraft_doc::project::resolve_placed_fit(doc, &vals, placed, &plane, kind, src, placement, scan_fit)?;
    // A mesh body's face is found again by its point, not a name (#13464), as on the ordinary path.
    let named = |body: &str| raw.body(body).filter(|body| !body.body.is_mesh());
    let face_name = match (&r.source, r.face_index) {
        (LinkSource::Face { body, at }, Some(index)) => named(body).and_then(|body| body.picked_face_name(index, *at)),
        (LinkSource::Face { body, at }, None) => named(body).and_then(|body| solidcraft_doc::naming::face_name_at_body(body, *at)),
        _ => None,
    };
    let edge_name = solidcraft_doc::project::resolved_edge_name(&raw, &r);
    Ok(NewLink { resolved: r, face_name, edge_name, seen: relative })
}

/// The source edges each of `links` (of sketch `id`) is made of now, with the geometry each
/// gives the sketch, by link id: what deleting some of a link's curves leaves out by identity
/// ([`solidcraft_sketch::Link::omit_edges`]). An error says why a link is kept whole.
pub(super) fn link_pieces(
    s: &Session,
    doc: &Document,
    id: u64,
    links: &[String],
) -> std::collections::BTreeMap<String, std::result::Result<Vec<solidcraft_doc::project::EdgePieces>, String>> {
    let raw = s.model.state_before(id);
    let shown = placed_candidate(s, doc);
    let sketch = sketch_store::read(doc, id).ok();
    let named: Vec<&str> = sketch.iter().flat_map(|sk| sk.links.iter()).filter(|l| links.contains(&l.id)).flat_map(|l| l.source.bodies()).collect();
    let framed = state_for_sketch(s, &shown, id, &raw, &named).map_err(|e| e.to_string());
    let plane = framed.as_ref().map_err(Clone::clone).and_then(|framed| sketch_plane(&shown, id, framed).map_err(|e| e.to_string()));
    let placed = solidcraft_doc::project::Placed { raw: &raw, component: doc.sketch_component(id) };
    let anchor = attachment(doc, id);
    links
        .iter()
        .filter_map(|l| sketch_store::read(doc, id).ok()?.link(l).cloned())
        .map(|link| {
            let pieces = match (&framed, &plane) {
                (Ok(framed), Ok(plane)) => {
                    solidcraft_doc::project::face_link_edges(doc, placed, framed, plane, &link, anchor).map_err(|e| e.to_string())
                }
                (Err(e), _) | (_, Err(e)) => Err(e.clone()),
            };
            (link.id, pieces)
        })
        .collect()
}

/// A scratch session holding `doc` evaluated to the end of its timeline.
fn unrolled_scratch(s: &Session, mut doc: Document) -> Session {
    let mut scratch = s.scratch();
    doc.marker = None;
    scratch.set_doc(doc);
    scratch.evaluate_in_place();
    scratch
}

/// A Break or Trim cut curves of sketch `source`: a later sketch that projects, includes or
/// intersects a cut curve gets a link for each new piece too, so it keeps the whole of what the
/// cut left, as the features listing the curve do
/// ([`solidcraft_doc::Document::follow_split_curve`]). `cuts` gives each cut curve with its
/// pieces. A link that is lost or frozen is left alone.
pub(super) fn follow_split_links(s: &mut Session, source: u64, cuts: &[(String, Vec<String>)]) -> Result<()> {
    let Ok(cut_sketch) = sketch_store::read(&s.doc, source) else { return Ok(()) };
    // A stroke may cut a piece it made itself: that piece's pieces are the first curve's too.
    let mut whole: Vec<(&str, Vec<&str>)> = Vec::new();
    for (cut, pieces) in cuts {
        let pieces = pieces.iter().map(String::as_str);
        match whole.iter_mut().find(|(_, held)| held.contains(&cut.as_str())) {
            Some((_, held)) => held.extend(pieces.filter(|p| *p != cut)),
            None => whole.push((cut, pieces.collect())),
        }
    }
    // The pieces each cut curve gained, less those a later crossing of the same stroke took away.
    let gained: Vec<(&str, Vec<&str>)> = whole
        .iter()
        .filter(|(cut, _)| cut_sketch.curve_index(cut).is_some())
        .map(|(cut, pieces)| (*cut, pieces.iter().copied().filter(|p| p != cut && cut_sketch.curve_index(p).is_some()).collect::<Vec<_>>()))
        .filter(|(_, pieces)| !pieces.is_empty())
        .collect();
    let follows = |link: &Link| match &link.source {
        LinkSource::SketchCurve { sketch, curve } if *sketch == source && !link.lost && !link.frozen => gained.iter().find(|(cut, _)| cut == curve),
        _ => None,
    };
    let later: Vec<u64> = s
        .doc
        .features
        .iter()
        .map(|f| f.id)
        .filter(|&id| id != source && sketch_store::read(&s.doc, id).is_ok_and(|sk| sk.links.iter().any(|l| follows(l).is_some())))
        .collect();
    for id in later {
        // The new pieces are read from a model that holds the cut and reaches this sketch: the
        // open edit of the cut sketch rolls the session's own model back to before it.
        let whole_model = unrolled_scratch(s, (*s.doc).clone());
        let mut doc = (*s.doc).clone();
        let mut sk = sketch_store::read(&doc, id)?.clone();
        let mut chained = Vec::new();
        for link in sk.links.clone() {
            let Some((_, pieces)) = follows(&link) else { continue };
            let curves: Vec<_> = sk.link_curves(&link.id).into_iter().filter_map(|i| sk.curves.get(i)).collect();
            let construction = curves.iter().all(|c| c.construction) && !curves.is_empty();
            let held = match curves.as_slice() {
                [one] => Some(one.id.clone()),
                _ => None,
            };
            let mut made = Vec::new();
            for piece in pieces {
                let src = LinkSource::SketchCurve { sketch: source, curve: (*piece).to_string() };
                // A piece that gives this link's kind nothing here (one that misses the plane an
                // Intersect reads) adds nothing. One that fails with a link half added (the sketch
                // is at its size limit) refuses the cut.
                let held_links = sk.links.len();
                let new = match add_link(&whole_model, &doc, id, &mut sk, link.kind, src, link.placement.clone()) {
                    Ok(new) => new,
                    Err(e) if sk.links.len() > held_links => return Err(e),
                    Err(_) => continue,
                };
                // The new piece is read in the frames the cut curve's link was made in, and is
                // hidden as that link is.
                if let Some(l) = sk.links.iter_mut().find(|l| l.id == new) {
                    l.sketch_placements.clone_from(&link.sketch_placements);
                    l.hidden = link.hidden;
                }
                for i in sk.link_curves(&new) {
                    if let Some(c) = sk.curves.get_mut(i) {
                        c.construction = construction;
                        made.push(c.id.clone());
                    }
                }
            }
            if let Some(held) = held
                && !made.is_empty()
            {
                made.insert(0, held.clone());
                chained.push((held, made));
            }
        }
        sketch_store::write(&mut doc, id, sk)?;
        // A projected circle that was broken is now an arc with an id of its own: what names the
        // circle has lost it, and is left to say so rather than be given the new piece beside it.
        let whole_model = unrolled_scratch(s, doc.clone());
        chained.retain(|(held, _)| whole_model.model.state().sketch(id).is_some_and(|read| read.sketch.curve_index(held).is_some()));
        for (curve, pieces) in &chained {
            doc.follow_split_curve(id, curve, pieces);
        }
        s.set_doc(doc);
        // A later sketch may project this sketch's projection in turn.
        follow_split_links(s, id, &chained)?;
    }
    Ok(())
}

/// Add a link for `src` to sketch `id` in `doc` (not stored in the session), reading the exact
/// `placement` of another component when given. Returns the link id.
pub(super) fn add_link(
    s: &Session,
    doc: &Document,
    id: u64,
    sk: &mut Sketch,
    kind: LinkKind,
    src: LinkSource,
    placement: Option<LinkPlacement>,
) -> Result<String> {
    add_link_noting_cut(s, doc, id, sk, kind, src, placement).map(|(link, _)| link)
}

/// [`add_link`], and whether a projection continued past its face's edge stopped short of the
/// curve's end (`solidcraft_doc::project::Resolved::cut_at_edge`).
pub(super) fn add_link_noting_cut(
    s: &Session,
    doc: &Document,
    id: u64,
    sk: &mut Sketch,
    kind: LinkKind,
    src: LinkSource,
    placement: Option<LinkPlacement>,
) -> Result<(String, bool)> {
    match add_link_unless_present(s, doc, id, sk, kind, src, placement, false)? {
        Added::Link(link, cut) => Ok((link, cut)),
        Added::Present(_) => Ok((String::new(), false)),
        Added::NoTrace(e) => Err(e),
    }
}

/// What [`add_link_unless_present`] did with one reference.
enum Added {
    /// A new link, by id, and whether its projection past a face's edge was cut short.
    Link(String, bool),
    /// Nothing: everything the reference resolves to is in the sketch already, shown by these
    /// links (see [`Sketch::links_showing`]).
    Present(Vec<String>),
    /// Nothing: a plane parallel to the sketch plane (its own plane among them) has no line on
    /// it (#34442). The error is the one its resolve gives.
    NoTrace(EngineError),
}

/// Whether `sk` already carries an unmarked (pre-`scan_fit`) body or face intersect link: picking
/// that mesh again resolves with `ChainFit::Scan`, whose curves differ from the older chord fit,
/// so the duplicate check also tests the legacy fit (curve-by-curve equality still prevents false
/// positives across different bodies or placements).
fn has_legacy_mesh_intersect(sk: &Sketch) -> bool {
    sk.links.iter().any(|l| l.kind == LinkKind::Intersect && !l.scan_fit && matches!(l.source, LinkSource::Body { .. } | LinkSource::Face { .. }))
}

/// [`add_link`]. With `skip_present`, nothing is added for a reference everything of which is
/// linked into the sketch already ([`Added::Present`]), nor for a plane with no line on the
/// sketch plane ([`Added::NoTrace`]).
fn add_link_unless_present(
    s: &Session,
    doc: &Document,
    id: u64,
    sk: &mut Sketch,
    kind: LinkKind,
    src: LinkSource,
    placement: Option<LinkPlacement>,
    skip_present: bool,
) -> Result<Added> {
    if let Some(placement) = placement {
        let new = resolve_new_placed(s, doc, id, kind, &src, &placement)?;
        let r = new.resolved;
        let present = match kind {
            LinkKind::Intersect => sk.link_geometry_or_points_present(&r.geom, &r.source, Some(placement.source.as_slice())),
            _ => sk.link_geometry_present(&r.geom),
        };
        if skip_present && r.wires.is_empty() {
            if present {
                return Ok(Added::Present(sk.links_showing(&r.geom, kind)));
            }
            if kind == LinkKind::Intersect
                && r.scan_fit
                && has_legacy_mesh_intersect(sk)
                && let Ok(old) = resolve_new_placed_fit(s, doc, id, kind, &src, &placement, false)
                && sk.link_geometry_or_points_present(&old.resolved.geom, &old.resolved.source, Some(placement.source.as_slice()))
            {
                return Ok(Added::Present(sk.links_showing(&old.resolved.geom, kind)));
            }
        }
        let link = sk.add_link_with_wires(kind, r.source, &r.geom, &r.wires)?;
        sk.set_link_curve_edges(&link, &r.geom, &r.edge_names);
        sk.set_link_wire_curves(&link, &r.exact)?;
        if let Some(l) = sk.links.iter_mut().find(|l| l.id == link) {
            l.face_name = new.face_name;
            l.numbered_piece = new.edge_name.as_deref().is_some_and(solidcraft_doc::project::names_numbered_piece);
            l.edge_name = new.edge_name;
            l.placement = Some(LinkPlacement { seen: Some(new.seen), ..placement });
            l.scan_fit = r.scan_fit;
            l.closed_control_spline = r.closed_control_spline;
        }
        return Ok(Added::Link(link, r.cut_at_edge));
    }
    let captured = doc;
    let doc = placed_candidate(s, doc);
    let vals = if sketch_plane_needs_params(&doc, id) || link_source_needs_params(&src) {
        doc.evaluation_values()
    } else {
        std::collections::BTreeMap::new()
    };
    let st = s.model.state_before(id);
    // The model as the sketch's component sees it.
    let st = state_for_sketch_scoped(s, &doc, id, &st, &src.bodies(), link_source_bodies_only(&src))?;
    let src = match src {
        LinkSource::Edge { body, at } if body.is_empty() => LinkSource::Edge { body: edge_owner(&st, at)?, at },
        src => src,
    };
    let plane = sketch_plane_with(&doc, &vals, id, &st)?;
    let frame = sketch_frame(s, &doc, id);
    let r = match resolve_at(&doc, &vals, &st, &plane, kind, &src, frame.as_ref()) {
        Ok(r) => r,
        Err(solidcraft_doc::DocError::Kernel(solidcraft_kernel::KernelError::Stopped(_))) if matches!(src, LinkSource::Spun { .. }) => {
            return Err(EngineError::Cancelled("sketch.spun_profile".into()));
        }
        Err(e) if skip_present && solidcraft_doc::project::plane_has_no_trace(&doc, &vals, &st, &plane, &src, frame.as_ref()) => {
            return Ok(Added::NoTrace(e.into()));
        }
        Err(e) => return Err(e.into()),
    };
    let present = match kind {
        LinkKind::Intersect => sk.link_geometry_or_points_present(&r.geom, &r.source, None),
        _ => sk.link_geometry_present(&r.geom),
    };
    if skip_present && r.wires.is_empty() {
        if present {
            return Ok(Added::Present(sk.links_showing(&r.geom, kind)));
        }
        if kind == LinkKind::Intersect
            && r.scan_fit
            && has_legacy_mesh_intersect(sk)
            && let Ok(old) = solidcraft_doc::project::resolve_at_fit(&doc, &vals, &st, &plane, kind, &src, frame.as_ref(), false)
            && sk.link_geometry_or_points_present(&old.geom, &old.source, None)
        {
            return Ok(Added::Present(sk.links_showing(&old.geom, kind)));
        }
    }
    // A mesh body is one face whose name says nothing of the flat patch picked: the link keeps
    // the point instead (#13464), as an edge of a mesh body keeps no name.
    let name = if let LinkSource::Face { body, at } = &r.source {
        st.body(body).filter(|body| !body.body.is_mesh()).and_then(|body| {
            if let Some(index) = r.face_index { body.picked_face_name(index, *at) } else { solidcraft_doc::naming::face_name_at_body(body, *at) }
        })
    } else {
        None
    };
    // The link is the face, edge or vertex that was picked, not whichever is nearest the picked point later.
    let curve_face = curve_face_name(s, captured, &doc, &st, id, &r);
    let sides = side_names(s, captured, &doc, &st, id, &r);
    let edge_name = solidcraft_doc::project::resolved_edge_name(&st, &r);
    let vertex_name = solidcraft_doc::project::resolved_vertex_name(&st, &r);
    let sketch_placements = match frame {
        Some((author, frame)) => solidcraft_doc::project::capture_link_sketch_placements(&doc, author, &frame, &r.source)?,
        None => Vec::new(),
    };
    let cut_at_edge = r.cut_at_edge;
    let read_planes = edge_name.as_ref().and_then(|_| solidcraft_doc::project::unturned_planes(&doc, Some(id)));
    let numbered_piece = edge_name.as_deref().is_some_and(solidcraft_doc::project::names_numbered_piece);
    let link = sk.add_link_with_wires(kind, r.source, &r.geom, &r.wires)?;
    // A face's curves keep the names of the edges they stand for, which find them again when
    // the face is read in another order (#18711).
    sk.set_link_curve_edges(&link, &r.geom, &r.edge_names);
    // The wires' exact curves, as a refresh of the link gives them (an included edge's record
    // curve): a link made now is the one its sketch would resolve.
    sk.set_link_wire_curves(&link, &r.exact)?;
    if let Some(l) = sk.links.iter_mut().find(|l| l.id == link) {
        l.face_name = name;
        l.keep_face(curve_face);
        l.keep_sides(sides);
        l.edge_name = edge_name;
        l.vertex_name = vertex_name;
        l.sketch_placements = sketch_placements;
        l.scan_fit = r.scan_fit;
        l.closed_control_spline = r.closed_control_spline;
        l.read_planes = read_planes;
        l.numbered_piece = numbered_piece;
    }
    Ok(Added::Link(link, cut_at_edge))
}

/// The frame sketch `id` is built in, where the design has it.
pub(in crate::cmd) fn built_frame(doc: &Document, id: u64) -> Option<solidcraft_doc::Mat> {
    let comp = doc.sketch_component(id);
    match attachment(doc, id) {
        Some(anchor) => anchor.author_frame(doc, comp).ok(),
        None => Some(doc.component_transform(comp)),
    }
}

/// The frames sketch `id` is built in and drawn in. None when no body can be shown elsewhere beside it
/// than the design has it: no move is pending, and the two are one.
fn built_and_drawn(s: &Session, doc: &Document, placed: &Document, id: u64) -> Option<(solidcraft_doc::Mat, solidcraft_doc::Mat)> {
    let built = built_frame(doc, id)?;
    let (_, drawn) = sketch_frame(s, placed, id)?;
    (!s.pending_moves.is_empty() || !super::sketch::face::same_place(&built, &drawn)).then_some((built, drawn))
}

/// Whether body `body` is shown elsewhere beside sketch `id` than the design has it: a part moved
/// and not captured yet, or a sketch drawn in a placement that is not its component's first. `doc`
/// is the design and `placed` the design as it is shown ([`placed_candidate`]). The sketch is drawn
/// on what is shown and built on what the design has.
fn shown_apart(s: &Session, doc: &Document, placed: &Document, id: u64, body: &str) -> bool {
    let raw = s.model.state_before(id);
    let comp = doc.sketch_component(id);
    let anchor = attachment(doc, id);
    let beside = |doc: &Document, frame: &solidcraft_doc::Mat| {
        let inverse = solidcraft_doc::mat_inverse(frame)?;
        let Some(own) = raw.body(body) else {
            // A further placement of a body, by its name in the world, where evaluation places it.
            let names = solidcraft_doc::WorldNames::new(doc, &raw);
            let owners = doc.model_body_components(&raw);
            return doc.placements_as_designed().into_iter().find_map(|(component, path, at)| {
                let mut inside = raw.bodies.iter().zip(&owners).filter(|(_, owner)| **owner == component).map(|(b, _)| b);
                let own = inside.find(|b| names.name(&b.name, component, &path) == body)?;
                let at = doc.model_body_offset(own).map_or(at, |offset| solidcraft_doc::mat_mul(&at, offset));
                Some(solidcraft_doc::mat_mul(&inverse, &at))
            });
        };
        match anchor {
            Some(anchor) if doc.anchored_body(&raw, &anchor.target).is_some_and(|on| on.name == own.name) => {
                anchor.source_to_author(doc, comp, own).ok()
            }
            _ => Some(solidcraft_doc::body_frame_in(doc, comp, frame, &inverse, &[], own)),
        }
    };
    let Some((built, drawn)) = built_and_drawn(s, doc, placed, id) else { return false };
    beside(doc, &built).zip(beside(placed, &drawn)).is_some_and(|(built, drawn)| !super::sketch::face::same_place(&built, &drawn))
}

/// The name of the face a curve made on one face lies on, for its link to keep
/// ([`solidcraft_doc::project::resolved_curve_face_name`]). None on a body that is not where the
/// design has it ([`shown_apart`]): by the name the curve would be made again there, away from where
/// it was drawn. It goes by its point then, and gets the name when the sketch is edited with the
/// body where the design has it.
fn curve_face_name(
    s: &Session,
    doc: &Document,
    placed: &Document,
    st: &solidcraft_doc::ModelState,
    id: u64,
    r: &solidcraft_doc::project::Resolved,
) -> Option<String> {
    let (body, _) = r.source.on_one_face()?;
    if shown_apart(s, doc, placed, id, body) { None } else { solidcraft_doc::project::resolved_curve_face_name(placed, st, r) }
}

/// [`curve_face_name`] for the faces of the two sides of an intersection curve, each by the body it
/// is on ([`solidcraft_doc::project::resolved_side_names`]).
fn side_names(
    s: &Session,
    doc: &Document,
    placed: &Document,
    st: &solidcraft_doc::ModelState,
    id: u64,
    r: &solidcraft_doc::project::Resolved,
) -> [Option<String>; 2] {
    let mut names = solidcraft_doc::project::resolved_side_names(placed, st, r);
    for (name, side) in names.iter_mut().zip(r.source.sides().into_iter().flatten()) {
        if name.is_some() && side_body(side).is_some_and(|body| shown_apart(s, doc, placed, id, body)) {
            *name = None;
        }
    }
    names
}

/// The body of a side of an intersection curve that is a face.
fn side_body(side: &LinkSource) -> Option<&str> {
    if let LinkSource::Face { body, .. } = side { Some(body) } else { None }
}

/// The bodies with a face that `source` is made on, and that its link can keep by name: of a curve
/// on one face, or of the two sides of an intersection curve.
fn bodies_by_face(source: &LinkSource) -> Vec<&str> {
    let sides = source.sides().into_iter().flatten().filter_map(side_body);
    source.on_one_face().map(|(body, _)| body).into_iter().chain(sides).collect()
}

/// After a refresh read the sides of intersection curve `l` where they are shown: a side on a body of
/// `apart`, not where the design has it, keeps the face and the point it had in `was`, and gets no name
/// when it had none. One that `was` has without its body goes on so: the one found now need not be the
/// one the design finds there.
fn put_sides_back(l: &mut solidcraft_sketch::Link, was: &solidcraft_sketch::Link, apart: &std::collections::BTreeSet<String>) {
    let named = was.kept_sides().map(|name| name.is_some());
    let (Some(before), Some(now)) = (was.source.sides(), l.source.sides_mut()) else { return };
    let faces = [(&was.side_faces.a, &mut l.side_faces.a), (&was.side_faces.b, &mut l.side_faces.b)];
    for (((before, now), (had, face)), named) in before.into_iter().zip(now).zip(faces).zip(named) {
        let Some(body) = side_body(before).filter(|body| apart.contains(*body)) else { continue };
        if named || body.is_empty() {
            now.clone_from(before);
        }
        *face = if named { had.clone() } else { None };
    }
}

/// Make the curves of `link` construction geometry: references to draw against, left out of
/// profiles (#13142). They stay linked; a link rebuilt because its shape changed comes back as
/// normal geometry, as curves switched to construction by hand do.
fn mark_construction(sk: &mut Sketch, link: &str) {
    for c in sk.link_curves(link) {
        if let Some(curve) = sk.curves.get_mut(c) {
            curve.construction = true;
        }
    }
}

/// [`mark_construction`] for `link` in sketch `id`, as the session's preference asks of the face
/// edges a new sketch projects (#13142).
pub(super) fn construct_link(s: &mut Session, id: u64, link: &str) -> Result<()> {
    sketch_store::update(s, id, |_, _, sk| {
        mark_construction(sk, link);
        Ok(())
    })
}

/// A command's reply as JSON: they build their replies from the types their output schemas
/// describe, so the two can't drift apart.
fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The ids of the curves and of the points that link `link` made.
fn link_parts(sk: &Sketch, link: &str) -> (Vec<String>, Vec<String>) {
    let curves: Vec<String> = sk.link_curves(link).iter().filter_map(|c| sk.curves.get(*c).map(|c| c.id.clone())).collect();
    let points: Vec<String> = sk.link_points(link).iter().filter_map(|p| sk.points.get(*p).map(|p| p.id.clone())).collect();
    (curves, points)
}

fn run_links(s: &mut Session, p: &Value, cmd: &str, kind: LinkKind, projection_link: bool) -> Result<Value> {
    let strict = match p.get("strict_occurrence_references") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad(cmd, "`strict_occurrence_references` must be a boolean")),
    };
    let refs: Vec<Value> = match p.get("refs").or_else(|| p.get("ref")) {
        Some(Value::Array(a)) => a.iter().take(MAX_REFS).cloned().collect(),
        Some(v) => vec![v.clone()],
        None => return Err(bad(cmd, "`refs` must list what to project")),
    };
    if refs.is_empty() {
        return Err(bad(cmd, "`refs` is empty"));
    }
    // A longer list is read only so far: the reply says so.
    let listed = p.get("refs").or_else(|| p.get("ref")).and_then(Value::as_array).map_or(0, Vec::len);
    let warning = (listed > MAX_REFS).then(|| format!("only the first {MAX_REFS} of {listed} references were read (ignored: {})", listed - MAX_REFS));
    let construction = match p.get("construction") {
        None => s.project_construction,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad(cmd, "`construction` must be a boolean")),
    };
    // `sketch` names the sketch (an annotation plane's too, RFC 0025); else the one being edited.
    let id = sketch_store::target(s, p, cmd)?;
    let (out, present, projects_to_nothing) = sketch_store::update(s, id, |s, doc, sk| {
        let picks: Vec<(LinkSource, Option<LinkPlacement>)> =
            refs.iter().map(|v| pick(s, doc, id, sk, v, cmd, strict, PickedIn::Component)).collect::<Result<_>>()?;
        refresh(s, doc, id, sk);
        let mut out = Vec::new();
        // Projecting what the sketch already shows (the border of the face it is on, an edge
        // projected before), or intersecting what was intersected before, would lay a second copy
        // over the first: those references are skipped.
        let mut present = Vec::new();
        // The same, each with the references that already show it, for the refusal (#34593).
        let mut shown = Vec::new();
        // A plane parallel to the sketch plane (the sketch's own plane, picked with the faces to
        // project) has no line on it: left out of a selection with others, refused alone (#34442).
        let mut no_trace = Vec::new();
        for (src, placement) in picks {
            let what = src.describe();
            // As the user names it: a construction plane by its name, not its id.
            let named = src.describe_with(&|f| doc.feature_label(f));
            match add_link_unless_present(s, doc, id, sk, kind, src, placement, matches!(kind, LinkKind::Project | LinkKind::Intersect)) {
                Ok(Added::Link(l, _)) => {
                    let (curves, points) = link_parts(sk, &l);
                    if construction {
                        mark_construction(sk, &l);
                    }
                    let mut result = ProjectedLink { link: Some(l.clone()), curves, points };
                    if !projection_link {
                        result.link = None;
                        sk.break_link(&l)?;
                    }
                    out.push(result);
                }
                Ok(Added::Present(links)) => {
                    shown.push(shown_as(sk, &what, &links));
                    present.push(what);
                }
                Ok(Added::NoTrace(e)) => no_trace.push((what, named, e.to_string())),
                Err(e) => return Err(bad(cmd, format!("{what}: {e}"))),
            }
        }
        // Nothing new: the sketch is kept as it was.
        if out.is_empty()
            && present.is_empty()
            && let Some((what, _, e)) = no_trace.first()
        {
            return Err(bad(cmd, format!("{what}: {e}")));
        }
        if out.is_empty() {
            let verb = if kind == LinkKind::Intersect { "intersected" } else { "projected" };
            return Err(bad(cmd, format!("already {verb} into this sketch: {}", shown.join(", "))));
        }
        Ok((out, present, no_trace.into_iter().map(|(_, named, _)| named).collect::<Vec<String>>()))
    })?;
    reply(cmd, ProjectResult { links: out, already_projected: present, projects_to_nothing, warning, created: None, param_warnings: Vec::new() })
}

/// `what`, a reference refused as already in `sk`, with the links that show it there, so the
/// user finds the outline in the sketch and sees no fault (#34593): "face of Body1 (in this sketch
/// as projected reference j1 from face of Body1)". `what` alone when no link's curves show it.
fn shown_as(sk: &Sketch, what: &str, links: &[String]) -> String {
    let named: Vec<String> = links
        .iter()
        .filter_map(|id| sk.link(id))
        .map(|l| {
            let kind = match l.kind {
                LinkKind::Project => "projected",
                LinkKind::Include => "included",
                LinkKind::Intersect => "intersected",
                LinkKind::Text => "text",
            };
            format!("{kind} reference {} from {}", l.id, l.source.describe())
        })
        .collect();
    if named.is_empty() {
        return what.to_string();
    }
    format!("{what} (in this sketch as {})", named.join(" and "))
}

fn project_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let projection_link = match p.get("projection_link") {
        None => true,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad("sketch.project", "`projection_link` must be a boolean")),
    };
    run_links(s, p, "sketch.project", LinkKind::Project, projection_link)
}

fn intersect_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let projection_link = match p.get("projection_link") {
        None => true,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad("sketch.intersect", "`projection_link` must be a boolean")),
    };
    run_links(s, p, "sketch.intersect", LinkKind::Intersect, projection_link)
}

fn include_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    run_links(s, p, "sketch.include_3d", LinkKind::Include, true)
}

/// A constraint's operands may be model geometry (#6348): an `{edge: [x,y,z], body?}` or
/// `{vertex: [x,y,z], body?}` under one of `keys` is projected into the sketch first, as
/// Project does, and stands for the projected curve (or point) in the parameters returned.
/// Any body's edges work, a mirrored or patterned copy's too; the link keeps the edge's
/// persistent name, so the constraint follows the edge through rebuilds. An edge's middle,
/// `{midpoint: {edge: [x,y,z], body?}}`, projects the edge and becomes `{midpoint: <its curve>}`,
/// the middle of the projected line (#17920).
pub(super) fn project_operands(s: &mut Session, p: &Value, cmd: &str, keys: &[&str]) -> Result<Value> {
    project_operands_with(s, p, cmd, keys, LinkKind::Project)
}

/// A model edge or another sketch's curve picked against 3D geometry keeps its 3D position, as
/// in Include 3D Geometry. Vertex and external sketch point picks use the sketch's existing linked
/// vertex/point projection (#30282).
pub(super) fn project_3d_coincident_operands(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    project_operands_with(s, p, cmd, &["a", "b"], LinkKind::Include)
}

fn middle_of(v: &Value) -> Option<Value> {
    v.get("midpoint").filter(|m| (m.get("edge").is_some() || m.get("curve").is_some()) && model_ref(m)).cloned()
}

fn project_operands_with(s: &mut Session, p: &Value, cmd: &str, keys: &[&str], edge_kind: LinkKind) -> Result<Value> {
    if !keys.iter().any(|k| p.get(*k).is_some_and(|v| model_ref(v) || middle_of(v).is_some())) {
        return Ok(p.clone());
    }
    if s.sheet_sketching() {
        return Err(bad(cmd, "not supported yet: model projection in a sheet sketch; use exact sheet-local geometry"));
    }
    let id = sketch_store::target(s, p, cmd)?;
    let mut doc = (*s.doc).clone();
    let mut sk = sketch_store::read(&doc, id)?.clone();
    refresh(s, &doc, id, &mut sk);
    let mut out = p.clone();
    for key in keys {
        let Some(v) = p.get(*key) else { continue };
        if let Some(m) = middle_of(v) {
            out[*key] = json!({"midpoint": project_ref(s, &doc, id, &mut sk, &m, cmd, LinkKind::Project)?});
        } else if model_ref(v) {
            let kind = if v.get("edge").is_some() || (v.get("sketch").is_some() && v.get("curve").is_some()) { edge_kind } else { LinkKind::Project };
            out[*key] = json!(project_ref(s, &doc, id, &mut sk, v, cmd, kind)?);
        }
    }
    sketch_store::write(&mut doc, id, sk)?;
    s.set_doc(doc);
    Ok(out)
}

/// A model's or other sketch's reference among a command's operands (#6348, #25898): an
/// `{edge: [x,y,z], body?}`, `{vertex: [x,y,z], body?}`, another sketch's `{sketch, curve}` or
/// `{sketch, point}`, an origin axis `{axis: X|Y|Z}`, or an origin or construction plane
/// `{plane: name or id}`, which stands for the line where it cuts the sketch (#7705).
pub(crate) fn model_ref(v: &Value) -> bool {
    // Either case, as `source` takes it.
    v.get("edge").is_some()
        || v.get("vertex").is_some()
        || (v.get("sketch").is_some() && (v.get("curve").is_some() || v.get("point").is_some()))
        || v.get("axis").and_then(Value::as_str).is_some_and(|a| matches!(a, "X" | "Y" | "Z"))
        || v.get("plane").is_some_and(Value::is_string)
}

/// What takes a point picked in the world into the frame sketch `id` reads the model in: the
/// frame its links resolve in ([`sketch_frame`]: a face sketch's captured author placement, else
/// its component's, placed as the world shows it). `frames` takes `sketch.project`'s picks out of
/// the world (`K::Here`); a model vertex or edge snapped to while drawing, or given as a
/// constraint's or a dimension's operand, is picked in the world too, and those commands are not
/// in its table. `None` when nothing is placed.
fn world_to_sketch(s: &Session, doc: &Document, id: u64) -> Option<solidcraft_doc::Mat> {
    if !crate::frames::placed(s) {
        return None;
    }
    let (_, frame) = sketch_frame(s, &placed_candidate(s, doc), id)?;
    solidcraft_doc::mat_inverse(&frame)
}

/// Link a model reference and return its included wire, projected curve, or projected point.
pub(super) fn project_ref(s: &Session, doc: &Document, id: u64, sk: &mut Sketch, v: &Value, cmd: &str, kind: LinkKind) -> Result<String> {
    // The edge or vertex is picked in the world: into the sketch's frame first ([`world_to_sketch`]).
    let mut framed = v.clone();
    if let (Some(m), Some(o)) = (world_to_sketch(s, doc, id), framed.as_object_mut()) {
        for key in ["edge", "vertex"] {
            if let Some(p) = v.get(key).and_then(vec3) {
                let q = solidcraft_doc::apply_point(&m, p);
                o.insert(key.into(), json!([q.x, q.y, q.z]));
            }
        }
    }
    let v = &framed;
    // An edge of another component's copy follows that copy, as Project does.
    let (src, placement) = pick(s, doc, id, sk, v, cmd, false, PickedIn::Sketch)?;
    let what = src.describe();
    let wants_curve = ["edge", "axis", "curve", "plane"].iter().any(|key| v.get(*key).is_some());
    let link = if kind == LinkKind::Include
        && let Some(existing) = sk.links.iter().find(|l| {
            l.kind == LinkKind::Include
                && !l.frozen
                && !l.lost
                && l.source == src
                && l.placement.as_ref().map(|p| p.source.as_slice()) == placement.as_ref().map(|p| p.source.as_slice())
                && (!sk.link_wires(&l.id).is_empty() || (wants_curve && !sk.link_curves(&l.id).is_empty()) || !sk.link_points(&l.id).is_empty())
        }) {
        existing.id.clone()
    } else {
        add_link(s, doc, id, sk, kind, src, placement).map_err(|e| bad(cmd, format!("{what}: {e}")))?
    };
    if kind == LinkKind::Include
        && let Some(wire) = sk.link_wires(&link).first().and_then(|wire| sk.wires.get(*wire))
    {
        return Ok(wire.id.clone());
    }
    // An edge, another sketch's curve, a plane or an axis stands for its curve (a point when it is
    // seen end on), a vertex or another sketch's point for its point.
    let curve = if wants_curve { sk.link_curves(&link).first().and_then(|c| sk.curves.get(*c)).map(|c| c.id.clone()) } else { None };
    curve
        .or_else(|| sk.link_points(&link).first().and_then(|q| sk.points.get(*q)).map(|q| q.id.clone()))
        .ok_or_else(|| bad(cmd, format!("{what} projects to nothing on this sketch")))
}

/// Most model references one call may project into a sketch: each one is a link and a resolve,
/// so the count is capped before any of them is projected.
pub(crate) const MAX_PROJECTED_ENTITIES: usize = 1_000;

/// An external point reference among a command's point operands: `{vertex: [x,y,z], body?}` or
/// another sketch's `{sketch, point}`.
pub(crate) fn model_point_ref(v: &Value) -> bool {
    v.get("vertex").is_some() || (v.get("sketch").is_some() && v.get("point").is_some())
}

/// Project any external references matching `matches` inside array parameter `key` into the sketch
/// first, replacing each with the projected curve or point id (or `{midpoint: <curve>}` for an
/// edge midpoint).
pub(super) fn project_operand_array(s: &mut Session, p: &Value, cmd: &str, key: &str, points_only: bool) -> Result<Value> {
    let Some(Value::Array(entities)) = p.get(key) else { return Ok(p.clone()) };
    // A long list is refused before anything is projected, so it costs nothing.
    if entities.len() > MAX_PROJECTED_ENTITIES {
        return Err(bad(cmd, format!("`{key}` may list at most {MAX_PROJECTED_ENTITIES} entities")));
    }
    let is_ref = |v: &Value| if points_only { model_point_ref(v) } else { model_ref(v) };
    if !entities.iter().any(|v| is_ref(v) || middle_of(v).is_some()) {
        return Ok(p.clone());
    }
    if s.sheet_sketching() {
        return Err(bad(cmd, "not supported yet: model projection in a sheet sketch; use exact sheet-local geometry"));
    }
    let id = sketch_store::target(s, p, cmd)?;
    let mut doc = (*s.doc).clone();
    let mut sk = sketch_store::read(&doc, id)?.clone();
    refresh(s, &doc, id, &mut sk);
    let mut out = entities.clone();
    for entity in out.iter_mut().take(MAX_PROJECTED_ENTITIES) {
        if let Some(m) = middle_of(entity) {
            *entity = json!({"midpoint": project_ref(s, &doc, id, &mut sk, &m, cmd, LinkKind::Project)?});
        } else if is_ref(entity) {
            *entity = json!(project_ref(s, &doc, id, &mut sk, entity, cmd, LinkKind::Project)?);
        }
    }
    let mut params = p.clone();
    if let Some(o) = params.as_object_mut() {
        o.insert(key.into(), Value::Array(out));
    }
    sketch_store::write(&mut doc, id, sk)?;
    s.set_doc(doc);
    Ok(params)
}

/// What the `entities` of a `sketch.dimension` stand for in `sketch`, with nothing changed: that
/// sketch holding the projections the command would add for the model references among them, and
/// each entity's id there (the same ids the command gives them). `None` when one cannot be
/// projected.
pub fn dimension_operands(s: &Session, sketch: u64, entities: &[Value]) -> Option<(Sketch, Vec<String>)> {
    let mut sk = sketch_store::read(&s.doc, sketch).ok()?.clone();
    if entities.iter().any(model_ref) {
        refresh(s, &s.doc, sketch, &mut sk);
    }
    let ids = entities
        .iter()
        .take(MAX_PROJECTED_ENTITIES)
        .map(|v| match v.as_str() {
            Some(id) => Some(id.to_string()),
            None if model_ref(v) => project_ref(s, &s.doc, sketch, &mut sk, v, "sketch.dimension", LinkKind::Project).ok(),
            None => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some((sk, ids))
}

/// A dimension's entities may be model geometry (#7912): an `{edge: [x,y,z], body?}` or
/// `{vertex: [x,y,z], body?}` among them is projected into the sketch first, as Project does,
/// and stands for the projected curve (or point) in the entities returned.
pub(super) fn project_entities(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    project_operand_array(s, p, cmd, "entities", false)
}

/// Add one link from `src` to the active sketch and report it.
pub(super) fn one_link(s: &mut Session, cmd: &str, kind: LinkKind, src: LinkSource) -> Result<LinkMade> {
    let id = sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()))?;
    check_link_source(s, id, &src, cmd)?;
    let src = own_part_source(s, src);
    sketch_store::update(s, id, |s, doc, sk| {
        refresh(s, doc, id, sk);
        let what = src.describe();
        let link = add_link(s, doc, id, sk, kind, src, None).map_err(|e| match e {
            EngineError::Cancelled(_) => e,
            _ => bad(cmd, format!("{what}: {e}")),
        })?;
        Ok(link_made(sk, link))
    })
}

/// What `link` made in `sk`, for a reply.
fn link_made(sk: &Sketch, link: String) -> LinkMade {
    let (curves, points) = link_parts(sk, &link);
    let wires = sk.link_wires(&link).iter().filter_map(|w| sk.wires.get(*w).map(|w| w.id.clone())).collect();
    LinkMade { link, curves, points, wires }
}

/// Change link `link` of the active sketch, a link that makes only 3D curves and whose source
/// `is_kind` accepts, to read `src` instead, and report it: one undo step, the link and its 3D
/// curves keep their ids (constraints and features naming them stay), as Edit Text keeps a text's.
/// `check` reads `src` in the model it is resolved against first, beside the source the link has
/// (from which it may carry over what `src` leaves out); its refusal refuses the change, and its
/// answer comes back with the link.
///
/// A source sketch the link already read is read where it was captured, as the link's refresh
/// reads it: an edit of the distance alone must not re-pin it to where its component stands now,
/// nor resolve it there. The 3D curves the change no longer makes go with their 3D constraints,
/// as deleting them would.
pub(super) fn relink<T>(
    s: &mut Session,
    cmd: &str,
    link: &str,
    src: LinkSource,
    is_kind: impl Fn(&LinkSource) -> bool,
    check: impl FnOnce(&solidcraft_doc::ModelState, &LinkSource, &mut LinkSource) -> std::result::Result<T, solidcraft_doc::DocError>,
) -> Result<(LinkMade, T)> {
    let id = sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()))?;
    let mut src = own_part_source(s, src);
    sketch_store::update(s, id, |s, doc, sk| {
        refresh(s, doc, id, sk);
        let old = match sk.link(link) {
            Some(l) if is_kind(&l.source) => l.clone(),
            Some(l) => return Err(bad(cmd, format!("`{link}` is {}, not what this command makes", l.source.describe()))),
            None => return Err(bad(cmd, format!("the sketch being edited has no link `{link}`"))),
        };
        let what = src.describe();
        // As `refresh`: captured frames are read against the design as committed, the rest where
        // the viewport shows it.
        let captured = doc;
        let doc = placed_candidate(s, doc);
        let (vals, _) = doc.param_values();
        let st = s.model.state_before(id);
        let st = state_for_sketch(s, &doc, id, &st, &src.bodies())?;
        let plane = sketch_plane(&doc, id, &st)?;
        let frame = sketch_frame(s, &doc, id);
        // The new source's captured sketch frames, as a new link gets them (none when it reads no
        // sketch of another component); one it already read keeps its own, and ones it no longer
        // reads go.
        let sketch_placements: Vec<solidcraft_sketch::SketchPlacement> = match &frame {
            Some((author, frame)) => solidcraft_doc::project::capture_link_sketch_placements(&doc, *author, frame, &src)
                .map_err(|e| bad(cmd, format!("{what}: {e}")))?
                .into_iter()
                .map(|fresh| old.sketch_placements.iter().find(|kept| kept.sketch == fresh.sketch).cloned().unwrap_or(fresh))
                .collect(),
            None => Vec::new(),
        };
        let reading = solidcraft_sketch::Link { source: src.clone(), sketch_placements: sketch_placements.clone(), ..old.clone() };
        let st = solidcraft_doc::project::state_for_link(captured, &st, &reading, frame.as_ref()).map_err(|e| bad(cmd, format!("{what}: {e}")))?;
        let checked = check(&st, &old.source, &mut src).map_err(|e| bad(cmd, e.to_string()))?;
        let r = resolve_at(&doc, &vals, &st, &plane, old.kind, &src, frame.as_ref()).map_err(|e| bad(cmd, format!("{what}: {e}")))?;
        if !r.geom.is_empty() {
            return Err(bad(cmd, format!("{what} makes sketch curves, which this change does not keep")));
        }
        let before: Vec<String> = sk.link_wires(link).iter().filter_map(|w| sk.wires.get(*w).map(|w| w.id.clone())).collect();
        let curve_face = curve_face_name(s, captured, &doc, &st, id, &r);
        let sides = side_names(s, captured, &doc, &st, id, &r);
        sk.set_link_source(link, r.source);
        if let Some(l) = sk.links.iter_mut().find(|l| l.id == link) {
            // The face picked now, not the one the curve was on.
            l.keep_face(curve_face);
            l.keep_sides(sides);
            l.sketch_placements = sketch_placements;
        }
        sk.set_link_lost(link, false);
        sk.set_link_wires(link, &r.wires)?;
        sk.set_link_wire_curves(link, &r.exact)?;
        let wires: Vec<String> = sk.link_wires(link).iter().filter_map(|w| sk.wires.get(*w).map(|w| w.id.clone())).collect();
        // Fewer pieces than before (a hole the old curve crossed is now missed): the 3D
        // constraints on the pieces that went would name curves the sketch no longer has.
        for gone in before.iter().filter(|w| !wires.contains(w)) {
            sk.drop_wire_constraints_on(gone);
        }
        let (curves, points) = link_parts(sk, link);
        Ok((LinkMade { link: link.to_string(), curves, points, wires }, checked))
    })
}

/// Whether `e`, a Project to Surface link's refusal, says the curve misses the face: the
/// projection found no curve on it (SMLib's empty answer, `curves_error`'s `Empty` in
/// kernel-solidcore), or every piece it found lies behind the side the projection meets first
/// (the link's "projects to nothing"). A link's refusal comes as words, so the words are
/// read; any other refusal is not a miss.
fn misses_the_face(e: &EngineError) -> bool {
    const MISSES: [&str; 2] = ["no curve on the face", "projects to nothing on this sketch plane"];
    let said = e.to_string();
    MISSES.iter().any(|m| said.contains(m))
}

/// The faces `sketch.project_to_surface` projects onto, each its body (empty: any body the point is
/// on) and a point on it: `face`, on `body`, then the `faces`, each `{face, body?}` (#41886). The
/// same face given twice in the same words counts once.
fn target_faces(p: &Value, cmd: &str) -> Result<Vec<(String, Vec3)>> {
    const FACES: &str = "`faces` must list 1…100 faces, each {face: [x,y,z], body?}";
    let mut faces = Vec::new();
    let more = p.get("faces").filter(|v| !v.is_null());
    if more.is_none() || p.get("face").is_some() {
        let at = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "`face` must be a point [x,y,z] on the target face"))?;
        faces.push((str_(p, "body").unwrap_or("").to_string(), at));
    }
    if let Some(more) = more {
        let list = more.as_array().filter(|list| (1..=MAX_TARGET_FACES).contains(&list.len())).ok_or_else(|| bad(cmd, FACES))?;
        for v in list {
            let Ok(RefForm::Face { body, at }) = ref_form(v) else { return Err(bad(cmd, FACES)) };
            if !faces.contains(&(body.clone(), at)) {
                faces.push((body, at));
            }
        }
    }
    Ok(faces)
}

fn project_to_surface(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.project_to_surface";
    let faces = target_faces(p, cmd)?;
    let direction = match p.get("direction") {
        None => SurfaceDirection::Sketch,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("sketch") => SurfaceDirection::Sketch,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("curve") => SurfaceDirection::Curve,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("face_normal") => SurfaceDirection::FaceNormal,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("x") => SurfaceDirection::X,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("y") => SurfaceDirection::Y,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("z") => SurfaceDirection::Z,
        Some(_) => return Err(bad(cmd, "`direction` must be sketch, curve, face_normal, x, y or z")),
    };
    let past_edge = match p.get("past_edge") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`past_edge` must be true or false")),
    };
    let list = p.get("curves").and_then(Value::as_array).cloned().ok_or_else(|| bad(cmd, "`curves` must list {sketch, curve}"))?;
    if list.is_empty() || list.len() > 500 {
        return Err(bad(cmd, "`curves` must list 1…500 curves"));
    }
    let mut sources = Vec::with_capacity(list.len());
    for v in list {
        let LinkSource::SketchCurve { sketch, curve } = source(s, &v, cmd)? else {
            return Err(bad(cmd, "each entry must be {sketch, curve}"));
        };
        // A curve that is not there is a bad request, not a miss: refused before anything is
        // projected, so it can't be listed as missing the face beside curves that land. A curve
        // of the sketch's plane or a 3D curve of the sketch (a wire) is there.
        let from = sketch_store::read(&s.doc, sketch)?;
        if from.curve_index(&curve).is_none() && from.wire_index(&curve).is_none() {
            return Err(bad(cmd, format!("unknown curve `{curve}` in sketch {sketch}")));
        }
        sources.push((sketch, curve));
    }
    if sources.len() * faces.len() > MAX_PROJECTED_ENTITIES {
        return Err(bad(cmd, format!("{} curves onto {} faces: at most {MAX_PROJECTED_ENTITIES} curves times faces", sources.len(), faces.len())));
    }
    // Each curve goes onto each face, so one that runs over several faces gets its piece on each.
    // A curve that misses every face (it lies beside them, seen along the direction) is left out and
    // named, so the curves that do land are still projected: a logo wider than the face, or a
    // rectangle whose sides run past it. Only when none lands is the command refused, with the
    // first curve's reason. Any other failure (a lost face, a projection that failed on a curve
    // that does land) refuses the command with its own reason: a curve is never dropped as a miss
    // when it did not miss.
    let id = sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()))?;
    let mut out = Vec::new();
    let mut cut_at_edge = Vec::new();
    let mut skipped = Vec::new();
    let mut landed = 0;
    // One change to the sketch for them all: its other links are worked out again once, not once for
    // each curve and face.
    sketch_store::update(s, id, |s, doc, sk| {
        refresh(s, doc, id, sk);
        let mut first_error = None;
        for (sketch, curve) in sources {
            let mut missed = None;
            let before = out.len();
            for (body, at) in &faces {
                let src = LinkSource::OnSurface {
                    sketch,
                    curve: curve.clone(),
                    body: body.clone(),
                    at: *at,
                    direction,
                    past_edge,
                    whole: false,
                    fitted_turns: false,
                };
                check_link_source(s, id, &src, cmd)?;
                let src = own_part_source(s, src);
                let what = src.describe();
                match add_link_noting_cut(s, doc, id, sk, LinkKind::Project, src, None).map_err(|e| bad(cmd, format!("{what}: {e}"))) {
                    Ok((link, cut)) => {
                        if cut {
                            cut_at_edge.push(link.clone());
                        }
                        out.push(link_made(sk, link));
                    }
                    Err(e) if misses_the_face(&e) => {
                        missed.get_or_insert(e);
                    }
                    Err(e) => return Err(e),
                }
            }
            if out.len() > before {
                landed += 1;
            } else if let Some(e) = missed {
                skipped.push(SkippedCurve { sketch, curve, reason: e.to_string() });
                first_error.get_or_insert(e);
            }
        }
        match first_error {
            Some(e) if out.is_empty() => Err(e),
            _ => Ok(()),
        }
    })?;
    let warning = (!skipped.is_empty()).then(|| {
        let names: Vec<&str> = skipped.iter().map(|c| c.curve.as_str()).collect();
        let target = if faces.len() == 1 { "the face" } else { "the faces" };
        format!("{} of {} curves miss {target} and were left out: {}", skipped.len(), skipped.len() + landed, names.join(", "))
    });
    reply(cmd, ProjectToSurfaceResult { links: out, skipped, warning, cut_at_edge, created: None, param_warnings: Vec::new() })
}

fn intersection_curve(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.intersection_curve";
    let side = |k: &str| -> Result<LinkSource> {
        let v = p.get(k).ok_or_else(|| bad(cmd, format!("missing `{k}`")))?;
        match source(s, v, cmd)? {
            x @ (LinkSource::Body { .. } | LinkSource::Face { .. } | LinkSource::SketchCurve { .. }) => Ok(x),
            _ => Err(bad(cmd, format!("`{k}` must be a body, a face or a curve of another sketch"))),
        }
    };
    let (a, b) = (side("a")?, side("b")?);
    let made = one_link(s, cmd, LinkKind::Include, LinkSource::Intersection { a: Box::new(a), b: Box::new(b) })?;
    reply(cmd, SketchLinkResult { made, created: None, param_warnings: Vec::new() })
}

fn spun_profile(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spun_profile";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` must name a body"))?.to_string();
    let axis = str_(p, "axis").ok_or_else(|| bad(cmd, "`axis` must be a sketch line or X|Y|Z"))?;
    let (origin, dir) = match axis.to_ascii_uppercase().as_str() {
        "X" => (Vec3::ZERO, Vec3::X),
        "Y" => (Vec3::ZERO, Vec3::Y),
        "Z" => (Vec3::ZERO, Vec3::Z),
        _ => {
            let id = sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()))?;
            let st = s.model.state();
            let ss = st.sketch(id).ok_or_else(|| EngineError::Other("the sketch is not evaluated".into()))?;
            let ci = ss.sketch.curve_index(axis).ok_or_else(|| bad(cmd, format!("unknown curve `{axis}`")))?;
            let Some(solidcraft_sketch::Shape::Line { a, b }) = ss.sketch.shape(ci) else { return Err(bad(cmd, "the axis must be a line")) };
            let (wa, wb) = (ss.plane.to_world(a), ss.plane.to_world(b));
            (wa, wb - wa)
        }
    };
    let made = one_link(s, cmd, LinkKind::Project, LinkSource::Spun { body, origin, dir })?;
    reply(cmd, SketchLinkResult { made, created: None, param_warnings: Vec::new() })
}

fn iso_curve(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.isoparametric_curve";
    let at = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "`face` must be a point [x,y,z] on the face"))?;
    let body = str_(p, "body").unwrap_or("").to_string();
    let dir = match p.get("direction") {
        None => "u".to_string(),
        Some(Value::String(d)) if d.eq_ignore_ascii_case("u") || d.eq_ignore_ascii_case("v") => d.to_ascii_lowercase(),
        Some(v) => {
            let d = direction3(v).ok_or_else(|| bad(cmd, "`direction` must be u, v or [x,y,z]"))?;
            format!("{},{},{}", d.x, d.y, d.z)
        }
    };
    let made = one_link(s, cmd, LinkKind::Include, LinkSource::Iso { body, at, dir })?;
    reply(cmd, SketchLinkResult { made, created: None, param_warnings: Vec::new() })
}

fn fit_section(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.fit_curves_to_section";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` must name a body"))?.to_string();
    // A further placement of a part is named as the world shows it ("Body1 (Part:2)"); a name the
    // model has keeps the body link it always took.
    let further = s.model.state().body(&body).is_none();
    if further && s.world_state()?.body(&body).is_none() {
        return Err(bad(cmd, format!("no body `{body}`")));
    }
    let id = sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()))?;
    let curves = sketch_store::update(s, id, |s, doc, sk| {
        // A further placement is read where it is, as Intersect reads one.
        let (src, placement) = if further {
            pick(s, doc, id, sk, &json!({"body": body}), cmd, false, PickedIn::Component)?
        } else {
            (LinkSource::Body { body: body.clone() }, None)
        };
        let l = add_link(s, doc, id, sk, LinkKind::Intersect, src, placement).map_err(|e| bad(cmd, e.to_string()))?;
        let curves: Vec<String> = sk.link_curves(&l).iter().filter_map(|c| sk.curves.get(*c).map(|c| c.id.clone())).collect();
        sk.break_link(&l)?;
        Ok(curves)
    })?;
    reply(cmd, FitSectionResult { curves, created: None, param_warnings: Vec::new() })
}

/// A link with a curve in a group, or outside the group open for editing, is not broken.
pub(super) fn refuse_break_link(sk: &Sketch, link: &str, cmd: &str) -> Result<()> {
    let link_curves = sk.link_curves(link);
    if let Some(why) = link_curves.iter().filter_map(|&ci| sk.curves.get(ci)).find_map(|c| sk.group_refusal(&c.id)) {
        return Err(bad(cmd, why));
    }
    if let Some(open) = sk.open_group_now()
        && let Some((_, inside)) = sk.open_contents()
        && let Some(cid) =
            link_curves.iter().find(|&&ci| !inside.get(ci).copied().unwrap_or(false)).and_then(|&ci| sk.curves.get(ci)).map(|c| c.id.clone())
    {
        return Err(bad(cmd, format!("`{cid}` is outside group {}, which is open for editing its contents: close the group first", open.label())));
    }
    Ok(())
}

fn break_link(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.break_link";
    let id = sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()))?;
    let links = sketch_store::update(s, id, |s, doc, sk| {
        let mut links: Vec<String> = Vec::new();
        if let Some(l) = str_(p, "link") {
            if sk.link(l).is_none() {
                return Err(bad(cmd, format!("no link `{l}`")));
            }
            links.push(l.to_string());
        }
        for e in crate::params::string_list(cmd, p, "entities")? {
            let l = sk
                .curves
                .iter()
                .find(|c| c.id == e)
                .and_then(|c| c.link.clone())
                .or_else(|| sk.points.iter().find(|q| q.id == e).and_then(|q| q.link.clone()))
                .or_else(|| sk.wires.iter().find(|w| w.id == e).and_then(|w| w.link.clone()))
                .ok_or_else(|| bad(cmd, format!("`{e}` is not linked geometry")))?;
            if !links.contains(&l) {
                links.push(l);
            }
        }
        if links.is_empty() {
            return Err(bad(cmd, "give `link` or `entities`"));
        }
        for l in &links {
            refuse_break_link(sk, l, cmd)?;
        }
        refresh(s, doc, id, sk);
        for l in &links {
            sk.break_link(l)?;
        }
        Ok(links)
    })?;
    reply(cmd, SketchBreakLinkResult { broken: links, created: None, param_warnings: Vec::new() })
}

fn auto_project(s: &mut Session, p: &Value) -> Result<Value> {
    s.auto_project = bool_(p, "value").unwrap_or(!s.auto_project);
    reply("sketch.auto_project", AutoProjectResult { auto_project: s.auto_project, created: None, param_warnings: Vec::new() })
}

/// `"x:<a>+<b>:x,y"` from interactive snapping: two distinct curve ids and a hint point.
fn curve_intersection_arg(v: &Value, cmd: &str) -> Result<Option<(String, String, Vec2)>> {
    let Some(raw) = v.as_str() else { return Ok(None) };
    let Some(t) = raw.strip_prefix("x:") else { return Ok(None) };
    if t.len() > 256 {
        return Err(bad(cmd, "`x:` snap is too long"));
    }
    let Some((ids, xy)) = t.rsplit_once(':') else {
        return Err(bad(cmd, "`x:` needs two curve ids and a point"));
    };
    if ids.bytes().filter(|b| *b == b'+').count() != 1 {
        return Err(bad(cmd, "`x:` needs two distinct curve ids"));
    }
    let Some((a, b)) = ids.split_once('+') else {
        return Err(bad(cmd, "`x:` needs two distinct curve ids"));
    };
    if a.is_empty() || b.is_empty() || a == b || a.len() > 128 || b.len() > 128 {
        return Err(bad(cmd, "`x:` needs two distinct curve ids"));
    }
    let n: Vec<f64> = xy.split(',').map(str::trim).filter(|s| !s.is_empty()).filter_map(|x| x.parse().ok()).collect();
    match n.as_slice() {
        [x, y] if x.is_finite() && y.is_finite() => Ok(Some((a.to_string(), b.to_string(), Vec2::new(*x, *y)))),
        _ => Err(bad(cmd, "`x:` point must be two finite numbers")),
    }
}

/// Point arguments that snap to model geometry while drawing, rewritten to sketch point ids:
/// `{"vertex": [x,y,z]}` projects the vertex (a linked point); `{"on_edge": [x,y,z]}` projects
/// the edge and makes a free point on it (coincident with the projection); `"mid:<line>"`
/// makes a point held at the line's midpoint; `"x:<a>+<b>:x,y"` makes a point at the crossing of
/// two lines, circles or arcs (and `"vertex:x,y,z"` is the vertex form). Everything else is left
/// as it is. The links are added to the active sketch in the session's document.
pub(super) fn snap_points(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    // A sheet may be open while the model retains its own active sketch. Never
    // project into that model or reinterpret its new local ids as sheet points.
    let sheet = s.sheet_sketching();
    let target = if sheet { None } else { sketch_store::active(s) };
    if !sheet && target.is_none() {
        return Ok(p.clone());
    }
    let mut out = p.clone();
    let mut doc: Option<(Document, Sketch)> = None;
    let into_sketch = target.and_then(|id| world_to_sketch(s, &s.doc, id));
    let in_sketch_frame = |p: Vec3| into_sketch.as_ref().map_or(p, |m| solidcraft_doc::apply_point(m, p));
    let fix = |v: &mut Value, s: &Session, doc: &mut Option<(Document, Sketch)>| -> Result<()> {
        // These spellings denote automatic projection/snap operations, not an
        // authored 2D point. Reject even malformed values with an `at` fallback.
        if sheet
            && (v.get("vertex").is_some()
                || v.get("on_edge").is_some()
                || v.as_str().is_some_and(|text| super::sketch::SNAP_PREFIXES.iter().any(|prefix| text.starts_with(prefix))))
        {
            return Err(bad(cmd, "not supported yet: automatic snap or projection in a sheet sketch; use a 2D point or exact local point id"));
        }
        let (vertex, edge) = (v.get("vertex").and_then(vec3), v.get("on_edge").and_then(vec3));
        // String forms from interactive snapping: "vertex:x,y,z", "mid:<line>", and
        // "sketch:<id>:p:<point>" / "sketch:<id>:mid:<curve>".
        let ext_sketch = v.as_str().and_then(|t| t.strip_prefix("sketch:")).and_then(|t| {
            let (sk_id, tail) = t.split_once(':')?;
            let sk_id = sk_id.parse::<u64>().ok()?;
            if let Some(pid) = tail.strip_prefix("p:").filter(|s| !s.is_empty()) {
                Some((sk_id, true, pid.to_string()))
            } else {
                let cid = tail.strip_prefix("mid:").filter(|s| !s.is_empty())?;
                Some((sk_id, false, cid.to_string()))
            }
        });
        let vertex = vertex.or_else(|| {
            let t = v.as_str()?.strip_prefix("vertex:")?;
            let n: Vec<f64> = t.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            match n[..] {
                [x, y, z] if x.is_finite() && y.is_finite() && z.is_finite() => Some(Vec3::new(x, y, z)),
                _ => None,
            }
        });
        let edge = edge.map(in_sketch_frame);
        let mid = v.as_str().and_then(|x| x.strip_prefix("mid:")).map(str::to_string);
        // "on:<curve>:x,y": a point on a curve of the sketch near x,y.
        let on = v.as_str().and_then(|x| x.strip_prefix("on:")).and_then(|t| {
            let (c, xy) = t.rsplit_once(':')?;
            let n: Vec<f64> = xy.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            match n[..] {
                [x, y] if x.is_finite() && y.is_finite() => Some((c.to_string(), Vec2::new(x, y))),
                _ => None,
            }
        });
        let crossing = curve_intersection_arg(v, cmd)?;
        if vertex.is_none() && edge.is_none() && mid.is_none() && on.is_none() && crossing.is_none() && ext_sketch.is_none() {
            return Ok(());
        }
        let id = target.ok_or_else(|| bad(cmd, "no model sketch is being edited"))?;
        if doc.is_none() {
            let d = (*s.doc).clone();
            let mut sk = sketch_store::read(&d, id)?.clone();
            refresh(s, &d, id, &mut sk);
            *doc = Some((d, sk));
        }
        let Some((d, sk)) = doc.as_mut() else { return Ok(()) };
        let body = str_(v, "body").unwrap_or("").to_string();
        let pid = if let Some((curve, near)) = on {
            let c = sk.curve_index(&curve).ok_or_else(|| bad(cmd, format!("unknown curve `{curve}`")))?;
            let at = match sk.shape(c) {
                Some(sh) => sh.project(near),
                None => near,
            };
            let pi = sk.add_point(at, None)?;
            sk.add_constraint(ConstraintKind::PointOnCurve { p: pi, c }, None)?;
            sk.points.get(pi).map(|q| q.id.clone()).unwrap_or_default()
        } else if let Some((a, b, near)) = crossing {
            let ci = sk.curve_index(&a).ok_or_else(|| bad(cmd, format!("unknown curve `{a}`")))?;
            let cj = sk.curve_index(&b).ok_or_else(|| bad(cmd, format!("unknown curve `{b}`")))?;
            if ci == cj {
                return Err(bad(cmd, "`x:` needs two distinct curves"));
            }
            sk.shape(ci).ok_or_else(|| bad(cmd, format!("`{a}` is not a line, circle or arc")))?;
            sk.shape(cj).ok_or_else(|| bad(cmd, format!("`{b}` is not a line, circle or arc")))?;
            let at = sk.nearest_crossing(ci, cj, near).ok_or_else(|| bad(cmd, "those curves do not meet"))?;
            let pi = sk.add_point(at, None)?;
            sk.add_constraint(ConstraintKind::PointOnCurve { p: pi, c: ci }, None)?;
            sk.add_constraint(ConstraintKind::PointOnCurve { p: pi, c: cj }, None)?;
            sk.points.get(pi).map(|q| q.id.clone()).unwrap_or_default()
        } else if let Some(line) = mid {
            // "mid:<line>": a new point at the line's midpoint, kept there.
            let l = sk.curve_index(&line).ok_or_else(|| bad(cmd, format!("unknown curve `{line}`")))?;
            let Some(solidcraft_sketch::Shape::Line { a, b }) = sk.shape(l) else { return Err(bad(cmd, format!("`{line}` is not a line"))) };
            let pi = sk.add_point((a + b) * 0.5, None)?;
            sk.add_constraint(ConstraintKind::Midpoint { p: pi, l }, None)?;
            sk.points.get(pi).map(|q| q.id.clone()).unwrap_or_default()
        } else if let Some((source_sketch, is_point, entity)) = ext_sketch {
            let picked = if is_point { json!({"sketch": source_sketch, "point": entity}) } else { json!({"sketch": source_sketch, "curve": entity}) };
            let (src, placement) = pick(s, d, id, sk, &picked, cmd, false, PickedIn::Sketch)?;
            let existing = sk
                .links
                .iter()
                .find(|l| l.kind == LinkKind::Project && !l.frozen && !l.lost && l.source == src && l.placement == placement)
                .map(|l| l.id.clone());
            let l = match existing {
                Some(l) => l,
                None => {
                    let l = add_link(s, d, id, sk, LinkKind::Project, src, placement).map_err(|e| bad(cmd, format!("sketch: {e}")))?;
                    if !is_point {
                        mark_construction(sk, &l);
                    }
                    l
                }
            };
            if is_point {
                let pi = sk.link_points(&l).first().copied().ok_or_else(|| bad(cmd, "sketch point projects to nothing"))?;
                sk.points.get(pi).map(|q| q.id.clone()).unwrap_or_default()
            } else if let Some(ci) = sk.link_curves(&l).first().copied() {
                let Some(solidcraft_sketch::Shape::Line { a, b }) = sk.shape(ci) else {
                    return Err(bad(cmd, "the projected curve is not a line"));
                };
                let pi = sk.add_point((a + b) * 0.5, None)?;
                sk.add_constraint(ConstraintKind::Midpoint { p: pi, l: ci }, None)?;
                sk.points.get(pi).map(|q| q.id.clone()).unwrap_or_default()
            } else if let Some(pi) = sk.link_points(&l).first().copied() {
                sk.points.get(pi).map(|q| q.id.clone()).unwrap_or_default()
            } else {
                return Err(bad(cmd, "sketch curve projects to nothing"));
            }
        } else if let Some(point) = vertex {
            // A further placement's vertex follows that placement, as Project's does (#33715).
            let at = in_sketch_frame(point);
            let mut picked = json!({"vertex": [at.x, at.y, at.z], "body": body});
            if let (Some(path), Some(o)) = (v.get("path"), picked.as_object_mut()) {
                o.insert("path".into(), path.clone());
            }
            let (src, placement) = pick(s, d, id, sk, &picked, cmd, false, PickedIn::Sketch)?;
            check_vertex_snap(s, id, &body, point, cmd)?;
            let l = add_link(s, d, id, sk, LinkKind::Project, src, placement).map_err(|e| bad(cmd, format!("vertex: {e}")))?;
            let pi = sk.link_points(&l).first().copied().ok_or_else(|| bad(cmd, "vertex projects to nothing"))?;
            sk.points.get(pi).map(|q| q.id.clone()).unwrap_or_default()
        } else if let Some(at) = edge {
            // A further placement's edge follows that placement, as the vertex does (#33715).
            let mut picked = json!({"edge": [at.x, at.y, at.z], "body": body});
            if let (Some(path), Some(o)) = (v.get("path"), picked.as_object_mut()) {
                o.insert("path".into(), path.clone());
            }
            let (src, placement) = pick(s, d, id, sk, &picked, cmd, false, PickedIn::Sketch)?;
            check_link_source(s, id, &LinkSource::Edge { body, at }, cmd)?;
            let l = add_link(s, d, id, sk, LinkKind::Project, src, placement).map_err(|e| bad(cmd, format!("edge: {e}")))?;
            let before = s.model.state_before(id);
            let plane = sketch_plane(d, id, &*state_for_sketch(s, d, id, &before, &[])?)?;
            let q = plane.to_local(at);
            let ci = sk.link_curves(&l).first().copied().ok_or_else(|| bad(cmd, "the edge projects to a point"))?;
            let pi = sk.add_point(q, None)?;
            sk.add_constraint(ConstraintKind::PointOnCurve { p: pi, c: ci }, None)?;
            sk.points.get(pi).map(|q| q.id.clone()).unwrap_or_default()
        } else {
            return Ok(());
        };
        *v = Value::String(pid);
        Ok(())
    };
    if let Some(o) = out.as_object_mut() {
        for (_, v) in o.iter_mut() {
            match v {
                Value::Array(a) if a.len() <= 10_000 => {
                    for x in a.iter_mut() {
                        fix(x, s, &mut doc)?;
                    }
                }
                Value::Object(_) | Value::String(_) => fix(v, s, &mut doc)?,
                _ => {}
            }
        }
    }
    if let Some((mut d, sk)) = doc {
        let id = target.ok_or_else(|| bad(cmd, "no model sketch is being edited"))?;
        sketch_store::write(&mut d, id, sk)?;
        s.set_doc(d);
    }
    Ok(out)
}

/// Private compatibility projection for generated face profiles. Named legacy links follow
/// edits, but cannot provide the construction certificate required by public attachments.
pub(super) fn project_internal_face(s: &mut Session, id: u64, body: &str, face: (usize, Vec3)) -> Result<String> {
    project_internal_faces(s, id, body, &[face])?.pop().ok_or_else(|| bad("face profile", "empty face projection"))
}

/// Capture individual replay names together, against the same unchanged source body: each face's
/// index and where it was picked, in the body's own coordinates.
pub(super) fn project_internal_faces(s: &mut Session, id: u64, body: &str, faces: &[(usize, Vec3)]) -> Result<Vec<String>> {
    if faces.len() > 1024 {
        return Err(bad("face profile", "too many faces"));
    }
    let mut doc = (*s.doc).clone();
    let raw = s.model.state_before(id);
    let component = doc.sketch_component(id);
    let state = solidcraft_doc::state_in_frame_at(&doc, &raw, component, owner_frame(s, &doc, component))?;
    let plane = sketch_plane(&doc, id, &state)?;

    let mut sk = sketch_store::read(&doc, id)?.clone();
    let mut links = Vec::with_capacity(faces.len());
    for &(index, clicked) in faces {
        let resolved =
            solidcraft_doc::project::resolve_face_indices(&state, &plane, LinkKind::Project, body, &[index], &Default::default(), None, false)?;
        let link = sk.add_link_with_wires(LinkKind::Project, resolved.source, &resolved.geom, &resolved.wires)?;
        sk.set_link_curve_edges(&link, &resolved.geom, &resolved.edge_names);
        if let Some(entry) = sk.links.iter_mut().find(|entry| entry.id == link) {
            entry.face_name = raw.body(body).and_then(|source| source.picked_face_name(index, clicked));
        }
        links.push(link);
    }
    sketch_store::write(&mut doc, id, sk)?;
    s.set_doc(doc);
    Ok(links)
}

/// Project the edges of the face a new sketch was created on (the default).
pub(super) fn auto_project_face(s: &mut Session, id: u64, _at: Vec3) -> Result<Option<String>> {
    let mut doc = (*s.doc).clone();
    let Some(anchor) = doc
        .feature(id)
        .and_then(|feature| match &feature.kind {
            solidcraft_doc::FeatureKind::Sketch { plane, .. } => super::sketch::face::anchor(plane),
            _ => None,
        })
        .cloned()
    else {
        return Ok(None);
    };
    let raw = s.model.state_before(id);
    let author = doc.sketch_component(id);
    let state = solidcraft_doc::state_for_face_anchor_only(&doc, &raw, &anchor, author)?;
    let plane = doc.resolve_face_anchor(&anchor, author, &raw)?;
    let resolved = solidcraft_doc::project::resolve_anchored_face(&doc, &state, &plane, LinkKind::Project, &anchor)?;
    let mut sk = sketch_store::read(&doc, id)?.clone();
    let link = sk.add_link_with_wires(LinkKind::Project, resolved.source, &resolved.geom, &resolved.wires)?;
    sk.set_link_curve_edges(&link, &resolved.geom, &resolved.edge_names);
    if let Some(link) = sk.links.iter_mut().find(|entry| entry.id == link) {
        link.face_name = Some(anchor.target.name.clone());
        link.auto_face = true;
    }
    sketch_store::write(&mut doc, id, sk)?;
    s.set_doc(doc);
    Ok(Some(link))
}

#[cfg(test)]
#[path = "sketch_project_tests.rs"]
mod tests;
