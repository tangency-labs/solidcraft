//! Bodies crossing between scx and another kernel ([`solidcraft_kernel_api::handover`]): scx's
//! neutral model first (`scx_cadir::write` / `read`, each entity named both ways by its key),
//! STEP text when that is not given or not read.

use scx_brep::{EdgeId, Entity, FaceId};
use solidcraft_kernel_api::handover::{DefinitionKind, HandedOver, Item, NeutralBody, NotKept, NotKeptReason, StepBody};
use solidcraft_kernel_api::{BackendError, HeldBody};

use super::{ScxBody, failed, with_cx};

/// Another kernel's body as scx holds it, with that kernel's id of each face and edge.
#[derive(Debug)]
pub struct Received {
    /// The body.
    pub body: ScxBody,
    /// The other kernel's id of each face, with the scx face it became.
    pub faces: Vec<(u64, FaceId)>,
    /// The other kernel's id of each edge, with the scx edge it became.
    pub edges: Vec<(u64, EdgeId)>,
}

/// `held` (a body another kernel holds) taken over by scx: through the neutral model, else as
/// STEP, else refused as unsupported.
pub fn take(held: &dyn HeldBody) -> Result<Received, BackendError> {
    solidcraft_kernel_api::hand_over(held, |n| Some(from_neutral(n)), |s| Some(from_step(s))).map(|(r, _)| r)
}

/// Each `(giver id, model id)` pair as `(giver id, entity)`, through `of` (the entities standing
/// for the model id).
fn pairs<T>(given: &[(u64, String)], mut of: impl FnMut(&str) -> Vec<T>) -> Vec<(u64, T)> {
    given.iter().flat_map(|(id, name)| of(name).into_iter().map(move |e| (*id, e))).collect()
}

/// The one region a handed-over body must be: a body of several lumps is not taken yet.
fn one<T>(mut items: Vec<T>, what: &str) -> Result<T, BackendError> {
    match items.len() {
        1 => items.pop().ok_or_else(|| BackendError::Failed(format!("{what}: none"))),
        0 => Err(BackendError::Invalid(format!("{what}: none given"))),
        n => Err(BackendError::Unsupported(format!("{what}: {n} given, where scx takes over one"))),
    }
}

/// A body given in the neutral model, read by scx.
pub fn from_neutral(n: &NeutralBody) -> Result<Received, BackendError> {
    let read = with_cx(|cx| scx_cadir::read(&n.model, scx_cadir::Gaps::AsWritten, cx)).map_err(|e| failed("neutral model read", e.name()))?;
    let body = one(read.bodies, "neutral model bodies")?;
    let body = body.outcome.map_err(|c| failed("neutral model read", format!("body {}: {}", body.id, c.name())))?;
    if body.placement.is_some() {
        return Err(BackendError::Unsupported("a placed body in the neutral model".into()));
    }
    let region = one(body.regions, "neutral model regions")?;
    if let Some(r) = region.refused.first() {
        return Err(failed("neutral model read", format!("face {} refused: {}", r.face, r.cause.name())));
    }
    let loaded = region.outcome.map_err(|c| failed("neutral model read", format!("region {}: {}", region.id, c.name())))?;
    let keys = loaded.key_map();
    let model = &n.model;
    let face_index: std::collections::HashMap<&str, usize> = model.faces.iter().enumerate().map(|(i, f)| (f.id.as_str(), i)).collect();
    let edge_index: std::collections::HashMap<&str, usize> = model.edges.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
    let faces = pairs(&n.faces, |name| {
        let Some(&i) = face_index.get(name) else { return Vec::new() };
        keys.id_of(scx_cadir::key::key(scx_cadir::Kind::Face, i))
            .iter()
            .filter_map(|e| if let Entity::Face(f) = e { Some(*f) } else { None })
            .collect()
    });
    let edges = pairs(&n.edges, |name| {
        let Some(&i) = edge_index.get(name) else { return Vec::new() };
        keys.id_of(scx_cadir::key::key(scx_cadir::Kind::Edge, i))
            .iter()
            .filter_map(|e| if let Entity::Edge(x) = e { Some(*x) } else { None })
            .collect()
    });
    Ok(Received { body: ScxBody::hold(loaded.body), faces, edges })
}

/// A body given as STEP text, read by scx (lengths in mm where the file states no unit).
pub fn from_step(s: &StepBody) -> Result<Received, BackendError> {
    let parsed = crate::step_in::p21::parse(&s.text).map_err(|e| BackendError::Invalid(format!("STEP handed over: {e}")))?;
    let opts = scx_step::ReadOptions::default().assuming_units(scx_p21::units::Units::default());
    let import = with_cx(|cx| scx_step::import(&parsed.exchange, &opts, cx)).map_err(|e| failed("STEP read", e))?;
    if let Some(u) = import.unbuilt.first() {
        return Err(failed("STEP read", format!("body #{} not built: {}", u.entity, u.why)));
    }
    let built = one(import.built, "STEP bodies")?;
    let face_of: std::collections::HashMap<u64, Vec<FaceId>> = built.faces.iter().fold(Default::default(), |mut m, &(k, f)| {
        m.entry(k).or_insert_with(Vec::new).push(f);
        m
    });
    let edge_of: std::collections::HashMap<u64, Vec<EdgeId>> = built.edges.iter().fold(Default::default(), |mut m, &(k, e)| {
        m.entry(k).or_insert_with(Vec::new).push(e);
        m
    });
    let faces = s.faces.iter().flat_map(|&(id, k)| face_of.get(&k).into_iter().flatten().map(move |&f| (id, f))).collect();
    let edges = s.edges.iter().flat_map(|&(id, k)| edge_of.get(&k).into_iter().flatten().map(move |&e| (id, e))).collect();
    Ok(Received { body: ScxBody::hold(built.body), faces, edges })
}

/// `r` as the kernel interface hands it on: each scx face and edge by its index in the body's
/// order (its id in [`HeldBody::topology`]).
pub fn handed_over(r: Received) -> HandedOver {
    let ids = r.body.ids().clone();
    let faces: Vec<(u64, u64)> = r.faces.iter().filter_map(|&(o, f)| Some((o, ids.face_index(f)? as u64))).collect();
    let edges: Vec<(u64, u64)> = r.edges.iter().filter_map(|&(o, e)| Some((o, ids.edge_index(e)? as u64))).collect();
    // What comes from nothing the giver named: a seam the reading made.
    let made = |count: usize, named: &[(u64, u64)]| {
        let named: std::collections::BTreeSet<u64> = named.iter().map(|(_, to)| *to).collect();
        (0..count as u64).filter(|i| !named.contains(i)).collect::<Vec<_>>()
    };
    let (made_faces, made_edges) = (made(r.body.brep().faces().count(), &faces), made(r.body.brep().edges().count(), &edges));
    // scx reads every form of the model or refuses the body, so the reading loses no definition.
    HandedOver { body: std::sync::Arc::new(r.body), faces, edges, made_faces, made_edges, not_kept: Vec::new() }
}

/// An scx body in the neutral model, each face and edge named by its index (its id in
/// [`HeldBody::topology`]). A face on a procedural surface crosses as the surface's net and is named
/// in [`NeutralBody::not_kept`].
pub fn to_neutral(b: &ScxBody) -> Result<NeutralBody, BackendError> {
    let written = with_cx(|cx| scx_cadir::write(b.brep(), cx)).map_err(|e| failed("neutral model write", e.name()))?;
    let ids = b.ids();
    let faces: Vec<(u64, String)> = written.faces.iter().filter_map(|(f, name)| Some((ids.face_index(*f)? as u64, name.clone()))).collect();
    let nets: Vec<(u64, DefinitionKind)> =
        written.approximations.iter().filter_map(|a| Some((ids.face_index(a.face)? as u64, definition(a.of)))).collect();
    let edges = written.edges.iter().filter_map(|(e, name)| Some((ids.edge_index(*e)? as u64, name.clone()))).collect();
    let model = written.into_parts().0;
    let not_kept = not_carried(&model, &faces, &nets);
    Ok(NeutralBody { model, faces, edges, not_kept })
}

/// What a surface written as its net was.
fn definition(of: scx_cadir::Source) -> DefinitionKind {
    use scx_cadir::Source;
    match of {
        Source::Revolution => DefinitionKind::Revolution,
        Source::Extrusion => DefinitionKind::Extrusion,
        Source::Sweep => DefinitionKind::ScrewWall,
        Source::Blend => DefinitionKind::Blend,
        Source::Offset => DefinitionKind::Offset,
        // (a drafted wall, a surface carried through a volume map, and what scx adds later)
        _ => DefinitionKind::Construction,
    }
}

/// Every face on a surface that crossed as a net: `nets` names the first face of each surface, and
/// the other faces written on the same one are named with it.
fn not_carried(model: &scx_cadir::Model, faces: &[(u64, String)], nets: &[(u64, DefinitionKind)]) -> Vec<NotKept> {
    let surface: std::collections::HashMap<&str, &str> = model.faces.iter().map(|f| (f.id.as_str(), f.surface.as_str())).collect();
    let on = |name: &str| surface.get(name).copied();
    let kinds: std::collections::HashMap<&str, DefinitionKind> =
        nets.iter().filter_map(|(id, kind)| Some((on(&faces.iter().find(|(face, _)| face == id)?.1)?, *kind))).collect();
    faces
        .iter()
        .filter_map(|(id, name)| Some(NotKept { item: Item::Face(*id), kind: *kinds.get(on(name)?)?, reason: NotKeptReason::NotCarried }))
        .collect()
}

/// An scx body as STEP text, each face named by its index. The writer does not say which
/// `EDGE_CURVE` each edge is, so no edge is named.
pub fn to_step(b: &ScxBody) -> Result<StepBody, BackendError> {
    let body = b.as_body();
    let export = crate::step_out::step_export_bodies_with_face_ids(
        &[crate::step_out::ExportBody { name: "body".into(), body: &body, color: None }],
        &crate::step_out::StepHeader::default(),
    )
    .map_err(|e| failed("STEP write", e))?;
    let written = export.face_ids.into_iter().next().unwrap_or_default();
    let faces = written.into_iter().enumerate().filter(|&(_, k)| k != 0).map(|(i, k)| (i as u64, k)).collect();
    Ok(StepBody { text: export.text, faces, edges: Vec::new() })
}
