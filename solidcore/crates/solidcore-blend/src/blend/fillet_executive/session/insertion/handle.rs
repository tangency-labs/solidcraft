//! Compact [`OperandObject::Keyed`] handle packing for live fillet insertion.
//!
//! Sharing [`OperandObject`] with `solidcore-kernel`'s boolean/merge intersector eliminates
//! duplicate `TopologyIntersector<FilletObject>`, `ProtoTopologyManager<FilletObject>`,
//! `CurveClassification<FilletObject>`, `SurfaceCache<FilletObject>`, and `TrimSrfCache<FilletObject>`
//! monomorphizations while keeping [`FilletObject`] unchanged in all public and session APIs.

use super::super::{FilletBody, FilletObject};
use super::geometry::InsertionBody;
use crate::blend::fillet_executive::p3::IntersectorObject;
use crate::blend::fillet_geom::p1::FilletGeomId;
use crate::blend::fillet_solver::p2::SolverErrorObject;
use crate::geom::solution_array::OperandObject;
use crate::intersect::point_class::ClassObjectKind;
use crate::topology::{
    BrepId, EdgeId, EdgeuseId, FaceId, FaceuseId, LoopId, LoopuseId, RegionId, ShellId, VertexId,
    VertexuseId,
};
use crate::EntityRef;

const TAG_BODY: u8 = 1;
const TAG_TOPO: u8 = 2;
const TAG_CURVE: u8 = 3;
const TAG_UV_CURVE: u8 = 4;
const TAG_FACE_SURFACE: u8 = 5;
const TAG_INSERTION_CURVE: u8 = 6;
const TAG_BOUND_SURFACE: u8 = 7;
const TAG_INTERSECTOR: u8 = 8;
const TAG_OWNED_FILLET_SURF: u8 = 9;

const fn role_code(role: InsertionBody) -> u8 {
    match role {
        InsertionBody::Target => 0,
        InsertionBody::Pseudo => 1,
        InsertionBody::Intermediate => 2,
    }
}

const fn code_role(code: u8) -> Option<InsertionBody> {
    match code {
        0 => Some(InsertionBody::Target),
        1 => Some(InsertionBody::Pseudo),
        2 => Some(InsertionBody::Intermediate),
        _ => None,
    }
}

const fn entity_parts(entity: EntityRef) -> (u8, u32, ClassObjectKind) {
    match entity {
        EntityRef::Brep(id) => (0, id.index(), ClassObjectKind::Other),
        EntityRef::Shell(id) => (1, id.index(), ClassObjectKind::Other),
        EntityRef::Face(id) => (2, id.index(), ClassObjectKind::Face),
        EntityRef::Loop(id) => (3, id.index(), ClassObjectKind::Loop),
        EntityRef::Edge(id) => (4, id.index(), ClassObjectKind::Edge),
        EntityRef::Vertex(id) => (5, id.index(), ClassObjectKind::Vertex),
        EntityRef::Region(id) => (6, id.index(), ClassObjectKind::Region),
        EntityRef::Faceuse(id) => (7, id.index(), ClassObjectKind::Faceuse),
        EntityRef::Loopuse(id) => (8, id.index(), ClassObjectKind::Loopuse),
        EntityRef::Edgeuse(id) => (9, id.index(), ClassObjectKind::Edgeuse),
        EntityRef::Vertexuse(id) => (10, id.index(), ClassObjectKind::Vertexuse),
    }
}

const fn parts_entity(kind: u8, idx: u32) -> Option<EntityRef> {
    match kind {
        0 => Some(EntityRef::Brep(BrepId::from_index(idx))),
        1 => Some(EntityRef::Shell(ShellId::from_index(idx))),
        2 => Some(EntityRef::Face(FaceId::from_index(idx))),
        3 => Some(EntityRef::Loop(LoopId::from_index(idx))),
        4 => Some(EntityRef::Edge(EdgeId::from_index(idx))),
        5 => Some(EntityRef::Vertex(VertexId::from_index(idx))),
        6 => Some(EntityRef::Region(RegionId::from_index(idx))),
        7 => Some(EntityRef::Faceuse(FaceuseId::from_index(idx))),
        8 => Some(EntityRef::Loopuse(LoopuseId::from_index(idx))),
        9 => Some(EntityRef::Edgeuse(EdgeuseId::from_index(idx))),
        10 => Some(EntityRef::Vertexuse(VertexuseId::from_index(idx))),
        _ => None,
    }
}

const fn keyed(key: u64, class_kind: ClassObjectKind) -> OperandObject {
    OperandObject::Keyed {
        key,
        class_kind,
        ivl: None,
    }
}

const fn tag_of(key: u64) -> u8 {
    (key >> 56) as u8
}

const fn role_of(key: u64) -> Option<InsertionBody> {
    code_role(((key >> 48) & 0xFF) as u8)
}

const fn kind_of(key: u64) -> u8 {
    ((key >> 40) & 0xFF) as u8
}

const fn idx_of(key: u64) -> u32 {
    key as u32
}

/// Pack an insertion body handle.
#[must_use]
pub(crate) const fn pack_body(role: InsertionBody) -> OperandObject {
    keyed(
        ((TAG_BODY as u64) << 56) | ((role_code(role) as u64) << 48),
        ClassObjectKind::Other,
    )
}

/// Pack a body-qualified topology entity (`EntityRef::Brep` normalizes to [`pack_body`]).
#[must_use]
pub(crate) const fn pack_topology(role: InsertionBody, entity: EntityRef) -> OperandObject {
    if matches!(entity, EntityRef::Brep(_)) {
        return pack_body(role);
    }
    let (kind, idx, class_kind) = entity_parts(entity);
    let key = ((TAG_TOPO as u64) << 56)
        | ((role_code(role) as u64) << 48)
        | ((kind as u64) << 40)
        | (idx as u64);
    keyed(key, class_kind)
}

/// Pack a body-qualified edge curve handle.
#[must_use]
pub(crate) const fn pack_curve(role: InsertionBody, edge: EdgeId) -> OperandObject {
    let key = ((TAG_CURVE as u64) << 56) | ((role_code(role) as u64) << 48) | (edge.index() as u64);
    keyed(key, ClassObjectKind::Curve)
}

/// Pack a body-qualified edge-use UV trim curve handle.
#[must_use]
pub(crate) const fn pack_uv_curve(role: InsertionBody, eu: EdgeuseId) -> OperandObject {
    let key =
        ((TAG_UV_CURVE as u64) << 56) | ((role_code(role) as u64) << 48) | (eu.index() as u64);
    keyed(key, ClassObjectKind::Curve)
}

/// Pack a body-qualified face surface handle.
#[must_use]
pub(crate) const fn pack_face_surface(role: InsertionBody, face: FaceId) -> OperandObject {
    let key = ((TAG_FACE_SURFACE as u64) << 56)
        | ((role_code(role) as u64) << 48)
        | (face.index() as u64);
    keyed(key, ClassObjectKind::Surface)
}

/// Pack an operation-owned insertion curve copy `(store_id, slot)`.
#[must_use]
pub(crate) fn pack_insertion_curve(store_id: u32, slot: usize) -> OperandObject {
    let key = (u64::from(TAG_INSERTION_CURVE) << 56)
        | (u64::from(store_id & 0x00FF_FFFF) << 32)
        | u64::from(slot as u32);
    keyed(key, ClassObjectKind::Curve)
}

/// Pack a bound original surface slot on [`super::geometry::InsertionGeometry`].
#[must_use]
pub(crate) fn pack_bound_surface(slot: usize) -> OperandObject {
    let key = (u64::from(TAG_BOUND_SURFACE) << 56) | u64::from(slot as u32);
    keyed(key, ClassObjectKind::Surface)
}

/// Pack the session's retained topology intersector identity.
#[must_use]
pub(crate) const fn pack_intersector() -> OperandObject {
    keyed((TAG_INTERSECTOR as u64) << 56, ClassObjectKind::Other)
}

/// Pack an unowned fillet surface identity (`FilletSurfaceStorage::Owned(g)`).
#[must_use]
pub(crate) const fn pack_owned_fillet_surface(geom: FilletGeomId) -> OperandObject {
    keyed(
        ((TAG_OWNED_FILLET_SURF as u64) << 56) | (geom.0 as u64),
        ClassObjectKind::Other,
    )
}

/// Unpack a body or topology entity handle.
#[must_use]
pub(crate) const fn unpack_topology(object: OperandObject) -> Option<(InsertionBody, EntityRef)> {
    let OperandObject::Keyed { key, .. } = object else {
        return None;
    };
    match tag_of(key) {
        TAG_BODY => match role_of(key) {
            Some(role) => Some((role, EntityRef::Brep(BrepId::from_index(0)))),
            None => None,
        },
        TAG_TOPO => match (role_of(key), parts_entity(kind_of(key), idx_of(key))) {
            (Some(role), Some(entity)) => Some((role, entity)),
            _ => None,
        },
        _ => None,
    }
}

/// Unpack an edge curve handle.
#[must_use]
pub(crate) const fn unpack_curve(object: OperandObject) -> Option<(InsertionBody, EdgeId)> {
    let OperandObject::Keyed { key, .. } = object else {
        return None;
    };
    if tag_of(key) != TAG_CURVE {
        return None;
    }
    match role_of(key) {
        Some(role) => Some((role, EdgeId::from_index(idx_of(key)))),
        None => None,
    }
}

/// Unpack an edge-use UV trim curve handle.
#[must_use]
pub(crate) const fn unpack_uv_curve(object: OperandObject) -> Option<(InsertionBody, EdgeuseId)> {
    let OperandObject::Keyed { key, .. } = object else {
        return None;
    };
    if tag_of(key) != TAG_UV_CURVE {
        return None;
    }
    match role_of(key) {
        Some(role) => Some((role, EdgeuseId::from_index(idx_of(key)))),
        None => None,
    }
}

/// Unpack a face surface handle.
#[must_use]
pub(crate) const fn unpack_face_surface(object: OperandObject) -> Option<(InsertionBody, FaceId)> {
    let OperandObject::Keyed { key, .. } = object else {
        return None;
    };
    if tag_of(key) != TAG_FACE_SURFACE {
        return None;
    }
    match role_of(key) {
        Some(role) => Some((role, FaceId::from_index(idx_of(key)))),
        None => None,
    }
}

/// Unpack an operation-owned insertion curve copy `(store_id, slot)`.
#[must_use]
pub(crate) const fn unpack_insertion_curve(object: OperandObject) -> Option<(u32, usize)> {
    let OperandObject::Keyed { key, .. } = object else {
        return None;
    };
    if tag_of(key) != TAG_INSERTION_CURVE {
        return None;
    }
    let store_id = ((key >> 32) & 0x00FF_FFFF) as u32;
    Some((store_id, idx_of(key) as usize))
}

/// Unpack a bound original surface slot.
#[must_use]
pub(crate) const fn unpack_bound_surface(object: OperandObject) -> Option<usize> {
    let OperandObject::Keyed { key, .. } = object else {
        return None;
    };
    if tag_of(key) != TAG_BOUND_SURFACE {
        return None;
    }
    Some(idx_of(key) as usize)
}

impl IntersectorObject for FilletObject {
    type Handle = OperandObject;

    fn into_intersector(self) -> Option<OperandObject> {
        match self {
            Self::Body(FilletBody::Target) => Some(pack_body(InsertionBody::Target)),
            Self::Body(FilletBody::Pseudo) => Some(pack_body(InsertionBody::Pseudo)),
            Self::IntermediateBrep => Some(pack_body(InsertionBody::Intermediate)),
            Self::Topology(FilletBody::Target, e) => Some(pack_topology(InsertionBody::Target, e)),
            Self::Topology(FilletBody::Pseudo, e) => Some(pack_topology(InsertionBody::Pseudo, e)),
            Self::IntermediateTopology(e) => Some(pack_topology(InsertionBody::Intermediate, e)),
            Self::Curve(FilletBody::Target, e) => Some(pack_curve(InsertionBody::Target, e)),
            Self::Curve(FilletBody::Pseudo, e) => Some(pack_curve(InsertionBody::Pseudo, e)),
            Self::IntermediateCurve(e) => Some(pack_curve(InsertionBody::Intermediate, e)),
            Self::UvCurve(FilletBody::Target, eu) => Some(pack_uv_curve(InsertionBody::Target, eu)),
            Self::UvCurve(FilletBody::Pseudo, eu) => Some(pack_uv_curve(InsertionBody::Pseudo, eu)),
            Self::IntermediateUvCurve(eu) => Some(pack_uv_curve(InsertionBody::Intermediate, eu)),
            Self::FaceSurface(role, face) => Some(pack_face_surface(role, face)),
            Self::Intersector => Some(pack_intersector()),
            Self::SolverError(SolverErrorObject::FilletSurface(g)) => {
                Some(pack_owned_fillet_surface(g))
            }
            _ => None,
        }
    }

    fn from_intersector(handle: OperandObject) -> Option<Self> {
        let OperandObject::Keyed { key, .. } = handle else {
            return None;
        };
        match tag_of(key) {
            TAG_BODY => Some(match role_of(key)? {
                InsertionBody::Target => Self::Body(FilletBody::Target),
                InsertionBody::Pseudo => Self::Body(FilletBody::Pseudo),
                InsertionBody::Intermediate => Self::IntermediateBrep,
            }),
            TAG_TOPO => {
                let entity = parts_entity(kind_of(key), idx_of(key))?;
                Some(match role_of(key)? {
                    InsertionBody::Target => Self::Topology(FilletBody::Target, entity),
                    InsertionBody::Pseudo => Self::Topology(FilletBody::Pseudo, entity),
                    InsertionBody::Intermediate => Self::IntermediateTopology(entity),
                })
            }
            TAG_CURVE => {
                let id = EdgeId::from_index(idx_of(key));
                Some(match role_of(key)? {
                    InsertionBody::Target => Self::Curve(FilletBody::Target, id),
                    InsertionBody::Pseudo => Self::Curve(FilletBody::Pseudo, id),
                    InsertionBody::Intermediate => Self::IntermediateCurve(id),
                })
            }
            TAG_UV_CURVE => {
                let id = EdgeuseId::from_index(idx_of(key));
                Some(match role_of(key)? {
                    InsertionBody::Target => Self::UvCurve(FilletBody::Target, id),
                    InsertionBody::Pseudo => Self::UvCurve(FilletBody::Pseudo, id),
                    InsertionBody::Intermediate => Self::IntermediateUvCurve(id),
                })
            }
            TAG_FACE_SURFACE => Some(Self::FaceSurface(
                role_of(key)?,
                FaceId::from_index(idx_of(key)),
            )),
            TAG_INTERSECTOR => Some(Self::Intersector),
            TAG_OWNED_FILLET_SURF => Some(Self::SolverError(SolverErrorObject::FilletSurface(
                FilletGeomId(idx_of(key)),
            ))),
            _ => None,
        }
    }
}
