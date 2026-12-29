//! The geometry a joint uses (#27919): the face, edge or plane each side of the joint was picked
//! on, as the view lights it while the joint's row or symbol is hovered, and while the joint is
//! picked.
//!
//! Each reference is found by the name the joint stores, on the bodies of the placement its
//! side belongs to: a face or an edge by its persistent name, an origin plane or a construction
//! plane by its name in the view. No mesh decides which face is meant. A side picked on a free
//! point, a sketch point, a typed frame or an axis has no geometry to light here.

use solidcraft_engine::Sel;
use solidcraft_engine::doc::PlaneRef;
use solidcraft_engine::doc::joints::{JointOrigin, Snap};

use crate::SolveApp;

/// The faces, edges and planes joint `id` uses, as the view lights them. Empty for a joint that
/// is gone or whose references can't be found (a renamed face, a placement no longer shown). A
/// joint of a rigid group stands for the group: every body the group holds (#9979).
pub(crate) fn references(app: &SolveApp, id: u64) -> Vec<Sel> {
    if let Some(group) = app.session.doc.assembly.joint_group_of(id) {
        return crate::joint_groups::bodies(app, group.id).into_iter().map(|name| Sel::Body { name }).collect();
    }
    let Some(joint) = app.session.doc.assembly.joints.iter().find(|j| j.id == id) else { return Vec::new() };
    let mut out = Vec::new();
    for side in [&joint.a, &joint.b] {
        side_references(app, side, &mut out);
    }
    out
}

/// The references of every joint in `ids`, each once.
pub(crate) fn references_of(app: &SolveApp, ids: impl IntoIterator<Item = u64>) -> Vec<Sel> {
    let mut ids: Vec<u64> = ids.into_iter().collect();
    crate::joint_groups::one_row_each(&app.session.doc, &mut ids, |id| *id);
    if let [id] = ids.as_slice() {
        return references(app, *id);
    }
    let mut out: Vec<Sel> = Vec::new();
    for id in ids {
        for item in references(app, id) {
            if !out.iter().any(|x| crate::selection::same_item(x, &item)) {
                out.push(item);
            }
        }
    }
    out
}

/// The joint whose references the view lights as hovered: the one whose Browser row is under
/// the pointer, else the one whose symbol is.
pub(crate) fn hovered_joint(app: &SolveApp) -> Option<u64> {
    app.viewport.hover_joint.or(app.viewport.hover_glyph)
}

/// The persistent names a snap's own faces and edges have, and the plane it is on.
struct Names<'a> {
    faces: Vec<&'a str>,
    edges: Vec<&'a str>,
    plane: Option<&'a PlaneRef>,
}

fn names(snap: &Snap) -> Names<'_> {
    let mut n = Names { faces: Vec::new(), edges: Vec::new(), plane: None };
    collect(snap, &mut n, 0);
    n
}

fn collect<'a>(snap: &'a Snap, n: &mut Names<'a>, depth: usize) {
    match snap {
        Snap::FaceCenter { face, .. } | Snap::CircleCenter { face, .. } => n.faces.extend(face.as_deref()),
        // An edge pick lights its edge; the face only finds the edge, so it stays dark.
        Snap::Edge { edge, face, .. } => match edge.as_deref() {
            Some(edge) => n.edges.push(edge),
            None => n.faces.extend(face.as_deref()),
        },
        Snap::BetweenFaces { a, b, snap } => {
            n.faces.push(&a.face);
            n.faces.push(&b.face);
            // A snap nests itself only once (the point between the faces); a deeper one is hostile.
            if let Some(inner) = snap.as_deref()
                && depth < 4
            {
                collect(inner, n, depth + 1);
            }
        }
        Snap::Plane { plane, .. } => n.plane = Some(plane.as_ref()),
        _ => {}
    }
}

fn side_references(app: &SolveApp, side: &JointOrigin, out: &mut Vec<Sel>) {
    let n = names(&side.snap);
    if let Some(plane) = n.plane
        && let Some((name, feature)) = plane_name(app, side, plane)
    {
        out.push(Sel::Plane { name, feature });
    }
    if n.faces.is_empty() && n.edges.is_empty() {
        return;
    }
    let doc = &app.session.doc;
    // The bodies of the side's own placement, as the view draws them: a part inside a linked
    // subassembly is reached through the occurrences the side names below its own.
    let bodies: Vec<String> = if side.occurrence == 0 {
        Vec::new()
    } else {
        let Some(mut path) = doc.occurrence_path(side.occurrence) else { return };
        path.extend(side.inside.iter().copied());
        app.session.occurrence_bodies_shared(&path, false).map(|b| b.to_vec()).unwrap_or_default()
    };
    let st = crate::open_meshing::shown_world(app);
    for b in &st.bodies {
        // A side on the design's own bodies (occurrence 0) looks among the bodies no component holds.
        let ours = if side.occurrence == 0 { doc.body_components.get(&b.name).is_none_or(|c| *c == 0) } else { bodies.contains(&b.name) };
        if !ours {
            continue;
        }
        if !n.faces.is_empty() {
            let face_names = solidcraft_engine::doc::naming::face_names(b);
            let pick = pick_of(&side.snap);
            for face in &n.faces {
                // The face is found by the name the joint stores; the doc crate gives a point on it.
                if let Some(index) = face_names.iter().position(|f| f == face)
                    && let Some((_, point)) = solidcraft_engine::doc::naming::face_on_body(b, face, pick)
                {
                    out.push(Sel::Face { body: b.name.clone(), index, point });
                }
            }
        }
        if !n.edges.is_empty() {
            let edge_names = solidcraft_engine::doc::naming::edge_names(b);
            let edges = b.body.edge_faces_and_points();
            for edge in &n.edges {
                if let Some(index) = edge_names.iter().position(|e| e == edge)
                    && let Some(point) = edges.get(index).and_then(|(_, pts)| pts.get(pts.len() / 2)).copied()
                {
                    out.push(Sel::Edge { body: b.name.clone(), index, point });
                }
            }
        }
    }
}

/// Where a side was picked: the point on the named face nearest it is the face's point. A side
/// between two faces has none, and any point still finds a point on the named face.
fn pick_of(snap: &Snap) -> cad_values::Vec3 {
    match snap {
        Snap::FaceCenter { pick, .. } | Snap::CircleCenter { pick, .. } | Snap::Edge { pick, .. } => *pick,
        _ => cad_values::Vec3::new(0.0, 0.0, 0.0),
    }
}

/// The name the view gives the plane a side is on: one of the design's origin planes, or a
/// construction plane by its feature. A placement's own origin planes and other plane kinds
/// have no plane of their own drawn in the view. A construction plane comes with its feature id.
fn plane_name(app: &SolveApp, side: &JointOrigin, plane: &PlaneRef) -> Option<(String, Option<u64>)> {
    match plane {
        PlaneRef::Origin { name } if side.occurrence == 0 => Some((name.clone(), None)),
        PlaneRef::Construction { feature, .. } => solidcraft_engine::view::construction_planes(&app.session)
            .into_iter()
            .find(|(id, _, _)| *id == feature.0)
            .map(|(id, name, _)| (name, Some(id))),
        _ => None,
    }
}
