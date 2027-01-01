//! A body scx holds, as SolidCraft reads it.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use scx_brep::{Brep, Changes, Document, EdgeId, EdgeShape, FaceId, FaceSide, RegionId, VertexId};
use scx_num::frame::Sense;
use scx_num::math::{Affine, det3};
use scx_num::vector3d::{Point3, Vec3};
use scx_surface::{Definition, Motion, Surface};
use solidcraft_kernel_api::history::{Change, FaceOrigin, FaceProv};
use solidcraft_kernel_api::neutral::Model;
use solidcraft_kernel_api::{
    BackendError, BackendId, DefinitionKind, Exported, HeldBody, HeldCurve, HeldEdge, HeldFace, HeldHistory, HeldLoop, HeldRegion, HeldShell,
    HeldTopology, Item, NeutralBody, NotKept, NotKeptReason, Note, StoredBody,
};

use crate::call::with_cx;
use crate::refusal::{fault, sorted};
use crate::{NAME, held, history, store};

/// How far from square and unit length a matrix's axes may be and still be a rotation.
const RIGID: f64 = 1e-9;

/// A body scx holds, with the history of the operation that made it.
///
/// Its faces, edges and vertices are named by their place in scx's id order (`Ids`).
#[derive(Debug)]
pub struct ScxBody {
    body: Brep,
    ids: Ids,
    history: Option<HeldHistory>,
    /// What scx has to say about the operation that made it.
    notes: Vec<Note>,
    /// The edges a face was split along on purpose, or pieces of such: the faces on either side stay
    /// two, though they lie on one surface.
    split_lines: BTreeSet<EdgeId>,
}

/// A body's faces, edges and vertices in scx's id order.
///
/// scx closes a face's loop at a pole (a sphere's) with a collapsed edge: no curve, both ends the
/// pole. That is how scx holds the loop and no edge of the shape, so it is left out here, and with it
/// from everything the interface is told of the body.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Ids {
    pub(crate) faces: Vec<FaceId>,
    pub(crate) edges: Vec<EdgeId>,
    vertices: Vec<VertexId>,
}

impl Ids {
    fn of(body: &Brep) -> Ids {
        Ids {
            faces: body.faces().map(|f| f.id()).collect(),
            edges: body.edges().filter(|e| !matches!(e.shape(), EdgeShape::Collapsed)).map(|e| e.id()).collect(),
            vertices: body.vertices().map(|v| v.id()).collect(),
        }
    }

    pub(crate) fn face(&self, id: FaceId) -> Result<u64, BackendError> {
        place(&self.faces, id, "face")
    }

    pub(crate) fn edge(&self, id: EdgeId) -> Result<u64, BackendError> {
        place(&self.edges, id, "edge")
    }

    fn vertex(&self, id: VertexId) -> Result<u64, BackendError> {
        place(&self.vertices, id, "vertex")
    }
}

/// Where `id` is in `ids`, which are in order.
fn place<T: Ord>(ids: &[T], id: T, what: &str) -> Result<u64, BackendError> {
    let at = ids.binary_search(&id).map_err(|_| fault("numbering", format_args!("a {what} the body does not list")))?;
    Ok(at as u64)
}

/// What a surface the neutral model holds only as a net is.
fn definition(surface: &Surface) -> DefinitionKind {
    let Surface::Procedural(made) = surface else { return DefinitionKind::Construction };
    match made.definition() {
        Definition::Revolution(_) => DefinitionKind::Revolution,
        Definition::Extrusion(_) => DefinitionKind::Extrusion,
        Definition::Sweep(sweep) if matches!(sweep.motion(), Motion::Screw(_)) => DefinitionKind::ScrewWall,
        Definition::Blend(_) => DefinitionKind::Blend,
        Definition::Offset(_) => DefinitionKind::Offset,
        // A profile carried along a path by more than a screw motion, a drafted wall, a face bent with
        // its body, and any kind scx adds later.
        _ => DefinitionKind::Construction,
    }
}

impl ScxBody {
    /// `body` with no history.
    pub(crate) fn hold(body: Brep) -> ScxBody {
        ScxBody { ids: Ids::of(&body), body, history: None, notes: Vec::new(), split_lines: BTreeSet::new() }
    }

    /// `body` made from no other: every edge new, and each face with its roles in `roles` (a wall over
    /// several segments of a profile has one for each).
    pub(crate) fn from_nothing(body: Brep, roles: &[(FaceId, FaceOrigin)]) -> Result<ScxBody, BackendError> {
        ScxBody::from_nothing_and(body, roles, &[])
    }

    /// [`ScxBody::from_nothing`] with `bare`, the faces that came from no part of what was drawn.
    pub(crate) fn from_nothing_and(body: Brep, roles: &[(FaceId, FaceOrigin)], bare: &[FaceId]) -> Result<ScxBody, BackendError> {
        let mut made = ScxBody::hold(body);
        let mut of: HashMap<FaceId, BTreeSet<FaceOrigin>> = HashMap::new();
        for &(face, origin) in roles {
            of.entry(face).or_default().insert(origin);
        }
        for &face in bare {
            of.entry(face).or_default();
        }
        let mut faces = Vec::with_capacity(made.ids.faces.len());
        for (place, id) in (0..).zip(&made.ids.faces) {
            let origins = of.remove(id).ok_or_else(|| fault("numbering", format_args!("face {place} of the new body has no role")))?;
            faces.push((place, FaceProv { origins: origins.into_iter().collect(), change: Change::Generated }));
        }
        let edges = (0..).zip(&made.ids.edges).map(|(place, _)| (place, Vec::new())).collect();
        made.history = Some(HeldHistory { operands: 0, faces, edges });
        Ok(made)
    }

    /// `body` made from `operands` with scx's `changes`: with its history over them ([`history::of`],
    /// where `own` is explained).
    pub(crate) fn from_operands(
        body: Brep,
        changes: &Changes,
        operands: &[&ScxBody],
        own: impl Fn(FaceId) -> Option<FaceProv>,
    ) -> Result<ScxBody, BackendError> {
        let mut made = ScxBody::hold(body);
        made.history = Some(history::of(&made, changes, operands, own)?);
        made.split_lines = history::split_lines(&made, changes, operands);
        Ok(made)
    }

    /// The body with what scx says of the operation that made it.
    pub(crate) fn with_notes(self, notes: Vec<Note>) -> ScxBody {
        ScxBody { notes, ..self }
    }

    /// The body with `lines`, edges of it that a face was split along on purpose, beside those it has.
    pub(crate) fn with_split_lines(mut self, lines: impl IntoIterator<Item = EdgeId>) -> ScxBody {
        self.split_lines.extend(lines);
        self
    }

    pub(crate) fn split_lines(&self) -> &BTreeSet<EdgeId> {
        &self.split_lines
    }

    /// Where the body's faces and edges are in scx's id order.
    pub(crate) fn ids(&self) -> &Ids {
        &self.ids
    }

    /// The empty space a closed sheet encloses at its face `face`, and whether the face looks into it.
    /// `None` for a face of a solid, of an open sheet, and of a closed one that doesn't tell its inside
    /// from the outside.
    #[cfg_attr(not(test), expect(dead_code, reason = "for the operations on sheets"))]
    pub(crate) fn encloses(&self, face: FaceId) -> Option<(RegionId, bool)> {
        let face = self.body.face(face)?;
        let [front, back] = [FaceSide::Front, FaceSide::Back].map(|side| face.shell(side).region());
        match [front.is_outside(), back.is_outside()] {
            [true, false] if !back.is_solid() => Some((back.id(), false)),
            [false, true] if !front.is_solid() => Some((front.id(), true)),
            _ => None,
        }
    }

    /// The body as scx has it.
    pub fn brep(&self) -> &Brep {
        &self.body
    }

    /// Regions in scx's order, the infinite one first (the interface never calls that one a void),
    /// and each face of a shell with whether its normal points out of the material: the same in the
    /// two regions a closed shell lies between.
    fn walk(&self) -> Result<HeldTopology, BackendError> {
        let ids = &self.ids;
        let mut regions = Vec::new();
        for region in self.body.regions() {
            let mut shells = Vec::new();
            // The side of a face with its normal out of the material, as this region meets it.
            let outward = if region.is_solid() { FaceSide::Back } else { FaceSide::Front };
            for shell in region.shells() {
                let mut faces = shell.faces().map(|(f, side)| Ok((ids.face(f.id())?, side == outward))).collect::<Result<Vec<_>, BackendError>>()?;
                // A sheet's face has both its sides in one shell, front first: the interface lists it once.
                faces.dedup_by_key(|&mut (face, _)| face);
                let wires = shell.wires().map(|e| ids.edge(e.id())).collect::<Result<Vec<_>, _>>()?;
                let lone = shell.lone_vertices().map(|v| ids.vertex(v.id())).collect::<Result<Vec<_>, _>>()?;
                if !faces.is_empty() {
                    shells.push(HeldShell::Faces { faces, wires });
                } else if !wires.is_empty() {
                    shells.push(HeldShell::Wire { edges: wires });
                }
                shells.extend(lone.into_iter().map(|vertex| HeldShell::Vertex { vertex }));
            }
            regions.push(HeldRegion { shells, void: !region.is_solid() && !region.is_outside() });
        }
        let mut faces = Vec::with_capacity(ids.faces.len());
        for face in self.body.faces() {
            let mut loops = Vec::new();
            for l in face.loops() {
                let mut uses = Vec::new();
                let mut pole = None;
                for u in l.uses() {
                    let edge = u.edge();
                    if matches!(edge.shape(), EdgeShape::Collapsed) {
                        pole = Some(edge.start().id());
                    } else {
                        uses.push((ids.edge(edge.id())?, u.sense() == Sense::Forward));
                    }
                }
                loops.push(match pole {
                    Some(pole) if uses.is_empty() => HeldLoop::Vertex(ids.vertex(pole)?),
                    _ => HeldLoop::Edges(uses),
                });
            }
            faces.push(HeldFace { id: ids.face(face.id())?, loops });
        }
        let mut edges = Vec::with_capacity(ids.edges.len());
        for (id, &edge) in (0..).zip(&ids.edges) {
            let edge = self.body.edge(edge).ok_or_else(|| fault("numbering", format_args!("the body has no edge {id}")))?;
            let [start, end] = edge.ends();
            edges.push(HeldEdge { id, vertices: [ids.vertex(start)?, ids.vertex(end)?] });
        }
        Ok(HeldTopology { regions, faces, edges })
    }

    fn write_neutral(&self) -> Result<NeutralBody, BackendError> {
        let what = "write in the neutral model";
        let written = with_cx(what, &Document::default(), |cx| scx_cadir::write(&self.body, cx).map_err(|e| sorted(what, e.kind(), e.name())))?;
        let faces = written.faces.iter().map(|(f, name)| Ok((self.ids.face(*f)?, name.clone()))).collect::<Result<_, BackendError>>()?;
        let edges = written.edges.iter().map(|(e, name)| Ok((self.ids.edge(*e)?, name.clone()))).collect::<Result<_, BackendError>>()?;
        let nets: Vec<FaceId> = written.approximations.iter().map(|net| net.face).collect();
        let names = written.faces.clone();
        let model = written.into_parts().0;
        let not_kept = self.not_carried(&model, &names, &nets)?;
        Ok(NeutralBody { model, faces, edges, not_kept })
    }

    /// The faces `model` holds only as a net of what scx has, each with what its surface is. `names`
    /// are the model's faces, and `nets` the first face on each such net.
    fn not_carried(&self, model: &Model, names: &[(FaceId, String)], nets: &[FaceId]) -> Result<Vec<NotKept>, BackendError> {
        let on: HashMap<&str, &str> = model.faces.iter().map(|f| (f.id.as_str(), f.surface.as_str())).collect();
        let surface = |name: &str| on.get(name).copied().ok_or_else(|| fault("numbering", format_args!("the model has no face {name}")));
        let mut kinds = HashMap::new();
        for (face, name) in names.iter().filter(|(face, _)| nets.contains(face)) {
            let face = self.body.face(*face).ok_or_else(|| fault("numbering", "a face the body does not have"))?;
            kinds.insert(surface(name)?, definition(face.surface()));
        }
        let mut lost = Vec::new();
        for (face, name) in names {
            if let Some(&kind) = kinds.get(surface(name)?) {
                lost.push(NotKept { item: Item::Face(self.ids.face(*face)?), kind, reason: NotKeptReason::NotCarried });
            }
        }
        Ok(lost)
    }

    fn placed(&self, by: &Affine) -> Result<ScxBody, BackendError> {
        let doc = Document::default();
        let mut draft = self.body.edit();
        draft.transform(by, &doc).map_err(|e| sorted("move", e.kind(), e))?;
        let (body, _) = draft.finish(&doc).map_err(|e| sorted("move", e.kind(), e))?;
        let moved = ScxBody::hold(body);
        // Numbered as before, or the move's history would not be the identity.
        if moved.ids != self.ids {
            return Err(fault("move", "the moved body is numbered afresh"));
        }
        Ok(ScxBody { split_lines: self.split_lines.clone(), ..moved })
    }
}

impl HeldBody for ScxBody {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn export(&self) -> Result<Exported, BackendError> {
        Err(BackendError::Unsupported("scx writes no record: it gives the body in the neutral model".into()))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn to_neutral(&self) -> Option<Result<NeutralBody, BackendError>> {
        Some(self.write_neutral())
    }

    fn face_normal_at(&self, face: u64, point: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        Some(self.normal(face, point))
    }

    fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
        Some(self.curve(edge).map(|curve| Box::new(curve) as Box<dyn HeldCurve>))
    }

    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        Some(self.walk())
    }

    fn history(&self) -> Option<Result<HeldHistory, BackendError>> {
        self.history.clone().map(Ok)
    }

    fn notes(&self) -> Vec<Note> {
        self.notes.clone()
    }

    fn store(&self) -> Option<Result<StoredBody, BackendError>> {
        Some(store::write(self))
    }

    fn moved(&self, matrix: [[f64; 4]; 4]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let [x, y, z, shift] = matrix;
        if [x[3], y[3], z[3], shift[3]] != [0.0, 0.0, 0.0, 1.0] {
            return None;
        }
        let axis = |v: [f64; 4]| Vec3::new(v[0], v[1], v[2]);
        let by = Affine::from_axes(axis(x), axis(y), axis(z), Point3::new(shift[0], shift[1], shift[2]));
        // A mirror image keeps the axes square and turns the body inside out.
        if !by.is_rigid(RIGID) || det3(&[x, y, z]) < 0.0 {
            return None;
        }
        Some(held(self.placed(&by)))
    }
}
