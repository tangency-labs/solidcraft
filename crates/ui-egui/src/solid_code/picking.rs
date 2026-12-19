//! Resolve the source of a single selection. An edge of a feature made on
//! another body (a round on a block, for example) need not belong to the
//! feature that created the body.
use crate::{SolveApp, timeline};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::persistent_name::{Base, EdgeName, Rounds, same_edge};
use solidcraft_engine::doc::{Document, FeatureKind, ModelState, naming};
use std::cell::Cell;
use std::sync::{Arc, Weak};

// The editor follows the selection on each paint. Don't repeat the kernel
// query or copy all edge names on each paint, or retain a closed design.
struct Pick {
    doc: Weak<Document>,
    world: Weak<ModelState>,
    revision: u64,
    item: Sel,
    result: Option<u64>,
}

thread_local! {
    static LAST: Cell<Option<Pick>> = const { Cell::new(None) };
}

pub(super) fn picked(app: &SolveApp) -> Option<u64> {
    let [item] = app.session.selection.as_slice() else { return None };
    match item {
        Sel::Feature { id } => Some(*id),
        Sel::Edge { body, index, point } => {
            let doc = &app.session.doc;
            let world = crate::open_meshing::still_world(app);
            let revision = app.session.revision;
            let last = LAST.take();
            if let Some(pick) = &last
                && pick.revision == revision
                && pick.item == *item
                && pick.doc.as_ptr() == Arc::as_ptr(doc)
                && pick.world.as_ptr() == Arc::as_ptr(&world)
            {
                let result = pick.result;
                LAST.set(last);
                return result;
            }
            let result = edge(doc, &world, body, *index, [point.x, point.y, point.z])
                .filter(|id| app.session.model.results.iter().any(|r| r.id == *id && r.error.is_none()));
            LAST.set(Some(Pick { doc: Arc::downgrade(doc), world: Arc::downgrade(&world), revision, item: item.clone(), result }));
            result
        }
        _ => timeline::picked_feature(app),
    }
}

fn edge(doc: &Document, world: &ModelState, body: &str, index: usize, point: [f64; 3]) -> Option<u64> {
    let mut bodies = world.bodies.iter().filter(|b| b.name == body);
    let b = bodies.next()?;
    if bodies.next().is_some()
        || b.body.is_mesh()
        || matches!(doc.feature(b.feature)?.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. })
    {
        return None;
    }
    let names = naming::edge_names(b);
    let name = names.get(index)?;
    if name.is_empty() || names.iter().filter(|s| *s == name).count() != 1 || !solidcraft_kernel::points::stored_edge(&b.body, index, point).ok()? {
        return None;
    }
    let mut faces = b.body.topology().edge_uses(index)?.peekable();
    let verified = faces.peek().is_some() && faces.all(|u| naming::face_name_exact(b, u.face as usize));
    origin(doc, doc.model_body_component(b), b.definition_name(), name, verified)
}

// Read the outer faces, not a substring of an inner name, copy or piece
// qualifier. For a rounded edge the face remembers the original sharp edge.
// Require that exact edge in the recorded feature, including any piece suffix.
fn origin(doc: &Document, component: u64, body: &str, name: &str, verified: bool) -> Option<u64> {
    let edge = EdgeName::parse(name).ok()?;
    if !(1..=2).contains(&edge.faces.len()) {
        return None;
    }
    let mut blend = None;
    let mut creator = None;
    for face in &edge.faces {
        let id = face.made_by()?.0;
        let at = doc.feature_index(id)?;
        let f = doc.features.get(at)?;
        if face.is_copy() || f.component != component || f.suppressed || doc.marker.is_some_and(|end| at >= end) {
            return None;
        }
        if let Base::Blend { rounds, .. } = &face.base {
            let Rounds::Edge(input) = rounds else { return None };
            let (FeatureKind::Fillet { body: target, .. } | FeatureKind::Chamfer { body: target, .. }) = &f.kind else { return None };
            let input = input.to_string();
            if target.as_deref().is_some_and(|target| target != body)
                || !f.edge_names.iter().any(|stored| same_edge(stored, &input))
                || blend.replace((at, id)).is_some_and(|(_, other)| other != id)
            {
                return None;
            }
        }
        // As in Edit Dimensions, the later incident face cut the edge.
        // Order is timeline order, which need not match numeric IDs.
        creator = creator.max(Some((at, id)));
    }
    if let Some(blend) = blend {
        // A later cut crossed the blend. Don't guess which of the two to edit.
        return (Some(blend) == creator).then_some(blend.1);
    }
    verified.then_some(creator?.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;
    use serde_json::json;
    use solidcraft_engine::solid_code;

    #[test]
    fn a_fillet_seam_reveals_the_round_after_the_box_grows() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
        h.app.run("solid.fillet", json!({"body":"Plate","edges":[[20,10,10]],"radius":2,"name":"Round"})).unwrap();
        h.app.run("code.enable", json!({})).unwrap();
        let id = h.app.session.doc.features[1].id;
        let input = h.app.session.doc.features[1].edge_names.clone();
        assert_eq!(input.len(), 1);
        let seam = |app: &SolveApp, x| crate::dialogs::edge_sel(&app.session, Vec3::new(x, 10., 10.)).unwrap();
        let old = seam(&h.app, 18.);
        h.app.session.selection = vec![old.clone()];
        assert_eq!(picked(&h.app), Some(id));
        let mut editor = super::super::Editor::default();
        let source = solid_code::verified(&h.app.session.doc).unwrap().replace("length=\"20\"", "length=\"40\"");
        let (cmd, args) = solid_code::command(&h.app.session.doc, &source).unwrap();
        h.app.run(cmd, args).unwrap();
        assert_eq!(h.app.session.doc.features[1].edge_names, input);
        h.app.session.selection = vec![old];
        assert_eq!(picked(&h.app), None, "a stale point must not select an unrelated edge");
        let current = seam(&h.app, 38.);
        h.app.session.selection = vec![current.clone()];
        assert_eq!(picked(&h.app), Some(id));
        editor.load(&h.app, false);
        editor.features = solid_code::parse_history(&source).unwrap().features;
        let (_, span) = editor.selection(&h.app).unwrap();
        assert_eq!(span, editor.features[&id]);
        assert!(source[span].contains("name=\"Round\""));
        h.app.session.selection.push(Sel::Feature { id });
        assert_eq!(picked(&h.app), None);
        h.app.session.selection = vec![Sel::Feature { id }];
        assert_eq!(picked(&h.app), Some(id));
    }

    #[test]
    fn unknown_unverified_and_copied_edges_do_not_fall_back_to_the_body() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
        let doc = &h.app.session.doc;
        let id = doc.features[0].id;
        let check = |name: &str, verified| origin(doc, 0, "Plate", name, verified);
        let edge = format!("F{id}:+x|F{id}:+z");
        assert_eq!(check(&edge, true), Some(id));
        assert_eq!(check(&edge, false), None);
        assert_eq!(check(&format!("{edge}@F7.1"), true), None);
        assert_eq!(check(&format!("{edge}|F{id}:-z"), true), None);
        assert_eq!(check(&format!("F{id}:blend({edge})"), true), None);
        assert_eq!(check("missing", true), None);
    }
}
