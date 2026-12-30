//! Inspect Joint (`joint.inspect`): what each joint is defined by and attached to — its two
//! origins (the occurrence, the snap as saved, and the feature, face, edge or sketch curve each
//! persistent name refers to), whether each origin is found today and why not, its kind, offset,
//! angle, flip, limits, values, expressions and the motion links it takes part in. Reads only.

use serde_json::Value;
use solidcraft_doc::joints::{self, Joint, JointOrigin, Snap, XRef};
use solidcraft_doc::naming::legacy_name;
use solidcraft_doc::persistent_name::{Base, EdgeName, FaceName, Role};
use solidcraft_doc::{Document, IDENTITY, MAX_PLACEMENT_DEPTH, Mat, ModelState, Occurrence};
use std::cell::OnceCell;
use std::collections::HashMap;

use super::filter::{Row, RowFilter, contents_groups, omit};
use super::{active_joint_values, joint_id, link_info, named_value_list, placed_assembly, reply, solution, solved_joints};
use crate::schema::joints::{
    EdgeReference, FaceReference, InspectJointResult, InspectedJoint, JointLink, JointSide, LinkRole, MadeBy, Omitted, Reference, ReferenceRole,
    Referent, SketchPointReference, SweptFrom, WorldFrame,
};
use crate::{Result, Session};

pub(super) fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.inspect";
    let mut omitted = Omitted::default();
    let solved = solved_joints(&placed_assembly(&s.doc));
    let ids: Vec<u64> = match p.get("joint") {
        None | Some(Value::Null) => {
            let rows = RowFilter::read(s, p, cmd)?;
            let groups = if rows.needs_groups() { contents_groups(&s.doc) } else { Default::default() };
            let mut ids = Vec::new();
            for j in &s.doc.assembly.joints {
                let ends = super::filter::ends(j);
                if rows.keeps(&Row { kind: j.kind, suppressed: !solved.contains(&j.id), ends: &ends, holds_contents: groups.contains_key(&j.id) }) {
                    ids.push(j.id);
                } else {
                    omit(&mut omitted, j.kind);
                }
            }
            ids
        }
        v => vec![joint_id(s, v, cmd)?],
    };
    let st = s.model.state();
    // The conflicts with their loops: no degree of freedom is in the reply.
    let sol = solution(s, &joints::Held::new(), joints::Analysis::Conflicts);
    let vals = active_joint_values(&s.doc);
    let found = Lookup::of(&s.doc, &st);
    let mut joints_by_id = HashMap::new();
    for j in &s.doc.assembly.joints {
        joints_by_id.entry(j.id).or_insert(j);
    }
    let out: Vec<InspectedJoint> = ids
        .iter()
        .filter_map(|id| joints_by_id.get(id).copied())
        .map(|j| {
            let q = vals.get(&j.id).map(Vec::as_slice).unwrap_or(&j.values);
            joint_json(s, &found, &sol, j, q, !j.suppressed && !solved.contains(&j.id))
        })
        .collect();
    reply(cmd, InspectJointResult { joints: out, omitted: omitted.some(), param_warnings: Vec::new() })
}

/// What a reply about many joints asks of the design for each side, looked up once: searching the
/// design for each side's occurrence, component, path and place made `joint.inspect` of a large
/// design take seconds. Where an id comes more than once, the first is kept, as a search finds.
struct Lookup<'a> {
    doc: &'a Document,
    st: &'a ModelState,
    occurrences: HashMap<u64, &'a Occurrence>,
    first_of: HashMap<u64, &'a Occurrence>,
    components: HashMap<u64, &'a str>,
    worlds: OnceCell<HashMap<u64, Mat>>,
    origins: joints::OriginResolver<'a>,
}

impl<'a> Lookup<'a> {
    fn of(doc: &'a Document, st: &'a ModelState) -> Self {
        let (mut occurrences, mut first_of, mut components) = (HashMap::new(), HashMap::new(), HashMap::new());
        for o in &doc.occurrences {
            occurrences.entry(o.id).or_insert(o);
            first_of.entry(o.component).or_insert(o);
        }
        for c in &doc.components {
            components.entry(c.id).or_insert(c.name.as_str());
        }
        Lookup { doc, st, occurrences, first_of, components, worlds: OnceCell::new(), origins: joints::OriginResolver::new(doc, st) }
    }

    /// The component `occurrence` places (0 for the root or an occurrence the design lacks).
    fn component_of(&self, occurrence: u64) -> u64 {
        if occurrence == 0 { 0 } else { self.occurrences.get(&occurrence).map_or(0, |o| o.component) }
    }

    /// Where `o` is in the world, as `Document::origin_world` says.
    fn origin_world(&self, o: &JointOrigin) -> solidcraft_doc::Result<Mat> {
        let on_part = self.origins.resolve(o)?;
        let worlds = self.worlds.get_or_init(|| {
            #[cfg(test)]
            super::solve_counts::worlds_computed();
            let mut at = HashMap::new();
            for (x, world) in self.doc.occurrences.iter().zip(joints::occurrence_worlds(self.doc)) {
                at.entry(x.id).or_insert(world);
            }
            at
        });
        let placed = if o.occurrence == 0 { IDENTITY } else { worlds.get(&o.occurrence).copied().unwrap_or(IDENTITY) };
        Ok(solidcraft_doc::mat_mul(&placed, &on_part))
    }
}

fn joint_json(s: &Session, found: &Lookup, sol: &joints::Solution, j: &Joint, q: &[f64], inactive: bool) -> InspectedJoint {
    let st = found.st;
    let links: Vec<JointLink> = s
        .doc
        .assembly
        .links
        .iter()
        .enumerate()
        .filter(|(_, l)| l.a == j.id || l.b == j.id)
        .map(|(i, l)| JointLink { index: i, role: if l.b == j.id { LinkRole::Driven } else { LinkRole::Driver }, link: link_info(s, st, l) })
        .collect();
    let why = |list: &[(u64, String, String)]| list.iter().filter(|(id, ..)| *id == j.id).map(|(.., why)| why.clone()).collect::<Vec<_>>();
    let a = side_json(found, &j.a, Some(j));
    // `offset` is measured along a's frame z, which the lateral offsets leave as it is.
    let offset_axis_world = a.frame.as_ref().map(|f| f.z);
    InspectedJoint {
        id: j.id,
        name: j.name.clone(),
        kind: j.kind,
        suppressed: j.suppressed,
        inactive,
        visible: s.joint_visible(j.id),
        flip: j.flip,
        offset: j.offset,
        offset_xy: j.offset_xy,
        offset_axis_world,
        angle: solidcraft_doc::expr::round_reported(j.angle.to_degrees()),
        values: named_value_list(j, q),
        dofs: j.kind.dofs().iter().map(|d| (*d).to_string()).collect(),
        a,
        b: side_json(found, &j.b, None),
        links,
        errors: why(&sol.errors),
        conflicts: why(&sol.conflicts),
        conflict_details: super::conflict_problems_of(sol, j.id),
        expressions: (!j.exprs.is_empty()).then(|| j.exprs.clone()),
        constraint: j.constraint,
    }
}

/// One of a joint's origins: what it sits on, what it refers to, and where it is now.
fn side_json(found: &Lookup, o: &JointOrigin, joint: Option<&Joint>) -> JointSide {
    let doc = found.doc;
    let component = found.component_of(o.occurrence);
    let component_name =
        if component == 0 { "root".to_string() } else { found.components.get(&component).map(|n| (*n).to_string()).unwrap_or_default() };
    let occurrence_name = if o.occurrence == 0 {
        "root".to_string()
    } else {
        found.occurrences.get(&o.occurrence).map_or_else(|| o.occurrence.to_string(), |x| x.name.clone())
    };
    let mut v = JointSide {
        occurrence: o.occurrence,
        occurrence_name,
        component,
        component_name,
        path: occurrence_path(found, o.occurrence),
        inside: o.inside.clone(),
        snap: o.snap.clone(),
        references: references(doc, &o.snap),
        resolves: false,
        frame: None,
        error: None,
    };
    match found.origin_world(o) {
        Ok(m) => {
            let m = joint.map_or(m, |j| j.offset_frame_a(m));
            v.resolves = true;
            v.frame = Some(WorldFrame { origin: [m[3][0], m[3][1], m[3][2]], z: [m[2][0], m[2][1], m[2][2]], x: [m[0][0], m[0][1], m[0][2]] });
        }
        Err(e) => v.error = Some(e.to_string()),
    }
    v
}

/// The occurrence names from the top of the assembly down to `occurrence` (`/` between); a
/// nested component's parent is taken at its first placement. Empty for the root.
fn occurrence_path(found: &Lookup, occurrence: u64) -> String {
    let mut names = Vec::new();
    let mut id = occurrence;
    for _ in 0..=MAX_PLACEMENT_DEPTH {
        let Some(o) = found.occurrences.get(&id) else { break };
        names.push(o.name.as_str());
        let Some(parent) = (o.parent != 0).then(|| found.first_of.get(&o.parent)).flatten() else { break };
        id = parent.id;
    }
    names.reverse();
    names.join("/")
}

/// Every persistent name the snap holds, with what it refers to.
fn references(doc: &Document, snap: &Snap) -> Vec<Reference> {
    let mut out = Vec::new();
    let mut face = |role: ReferenceRole, name: Option<&str>| {
        if let Some(n) = name {
            out.push(Reference { role, to: Referent::Face(face_ref(doc, n)) });
        }
    };
    match snap {
        Snap::FaceCenter { face: f, x, .. } => {
            face(ReferenceRole::Face, f.as_deref());
            if let Some(XRef::Face { face: n, .. }) = x {
                face(ReferenceRole::X, Some(n));
            }
        }
        Snap::CircleCenter { face: f, end, x, .. } => {
            face(ReferenceRole::Face, f.as_deref());
            face(ReferenceRole::End, end.as_deref());
            if let Some(XRef::Face { face: n, .. }) = x {
                face(ReferenceRole::X, Some(n));
            }
        }
        Snap::Edge { edge, face: f, corner, .. } => {
            if let Some(e) = edge {
                out.push(Reference { role: ReferenceRole::Edge, to: Referent::Edge(edge_ref(doc, e)) });
            }
            if let Some(n) = f {
                out.push(Reference { role: ReferenceRole::Face, to: Referent::Face(face_ref(doc, n)) });
            }
            if let Some(e) = corner {
                out.push(Reference { role: ReferenceRole::Corner, to: Referent::Edge(edge_ref(doc, e)) });
            }
        }
        Snap::BetweenFaces { a, b, snap } => {
            face(ReferenceRole::Face, Some(&a.face));
            face(ReferenceRole::Face, Some(&b.face));
            if let Some(inner) = snap {
                out.extend(references(doc, inner));
            }
        }
        Snap::Plane { x, .. } | Snap::Axis { x, .. } => {
            if let Some(XRef::Face { face: n, .. }) = x {
                face(ReferenceRole::X, Some(n));
            }
        }
        Snap::SketchPoint { sketch, point, x } => {
            let (sketch_name, error) = match doc.feature(*sketch) {
                Some(f) => (f.name.clone(), None),
                None => (String::new(), Some(format!("sketch {sketch} is gone"))),
            };
            if let Some(XRef::Face { face: n, .. }) = x {
                face(ReferenceRole::X, Some(n));
            }
            out.push(Reference {
                role: ReferenceRole::SketchPoint,
                to: Referent::SketchPoint(SketchPointReference { sketch: *sketch, sketch_name, point: point.clone(), error }),
            });
        }
        Snap::Frame { .. } | Snap::Point { .. } => {}
    }
    let x = match snap {
        Snap::FaceCenter { x, .. } | Snap::CircleCenter { x, .. } | Snap::Plane { x, .. } | Snap::Axis { x, .. } | Snap::SketchPoint { x, .. } => {
            x.as_ref()
        }
        _ => None,
    };
    use joints::AlignmentRef;
    match x {
        Some(XRef::Planar { planar_face: name, .. } | XRef::Reference { reference: AlignmentRef::Cylinder { name }, .. }) => {
            out.push(Reference { role: ReferenceRole::X, to: Referent::Face(face_ref(doc, name)) });
        }
        Some(XRef::Reference { reference: AlignmentRef::Edge { name }, .. }) => {
            out.push(Reference { role: ReferenceRole::X, to: Referent::Edge(edge_ref(doc, name)) });
        }
        Some(XRef::Reference { reference: AlignmentRef::CircleCenter(rim), .. }) => {
            for name in [&rim.name, &rim.end] {
                out.push(Reference { role: ReferenceRole::X, to: Referent::Face(face_ref(doc, name)) });
            }
        }
        _ => {}
    }
    out
}

/// What a face's persistent name refers to: `F<feature>:<role>` names the feature that made the
/// face, and a side `side:<curve>` (or a later profile's `side:s<k>.<curve>`) the sketch curve
/// it was swept from. Names of another form are given as they are.
fn face_ref(doc: &Document, name: &str) -> FaceReference {
    let mut v = FaceReference { name: name.to_string(), unverified: None, role_in_feature: None, feature: None, sketch: None };
    let bare = match legacy_name(name) {
        Some(n) => {
            v.unverified = Some(true);
            n
        }
        None => name,
    };
    let Ok(face) = FaceName::parse(bare) else { return v };
    let Some(fid) = face.made_by().map(|id| id.0) else { return v };
    let stem = face.stem().to_string();
    v.role_in_feature = Some(stem.strip_prefix(&format!("F{fid}:")).unwrap_or(&stem).to_string());
    let Some(f) = doc.feature(fid) else {
        v.feature = Some(MadeBy::Gone { id: fid, error: format!("feature {fid} is gone") });
        return v;
    };
    v.feature = Some(MadeBy::Feature { id: f.id, name: f.name.clone(), kind: f.kind.type_name().to_string() });
    // A side swept from a sketch curve (a later profile's too, `side:s<k>.<curve>`).
    if let Base::Made { role: Role::Side { curve, profile }, .. } = &face.base {
        // A Web of several sketches says in the name which of them the wall's curve is in.
        let numbers = f.kind.web_sketch_numbers();
        let sketches = if numbers.is_empty() {
            f.kind.input_sketches()
        } else {
            numbers.into_iter().filter(|(number, _)| *number == profile.unwrap_or(0)).map(|(_, sketch)| sketch.0).collect()
        };
        let found = sketches.into_iter().find_map(|id| {
            // design-only: a joint names a curve of one of the design's sketches.
            let sk = doc.sketch(id).ok()?;
            let c = sk.curves.iter().find(|c| c.id == *curve)?;
            let curve_type = serde_json::to_value(&c.kind).ok().and_then(|k| k.get("type").and_then(Value::as_str).map(str::to_string));
            let name = doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
            Some(SweptFrom::Curve { id, name, curve: curve.clone(), curve_type })
        });
        v.sketch = Some(
            found.unwrap_or_else(|| SweptFrom::Missing { curve: curve.clone(), error: format!("no sketch of {} has a curve `{curve}`", f.name) }),
        );
    }
    v
}

/// An edge's persistent name (`<face A>|<face B>`, `~k` for one of several between them) with
/// what each of its faces refers to.
fn edge_ref(doc: &Document, name: &str) -> EdgeReference {
    let bare = legacy_name(name).unwrap_or(name);
    let faces: Vec<FaceReference> = match EdgeName::parse(bare) {
        Ok(e) => e.faces.iter().map(|f| face_ref(doc, &f.to_string())).collect(),
        Err(_) => Vec::new(),
    };
    EdgeReference { name: name.to_string(), faces, unverified: legacy_name(name).is_some().then_some(true) }
}
