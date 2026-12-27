//! Borrowed, owner-local geometry for the primitive rotational-axis classifier.
//!
//! Upstream: `source/SMLib/src/SmPrimitiveCreation.cpp`,
//! `source/SMLib/src/SmFace.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `axis_inside_face` | the `SmFace::CurveOnClassify` axis check in `SmPrimitiveCreation::CreateRotationalSweep` |
//! | `Geometry`, `Handle` | caller-owned object and topology resolution for classification |
//!
//! Deviations: borrowed typed handles replace object pointers. The classification
//! runs on the face's B-rep in place (`curve_on_classify_mut`); the gaps this
//! adapter answers through `ClassGeometry::vertex_face_gap` (a `&self` query) are
//! computed on a private copy of it, so those lazy gap updates are not kept. No classification algorithm or recursion is introduced; decisions
//! use the existing curve/face classifier and its interval midpoint classes.

use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::object::ObjectRef;
use crate::geom::solution_array::OperandObject;
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::curve_class::p5::ClassGeometryMut;
use crate::intersect::point_class::{
    curve_on_classify_mut_operand, ClassGeometry, ClassObjectKind, PointClassType,
};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::face::p2::{CurveOnClassifyBrep, CurveOnClassifyObjects, FaceBrep};
use crate::surface::surface::Surface;
use crate::surface::volume::Volume;
use crate::topology::{
    Brep, EdgeId, EdgeuseId, FaceId, FaceuseId, LoopId, LoopuseId, RegionId, ShellId, VertexId,
    VertexuseId,
};

type Handle = OperandObject;

const TAG_AXIS: u8 = 1;
const TAG_EDGE_CURVE: u8 = 2;
const TAG_TRIM: u8 = 3;
const TAG_SURFACE: u8 = 4;
const TAG_FACE: u8 = 5;
const TAG_EDGE: u8 = 6;
const TAG_VERTEX: u8 = 7;
const TAG_LOOP: u8 = 8;
const TAG_FACEUSE: u8 = 9;
const TAG_LOOPUSE: u8 = 10;
const TAG_EDGEUSE: u8 = 11;
const TAG_VERTEXUSE: u8 = 12;
const TAG_REGION: u8 = 13;
const TAG_SHELL: u8 = 14;
const TAG_BREP: u8 = 15;

const fn pack(tag: u8, id: u32, kind: ClassObjectKind) -> Handle {
    OperandObject::keyed(((tag as u64) << 32) | (id as u64), kind, None)
}

const fn unpack(o: Handle) -> (u8, u32) {
    let raw = o.tag();
    (((raw >> 32) & 0xff) as u8, (raw & 0xffff_ffff) as u32)
}

const AXIS_HANDLE: Handle = pack(TAG_AXIS, 0, ClassObjectKind::Curve);

const fn topo_handle(e: EntityRef) -> Handle {
    match e {
        EntityRef::Face(id) => pack(TAG_FACE, id.index(), ClassObjectKind::Face),
        EntityRef::Edge(id) => pack(TAG_EDGE, id.index(), ClassObjectKind::Edge),
        EntityRef::Vertex(id) => pack(TAG_VERTEX, id.index(), ClassObjectKind::Vertex),
        EntityRef::Loop(id) => pack(TAG_LOOP, id.index(), ClassObjectKind::Loop),
        EntityRef::Faceuse(id) => pack(TAG_FACEUSE, id.index(), ClassObjectKind::Faceuse),
        EntityRef::Loopuse(id) => pack(TAG_LOOPUSE, id.index(), ClassObjectKind::Loopuse),
        EntityRef::Edgeuse(id) => pack(TAG_EDGEUSE, id.index(), ClassObjectKind::Edgeuse),
        EntityRef::Vertexuse(id) => pack(TAG_VERTEXUSE, id.index(), ClassObjectKind::Vertexuse),
        EntityRef::Region(id) => pack(TAG_REGION, id.index(), ClassObjectKind::Region),
        EntityRef::Shell(id) => pack(TAG_SHELL, id.index(), ClassObjectKind::Other),
        EntityRef::Brep(id) => pack(TAG_BREP, id.index(), ClassObjectKind::Other),
    }
}

const fn handle_topo(o: Handle) -> Option<EntityRef> {
    let (tag, id) = unpack(o);
    match tag {
        TAG_FACE => Some(EntityRef::Face(FaceId::from_index(id))),
        TAG_EDGE => Some(EntityRef::Edge(EdgeId::from_index(id))),
        TAG_VERTEX => Some(EntityRef::Vertex(VertexId::from_index(id))),
        TAG_LOOP => Some(EntityRef::Loop(LoopId::from_index(id))),
        TAG_FACEUSE => Some(EntityRef::Faceuse(FaceuseId::from_index(id))),
        TAG_LOOPUSE => Some(EntityRef::Loopuse(LoopuseId::from_index(id))),
        TAG_EDGEUSE => Some(EntityRef::Edgeuse(EdgeuseId::from_index(id))),
        TAG_VERTEXUSE => Some(EntityRef::Vertexuse(VertexuseId::from_index(id))),
        TAG_REGION => Some(EntityRef::Region(RegionId::from_index(id))),
        TAG_SHELL => Some(EntityRef::Shell(ShellId::from_index(id))),
        TAG_BREP => Some(EntityRef::Brep(crate::topology::BrepId::from_index(id))),
        _ => None,
    }
}

struct Geometry<'a> {
    kernel: &'a Kernel,
    brep: &'a mut Brep,
    axis: &'a Curve,
}

impl ClassGeometry<Handle> for Geometry<'_> {
    fn curve(&self, o: Handle) -> Option<&Curve> {
        match unpack(o) {
            (TAG_AXIS, 0) => Some(self.axis),
            (TAG_EDGE_CURVE, e) => self.brep.edge(EdgeId::from_index(e)).ok()?.curve.as_ref(),
            (TAG_TRIM, eu) => {
                crate::topology::edgeuse::p1::uv_trim_curve(&*self.brep, EdgeuseId::from_index(eu))
                    .ok()?
                    .0
            }
            _ => None,
        }
    }
    fn surface(&self, o: Handle) -> Option<&Surface> {
        if let (TAG_SURFACE, f) = unpack(o) {
            self.brep.face(FaceId::from_index(f)).ok()?.surface.as_ref()
        } else {
            None
        }
    }
    fn volume(&self, _: Handle) -> Option<&Volume> {
        None
    }
    fn point(&self, _: Handle) -> Option<Point3> {
        None
    }
    fn classification_vertex_point(&self, o: Handle) -> Option<Point3> {
        if let Some(EntityRef::Vertex(v)) = handle_topo(o) {
            Some(self.brep.vertex(v).ok()?.point)
        } else {
            None
        }
    }
    fn topology_zone_tol_3d(&self, o: Handle) -> Option<f64> {
        match handle_topo(o) {
            Some(EntityRef::Vertex(v)) => Some(self.brep.vertex(v).ok()?.tolerance),
            Some(EntityRef::Edge(e)) => Some(self.brep.edge(e).ok()?.tolerance),
            Some(EntityRef::Face(f)) => Some(self.brep.face(f).ok()?.tolerance),
            _ => None,
        }
    }
    fn topology_entity(&self, o: Handle) -> Option<(&Brep, EntityRef)> {
        handle_topo(o).map(|e| (&*self.brep, e))
    }
    fn topology_handle(&self, e: EntityRef) -> Option<Handle> {
        Some(topo_handle(e))
    }
    fn owner_of(&self, owner: ObjectRef) -> Option<ObjectRef> {
        // Owner topology resolves directly through topology_entity/handle. Curves
        // passed here have no additional generating-curve owner chain.
        let _ = owner;
        None
    }
    fn vertex_face_gap(&self, vertex: Handle, _: &Surface, face: Option<Handle>) -> Option<f64> {
        let Some(EntityRef::Vertex(v)) = handle_topo(vertex) else {
            return None;
        };
        let Some(EntityRef::Face(f)) = handle_topo(face?) else {
            return None;
        };
        for &vu in &self.brep.vertex(v).ok()?.vertexuses {
            let Some(fu) = crate::topology::vertexuse::faceuse(&*self.brep, vu).ok()? else {
                continue;
            };
            if self.brep.faceuse(fu).ok()?.face != Some(f) {
                continue;
            }
            // As query::face's boundary views do, retain lazy gap mutations in a
            // private topology snapshot while evaluating under the real kernel.
            let mut snapshot = self.brep.clone_standing_for_self().ok()?;
            return crate::topology::vertexuse::vertex_face_gap(
                self.kernel,
                &mut snapshot,
                vu,
                false,
            )
            .ok()
            .map(|gap| gap.map_or(0.0, |g| g.gap_3d));
        }
        None
    }
}

impl CurveOnClassifyObjects<Handle> for Geometry<'_> {
    fn face(&self, f: FaceId) -> Handle {
        topo_handle(EntityRef::Face(f))
    }
    fn vertex(&self, v: VertexId) -> Handle {
        topo_handle(EntityRef::Vertex(v))
    }
    fn edge(&self, e: EdgeId) -> Handle {
        topo_handle(EntityRef::Edge(e))
    }
    fn vertexuse(&self, v: VertexuseId) -> Handle {
        topo_handle(EntityRef::Vertexuse(v))
    }
    fn edgeuse(&self, e: EdgeuseId) -> Handle {
        topo_handle(EntityRef::Edgeuse(e))
    }
    fn edge_curve(&self, e: EdgeId) -> Handle {
        pack(TAG_EDGE_CURVE, e.index(), ClassObjectKind::Curve)
    }
    fn trim_curve(&self, e: EdgeuseId) -> Handle {
        pack(TAG_TRIM, e.index(), ClassObjectKind::Curve)
    }
    fn face_surface(&self, f: FaceId) -> Option<Handle> {
        self.brep
            .face(f)
            .ok()?
            .surface
            .as_ref()
            .map(|_| pack(TAG_SURFACE, f.index(), ClassObjectKind::Surface))
    }
    fn loop_id(&self, o: Handle) -> Option<LoopId> {
        if let Some(EntityRef::Loop(l)) = handle_topo(o) {
            Some(l)
        } else {
            None
        }
    }
}

impl ClassGeometryMut<Handle> for Geometry<'_> {
    fn curve_mut(&mut self, _o: Handle) -> Option<&mut Curve> {
        // the axis is the caller's (read-only); ClassifyFaceInterval does not edit it
        None
    }
    fn topology_entity_mut(&mut self, o: Handle) -> Option<(&mut Brep, EntityRef)> {
        let (_, e) = self.topology_entity(o)?;
        Some((&mut *self.brep, e))
    }
}

impl FaceBrep for Geometry<'_> {
    fn brep(&self) -> &Brep {
        self.brep
    }
}

impl CurveOnClassifyBrep<Handle> for Geometry<'_> {
    fn brep_mut(&mut self) -> &mut Brep {
        self.brep
    }
}

pub(crate) fn axis_inside_face(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    axis: &Curve,
) -> Result<bool> {
    let tolerance = b.face(face)?.tolerance;
    let mut geometry = Geometry {
        kernel: k,
        brep: b,
        axis,
    };
    let mut cc = CurveClassification::with_curve_interval(
        k,
        AXIS_HANDLE,
        axis.natural_interval(),
        tolerance,
    );
    curve_on_classify_mut_operand(k, face, &mut geometry, true, &mut cc, false, true, true)?;
    Ok(cc
        .intervals()
        .iter()
        .any(|i| i.mid.point_class() == PointClassType::Face))
}
