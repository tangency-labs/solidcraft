//! Proto topology, part 1: the containers of the Boolean's intersect-insert-relate
//! phase (vertex and edge definitions, proto vertices, edges and faces, and their
//! manager), their accessors and list management, evaluation, and the static helpers
//! of `SmProtoTopology.cpp`.
//!
//! Deviation: deleting a proto edge removes every incident entry at its endpoints
//! (#374), including the two entries of a closed edge. Upstream removes only one.

use std::collections::{BTreeMap, BTreeSet};

use crate::curve::curve::p2::Curve;
use crate::error::{ignore_status, ignored, EntityRef, Result, SolidError};
use crate::geom::attribute::ObjectKey;
use crate::geom::certified::next_up;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{ObjectKind, SolutionObject};
use crate::geom::tol::{within_coincidence_tol, xsect_tol3d, zone_tol3d, GAP_REMEASURE_ULPS};
use crate::intersect::curve_class::{src_zone_tol_3d_of, CurveClassification, CurveInterval};
use crate::intersect::point_class::{
    object_zone_tol_3d, ClassGeometry, ClassObject, ClassObjectKind, PointClassType,
    PointClassification,
};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{max2, min2, Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
use crate::nurbs::math::gamma;
use crate::query::api_queries::face_normal_at_uv;
use crate::query::face::p2 as face_p2;
use crate::surface::surface::Surface;
use crate::topology::brep::p2 as brep_p2;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face_p2_topology;
use crate::topology::proto_topology::face_definitions::{Definition, FaceDefinitions};
use crate::topology::proto_topology::p2::EXACT_TOL_FACTOR;
use crate::topology::topology as topo;
use crate::topology::{edge, vertex, vertexuse, Brep, EdgeId, FaceId, VertexId};

use crate::curve::curve::p1::GlobalPointSolveOptions;

const OP: &str = "topology::proto_topology::p1";
const OP_REMOVE_COINCIDENT: &str =
    "topology::proto_topology::p1::remove_coincident_no_edge_proto_vertex";

/// The factor of `CanCombineEdgeDefinitions`: the distance allowed between the curves of
/// two combinable edge definitions, in units of their summed tolerances (upstream's).
pub const ED_TOL_FACTOR: f64 = 5.0;
const OP_POSITION: &str = "topology::proto_topology::p1::find_position_from_pcs";
const OP_RESOLVE: &str =
    "topology::proto_topology::p1::ProtoTopologyManager::resolve_vertex_definition";
const OP_SET_POSITION: &str = "topology::proto_topology::p1::VertexDefinition::set_position";
const OP_EVALUATE: &str = "topology::proto_topology::p1::ProtoTopologyManager::proto_edge_evaluate";
const OP_SRC_TOPO: &str = "topology::proto_topology::p1::VertexDefinition::set_src_topo";
const OP_DEGEN: &str = "topology::proto_topology::p1::find_ed_on_degen_face";
const OP_END: &str = "topology::proto_topology::p1::ProtoTopologyManager::end_position";

use crate::error::topology::TopologyFailure;

/// `SmProtoTopologyManager_TYPE` (`TOPO_BASE_TYPE + 680`).
pub const MANAGER_TYPE: i64 = 16680;

/// `SmProtoTopologyManager::GetTypeString`.
pub const MANAGER_TYPE_STRING: &str = "SmProtoTopologyManager_TYPE";

/// `SmProtoTopologyManager::GetClassString`.
pub const MANAGER_CLASS_STRING: &str = "SmProtoTopologyManager";

/// `SmProtoTopologyManager::IsKindOf`: [`MANAGER_TYPE`], then the `SmTopology` chain.
#[must_use]
pub const fn manager_is_kind_of(t: i64) -> bool {
    if t == MANAGER_TYPE {
        true
    } else {
        topo::is_kind_of(t)
    }
}

macro_rules! proto_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u32);

        impl $name {
            /// The creation index of the object in its manager.
            #[must_use]
            pub const fn index(self) -> u32 {
                self.0
            }

            /// The id with creation index `index`.
            #[must_use]
            pub const fn from_index(index: u32) -> Self {
                Self(index)
            }
        }
    };
}

proto_id!(
    /// Identifies a [`VertexDefinition`] of a [`ProtoTopologyManager`].
    VertexDefId
);
proto_id!(
    /// Identifies an [`EdgeDefinition`] of a [`ProtoTopologyManager`].
    EdgeDefId
);
proto_id!(
    /// Identifies a [`ProtoVertex`] of a [`ProtoTopologyManager`].
    ProtoVertexId
);
proto_id!(
    /// Identifies a [`ProtoEdge`] of a [`ProtoTopologyManager`].
    ProtoEdgeId
);
proto_id!(
    /// Identifies a [`ProtoFace`] of a [`ProtoTopologyManager`].
    ProtoFaceId
);

/// Mutable access to the curves behind handles, for the edits of an
/// [`EdgeDefinition`]'s curves (reversal, reparameterisation).
pub trait ProtoGeometry<O>: ClassGeometry<O> {
    /// The curve of a [`ClassObjectKind::Curve`] handle.
    fn curve_mut(&mut self, o: O) -> Option<&mut Curve>;
}

/// The B-rep topology walks the proto topology makes over the handles' vertices,
/// edges and faces (`sm_AreConnected`, `SmProtoVertex::GetFinalVertex`,
/// `sm_FindEDOnDegenFace`). [`Brep`] answers them for [`EntityRef`] handles of its
/// own entities.
pub trait ProtoTopology<O> {
    /// `SmVertex::GetVertexuses`, each use's face (`SmVertexuse::GetFaceuse`, then
    /// `SmFaceuse::GetFace`): `None` for a use without face use or face.
    ///
    /// # Errors
    ///
    /// Those of the implementation's topology walk.
    fn vertex_use_faces(&self, vertex: O) -> Result<Vec<Option<O>>>;
    /// `SmEdge::GetEdgeuses`, each use's face (`SmEdgeuse::GetFace`).
    ///
    /// # Errors
    ///
    /// Those of the implementation's topology walk.
    fn edge_use_faces(&self, edge: O) -> Result<Vec<Option<O>>>;
    /// `SmEdge::GetStartVertex`.
    ///
    /// # Errors
    ///
    /// Those of the implementation's topology walk (an edge without primary edge use
    /// is a `NULL` dereference upstream).
    fn edge_start_vertex(&self, edge: O) -> Result<Option<O>>;
    /// `SmEdge::GetOtherVertex`: `None` when `vertex` is not an end of the edge.
    ///
    /// # Errors
    ///
    /// Those of the implementation's topology walk.
    fn edge_other_vertex(&self, edge: O, vertex: Option<O>) -> Result<Option<O>>;
    /// `SmVertex::GetPoint`.
    ///
    /// # Errors
    ///
    /// Those of the implementation's lookup.
    fn vertex_point(&self, vertex: O) -> Result<Point3>;
    /// `SmEdge::GetBrep`: the identity of the edge's B-rep, `None` without one.
    ///
    /// # Errors
    ///
    /// Those of the implementation's topology walk.
    fn edge_brep(&self, edge: O) -> Result<Option<ObjectKey>>;
    /// `SmEdge::GetFaces`.
    ///
    /// # Errors
    ///
    /// Those of the implementation's topology walk.
    fn edge_faces(&self, edge: O) -> Result<Vec<O>>;
    /// Not upstream: a point of the planar face `face` and its normal out of its body;
    /// `None` for a face that is not planar, or whose B-rep the implementation does not
    /// have (the default).
    ///
    /// # Errors
    ///
    /// Those of the implementation's queries.
    fn face_outward_plane(&self, k: &Kernel, face: O) -> Result<Option<(Point3, Vec3)>> {
        let _ = (k, face);
        Ok(None)
    }
}

/// [`ProtoTopology::face_outward_plane`] of face `f` of `b`. A normal that cannot be
/// read gives `None`, except for a stop.
///
/// # Errors
///
/// Those of the face's lookups and of its planarity test.
pub(crate) fn outward_plane(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(surface) = face_p2_topology::surface(b, f)? else {
        return Ok(None);
    };
    let planar = surface.is_planar(k, face_p2_topology::tolerance(b, f)?)?;
    let Some(faceuse) = face_p2_topology::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    if !planar.is_planar {
        return Ok(None);
    }
    let uv = face_p2_topology::uv_domain(b, f)?.mid();
    match face_normal_at_uv(k, b, f, uv, faceuse) {
        Ok(normal) => Ok(Some((planar.point, normal.value))),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// An [`EntityRef`] of `kind`, else an invalid-input error (a failed `dynamic_cast`
/// that upstream never reaches).
fn vertex_id(o: EntityRef) -> Result<VertexId> {
    match o {
        EntityRef::Vertex(v) => Ok(v),
        _ => Err(dangling("handle is not a vertex")),
    }
}

fn edge_id(o: EntityRef) -> Result<EdgeId> {
    match o {
        EntityRef::Edge(e) => Ok(e),
        _ => Err(dangling("handle is not an edge")),
    }
}

/// The walks over one B-rep's own entities, through units `topology.vertex`,
/// `topology.vertexuse`, `topology.edge` and `topology.edgeuse_p1`.
impl ProtoTopology<EntityRef> for Brep {
    fn vertex_use_faces(&self, vertex: EntityRef) -> Result<Vec<Option<EntityRef>>> {
        let mut out = Vec::new();
        for vu in vertex::vertexuses(self, vertex_id(vertex)?)? {
            let face = match vertexuse::faceuse(self, vu)? {
                Some(fu) => eu1::faceuse_face(self, fu)?,
                None => None,
            };
            out.push(face.map(EntityRef::Face));
        }
        Ok(out)
    }

    fn edge_use_faces(&self, edge: EntityRef) -> Result<Vec<Option<EntityRef>>> {
        let mut out = Vec::new();
        for eu in edge::edgeuses(self, edge_id(edge)?, None, None)? {
            out.push(eu1::face(self, eu)?.map(EntityRef::Face));
        }
        Ok(out)
    }

    fn edge_start_vertex(&self, edge: EntityRef) -> Result<Option<EntityRef>> {
        Ok(edge::start_vertex(self, edge_id(edge)?)?.map(EntityRef::Vertex))
    }

    fn edge_other_vertex(
        &self,
        edge: EntityRef,
        vertex: Option<EntityRef>,
    ) -> Result<Option<EntityRef>> {
        let v = match vertex {
            Some(v) => Some(vertex_id(v)?),
            None => None,
        };
        Ok(edge::other_vertex(self, edge_id(edge)?, v)?.map(EntityRef::Vertex))
    }

    fn vertex_point(&self, vertex: EntityRef) -> Result<Point3> {
        vertex::point(self, vertex_id(vertex)?)
    }

    fn edge_brep(&self, edge: EntityRef) -> Result<Option<ObjectKey>> {
        Ok(eu1::edge_brep(self, edge_id(edge)?)?.map(Brep::key))
    }

    fn edge_faces(&self, edge: EntityRef) -> Result<Vec<EntityRef>> {
        Ok(edge::faces(self, edge_id(edge)?, None)?
            .into_iter()
            .map(EntityRef::Face)
            .collect())
    }

    fn face_outward_plane(&self, k: &Kernel, face: EntityRef) -> Result<Option<(Point3, Vec3)>> {
        match face {
            EntityRef::Face(f) => outward_plane(k, self, f),
            _ => Err(dangling("handle is not a face")),
        }
    }
}

/// The handle the curve point solves name (only the solution count is used).
#[derive(Debug, Clone, Copy, PartialEq)]
struct CurveHandle(Extent1d);

impl SolutionObject for CurveHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.0)
    }
}

/// A dereference of a null pointer or a deleted object upstream (undefined
/// behaviour).
const fn dangling(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason,
    }
}

/// `SM_CAST_PTR(SmTopology, obj)`: the object when it is a topology object.
fn as_topology<O: ClassObject>(o: Option<O>) -> Option<O> {
    o.filter(|o| {
        matches!(
            o.class_kind(),
            ClassObjectKind::Vertex
                | ClassObjectKind::Edge
                | ClassObjectKind::Face
                | ClassObjectKind::Loop
                | ClassObjectKind::Region
                | ClassObjectKind::Vertexuse
                | ClassObjectKind::Edgeuse
                | ClassObjectKind::Faceuse
                | ClassObjectKind::Loopuse
        )
    })
}

/// The curve behind `o` (a `NULL` dereference upstream for none).
fn curve_of<O: Copy>(geometry: &impl ClassGeometry<O>, o: Option<O>) -> Result<&Curve> {
    o.and_then(|o| geometry.curve(o))
        .ok_or(dangling("curve handle is null or unknown"))
}

/// `FindObjPoint3d` with its status ignored: the object point, `SetUninitialized`
/// on failure.
fn obj_point<O: ClassObject>(
    k: &Kernel,
    pc: &PointClassification<O>,
    geometry: &impl ClassGeometry<O>,
) -> Result<Point3> {
    Ok(ignored(pc.find_obj_point_3d(k, geometry))?.unwrap_or(Vec3::UNDEF))
}

/// `FindObjPoint3d` of a vertex definition's classification `pc`, the definition being
/// at `position`. A classification without parameters (an interval's midpoint after a
/// split, a region) has no object point, and upstream's `FindObjPoint3d` fails on it,
/// its status ignored and the unset point read. Not upstream (#18927): such a side gives
/// no evidence against the definition, whose position `sm_FindPositionFromPCs` took from
/// the other side, so its object point is `position`; the definition is then moved only
/// by a gap between two real object points. Every other failure is passed on, as the
/// fork does (bcc6f01).
fn definition_object_point<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    pc: &PointClassification<O>,
    position: Point3,
) -> Result<Point3> {
    if !pc.are_parameters_set() || pc.point_class() == PointClassType::Region {
        return Ok(position);
    }
    pc.find_obj_point_3d(k, geometry)
}

/// `EvaluatePoint` as the fork reads it (bcc6f01): `None` for a point that cannot be
/// evaluated, where the answer is then "no" ("no value, no evidence"; upstream reads
/// the unset point).
fn eval_point_or_no(k: &Kernel, curve: &Curve, t: f64) -> Result<Option<Point3>> {
    ignored(curve.evaluate_point(k, t))
}

// ---- static helpers ------------------------------------------------------------------

/// Whether a classification of type `t` can be imprinted (`sm_CanImprint`): regions,
/// faces, edges and vertices.
#[must_use]
pub fn can_imprint(t: PointClassType) -> bool {
    t == PointClassType::Region
        || t == PointClassType::Face
        || t == PointClassType::Edge
        || t == PointClassType::Vertex
}

/// The dimension of a topology object (`sm_TopoDimension`): 0 for a vertex, 1 for an
/// edge, 2 for a face, -1 otherwise.
#[must_use]
pub fn topo_dimension<O: ClassObject>(topo: O) -> i32 {
    match topo.class_kind() {
        ClassObjectKind::Vertex => 0,
        ClassObjectKind::Edge => 1,
        ClassObjectKind::Face => 2,
        _ => -1,
    }
}

/// The result of [`find_position_from_pcs`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionFromPcs {
    /// `rPosition`: the position the two classifications agree on.
    pub position: Point3,
    /// `rdDeviation`: the distance between the two object points (0 when only one
    /// was known at the start).
    pub deviation: f64,
}

/// Not upstream: the curve of the seam `pc` classifies onto: the seam edge its vertex ends
/// ([`vertex::seam_edge`]), or the seam edge itself when `pc` lies on one
/// ([`vertex::is_seam_edge`]), where the definition's vertex will split it and end both
/// pieces. `None` when `pc` is on neither, or the adapter cannot resolve its handle.
///
/// # Errors
///
/// Those of [`vertex::seam_edge`], [`vertex::is_seam_edge`] and [`edge::curve`].
pub(in super::super) fn seam_curve<'g, O: ClassObject>(
    geometry: &'g impl ClassGeometry<O>,
    pc: &PointClassification<O>,
) -> Result<Option<&'g Curve>> {
    let Some((b, entity)) = pc.object().and_then(|o| geometry.topology_entity(o)) else {
        return Ok(None);
    };
    match (pc.point_class(), entity) {
        (PointClassType::Vertex, EntityRef::Vertex(v)) => match vertex::seam_edge(b, v)? {
            Some(e) => edge::curve(b, e),
            None => Ok(None),
        },
        (PointClassType::Edge, EntityRef::Edge(e)) if vertex::is_seam_edge(b, e)? => {
            edge::curve(b, e)
        }
        _ => Ok(None),
    }
}

/// Not upstream: the point of the seam `curve` that `p` lies over: `p`'s foot on the curve
/// over its natural interval, moved along the curve's tangent there by `p`'s offset along
/// that tangent. With the foot inside the interval the offset is zero and the point is the
/// seam's nearest to `p`; where the curve stops short of `p` (a seam line ending at the
/// vertex, `p` past that end) it carries on along the seam's direction, as the seam of the
/// closed surface does.
///
/// # Errors
///
/// Those of [`Curve::drop_point`] and [`Curve::evaluate`]; a topology failure when `p`
/// does not drop onto the curve.
fn onto_seam(k: &Kernel, curve: &Curve, p: Point3) -> Result<Point3> {
    let natural = curve.natural_interval();
    let foot = curve.drop_point(k, &natural, p, None, 0.0, None, SolverOperation::Minimize)?;
    if !foot.success {
        return Err(SolidError::topology(
            OP_RESOLVE,
            TopologyFailure::NoFootOnSeam,
        ));
    }
    let eval = curve.evaluate(k, foot.parameter, 1, false, false)?;
    let (Some(&at), Some(&tangent)) = (eval.first(), eval.get(1)) else {
        return Err(SolidError::topology(
            OP_RESOLVE,
            TopologyFailure::Defect {
                why: "the seam's evaluation with one derivative at the definition's foot gave \
                      no point or no tangent, though it returns both at every parameter it \
                      evaluates",
            },
        ));
    };
    let len2 = tangent.dot(tangent);
    if len2 <= 0.0 {
        return Ok(at);
    }
    Ok(at + ((p - at).dot(tangent) / len2) * tangent)
}

/// The position two point classifications define (`sm_FindPositionFromPCs`). A
/// classification without parameters gets them from the other's object point when
/// possible. With both points known, the lower-dimensional object wins; at equal
/// dimension the points are blended towards the one with the smaller gap.
///
/// # Errors
///
/// `SM_ERR` when neither classification has parameters; those of
/// [`PointClassification::find_obj_point_3d`] and of the objects' zone tolerances
/// ([`SolidError::Unported`] for topology objects).
pub fn find_position_from_pcs<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    pc1: &mut PointClassification<O>,
    pc2: &mut PointClassification<O>,
) -> Result<PositionFromPcs> {
    let mut pt1 = Vec3::UNDEF;
    let mut pt2 = Vec3::UNDEF;

    // These should have been set in the SmVertexDefinition constructor.
    let mut found1 = pc1.are_parameters_set();
    let mut found2 = pc2.are_parameters_set();

    // error - both Parameters are not Set
    if !found1 && !found2 {
        return Err(SolidError::topology(
            OP_POSITION,
            TopologyFailure::ClassificationParametersUnset,
        ));
    }

    if found1 {
        pt1 = pc1.find_obj_point_3d(k, geometry)?;
    }
    if found2 {
        pt2 = pc2.find_obj_point_3d(k, geometry)?;
    }

    // (SmTol::GetXSectTol3d of the two objects only feeds a diagnostic message when
    // the deviation exceeds it; it is not computed here.)

    // deviation = dist between PtClassifyObjects when both point classifies have
    // ParametersSet, else 0.0
    let deviation = if found1 && found2 {
        pt1.distance(pt2)
    } else {
        0.0
    };

    let mut position = Vec3::UNDEF;
    if !found1 {
        // See if we can find a position for rPC1 from sPt2.
        let ok = ignored(pc1.compute_point_parameters(k, geometry, pt2))?.is_some();
        if ok && pc1.are_parameters_set() {
            pt1 = pc1.find_obj_point_3d(k, geometry)?;
            found1 = true;
        } else {
            position = pt2;
        }
    } else if !found2 {
        // See if we can find a position for rPC2 from sPt1.
        let ok = ignored(pc2.compute_point_parameters(k, geometry, pt1))?.is_some();
        if ok && pc2.are_parameters_set() {
            pt2 = pc2.find_obj_point_3d(k, geometry)?;
            found2 = true;
        } else {
            position = pt1;
        }
    }

    // when both PCs have Parameters
    if found1 && found2 {
        // high dimension means low weight
        let dim1 = as_topology(pc1.object()).map_or(3, topo_dimension);
        let dim2 = as_topology(pc2.object()).map_or(3, topo_dimension);

        // Give more weight to the one with lower dimension.
        position = match dim1.cmp(&dim2) {
            core::cmp::Ordering::Less => pt1,
            core::cmp::Ordering::Greater => pt2,
            core::cmp::Ordering::Equal => {
                // Same dimension. Give more weight to the one with the tighter gap.
                let gap1 = pc1.gap_3d(k, geometry, None)?;
                let gap2 = pc2.gap_3d(k, geometry, None)?;
                let sum = gap1 + gap2;
                let frac = if sum > EFF_ZERO { gap1 / sum } else { 0.5 };
                (1.0 - frac) * pt1 + frac * pt2
            }
        };
    }

    Ok(PositionFromPcs {
        position,
        deviation,
    })
}

/// Whether two intersection curves are meant to be the same (`sm_AreSameCurve`): the
/// same curve over the same interval, or the midpoint of the first drops onto the
/// second (an intersecting drop, guessed at the second interval's middle) closer than
/// `tol`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a missing curve that is dereferenced (undefined
/// upstream); [`SolidError::Unported`] from the drop.
pub fn are_same_curve<O: Copy + PartialEq>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    crv1: Option<O>,
    ivl1: &Extent1d,
    crv2: Option<O>,
    ivl2: &Extent1d,
    tol: f64,
) -> Result<bool> {
    // low work - same curve.
    if crv1 == crv2 {
        // return TRUE when intervals are the same
        return Ok(ivl1.are_same(ivl2));
    }

    // return TRUE when DropPoint() succeeded and DropDist < dTol
    Ok(midpoint_drop_distance(k, geometry, crv1, ivl1, crv2, ivl2, tol)?.is_some_and(|d| d < tol))
}

/// Not upstream (#18475): how many times the two curves' tolerances together a midpoint of a
/// definition must lie from an incoming curve between the same two proto vertices for the
/// two to be different edges ([`ProtoTopologyManager::is_same_edge_definition`]). The two arcs
/// of the nearly aligned crossing holes are 850 reaches apart, the halves of a loop in
/// `boolean.api_brep`'s `more0068` 33, and the two circles of a shaft's built-twice end chamfer
/// 1.5 (one offset along their whole lengths, one edge).
const TWO_BRANCHES_BEYOND_REACH: f64 = 10.0;

/// The distance [`are_same_curve`] reads: the midpoint of the first curve's interval dropped
/// onto the second curve (an intersecting drop within `tol`, guessed at the second interval's
/// middle). `None` when the midpoint cannot be evaluated or the drop does not succeed.
///
/// # Errors
///
/// As [`are_same_curve`].
fn midpoint_drop_distance<O: Copy + PartialEq>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    crv1: Option<O>,
    ivl1: &Extent1d,
    crv2: Option<O>,
    ivl2: &Extent1d,
    tol: f64,
) -> Result<Option<f64>> {
    // locals
    let param1 = ivl1.mid();
    let guess = ivl2.mid();

    // Crv1 mid point
    let Some(mid_pt1) = eval_point_or_no(k, curve_of(geometry, crv1)?, param1)? else {
        return Ok(None);
    };

    // Drop Crv1 mid point to Crv2 - get drop distance
    let dropped = ignored(curve_of(geometry, crv2)?.drop_point(
        k,
        ivl2,
        mid_pt1,
        None,
        tol,
        Some(guess),
        SolverOperation::Intersect,
    ))?;
    Ok(dropped.and_then(|d| d.success.then_some(d.distance)))
}

/// Not upstream (#15718): whether two edge definitions on lines are one piece within
/// `tol`, decided over both whole pieces: each end of the first definition's interval lies
/// within `tol` of the second's segment (the piece itself, not its infinite line), and
/// each end of the second's within `tol` of the first's ([`end_within_segment`], rounding
/// counted). The distance from a point to a segment is convex in the point (a segment is
/// convex), so along a piece its maximum is reached at one of the piece's ends: the four
/// end checks bound every point of each piece within `tol` of the other piece, in both
/// directions (their Hausdorff distance). Two pieces of one line shifted along it by more
/// than `tol` are therefore two pieces, as two crossing pieces are; upstream's
/// [`are_same_curve`] drops one midpoint onto the other's curve instead. `false` when either
/// curve is not a line or either piece has zero length (nothing combined: the definitions
/// are kept).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a missing curve; those of the end evaluations.
fn exact_lines_coincide<O: Copy>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    d1: &EdgeDefinition<O>,
    d2: &EdgeDefinition<O>,
    tol: f64,
) -> Result<bool> {
    use crate::curve::curve::CurveKind;
    let c1 = curve_of(geometry, d1.xsect_curve_3d)?;
    let c2 = curve_of(geometry, d2.xsect_curve_3d)?;
    let line = |c: &Curve| matches!(c.kind(), CurveKind::Line(_));
    if !line(c1) || !line(c2) {
        return Ok(false);
    }
    let ends = |c: &Curve, ivl: &Extent1d| -> Result<[Point3; 2]> {
        Ok([
            c.evaluate_point(k, ivl.min())?,
            c.evaluate_point(k, ivl.max())?,
        ])
    };
    let p1 = ends(c1, &d1.xsect_interval)?;
    let p2 = ends(c2, &d2.xsect_interval)?;
    Ok(p1.iter().all(|&p| end_within_segment(p, p2, tol))
        && p2.iter().all(|&p| end_within_segment(p, p1, tol)))
}

/// Not upstream (#15718): whether `p` lies within `tol` of the segment `seg`, with an upper
/// bound of the distance: the distance to the nearer end when the computed foot falls
/// outside the segment (an end is a point of the segment, so that bounds the distance
/// whatever the foot's rounding), and otherwise the distance to the segment's line plus the
/// rounding of the foot and the line distance (the differences carry a few units in the
/// last place of the coordinates, amplified by `|p - a| / |b - a|`). `false` for a segment
/// of zero length and for any NaN.
fn end_within_segment(p: Point3, seg: [Point3; 2], tol: f64) -> bool {
    use crate::nurbs::math::gamma;
    let [a, b] = seg;
    let along = b - a;
    let length = along.length();
    let usable = length > 0.0;
    if !usable {
        return false;
    }
    let w = p - a;
    let s = w.dot(along) / (length * length);
    let scale = p.length() + a.length() + b.length();
    let bound = if s <= 0.0 {
        p.distance(a) + gamma(8) * (p.length() + a.length())
    } else if s >= 1.0 {
        p.distance(b) + gamma(8) * (p.length() + b.length())
    } else {
        w.cross(along).length() / length + gamma(16) * scale * (1.0 + w.length() / length)
    };
    bound < tol
}

/// `sm_AreConnected(const SmVertex*, const SmFace*)`.
fn are_connected_vertex_face<O: Copy + PartialEq>(
    topology: &impl ProtoTopology<O>,
    vtx: O,
    face: O,
) -> Result<bool> {
    for f in topology.vertex_use_faces(vtx)? {
        if f == Some(face) {
            return Ok(true);
        }
    }

    Ok(false)
}

/// `sm_AreConnected(const SmEdge*, const SmFace*)`.
fn are_connected_edge_face<O: Copy + PartialEq>(
    topology: &impl ProtoTopology<O>,
    edge: O,
    face: O,
) -> Result<bool> {
    for f in topology.edge_use_faces(edge)? {
        if f == Some(face) {
            return Ok(true);
        }
    }

    Ok(false)
}

/// `sm_AreConnected(const SmVertex*, const SmEdge*)`.
fn are_connected_vertex_edge<O: Copy + PartialEq>(
    topology: &impl ProtoTopology<O>,
    vertex: O,
    edge: O,
) -> Result<bool> {
    let vtx = topology.edge_start_vertex(edge)?;
    if vtx == Some(vertex) {
        return Ok(true);
    }

    let vtx = topology.edge_other_vertex(edge, vtx)?;
    Ok(vtx == Some(vertex))
}

/// Whether two topology objects are neighbours in their B-rep
/// (`sm_AreConnected(const SmTopology*, const SmTopology*)`): the same object, or a
/// face and a boundary edge or vertex, or an edge and a boundary vertex; any other
/// pair is not connected.
///
/// # Errors
///
/// Those of the `topology` walks.
pub fn are_connected<O: ClassObject>(
    topology: &impl ProtoTopology<O>,
    topo1: Option<O>,
    topo2: Option<O>,
) -> Result<bool> {
    use ClassObjectKind as K;
    if topo1 == topo2 {
        return Ok(true);
    }
    let of_kind = |o: Option<O>, k: K| o.filter(|o| o.class_kind() == k);

    if let Some(face1) = of_kind(topo1, K::Face) {
        if let Some(edge2) = of_kind(topo2, K::Edge) {
            return are_connected_edge_face(topology, edge2, face1);
        }
        if let Some(vertex2) = of_kind(topo2, K::Vertex) {
            return are_connected_vertex_face(topology, vertex2, face1);
        }
    }
    if let Some(edge1) = of_kind(topo1, K::Edge) {
        if let Some(face2) = of_kind(topo2, K::Face) {
            return are_connected_edge_face(topology, edge1, face2);
        }
        if let Some(vertex2) = of_kind(topo2, K::Vertex) {
            return are_connected_vertex_edge(topology, vertex2, edge1);
        }
    }
    if let Some(vertex1) = of_kind(topo1, K::Vertex) {
        if let Some(face2) = of_kind(topo2, K::Face) {
            return are_connected_vertex_face(topology, vertex1, face2);
        }
        if let Some(edge2) = of_kind(topo2, K::Edge) {
            return are_connected_vertex_edge(topology, vertex1, edge2);
        }
    }
    Ok(false)
}

/// Whether `param` is strictly inside `domain` of `curve`, also in 3d
/// (`sm_IsInterior`): inside the domain, and its point farther than `zone_tol_3d`
/// from both end points.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a missing curve; [`SolidError::Unported`] from
/// the evaluations.
pub fn is_interior<O: Copy>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    curve: Option<O>,
    domain: &Extent1d,
    param: f64,
    zone_tol_3d: f64,
) -> Result<bool> {
    // low work - When Param is outside of Curve domain - it's not interior
    if !domain.contains_value(param, 0.0) {
        return Ok(false);
    }

    // next: Check 3d Pts. if this param's Pt3d is within ZoneTol3d dist of a crv
    // endpoint it on the boundary not the interior
    let c = curve_of(geometry, curve)?;
    let (Some(crv_pt), Some(start_pt), Some(end_pt)) = (
        eval_point_or_no(k, c, param)?,
        eval_point_or_no(k, c, domain.min())?,
        eval_point_or_no(k, c, domain.max())?,
    ) else {
        return Ok(false);
    };

    if crv_pt.closer_than(zone_tol_3d, start_pt) {
        return Ok(false);
    }
    if crv_pt.closer_than(zone_tol_3d, end_pt) {
        return Ok(false);
    }
    Ok(true)
}

/// Drops `point` onto `curve` over `domain` (intersecting within `tol`, guessed at
/// `guess`) and tests the drop parameter with [`is_interior`].
fn drop_is_interior<O: Copy>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    curve: Option<O>,
    domain: &Extent1d,
    point: Point3,
    tol: f64,
    guess: f64,
) -> Result<bool> {
    let c = curve_of(geometry, curve)?;
    let dropped = ignored(c.drop_point(
        k,
        domain,
        point,
        None,
        tol,
        Some(guess),
        SolverOperation::Intersect,
    ))?;
    match dropped {
        Some(d) if d.success => is_interior(k, geometry, curve, domain, d.parameter, tol),
        _ => Ok(false),
    }
}

/// Whether a curve interval and an edge definition overlap over a segment
/// (`sm_AreOverlapping`): an end of either curve drops (within the larger of the
/// interval's source zone tolerance and the definition's tolerance) to the interior
/// of the other. `classification` is the classification `interval` belongs to (its
/// curve and tolerance; upstream reaches it through the interval's back pointer).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a missing curve; [`SolidError::Unported`] from
/// the drops.
pub fn are_overlapping<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    classification: &CurveClassification<O>,
    interval: &CurveInterval<O>,
    ed: &EdgeDefinition<O>,
) -> Result<bool> {
    // locals
    let ci_curve = classification.curve();
    let ci_domain = *interval.interval();
    let ed_curve = ed.xsect_curve_3d();
    let ed_domain = ed.xsect_interval();

    // tolerance
    let zone_tol_3d = zone_tol3d(
        k,
        max2(src_zone_tol_3d_of(k, Some(classification)), ed.tolerance(k)),
    );

    // Drop ED->Curve Start and End Pts to CI->CurveClassification->Curve
    {
        let Some(start_pt) = eval_point_or_no(k, curve_of(geometry, ed_curve)?, ed_domain.min())?
        else {
            return Ok(false);
        };
        if drop_is_interior(
            k,
            geometry,
            ci_curve,
            &ci_domain,
            start_pt,
            zone_tol_3d,
            ci_domain.evaluate(0.1),
        )? {
            return Ok(true);
        }

        let Some(end_pt) = eval_point_or_no(k, curve_of(geometry, ed_curve)?, ed_domain.max())?
        else {
            return Ok(false);
        };
        if drop_is_interior(
            k,
            geometry,
            ci_curve,
            &ci_domain,
            end_pt,
            zone_tol_3d,
            ci_domain.evaluate(0.9),
        )? {
            return Ok(true);
        }
    }

    // Drop CI->Curve->EndPts to ED->Curve
    {
        let Some(start_pt) = eval_point_or_no(k, curve_of(geometry, ci_curve)?, ci_domain.min())?
        else {
            return Ok(false);
        };
        if drop_is_interior(
            k,
            geometry,
            ed_curve,
            &ed_domain,
            start_pt,
            zone_tol_3d,
            ci_domain.evaluate(0.1),
        )? {
            return Ok(true);
        }

        let Some(end_pt) = eval_point_or_no(k, curve_of(geometry, ci_curve)?, ci_domain.max())?
        else {
            return Ok(false);
        };
        if drop_is_interior(
            k,
            geometry,
            ed_curve,
            &ed_domain,
            end_pt,
            zone_tol_3d,
            ed_domain.evaluate(0.9),
        )? {
            return Ok(true);
        }
    }

    // none of the CI or CD curve endpoints drop to the interior of the other curve
    Ok(false)
}

/// Which of two coincident edges of one B-rep lies on a degenerate face and can be
/// deleted (`sm_FindEDOnDegenFace`; 0 neither, 1 the first, 2 the second): 0 when the
/// edges share no face.
///
/// # Errors
///
/// `SM_ERR_ASSERT_FAILURE` for edges of different B-reps; those of the `topology`
/// walks; [`SolidError::Unported`] for a shared face (`SmFace::GetEdges`, unit
/// `topology.face_p4`).
pub fn find_ed_on_degen_face<O: Copy + PartialEq>(
    topology: &impl ProtoTopology<O>,
    edge1: O,
    edge2: O,
) -> Result<u64> {
    // Check inputs
    let brep1 = topology.edge_brep(edge1)?;
    let brep2 = topology.edge_brep(edge2)?;
    if brep1 != brep2 {
        return Err(SolidError::topology(
            OP_DEGEN,
            TopologyFailure::EdgesOnDifferentBreps,
        ));
    }

    // Find shared faces (FindCommonElements: the second list's faces found in the first)
    let ed1_fs = topology.edge_faces(edge1)?;
    let ed2_fs = topology.edge_faces(edge2)?;
    let common: Vec<O> = ed2_fs.into_iter().filter(|f| ed1_fs.contains(f)).collect();

    // Degenerate face has 2 edges within tol of edge on other brep
    if let Some(face) = common.first() {
        let _ = face;
        // UNPORTED(topology.face_p4): SmFace::GetEdges, then SmBrep::DeleteFace(pFace,
        // FALSE, TRUE, &sTopos)
        // Proof (unreachable): the only caller, `CanCombineEdgeDefinitions`, gets here
        // with two different edges of one B-rep, which `sm_AreConnected` (no edge-edge
        // case, upstream and `are_connected`) reports unconnected, so it has already
        // returned 0. Upstream's `DeleteFace` without `bDeleteEdgesVertices` also leaves
        // `sTopos` empty, so even a reached call would answer 0 (its only effect being
        // the face deletion).
        return Err(SolidError::unported("SmFace::GetEdges", "topology.face_p4"));
    }

    // If no common faces, or deleted common face w/out deleting edge, then we have
    // coincident unstitched edges
    Ok(0)
}

// ---- SmVertexDefinition -----------------------------------------------------------------

/// One point intersection between a topology object of each B-rep
/// (`SmVertexDefinition`).
#[derive(Debug, Clone, PartialEq)]
pub struct VertexDefinition<O> {
    /// `m_sPC1`: the B-rep 1 classification of the point.
    pc1: PointClassification<O>,
    /// `m_sPC2`: the B-rep 2 classification of the point.
    pc2: PointClassification<O>,
    /// `m_sPosition`.
    position: Point3,
    /// `m_dTol`.
    tol: f64,
    /// `m_dGap`.
    gap: f64,
    /// `m_pMyProtoVertex`.
    proto_vertex: Option<ProtoVertexId>,
    /// `m_pFinalVtx1`.
    final_vtx1: Option<O>,
    /// `m_pFinalVtx2`.
    final_vtx2: Option<O>,
    /// Not upstream (WR-410, tangency-labs/solidcore#1059; the SolidCraft fork's
    /// `m_dCrossingSine`): the sine of the angle at which the intersection curve that
    /// placed this definition crosses its source edge; `-1` when no such crossing placed
    /// it ([`VertexDefinition::place_by_crossing`]).
    crossing_sine: f64,
    /// Not upstream (WR-410): the classifications this definition had when the first
    /// crossing reached it, from which every later placement's stretch is certified
    /// ([`VertexDefinition::place_by_crossing`]); `None` before that.
    first_placement: Option<[PointClassification<O>; 2]>,
    /// Not upstream (WR-410): the intersection curve whose crossing placed this definition
    /// first and its parameter at that end; `None` before the first crossing or when the
    /// crossing named no curve.
    first_curve: Option<(O, f64)>,
    /// Not upstream (WR-306): the certain hull points of the curves this definition
    /// absorbed (`resolve_proto_edge`), each with the error bound of its coordinates,
    /// which [`VertexDefinition::set_position`] keeps within the tolerance.
    absorbed_hull: Vec<(Point3, f64)>,
    /// Not upstream: the B-rep (1 or 2) whose imprint keeps its vertex at the position, and
    /// the position this holds for: `resolve_vertex_definition` put that position on a seam
    /// edge of the other B-rep, and this B-rep's classification is on no seam
    /// ([`VertexDefinition::kept_on_seam_in`]). `None` before that, and when both
    /// classifications or neither are on a seam.
    seam_kept: Option<(i32, Point3)>,
}

/// Not upstream (WR-410; the SolidCraft fork's `sm_CrossingError`): how far along its
/// edge a crossing at angle `asin(crossing_sine)`, whose points lie `gap` apart, may
/// misplace a vertex definition: the gap over the sine, or `BIG_DOUBLE` when the curve
/// runs along the edge (within the angular tolerance) or the angle is unknown.
fn crossing_error(gap: f64, crossing_sine: f64) -> f64 {
    // (upstream's `!(sine >= min)`: a NaN sine is unknown too)
    if crossing_sine.partial_cmp(&det::sin(crate::geom::tol::ang_tol_rad()))
        == Some(core::cmp::Ordering::Less)
        || crossing_sine.is_nan()
    {
        return BIG_DOUBLE;
    }
    max2(gap, 0.0) / crossing_sine
}

/// Not upstream (WR-410): whether a vertex definition placed by `from` (its classifications
/// at the first crossing, made by the intersection curve `first_curve` at its parameter
/// there) and placed again by `to` stays one point. For each side classified on an edge
/// whose parameter moved, two certificates over the stretch of the edge between its two
/// parameters ([`curve_piece_gap_bound`], a bound over the whole piece with rounding
/// counted), both at most `tol`:
///
/// - the edge stays within `tol` of the other side's object all along it: its vertex's
///   point, its face's surface (matched by the straight map between the face's two
///   parameters) or its edge's curve (likewise), so every point of the stretch is a point of
///   both source objects;
/// - the edge stays within `tol` of the first crossing's curve all along it, matched to the
///   curve's piece from its parameter at the first crossing to the one nearest the new
///   point (a local drop, a witness only: the bound holds for any parameter; the straight
///   map is onto that piece, so each of the two lies within the bound of the other), so the
///   first crossing does not fix where along the stretch the curve meets the edge, and the
///   curve reaches the new point. A new point past the curve's end drops onto the end, and
///   the whole stretch must then lie within `tol` of that one point.
///
/// A steep first crossing leaves the edge at once, so it certifies only a stretch within
/// the tolerance; a grazing one runs along the edge as far as it stays within it, and no
/// farther (no reach argued from the angle). A side on a vertex has no stretch of its own;
/// its other side's edge bounds it. A side on a face whose uv moved is certified only as the
/// target of the other side's moved edge stretch (its surface piece between the two uv's);
/// a uv move without one is `false`. `false` also when a
/// classification's kind or object changed since `from`, the first crossing named no
/// curve, a drop or a bound is not made (another curve kind, a surface without a net) or a
/// bound is past `tol` (NaN included): the definition then keeps its placement.
///
/// # Errors
///
/// Those of resolving the classifications' objects and the kernel's unported and cancelled
/// statuses.
fn crossing_stretch_certified<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    from: &[PointClassification<O>; 2],
    first_curve: Option<(O, f64)>,
    to: [&PointClassification<O>; 2],
    tol: f64,
) -> Result<bool> {
    use crate::geom::global_solver::SolverOperation;
    use crate::query::curve_surface_gap::{curve_piece_gap_bound, PieceTarget};
    // (`bound <= tol`; NaN or no bound refuses)
    let within = |bound: Option<f64>| {
        matches!(
            bound.and_then(|g| g.partial_cmp(&tol)),
            Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
        )
    };
    for (a, b) in from.iter().zip(to) {
        if a.point_class() != b.point_class() || as_topology(a.object()) != as_topology(b.object())
        {
            return Ok(false);
        }
    }
    for (i, j) in [(0_usize, 1_usize), (1, 0)] {
        let (Some(a), Some(b), Some(oa), Some(ob)) =
            (from.get(i), to.get(i), from.get(j), to.get(j))
        else {
            return Ok(false);
        };
        // (a face's uv that moved is certified only as the target of the other side's
        // moved edge stretch, below; with no such stretch the move is not certified)
        if b.point_class() == PointClassType::Face
            && a.uv_param() != b.uv_param()
            && (ob.point_class() != PointClassType::Edge || oa.t_param() == ob.t_param())
        {
            return Ok(false);
        }
        // (only an edge's parameter moves along a stretch; equal ones have none)
        if b.point_class() != PointClassType::Edge || a.t_param() == b.t_param() {
            continue;
        }
        let Some(edge) = b.curve_object(geometry)? else {
            return Ok(false);
        };
        let stretch = [a.t_param(), b.t_param()];
        let target = match ob.point_class() {
            PointClassType::Vertex => PieceTarget::Point(ob.find_obj_point_3d(k, geometry)?),
            PointClassType::Face => {
                let Some(s) = ob.surface_object(geometry)? else {
                    return Ok(false);
                };
                PieceTarget::Surface(s, [oa.uv_param(), ob.uv_param()])
            }
            PointClassType::Edge => {
                let Some(c) = ob.curve_object(geometry)? else {
                    return Ok(false);
                };
                PieceTarget::Curve(c, [oa.t_param(), ob.t_param()])
            }
            _ => return Ok(false),
        };
        let on_other = curve_piece_gap_bound(k, edge, stretch, target, 0.01 * tol, tol)?;
        // the first crossing's curve, from its crossing to its point nearest the new one
        let Some((curve, s0)) = first_curve.and_then(|(o, s)| Some((geometry.curve(o)?, s))) else {
            return Ok(false);
        };
        let to_point = b.find_obj_point_3d(k, geometry)?;
        let dropped = match curve.drop_point(
            k,
            &curve.natural_interval(),
            to_point,
            None,
            tol,
            Some(s0),
            SolverOperation::Minimize,
        ) {
            Ok(d) => d,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
        if !dropped.success {
            return Ok(false);
        }
        // (the edge against the curve, matched end to end: the straight map is onto the
        // curve's piece, so every point of either lies within the bound of the other; a
        // drop onto the crossing itself makes the piece that point)
        let along = curve_piece_gap_bound(
            k,
            edge,
            stretch,
            PieceTarget::Curve(curve, [s0, dropped.parameter]),
            0.01 * tol,
            tol,
        )?;
        if !(within(on_other) && within(along)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The most Newton steps [`common_point`] takes: a bound on the loop; convergence is
/// checked at each step, never assumed.
const COMMON_POINT_STEPS: usize = 32;

/// Not upstream (#3062): the value at `x` of the implicit equation of `a` and its gradient
/// (a plane, a cylinder or cone, a sphere; `None` for a torus, whose equation is quartic).
fn implicit_value(a: &crate::surface::implicit::Implicit, x: Point3) -> Option<(f64, Vec3)> {
    use crate::surface::implicit::Implicit;
    Some(match *a {
        Implicit::Plane { origin, normal } => ((x - origin).dot(normal), normal),
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let u = x - origin;
            let h = u.dot(axis);
            let radial = u - axis * h;
            let r = radius + tan_angle * h;
            let f = radial.dot(radial) - r * r;
            let g = (radial - axis * (r * tan_angle)) * 2.0;
            (f, g)
        }
        Implicit::Sphere { centre, radius } => {
            let u = x - centre;
            (u.dot(u) - radius * radius, u * 2.0)
        }
        Implicit::Torus { .. } => return None,
    })
}

/// Not upstream (#3062): the common point of three analytic surfaces nearest `start`, by
/// Newton's method on their implicit equations: `None` where one is not a plane, cylinder,
/// cone or sphere, the normals do not span space at a step, or it does not converge in
/// [`COMMON_POINT_STEPS`] steps to within rounding of `start`'s size.
fn common_point(surfaces: [&Surface; 3], start: Point3) -> Option<Point3> {
    use crate::surface::implicit::AnalyticSupport;
    let of = |s: &Surface| AnalyticSupport::of(s).map(|a| a.implicit());
    let [s0, s1, s2] = surfaces;
    let eq = [of(s0)?, of(s1)?, of(s2)?];
    let size = 1.0 + start.max_dimension();
    let mut x = start;
    for _ in 0..COMMON_POINT_STEPS {
        let mut rows = [(0.0, Vec3::ZERO); 3];
        for (row, a) in rows.iter_mut().zip(&eq) {
            *row = implicit_value(a, x)?;
        }
        let [(f0, g0), (f1, g1), (f2, g2)] = rows;
        let det = g0.dot(g1.cross(g2));
        let scale = g0.length() * g1.length() * g2.length();
        if det.is_nan() || det.abs() <= EFF_ZERO * scale {
            return None;
        }
        // Cramer's rule for g_i . dx = -f_i
        let dx = (g1.cross(g2) * -f0 + g2.cross(g0) * -f1 + g0.cross(g1) * -f2) / det;
        x += dx;
        if dx.length() <= 4.0 * f64::EPSILON * size {
            return Some(x);
        }
    }
    None
}

/// The largest curvature of `a` at `x`, a bound on how fast its normal turns along it: none
/// for a plane, one over the radius there for a cylinder or cone (a cone's normal turns by
/// less, its radius's cosine over it), one over the radius for a sphere; infinite at a cone's
/// apex, `None` for a torus.
fn curvature_bound(a: &crate::surface::implicit::Implicit, x: Point3) -> Option<f64> {
    use crate::surface::implicit::Implicit;
    Some(match *a {
        Implicit::Plane { .. } => 0.0,
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let r = (radius + tan_angle * (x - origin).dot(axis)).abs();
            if r > 0.0 {
                1.0 / r
            } else {
                f64::INFINITY
            }
        }
        Implicit::Sphere { radius, .. } => 1.0 / radius.abs(),
        Implicit::Torus { .. } => return None,
    })
}

/// Whether surfaces `a` and `b` are tangent at `x` as far as a point within `tol` of it can
/// tell (`None` where one is not a plane, cylinder, cone or sphere). Where two surfaces touch
/// along a line, at a point `d` off it each one's normal has turned from the shared one by at
/// most its curvature times `d`: within `tol`, their normals differ by up to `tol` times the
/// sum of the curvatures. Tangent there, the two do not cross at `x`, and with a third surface
/// they have no one common point: their equations meet in a double root, which rounding moves
/// along the line (a sheet's web running into its bend: 2.8e-6 at a hole across their line).
fn tangent_within(a: &Surface, b: &Surface, x: Point3, tol: f64) -> Option<bool> {
    use crate::surface::implicit::AnalyticSupport;
    implicits_tangent_within(
        &AnalyticSupport::of(a)?.implicit(),
        &AnalyticSupport::of(b)?.implicit(),
        x,
        tol,
    )
}

/// [`tangent_within`] on the surfaces' implicit equations.
fn implicits_tangent_within(
    a: &crate::surface::implicit::Implicit,
    b: &crate::surface::implicit::Implicit,
    x: Point3,
    tol: f64,
) -> Option<bool> {
    let (_, ga) = implicit_value(a, x)?;
    let (_, gb) = implicit_value(b, x)?;
    let sine = ga.cross(gb).length() / (ga.length() * gb.length());
    let turn = tol * (curvature_bound(a, x)? + curvature_bound(b, x)?);
    // (a NaN sine, from a zero gradient, is not a crossing either)
    Some(sine.is_nan() || sine <= turn)
}

impl<O: ClassObject> VertexDefinition<O> {
    /// Not upstream (#3062): where this definition is a crossing of an edge of one B-rep
    /// (between two faces) and a face of the other, all three on planes, cylinders, cones or
    /// spheres, it is placed at their common point, solved on the surfaces from its
    /// position: a curve crossing the edge at a grazing angle fixes the crossing along the
    /// edge only to the tolerance over the angle's sine, and the curves meeting there each
    /// come within tolerance of the third face at a different point. Moved only within the
    /// definition's own tolerance. Returns whether it moved.
    ///
    /// # Errors
    ///
    /// Those of the topology walks.
    pub fn place_on_three_surfaces(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
    ) -> Result<bool> {
        let (edge_pc, face_pc) = match (self.pc1.point_class(), self.pc2.point_class()) {
            (PointClassType::Edge, PointClassType::Face) => (self.pc1, self.pc2),
            (PointClassType::Face, PointClassType::Edge) => (self.pc2, self.pc1),
            _ => return Ok(false),
        };
        let (Some(eo), Some(fo)) = (edge_pc.object(), face_pc.object()) else {
            return Ok(false);
        };
        let (Some((eb, EntityRef::Edge(e))), Some((fb, EntityRef::Face(f)))) =
            (geometry.topology_entity(eo), geometry.topology_entity(fo))
        else {
            return Ok(false);
        };
        let [a, b] = edge::faces(eb, e, None)?[..] else {
            return Ok(false);
        };
        let (Some(sa), Some(sb), Some(sf)) = (
            crate::topology::face::p2::surface(eb, a)?,
            crate::topology::face::p2::surface(eb, b)?,
            crate::topology::face::p2::surface(fb, f)?,
        ) else {
            return Ok(false);
        };
        // An edge whose two faces are tangent where it is crossed (a flat running into a
        // round) is not a crease the three surfaces fix a point on: left where the crossing put it.
        if tangent_within(sa, sb, self.position, self.tolerance(k)) != Some(false) {
            return Ok(false);
        }
        let Some(x) = common_point([sa, sb, sf], self.position) else {
            return Ok(false);
        };
        let moved = x.distance(self.position);
        if moved.is_nan() || moved > self.tolerance(k) {
            return Ok(false);
        }
        // Already at the common point to rounding: left as it is, bit for bit, so a vertex
        // the crossing placed exactly is not nudged by the last digits of the solve.
        if moved <= 8.0 * f64::EPSILON * (1.0 + self.position.max_dimension()) {
            return Ok(false);
        }
        self.position = x;
        Ok(true)
    }

    /// `SmVertexDefinition(pCtx, cpPC1, cpPC2, rPosition, dTol, dGap, pOwner)`: copies
    /// the classifications and computes their parameters at `position` when unset
    /// (statuses ignored); a non-positive `gap` becomes the distance between the two
    /// object points, at least either classification's gap.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the classifications (topology objects, surface
    /// point solves).
    pub fn new(
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pc1: &PointClassification<O>,
        pc2: &PointClassification<O>,
        position: Point3,
        tol: f64,
        gap: f64,
        owner: Option<ProtoVertexId>,
    ) -> Result<Self> {
        let mut vd = Self {
            pc1: *pc1,
            pc2: *pc2,
            position,
            tol,
            gap,
            proto_vertex: owner,
            final_vtx1: None,
            final_vtx2: None,
            crossing_sine: -1.0,
            first_placement: None,
            first_curve: None,
            absorbed_hull: Vec::new(),
            seam_kept: None,
        };

        if !vd.pc1.are_parameters_set() {
            ignore_status(vd.pc1.compute_point_parameters(k, geometry, position))?;
        }
        if !vd.pc2.are_parameters_set() {
            ignore_status(vd.pc2.compute_point_parameters(k, geometry, position))?;
        }

        if gap <= 0.0 {
            let pt1 = obj_point(k, &vd.pc1, geometry)?;
            let pt2 = obj_point(k, &vd.pc2, geometry)?;
            vd.gap = pt1.distance(pt2);
            vd.gap = max2(vd.gap, pc1.gap_3d(k, geometry, None)?);
            vd.gap = max2(vd.gap, pc2.gap_3d(k, geometry, None)?);
        }
        Ok(vd)
    }

    /// The position (`GetPosition`).
    #[must_use]
    pub const fn position(&self) -> Point3 {
        self.position
    }

    /// Not upstream (WR-410, tangency-labs/solidcore#1059; the SolidCraft fork's
    /// `SmVertexDefinition::PlaceByCrossing`): places this definition by another
    /// intersection curve's crossing of its source edge (`pc1`, `pc2`, the crossing's
    /// classifications against this definition's objects, at angle
    /// `asin(crossing_sine)`) when that crossing fixes it more closely. The first
    /// crossing placed it. A later one replaces the point parameters on the source
    /// objects (an edge's t, a face's uv), the gap, the position and the crossing angle
    /// only when its points lie within both objects' tolerance of each other (a farther
    /// one is another point the proto vertex took in), its misplacement bound
    /// (`crossing_error`) is smaller, and the stretch between the first placement and the
    /// new one is certified one point ([`crossing_stretch_certified`]): every point of the
    /// source edge between its two parameters lies within this definition's tolerance of
    /// the other object and of the first crossing's curve (`curve`, the intersection curve
    /// and its parameter at this end, kept from the first crossing), by bounds over the
    /// whole piece with rounding counted. Without
    /// that certificate the definition keeps its placement (the first crossing's, as
    /// upstream). Each later crossing is certified from the first placement, so which one
    /// places the definition last does not depend on the order they arrive in (the least
    /// misplacement bound among the certified ones; of equal ones, the first). Returns
    /// whether it was placed again.
    ///
    /// # Errors
    ///
    /// Those of `FindObjPoint3d`, the objects' zone tolerances and
    /// [`find_position_from_pcs`].
    pub fn place_by_crossing(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pc1: &PointClassification<O>,
        pc2: &PointClassification<O>,
        crossing_sine: f64,
        curve: Option<(O, f64)>,
    ) -> Result<bool> {
        if self.crossing_sine < 0.0 {
            // The first crossing to reach this VertexDefinition placed it.
            self.crossing_sine = crossing_sine;
            self.first_placement = Some([self.pc1, self.pc2]);
            self.first_curve = curve;
            return Ok(false);
        }

        // This VertexDefinition with the crossing's point parameters.
        let mut pcs = [self.pc1, self.pc2];
        for (pc, new) in pcs.iter_mut().zip([pc1, pc2]) {
            if !new.are_parameters_set() {
                return Ok(false);
            }
            match pc.point_class() {
                PointClassType::Edge => pc.set_t_param(new.t_param(), false),
                PointClassType::Face => pc.set_uv_param(new.uv_param()),
                _ => continue,
            }
            pc.set_gap_3d(new.gap_3d(k, geometry, None)?);
        }
        let [mut pc1, mut pc2] = pcs;
        let pt1 = pc1.find_obj_point_3d(k, geometry)?;
        let pt2 = pc2.find_obj_point_3d(k, geometry)?;
        let gap = max2(
            max2(pt1.distance(pt2), pc1.gap_3d(k, geometry, None)?),
            pc2.gap_3d(k, geometry, None)?,
        );

        // Points farther apart than both source objects' tolerances are no point on
        // both: the crossing is another point that the ProtoVertex's containment radius
        // took in (the far end of a short curve it absorbs), not this one placed again.
        let obj_tol = max2(
            pc1.obj_zone_tol_3d(k, geometry)?,
            pc2.obj_zone_tol_3d(k, geometry)?,
        );
        // (upstream's `!(gap <= tol)` and `!(new < old)`: NaN keeps the placement)
        if !matches!(
            gap.partial_cmp(&obj_tol),
            Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
        ) {
            return Ok(false);
        }
        let (new_error, old_error) = (
            crossing_error(gap, crossing_sine),
            crossing_error(self.gap, self.crossing_sine),
        );
        if new_error.partial_cmp(&old_error) != Some(core::cmp::Ordering::Less) {
            return Ok(false);
        }

        let position = find_position_from_pcs(k, geometry, &mut pc1, &mut pc2)?;
        // Both points lie on both objects, but they are one point only where the objects
        // stay within the same tolerance of each other all the way between them; else the
        // crossing is another point the proto vertex took in, and moving there would carry
        // the proto vertex away from what placed it.
        let Some(first) = self.first_placement else {
            return Ok(false);
        };
        if !crossing_stretch_certified(
            k,
            geometry,
            &first,
            self.first_curve,
            [&pc1, &pc2],
            self.tolerance(k),
        )? {
            return Ok(false);
        }
        self.pc1 = pc1;
        self.pc2 = pc2;
        self.position = position.position;
        self.tol = max2(self.tol, position.deviation);
        self.gap = gap;
        self.crossing_sine = crossing_sine;
        Ok(true)
    }

    /// The tolerance (`GetTolerance`, as an `SmZoneTol3d`).
    #[must_use]
    pub fn tolerance(&self, k: &Kernel) -> f64 {
        zone_tol3d(k, self.tol)
    }

    /// The gap between the two source objects (`GetGap`).
    #[must_use]
    pub const fn gap(&self) -> f64 {
        self.gap
    }

    /// The vertex made in B-rep `which` (1, else 2) by the imprint
    /// (`GetFinalVertex`).
    #[must_use]
    pub const fn final_vertex(&self, which: i32) -> Option<O> {
        if which == 1 {
            self.final_vtx1
        } else {
            self.final_vtx2
        }
    }

    /// The owning proto vertex (`GetProtoVertex`).
    #[must_use]
    pub const fn proto_vertex(&self) -> Option<ProtoVertexId> {
        self.proto_vertex
    }

    /// The B-rep 1 topology object (`GetBrep1Topo`: the classification object when
    /// it is topology).
    #[must_use]
    pub fn brep1_topo(&self) -> Option<O> {
        as_topology(self.pc1.object())
    }

    /// The B-rep 2 topology object (`GetBrep2Topo`).
    #[must_use]
    pub fn brep2_topo(&self) -> Option<O> {
        as_topology(self.pc2.object())
    }

    /// The B-rep 1 classification type (`GetBrep1TopoType`).
    #[must_use]
    pub const fn brep1_topo_type(&self) -> PointClassType {
        self.pc1.point_class()
    }

    /// The B-rep 2 classification type (`GetBrep2TopoType`).
    #[must_use]
    pub const fn brep2_topo_type(&self) -> PointClassType {
        self.pc2.point_class()
    }

    /// The topology object in B-rep `which` (1, else 2) (`GetSrcTopo`).
    #[must_use]
    pub fn src_topo(&self, which: i32) -> Option<O> {
        if which == 1 {
            self.brep1_topo()
        } else {
            self.brep2_topo()
        }
    }

    /// The classification type in B-rep `which` (`GetSrcTopo_TYPE`).
    #[must_use]
    pub const fn src_topo_type(&self, which: i32) -> PointClassType {
        if which == 1 {
            self.brep1_topo_type()
        } else {
            self.brep2_topo_type()
        }
    }

    /// The edge parameter in B-rep `which` (`GetBrepTParam`).
    #[must_use]
    pub const fn brep_t_param(&self, which: i32) -> f64 {
        if which == 1 {
            self.pc1.t_param()
        } else {
            self.pc2.t_param()
        }
    }

    /// The face parameters in B-rep `which` (`GetBrepUVParam`).
    #[must_use]
    pub const fn brep_uv_param(&self, which: i32) -> Point2 {
        if which == 1 {
            self.pc1.uv_param()
        } else {
            self.pc2.uv_param()
        }
    }

    /// The classification in B-rep `which` (`GetBrepPointClassif`).
    #[must_use]
    pub const fn brep_point_classif(&self, which: i32) -> &PointClassification<O> {
        if which == 1 {
            &self.pc1
        } else {
            &self.pc2
        }
    }

    /// Mutable access to the classification in B-rep `which` (`GetBrepPointClassif`).
    pub fn brep_point_classif_mut(&mut self, which: i32) -> &mut PointClassification<O> {
        if which == 1 {
            &mut self.pc1
        } else {
            &mut self.pc2
        }
    }

    /// Not upstream: the B-rep (1 or 2) whose imprint keeps its vertex at the position:
    /// `resolve_vertex_definition` put the position on a seam edge of the other B-rep, this
    /// B-rep's classification was on no seam then, and the position has not moved since.
    /// `None` otherwise: each B-rep's vertex is then placed as upstream places it.
    #[must_use]
    pub fn kept_on_seam_in(&self) -> Option<i32> {
        self.seam_kept
            .filter(|&(_, at)| at == self.position)
            .map(|(which, _)| which)
    }

    /// Not upstream (WR-306): the tolerance this definition needs at `position` to keep
    /// every absorbed hull point ([`VertexDefinition::absorb_hull`]) covered, by the same
    /// rounded distance `resolve_proto_edge` took it in by,
    /// `|p - position| * (1 + gamma(8)) + 2 * err`, and never below its tolerance now;
    /// `None` when a distance is not finite.
    #[must_use]
    pub fn covering_tolerance(&self, k: &Kernel, position: Point3) -> Option<f64> {
        let mut needed = self.tolerance(k);
        for &(p, err) in &self.absorbed_hull {
            let d = p.distance(position) * (1.0 + gamma(8)) + 2.0 * err;
            if !d.is_finite() {
                return None;
            }
            needed = max2(needed, d);
        }
        Some(needed)
    }

    /// Sets the position (`SetPosition`). Not upstream (WR-306): the tolerance then grows,
    /// never shrinks, to [`VertexDefinition::covering_tolerance`] at the new position, so
    /// each curve the definition absorbed stays within its tolerance.
    ///
    /// # Errors
    ///
    /// [`SolidError::Failed`] (a topology failure) when a hull point's distance from
    /// `position` is not finite; the definition is left unchanged then.
    pub fn set_position(&mut self, k: &Kernel, position: Point3) -> Result<()> {
        let needed = self.covering_tolerance(k, position).ok_or_else(|| {
            SolidError::topology(
                OP_SET_POSITION,
                TopologyFailure::AbsorbedCurveAtNoFiniteDistance,
            )
        })?;
        self.position = position;
        if needed > self.tolerance(k) {
            self.tol = needed;
        }
        Ok(())
    }

    /// Not upstream (WR-306): records the certain hull points (each with the error bound
    /// of its coordinates) of a curve this definition absorbed, for
    /// [`VertexDefinition::set_position`] to keep covered.
    pub fn absorb_hull(&mut self, points: impl IntoIterator<Item = (Point3, f64)>) {
        self.absorbed_hull.extend(points);
    }

    /// Not upstream (WR-306): the hull points recorded by
    /// [`VertexDefinition::absorb_hull`].
    #[must_use]
    pub fn absorbed_hull(&self) -> &[(Point3, f64)] {
        &self.absorbed_hull
    }

    /// Not upstream (WR-306): takes over the hull points `points` of a definition combined
    /// into this one, and grows the tolerance, never shrinks it, to
    /// [`VertexDefinition::covering_tolerance`] where the definition is, so the curves that
    /// definition absorbed stay within this one's tolerance.
    ///
    /// # Errors
    ///
    /// [`SolidError::Failed`] (a topology failure) when a point's distance from the
    /// position is not finite; the definition is left unchanged then.
    pub fn take_over_hull(&mut self, k: &Kernel, points: &[(Point3, f64)]) -> Result<()> {
        let kept = self.absorbed_hull.len();
        self.absorbed_hull.extend_from_slice(points);
        let position = self.position;
        if let Err(e) = self.set_position(k, position) {
            self.absorbed_hull.truncate(kept);
            return Err(e);
        }
        Ok(())
    }

    /// Sets the owning proto vertex (`SetProtoVertex`).
    pub fn set_proto_vertex(&mut self, pv: Option<ProtoVertexId>) {
        self.proto_vertex = pv;
    }

    /// Sets the vertex of B-rep `which` (1, else 2) (`SetFinalVertex`).
    pub fn set_final_vertex(&mut self, which: i32, vertex: Option<O>) {
        if which == 1 {
            self.final_vtx1 = vertex;
        } else {
            self.final_vtx2 = vertex;
        }
    }

    /// Sets the classification object of B-rep `which` (`SetSrcTopo`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for `which` other than 1 and 2.
    pub fn set_src_topo(&mut self, which: i32, t: PointClassType, topo: Option<O>) -> Result<()> {
        if which == 1 {
            self.pc1.set_class_object(t, topo);
        } else if which == 2 {
            self.pc2.set_class_object(t, topo);
        } else {
            return Err(SolidError::topology(
                OP_SRC_TOPO,
                TopologyFailure::BrepSideNotOneOrTwo { which },
            ));
        }
        Ok(())
    }

    /// Recomputes both classifications' parameters at the position
    /// (`SetPointParameters`; statuses ignored upstream, passed on as the fork does,
    /// bcc6f01).
    ///
    /// # Errors
    ///
    /// Those of the classifications.
    pub fn set_point_parameters(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
    ) -> Result<()> {
        self.pc1
            .compute_point_parameters(k, geometry, self.position)?;
        self.pc2
            .compute_point_parameters(k, geometry, self.position)?;
        Ok(())
    }
}

// ---- SmEdgeDefinition -------------------------------------------------------------------

/// The `SM_TYPE` of a source topology object, as an [`EdgeDefinition`] caches it
/// (`m_pSrcTopo1_TYPE`).
fn src_type<O: ClassObject>(topo: O) -> ClassObjectKind {
    topo.class_kind()
}

/// One curve intersection between a topology object of each B-rep
/// (`SmEdgeDefinition`). Its curves are handles to the caller's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeDefinition<O> {
    /// `m_pXSectCurve3d`.
    xsect_curve_3d: Option<O>,
    /// `m_pXSectUVCurve1`.
    xsect_uv_curve1: Option<O>,
    /// `m_pXSectUVCurve2`.
    xsect_uv_curve2: Option<O>,
    /// `m_pXSectInterval`.
    xsect_interval: Extent1d,
    /// `m_pSrcTopo1` (never null: set by the constructor and by `set_src_topo`).
    src_topo1: O,
    /// `m_pSrcTopo2` (never null, as `src_topo1`).
    src_topo2: O,
    /// `m_pSrcTopo1_TYPE`.
    src_topo1_type: ClassObjectKind,
    /// `m_pSrcTopo2_TYPE`.
    src_topo2_type: ClassObjectKind,
    /// `m_pProtoEdge`.
    proto_edge: Option<ProtoEdgeId>,
    /// `m_dTol`.
    tol: f64,
    /// `m_pFinalEdge1`.
    final_edge1: Option<O>,
    /// `m_pFinalEdge2`.
    final_edge2: Option<O>,
    /// Not upstream (#34987): the intersection curve `xsect_curve_3d` was cut from and the
    /// interval it was cut over, in that curve's parameter ([`EdgeDefinition::cut_from`]).
    /// `None` for a definition that was not made from a classified interval.
    xsect_source: Option<(O, Extent1d)>,
}

impl<O: ClassObject> EdgeDefinition<O> {
    /// `SmEdgeDefinition(pXSectCurve3d, pXSectInterval, pSrcTopo1, pSrcTopo2, dTol,
    /// pXSectUVCurve1, pXSectUVCurve2, pMyProtoEdge)`; the source objects' types are
    /// cached.
    #[must_use]
    pub fn new(
        xsect_curve_3d: Option<O>,
        xsect_interval: Extent1d,
        src_topo1: O,
        src_topo2: O,
        tol: f64,
        xsect_uv_curve1: Option<O>,
        xsect_uv_curve2: Option<O>,
        proto_edge: Option<ProtoEdgeId>,
    ) -> Self {
        Self {
            xsect_curve_3d,
            xsect_uv_curve1,
            xsect_uv_curve2,
            xsect_interval,
            src_topo1,
            src_topo2,
            src_topo1_type: src_type(src_topo1),
            src_topo2_type: src_type(src_topo2),
            proto_edge,
            tol,
            final_edge1: None,
            final_edge2: None,
            xsect_source: None,
        }
    }

    /// Not upstream (#34987): this definition, recording that its curve is a trimmed copy
    /// of the intersection curve `curve` over `interval`. The copy is another object, and
    /// the definition's own interval may be reparametrised to its proto edge's, so only
    /// this record says which piece of which curve the definition is
    /// ([`EdgeDefinition::is_another_piece_of`]). A definition copied or split from this one
    /// keeps the record: its piece lies within `interval`.
    #[must_use]
    pub fn cut_from(mut self, curve: Option<O>, interval: Extent1d) -> Self {
        self.xsect_source = curve.map(|c| (c, interval));
        self
    }

    /// Not upstream (#34987): whether the interval `tgt_domain` of the intersection curve
    /// `tgt_curve`, whose natural interval is `natural`, is another piece of the curve this
    /// definition was cut from: the same curve, over an interval that shares no more than
    /// an end with the definition's. Two such pieces are two different runs of points,
    /// however near each other they lie. Both intervals must lie within `natural`, so that
    /// neither is read a period off the other; `false` for a definition with no record
    /// ([`EdgeDefinition::cut_from`]).
    #[must_use]
    pub fn is_another_piece_of(
        &self,
        tgt_curve: Option<O>,
        tgt_domain: &Extent1d,
        natural: &Extent1d,
    ) -> bool {
        let (Some((source, cut)), Some(tgt)) = (self.xsect_source, tgt_curve) else {
            return false;
        };
        let within = |i: &Extent1d| natural.min() <= i.min() && i.max() <= natural.max();
        source == tgt
            && within(&cut)
            && within(tgt_domain)
            && (tgt_domain.min() >= cut.max() || tgt_domain.max() <= cut.min())
    }

    /// The copy constructor `SmEdgeDefinition(const SmEdgeDefinition&)`: everything
    /// but the final edges (left null).
    #[must_use]
    pub fn copy_definition(&self) -> Self {
        Self {
            final_edge1: None,
            final_edge2: None,
            ..self.clone()
        }
    }

    /// The destructor `~SmEdgeDefinition`: the curves it deletes, those not consumed
    /// by an imprint (the 3d and first UV curve when B-rep 1's source is an edge, the
    /// second UV curve when B-rep 2's is).
    #[must_use]
    pub fn destroy(mut self) -> Vec<O> {
        let mut deleted = Vec::new();
        if self.src_topo_type(1) == PointClassType::Edge {
            deleted.extend(self.xsect_curve_3d.take());
            deleted.extend(self.xsect_uv_curve1.take());
        }
        if self.src_topo_type(2) == PointClassType::Edge {
            deleted.extend(self.xsect_uv_curve2.take());
        }
        deleted
    }

    /// Deletes all three curves (`Destruct`): the handles deleted.
    pub fn destruct(&mut self) -> Vec<O> {
        let mut deleted = Vec::new();
        deleted.extend(self.xsect_curve_3d.take());
        deleted.extend(self.xsect_uv_curve1.take());
        deleted.extend(self.xsect_uv_curve2.take());
        deleted
    }

    /// The 3d intersection curve (`GetXSectCurve3d`).
    #[must_use]
    pub const fn xsect_curve_3d(&self) -> Option<O> {
        self.xsect_curve_3d
    }

    /// The curve interval (`GetXSectInterval`).
    #[must_use]
    pub const fn xsect_interval(&self) -> Extent1d {
        self.xsect_interval
    }

    /// The tolerance (`GetTolerance`, as an `SmZoneTol3d`).
    #[must_use]
    pub fn tolerance(&self, k: &Kernel) -> f64 {
        zone_tol3d(k, self.tol)
    }

    /// The raw tolerance `m_dTol` (read directly by `Imprint`).
    #[must_use]
    pub const fn raw_tolerance(&self) -> f64 {
        self.tol
    }

    /// The UV curve on B-rep `which`'s face (1, else 2) (`GetXSectUVCurve`).
    #[must_use]
    pub const fn xsect_uv_curve(&self, which: i32) -> Option<O> {
        if which == 1 {
            self.xsect_uv_curve1
        } else {
            self.xsect_uv_curve2
        }
    }

    /// The source object in B-rep `which` (`GetSrcTopo`).
    #[must_use]
    pub const fn src_topo(&self, which: i32) -> Option<O> {
        if which == 1 {
            Some(self.src_topo1)
        } else {
            Some(self.src_topo2)
        }
    }

    /// The classification type of the cached source type in B-rep `which`
    /// (`GetSrcTopo_TYPE`): vertex, edge, face, region, else unknown.
    #[must_use]
    pub fn src_topo_type(&self, which: i32) -> PointClassType {
        let t = if which == 1 {
            self.src_topo1_type
        } else {
            self.src_topo2_type
        };
        match t {
            ClassObjectKind::Vertex => PointClassType::Vertex,
            ClassObjectKind::Edge => PointClassType::Edge,
            ClassObjectKind::Face => PointClassType::Face,
            ClassObjectKind::Region => PointClassType::Region,
            _ => PointClassType::Unknown,
        }
    }

    /// The owning proto edge (`GetProtoEdge`).
    #[must_use]
    pub const fn proto_edge(&self) -> Option<ProtoEdgeId> {
        self.proto_edge
    }

    /// The edge made in B-rep `which` (`GetFinalEdge`).
    #[must_use]
    pub const fn final_edge(&self, which: i32) -> Option<O> {
        if which == 1 {
            self.final_edge1
        } else {
            self.final_edge2
        }
    }

    /// Sets the edge made in B-rep `which` (1, else 2) (the imprint's write of
    /// `m_pFinalEdge`).
    pub fn set_final_edge(&mut self, which: i32, edge: Option<O>) {
        if which == 1 {
            self.final_edge1 = edge;
        } else {
            self.final_edge2 = edge;
        }
    }

    /// Sets the 3d curve (`SetXSectCurve3d`).
    pub fn set_xsect_curve_3d(&mut self, curve: Option<O>) {
        self.xsect_curve_3d = curve;
    }

    /// Sets the UV curve of B-rep `which` (1, else 2) (`SetXSectCurveUV`).
    pub fn set_xsect_curve_uv(&mut self, which: i32, curve: Option<O>) {
        if which == 1 {
            self.xsect_uv_curve1 = curve;
        } else {
            self.xsect_uv_curve2 = curve;
        }
    }

    /// Sets the owning proto edge (`SetProtoEdge`).
    pub fn set_proto_edge(&mut self, pe: Option<ProtoEdgeId>) {
        self.proto_edge = pe;
    }

    /// Sets the curve interval (`SetXSectInterval(const SmExtent1d&)`).
    pub fn set_xsect_interval(&mut self, interval: Extent1d) {
        self.xsect_interval = interval;
    }

    /// Sets the source object of B-rep `which` (1, else 2) and caches its type
    /// (`SetSrcTopo`; the classification type is unused).
    pub fn set_src_topo(&mut self, which: i32, _t: PointClassType, topo: O) {
        if which == 1 {
            self.src_topo1 = topo;
            self.src_topo1_type = src_type(topo);
        } else {
            self.src_topo2 = topo;
            self.src_topo2_type = src_type(topo);
        }
    }

    /// The 3d curve's point at the start (or end) of the interval
    /// (`GetEndPosition(SmBoolean, SmPoint3d&)`; the evaluation status is ignored
    /// upstream, passed on as the fork does, bcc6f01).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a curve; [`SolidError::Unported`] from
    /// the evaluation.
    pub fn end_position(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        at_start: bool,
    ) -> Result<Point3> {
        // pick end param
        let param = if at_start {
            self.xsect_interval.min()
        } else {
            self.xsect_interval.max()
        };

        // evaluate Pos3d (passed on, fork bcc6f01)
        curve_of(geometry, self.xsect_curve_3d)?.evaluate_point(k, param)
    }

    /// The point and/or tangent of the 3d curve at `param` (`Evaluate`): `None` for
    /// what was not asked.
    ///
    /// # Errors
    ///
    /// Those of the curve's evaluation; [`SolidError::InvalidInput`] without a curve.
    pub fn evaluate(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        param: f64,
        want_pos: bool,
        want_tan: bool,
    ) -> Result<(Option<Point3>, Option<Vec3>)> {
        if !want_pos && !want_tan {
            return Ok((None, None));
        }

        let curve = curve_of(geometry, self.xsect_curve_3d)?;
        if !want_tan {
            return Ok((Some(curve.evaluate_point(k, param)?), None));
        }

        // Caller wants the deriv vector.
        let pt_vec = curve.evaluate(k, param, 1, true, true)?;
        let pos = pt_vec
            .first()
            .copied()
            .ok_or(dangling("evaluation result"))?;
        let tan = pt_vec
            .get(1)
            .copied()
            .ok_or(dangling("evaluation result"))?;
        Ok((want_pos.then_some(pos), Some(tan)))
    }

    /// [`EdgeDefinition::evaluate`] at the middle of the interval (`EvaluateMid`).
    ///
    /// # Errors
    ///
    /// Those of [`EdgeDefinition::evaluate`].
    pub fn evaluate_mid(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        want_pos: bool,
        want_tan: bool,
    ) -> Result<(Option<Point3>, Option<Vec3>)> {
        let param = self.xsect_interval.mid();
        self.evaluate(k, geometry, param, want_pos, want_tan)
    }

    /// Reverses the parameterisation of the 3d and UV curves, each updating the
    /// interval in turn (`ReverseOrientation`).
    ///
    /// # Errors
    ///
    /// Those of [`Curve::reverse_parameterization`] (the first failure stops);
    /// [`SolidError::InvalidInput`] for an unknown curve handle.
    pub fn reverse_orientation(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoGeometry<O>,
    ) -> Result<()> {
        for c in [
            self.xsect_curve_3d,
            self.xsect_uv_curve1,
            self.xsect_uv_curve2,
        ]
        .into_iter()
        .flatten()
        {
            let curve = geometry
                .curve_mut(c)
                .ok_or(dangling("curve handle is unknown"))?;
            self.xsect_interval = curve.reverse_parameterization(k, &self.xsect_interval)?;
        }
        Ok(())
    }

    /// Sets the interval from two values, reversing the curves first when
    /// `min > max` (`SetXSectInterval(double, double)`; the reversal's status is
    /// ignored).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the reversal.
    pub fn set_xsect_interval_min_max(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoGeometry<O>,
        min: f64,
        max: f64,
    ) -> Result<()> {
        // fork bcc6f01: returns the reversal's and the interval's statuses
        if min <= max {
            self.xsect_interval.set_min_max(min, max)?;
        } else {
            self.reverse_orientation(k, geometry)?;
            self.xsect_interval.set_min_max(max, min)?;
        }
        Ok(())
    }

    /// Reparameterises the curves to `new_domain`, reversing them first when asked
    /// (`Reparameterize`; the reversal's status is ignored). Nothing is edited when
    /// the domain is already the interval (to the scaled zero).
    ///
    /// # Errors
    ///
    /// Those of [`Curve::edit_parameterization`]; [`SolidError::InvalidInput`]
    /// without a 3d curve.
    pub fn reparameterize(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoGeometry<O>,
        new_domain: &Extent1d,
        reverse: bool,
    ) -> Result<()> {
        if reverse {
            self.reverse_orientation(k, geometry)?;
        }

        if new_domain.are_same(&self.xsect_interval) {
            return Ok(());
        }

        self.xsect_interval = *new_domain;

        let c3 = self
            .xsect_curve_3d
            .and_then(|c| geometry.curve_mut(c))
            .ok_or(dangling("curve handle is null or unknown"))?;
        c3.edit_parameterization(k, new_domain)?;

        for c in [self.xsect_uv_curve1, self.xsect_uv_curve2]
            .into_iter()
            .flatten()
        {
            geometry
                .curve_mut(c)
                .ok_or(dangling("curve handle is unknown"))?
                .edit_parameterization(k, new_domain)?;
        }
        Ok(())
    }

    /// Whether `position` is an interior point of the definition near its start (or
    /// end) (`IsInteriorPoint`): farther than `tol` from that end, dropping onto the
    /// 3d curve (minimising, guessed at that end) within `tol` of it, in that half of
    /// the interval, with the drop point farther than `tol` from the end. The parameter is the drop
    /// parameter when the result is `true` (or the end parameter when the position
    /// is at the end).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a curve; [`SolidError::Unported`] from
    /// the drop.
    pub fn is_interior_point(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        position: Point3,
        tol: f64,
        at_start: bool,
    ) -> Result<(bool, f64)> {
        let guess = if at_start {
            self.xsect_interval.min()
        } else {
            self.xsect_interval.max()
        };
        let mut param = guess;

        // fork bcc6f01: no end position, no evidence
        let Some(end_pos) = eval_point_or_no(k, curve_of(geometry, self.xsect_curve_3d)?, guess)?
        else {
            return Ok((false, guess));
        };
        let dist = position.distance(end_pos);
        if dist < tol {
            return Ok((false, param));
        }

        // Drop the point to our 3d curve.
        let dropped = ignored(curve_of(geometry, self.xsect_curve_3d)?.drop_point(
            k,
            &self.xsect_interval,
            position,
            None,
            tol,
            Some(guess),
            SolverOperation::Minimize,
        ))?;
        let Some(d) = dropped else {
            return Ok((false, param));
        };
        param = d.parameter;
        if !d.success {
            return Ok((false, param));
        }

        // SM_SO_MINIMIZE succeeds for any converged closest point, however far away.
        // A true result lets UpdateEdges() trim this EdgeDef to the parameter, so the
        // position must actually lie on the curve. (`!(dDropDist <= sTol3d)`: a NaN
        // distance is rejected.)
        if d.distance.is_nan() || d.distance > tol {
            return Ok((false, param));
        }

        // Sometimes for very short Edges, the point will be at or near the far end.
        if at_start && param > self.xsect_interval.mid() {
            return Ok((false, param));
        }
        if !at_start && param < self.xsect_interval.mid() {
            return Ok((false, param));
        }

        // See whether the split point is interior to this EdgeDef (in 3d).
        let edge_pt = match self.evaluate(k, geometry, param, true, false) {
            Ok((Some(p), _)) => p,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // fork bcc6f01: no value, no evidence
            Err(_) => return Ok((false, param)),
            Ok((None, _)) => Vec3::UNDEF,
        };
        let dist = edge_pt.distance(end_pos);
        Ok((dist > tol, param))
    }
}

// ---- SmProtoVertex ----------------------------------------------------------------------

/// A set of vertex definitions at about the same position (`SmProtoVertex`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProtoVertex {
    /// `m_sPosition`.
    position: Point3,
    /// `m_dTol`.
    tol: f64,
    /// `m_sVertexDefinitions`.
    vertex_defs: Vec<VertexDefId>,
    /// `m_sProtoEdges` (a closed proto edge is listed twice).
    proto_edges: Vec<ProtoEdgeId>,
    /// The SMLib fork's `m_bAbsorbedProtoEdge`: a degenerate proto edge of ours was dropped,
    /// so our vertices stand for its curve (WR-306, opt-in).
    absorbed_proto_edge: bool,
    /// Not upstream (#16637): the computed points (positions and object points) of the
    /// vertex definitions combined away at this proto vertex, the attached curve ends
    /// evaluated when it combined them, and the points of the definitions that remained
    /// when it moved, which every write of its position covers
    /// ([`ProtoVertex::set_position`]).
    absorbed_points: Vec<Point3>,
    /// Not upstream (#16637): a point to absorb here (of a definition combined away or an
    /// attached curve end) could not be computed, so `absorbed_points` is incomplete and
    /// `resolve_proto_vertex` leaves the position where upstream puts it.
    absorbed_unbounded: bool,
    /// Not upstream (solidcraft#40889): a second crossing of an edge that only touches a face
    /// was given up for a vertex here.
    joined_touch: bool,
}

impl ProtoVertex {
    /// Not upstream (solidcraft#40889): whether a second crossing of an edge that only touches a
    /// face was given up for a vertex here ([`ProtoVertex::set_joined_touch`]). The curves that
    /// ended there are then continued to the vertex.
    #[must_use]
    pub const fn joined_touch(&self) -> bool {
        self.joined_touch
    }

    /// Records it ([`ProtoVertex::joined_touch`]).
    pub fn set_joined_touch(&mut self) {
        self.joined_touch = true;
    }

    /// Whether a degenerate proto edge of this proto vertex was dropped (the fork's
    /// `AbsorbedProtoEdge`, WR-306).
    #[must_use]
    pub const fn absorbed_proto_edge(&self) -> bool {
        self.absorbed_proto_edge
    }

    /// Not upstream (#16637): the computed points (positions and object points) of the
    /// vertex definitions combined away at this proto vertex, the attached curve ends
    /// evaluated when it combined them, and, when it moved, the points of the definitions
    /// that remained and the attached curve ends that trace to them.
    #[must_use]
    pub fn absorbed_points(&self) -> &[Point3] {
        &self.absorbed_points
    }

    /// Not upstream (#16637): whether a point to absorb here could not be computed (so
    /// [`ProtoVertex::absorbed_points`] is incomplete).
    #[must_use]
    pub const fn absorbed_unbounded(&self) -> bool {
        self.absorbed_unbounded
    }

    /// Not upstream (#16637): records the computed points of vertex definitions combined
    /// away at this proto vertex, and whether every point of them was computed. It does not
    /// change the tolerance: the caller places the vertex ([`ProtoVertex::set_position`])
    /// or covers the points where it is ([`ProtoVertex::cover_absorbed`]).
    pub fn absorb(&mut self, points: &[Point3], bounded: bool) {
        self.absorbed_points.extend_from_slice(points);
        self.absorbed_unbounded = self.absorbed_unbounded || !bounded;
    }

    /// Not upstream (#16637): widens the tolerance to reach every absorbed point from the
    /// position: the largest computed distance, rounded up by `γ_4` for the distance's own
    /// rounding. Distances between computed points only, no stored gap and no estimate.
    /// A non-finite distance (a non-finite position, or a distance that overflows) never
    /// widens, so the tolerance stays finite; that point is then not covered, so it marks
    /// the absorbed points unbounded ([`ProtoVertex::absorbed_unbounded`]: no later move).
    pub fn cover_absorbed(&mut self) {
        use crate::nurbs::math::gamma;
        let mut reach = 0.0_f64;
        for &at in &self.absorbed_points {
            let r = self.position.distance(at) * (1.0 + gamma(4));
            if !r.is_finite() {
                self.absorbed_unbounded = true;
            } else if r > reach {
                reach = r;
            }
        }
        if reach > self.tol {
            self.tol = reach;
        }
    }

    /// Not upstream: the largest distance from `centre` to any point in
    /// [`ProtoVertex::absorbed_points`], or `0.0` when none are recorded, the set is
    /// incomplete ([`ProtoVertex::absorbed_unbounded`]), or any distance is non-finite.
    #[must_use]
    pub fn absorbed_reach(&self, centre: Point3) -> f64 {
        if self.absorbed_points.is_empty() || self.absorbed_unbounded {
            return 0.0;
        }
        let mut reach = 0.0_f64;
        for &at in &self.absorbed_points {
            let d = centre.distance(at);
            if !d.is_finite() {
                return 0.0;
            }
            if d > reach {
                reach = d;
            }
        }
        reach
    }

    /// Marks a degenerate proto edge of this proto vertex as dropped (the fork's
    /// `SetAbsorbedProtoEdge`, WR-306).
    pub fn set_absorbed_proto_edge(&mut self) {
        self.absorbed_proto_edge = true;
    }

    /// The position (`GetPosition`).
    #[must_use]
    pub const fn position(&self) -> Point3 {
        self.position
    }

    /// Sets the position (through `GetPosition`'s reference). Not upstream (#16637): the
    /// tolerance then grows to cover every absorbed point from there
    /// ([`ProtoVertex::cover_absorbed`]); with none absorbed it is upstream's write. A
    /// vertex that absorbed points is not moved to a non-finite position, from which no
    /// distance to them could be measured: it stays where it is, still covering them.
    pub fn set_position(&mut self, position: Point3) {
        let finite = position.x.is_finite() && position.y.is_finite() && position.z.is_finite();
        if finite || self.absorbed_points.is_empty() {
            self.position = position;
        }
        self.cover_absorbed();
    }

    /// The tolerance (`GetTolerance`, as an `SmZoneTol3d`).
    #[must_use]
    pub fn tolerance(&self, k: &Kernel) -> f64 {
        zone_tol3d(k, self.tol)
    }

    /// The raw tolerance `m_dTol`.
    #[must_use]
    pub const fn raw_tolerance(&self) -> f64 {
        self.tol
    }

    /// Sets the raw tolerance `m_dTol` (the writes of `AddVertexDefinition`).
    pub fn set_raw_tolerance(&mut self, tol: f64) {
        self.tol = tol;
    }

    /// `GetNumVertexDefinitions`.
    #[must_use]
    pub fn num_vertex_definitions(&self) -> usize {
        self.vertex_defs.len()
    }

    /// `GetNumProtoEdges`.
    #[must_use]
    pub fn num_proto_edges(&self) -> usize {
        self.proto_edges.len()
    }

    /// The vertex definitions (`GetVertexDefinitions`).
    #[must_use]
    pub fn vertex_definitions(&self) -> &[VertexDefId] {
        &self.vertex_defs
    }

    /// Mutable access to the vertex definitions (`GetVertexDefinitions`).
    pub fn vertex_definitions_mut(&mut self) -> &mut Vec<VertexDefId> {
        &mut self.vertex_defs
    }

    /// The connected proto edges (`GetProtoEdges`).
    #[must_use]
    pub fn proto_edges(&self) -> &[ProtoEdgeId] {
        &self.proto_edges
    }

    /// Mutable access to the connected proto edges (`GetProtoEdges`).
    pub fn proto_edges_mut(&mut self) -> &mut Vec<ProtoEdgeId> {
        &mut self.proto_edges
    }

    /// Forgets the vertex definitions (`ClearVertexDefinitions`).
    pub fn clear_vertex_definitions(&mut self) {
        self.vertex_defs.clear();
    }

    /// Lists `pe`, even when already listed (`AddProtoEdge`, design decision DD1).
    pub fn add_proto_edge(&mut self, pe: ProtoEdgeId) {
        self.proto_edges.push(pe);
    }

    /// Unlists the first entry `vd` (`RemoveVertexDefinition`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `vd` is not listed.
    pub fn remove_vertex_definition(&mut self, vd: VertexDefId) -> Result<()> {
        match self.vertex_defs.iter().position(|&x| x == vd) {
            Some(i) => {
                self.vertex_defs.remove(i);
                Ok(())
            }
            None => Err(SolidError::topology(OP, TopologyFailure::NotOnOwnerList)),
        }
    }

    /// Unlists the first entry `pe` (`RemoveProtoEdge`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `pe` is not listed.
    pub fn remove_proto_edge(&mut self, pe: ProtoEdgeId) -> Result<()> {
        match self.proto_edges.iter().position(|&x| x == pe) {
            Some(i) => {
                self.proto_edges.remove(i);
                Ok(())
            }
            None => Err(SolidError::topology(OP, TopologyFailure::NotOnOwnerList)),
        }
    }
}

// ---- SmProtoEdge ------------------------------------------------------------------------

/// A set of edge definitions along about the same curve between two proto vertices
/// (`SmProtoEdge`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProtoEdge {
    /// `m_pXSectInterval`.
    xsect_interval: Extent1d,
    /// `m_pStartPV`.
    start_pv: Option<ProtoVertexId>,
    /// `m_pEndPV`.
    end_pv: Option<ProtoVertexId>,
    /// `m_sEdgeDefs`.
    edge_defs: Vec<EdgeDefId>,
    /// `m_dTol`.
    tol: f64,
    /// `m_sOverlappingPEs`.
    overlapping_pes: Vec<ProtoEdgeId>,
    /// `m_sCoincPFs`.
    coinc_pfs: Vec<ProtoFaceId>,
}

impl ProtoEdge {
    /// The interval (`GetXSectInterval`).
    #[must_use]
    pub const fn xsect_interval(&self) -> Extent1d {
        self.xsect_interval
    }

    /// The tolerance (`GetTolerance`, as an `SmZoneTol3d`).
    #[must_use]
    pub fn tolerance(&self, k: &Kernel) -> f64 {
        zone_tol3d(k, self.tol)
    }

    /// The raw tolerance `m_dTol`.
    #[must_use]
    pub const fn raw_tolerance(&self) -> f64 {
        self.tol
    }

    /// Sets the raw tolerance `m_dTol` (the write of `CombineProtoEdge`).
    pub fn set_raw_tolerance(&mut self, tol: f64) {
        self.tol = tol;
    }

    /// The start proto vertex (`GetStartProtoVertex`).
    #[must_use]
    pub const fn start_proto_vertex(&self) -> Option<ProtoVertexId> {
        self.start_pv
    }

    /// The end proto vertex (`GetEndProtoVertex`).
    #[must_use]
    pub const fn end_proto_vertex(&self) -> Option<ProtoVertexId> {
        self.end_pv
    }

    /// The overlapping proto edges (`GetOverlappingPEs`).
    #[must_use]
    pub fn overlapping_pes(&self) -> &[ProtoEdgeId] {
        &self.overlapping_pes
    }

    /// Empties the overlapping proto edges (`GetOverlappingPEs().ReSet()`).
    pub fn clear_overlapping_pes(&mut self) {
        self.overlapping_pes.clear();
    }

    /// `GetNumEdgeDefinitions`.
    #[must_use]
    pub fn num_edge_definitions(&self) -> usize {
        self.edge_defs.len()
    }

    /// The edge definitions (`GetEdgeDefinitions`).
    #[must_use]
    pub fn edge_definitions(&self) -> &[EdgeDefId] {
        &self.edge_defs
    }

    /// Mutable access to the edge definitions (`GetEdgeDefinitions`).
    pub fn edge_definitions_mut(&mut self) -> &mut Vec<EdgeDefId> {
        &mut self.edge_defs
    }

    /// The coincident proto faces this edge bounds (`GetCoincProtoFaces`).
    #[must_use]
    pub fn coinc_proto_faces(&self) -> &[ProtoFaceId] {
        &self.coinc_pfs
    }

    /// The coincident proto faces, for the edits upstream makes to `m_sCoincPFs`.
    pub fn coinc_proto_faces_mut(&mut self) -> &mut Vec<ProtoFaceId> {
        &mut self.coinc_pfs
    }

    /// Sets the interval (`SetXSectInterval`).
    pub fn set_xsect_interval(&mut self, interval: Extent1d) {
        self.xsect_interval = interval;
    }

    /// Sets the start proto vertex (`SetStartProtoVertex`).
    pub fn set_start_proto_vertex(&mut self, pv: Option<ProtoVertexId>) {
        self.start_pv = pv;
    }

    /// Sets the end proto vertex (`SetEndProtoVertex`).
    pub fn set_end_proto_vertex(&mut self, pv: Option<ProtoVertexId>) {
        self.end_pv = pv;
    }

    /// Lists an overlapping proto edge (`AddOverlappingPE`).
    pub fn add_overlapping_pe(&mut self, pe: ProtoEdgeId) {
        self.overlapping_pes.push(pe);
    }

    /// Lists overlapping proto edges (`AppendOverlappingPEs`).
    pub fn append_overlapping_pes(&mut self, pes: &[ProtoEdgeId]) {
        self.overlapping_pes.extend_from_slice(pes);
    }

    /// Forgets the edge definitions (`ClearEdgeDefinitions`).
    pub fn clear_edge_definitions(&mut self) {
        self.edge_defs.clear();
    }

    /// Replaces `old_pv` by `new_pv` at either end (`ReplaceProtoVertex`).
    pub fn replace_proto_vertex(
        &mut self,
        old_pv: Option<ProtoVertexId>,
        new_pv: Option<ProtoVertexId>,
    ) {
        if self.start_pv == old_pv {
            self.start_pv = new_pv;
        }
        if self.end_pv == old_pv {
            self.end_pv = new_pv;
        }
    }

    /// Unlists the first entry `ed` (`RemoveEdgeDefinition`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `ed` is not listed.
    pub fn remove_edge_definition(&mut self, ed: EdgeDefId) -> Result<()> {
        match self.edge_defs.iter().position(|&x| x == ed) {
            Some(i) => {
                self.edge_defs.remove(i);
                Ok(())
            }
            None => Err(SolidError::topology(OP, TopologyFailure::NotOnOwnerList)),
        }
    }

    /// Clears the ends equal to `pv` (`RemoveProtoVertex`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when neither end is `pv`.
    pub fn remove_proto_vertex(&mut self, pv: Option<ProtoVertexId>) -> Result<()> {
        let mut deleted = false;
        if pv == self.start_pv {
            self.start_pv = None;
            deleted = true;
        }
        if pv == self.end_pv {
            self.end_pv = None;
            deleted = true;
        }
        if deleted {
            Ok(())
        } else {
            Err(SolidError::topology(
                OP,
                TopologyFailure::ProtoVertexNotAnEnd,
            ))
        }
    }
}

// ---- SmProtoFace ------------------------------------------------------------------------

/// A coincident face pair of the two B-reps and the proto edges bounding it
/// (`SmProtoFace`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProtoFace<O> {
    /// `m_pBrep1Face`.
    brep1_face: Option<O>,
    /// `m_pBrep2Face`.
    brep2_face: Option<O>,
    /// `m_sCoincPEs`.
    coinc_pes: Vec<ProtoEdgeId>,
}

impl<O: ClassObject> ProtoFace<O> {
    /// The face of B-rep `which` (1, else 2) (`GetSrcTopo`).
    #[must_use]
    pub const fn src_topo(&self, which: i32) -> Option<O> {
        if which == 1 {
            self.brep1_face
        } else {
            self.brep2_face
        }
    }

    /// Always [`PointClassType::Face`] (`GetSrcTopo_TYPE`).
    #[must_use]
    pub const fn src_topo_type(&self, _which: i32) -> PointClassType {
        PointClassType::Face
    }

    /// The bounding proto edges (`GetCoincProtoEdges`).
    #[must_use]
    pub fn coinc_proto_edges(&self) -> &[ProtoEdgeId] {
        &self.coinc_pes
    }

    /// The bounding proto edges, for the edits of the list upstream makes through the
    /// pointer `GetCoincProtoEdges` returns.
    pub fn coinc_proto_edges_mut(&mut self) -> &mut Vec<ProtoEdgeId> {
        &mut self.coinc_pes
    }

    /// Sets the face of B-rep `which` (1, else 2): the object when it is a face
    /// (`SetSrcTopo`, `SM_CAST_PTR(SmFace, pTopo)`).
    pub fn set_src_topo(&mut self, which: i32, _t: PointClassType, topo: Option<O>) {
        let face = topo.filter(|t| t.class_kind() == ClassObjectKind::Face);
        if which == 1 {
            self.brep1_face = face;
        } else {
            self.brep2_face = face;
        }
    }
}

// ---- SmProtoTopologyManager -------------------------------------------------------------

/// The proto topology of one Boolean (`SmProtoTopologyManager`): the lists of proto
/// vertices, edges and faces, and the store every proto object and definition of
/// the operation lives in (upstream allocates them with `new (pOwner)`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProtoTopologyManager<O> {
    /// `m_pBrep1`.
    brep1: O,
    /// `m_pBrep2`.
    brep2: O,
    /// `m_pTI`.
    ti: O,
    /// `m_dTol`.
    tol: f64,
    /// Not upstream: tighter of the two operand B-reps' tolerances, for bounding the
    /// vertex tolerance that `same_contact` combining may introduce (`Test #82`).
    min_brep_tol: f64,
    max_brep_tol: f64,
    /// Not upstream (#33616): how many crossings classified onto a vertex of each B-rep were
    /// left without a proto vertex because the two vertices lie farther apart than their
    /// intersection tolerance (`find_or_create_proto_vertex_crossing`).
    pub(crate) apart_vertex_crossings: usize,
    /// Not upstream (#37090): edges newly created by `brep_make_edge_in_face` in B-rep 1
    /// and B-rep 2 during this imprint (never pre-existing B-rep edges reused via
    /// `along_edge` or `PointClassType::Edge`).
    imprinted_edges1: Vec<O>,
    imprinted_edges2: Vec<O>,
    /// `m_dCaptureDistance`.
    capture_distance: f64,
    /// `m_sPVs`.
    pvs: Vec<ProtoVertexId>,
    /// `m_sPEs`.
    pes: Vec<ProtoEdgeId>,
    /// `m_sPFs`.
    pfs: Vec<ProtoFaceId>,
    /// Every vertex definition made (`None` once deleted).
    vertex_def_store: Vec<Option<VertexDefinition<O>>>,
    /// Every edge definition made.
    edge_def_store: Vec<Option<EdgeDefinition<O>>>,
    /// Every proto vertex made.
    pv_store: Vec<Option<ProtoVertex>>,
    /// Every proto edge made.
    pe_store: Vec<Option<ProtoEdge>>,
    /// Every proto face made.
    pf_store: Vec<Option<ProtoFace<O>>>,
    /// Not upstream (WR-619): final vertices `(vertex, max_gap, speck_start, speck_end)`
    /// whose collapsed speck definition `SmEdgeDefinition::Imprint` skipped, so
    /// `ImprintIntersections` grows each vertex's tolerance to cover the speck's span.
    skipped_speck_vertices: Vec<(O, f64, Point3, Point3)>,
    /// Not upstream: the contact points a rule has proved one point
    /// ([`ProtoTopologyManager::set_declared_contacts`]).
    declared_contacts: Vec<DeclaredContact>,
    /// Not upstream: the uncertainty regions of the points each listed proto vertex was
    /// made of or took in ([`ProtoTopologyManager::find_proto_vertex_within`]).
    regions: Vec<(ProtoVertexId, DeclaredContact)>,
    /// Not upstream: the points a listed proto vertex took in on one face of a B-rep across
    /// that face's seam from a definition of its own on the same objects
    /// ([`ProtoTopologyManager::note_seam_straddle`]).
    seam_straddles: Vec<SeamStraddle>,
    /// Not upstream (#15718): pairs (B-rep 1's edge, B-rep 2's edge) of line edges whose
    /// two ends lie within their intersection tolerance of each other, end for end: one
    /// coincident interval, so a point where the two cross is no event and gets no vertex
    /// definition ([`ProtoTopologyManager::set_coincident_edges`]).
    coincident_edges: Vec<(O, O)>,
    /// Not upstream (WR-214): the first refusal of a proto edge from a proto vertex back
    /// to itself whose curve leaves its ends' reach of a definition on a vertex; the
    /// Boolean returns it once every proto edge is resolved
    /// ([`ProtoTopologyManager::take_self_loop_refusal`]).
    self_loop_refusal: Option<SolidError>,
    /// Not upstream (tangency-labs/solidcraft#35333): the definitions by the face they lie on,
    /// for the splits of the imprint
    /// ([`ProtoTopologyManager::definitions_a_split_can_move`]).
    pub(in crate::topology::proto_topology) face_definitions: FaceDefinitions,
    /// Derived `EntityRef`-keyed lookup cache for listed `EdgeDefinition`s and
    /// `VertexDefinition`s (pure cache; ignored by `PartialEq`).
    def_index: DefIndex,
    /// Derived per-PV region adjacency ordered by `region_seq` matching `self.regions`
    /// (pure cache; ignored by `PartialEq`).
    pv_regions: PvRegionIndex,
    /// Derived 3D spatial grid for listed `ProtoVertex` lookups once `pvs.len()` exceeds
    /// [`PV_SPATIAL_THRESHOLD`] (pure cache; ignored by `PartialEq`).
    pv_spatial: PvSpatialIndex,
}

/// Minimum listed proto-vertex count before activating the 3D spatial grid so tiny
/// booleans (e.g. single-cylinder sequential cuts) pay zero grid allocation overhead.
pub(crate) const PV_SPATIAL_THRESHOLD: usize = 24;

/// Derived per-PV region index storing `(region_seq, DeclaredContact)` in exact
/// chronological `self.regions` order. Ignored by `PartialEq`.
#[derive(Debug, Clone, Default)]
struct PvRegionIndex {
    next_seq: u64,
    by_pv: Vec<Vec<(u64, DeclaredContact)>>,
}

impl PartialEq for PvRegionIndex {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl PvRegionIndex {
    fn clear(&mut self) {
        self.next_seq = 0;
        self.by_pv.clear();
    }

    fn push(&mut self, pv: ProtoVertexId, region: DeclaredContact) {
        let idx = pv.0 as usize;
        if self.by_pv.len() <= idx {
            self.by_pv.resize_with(idx + 1, Vec::new);
        }
        let seq = self.next_seq;
        self.next_seq = seq.wrapping_add(1);
        if let Some(list) = self.by_pv.get_mut(idx) {
            list.push((seq, region));
        }
    }

    fn of(&self, pv: ProtoVertexId) -> &[(u64, DeclaredContact)] {
        self.by_pv.get(pv.0 as usize).map_or(&[], Vec::as_slice)
    }

    fn clear_pv(&mut self, pv: ProtoVertexId) {
        if let Some(list) = self.by_pv.get_mut(pv.0 as usize) {
            list.clear();
        }
    }

    fn merge_into(&mut self, target: ProtoVertexId, source: ProtoVertexId) {
        if target == source {
            return;
        }
        let Some(src) = self.by_pv.get_mut(source.0 as usize).map(core::mem::take) else {
            return;
        };
        if src.is_empty() {
            return;
        }
        let dst_idx = target.0 as usize;
        if self.by_pv.len() <= dst_idx {
            self.by_pv.resize_with(dst_idx + 1, Vec::new);
        }
        let Some(dst) = self.by_pv.get_mut(dst_idx) else {
            return;
        };
        if dst.is_empty() {
            *dst = src;
            return;
        }
        let old_dst = core::mem::take(dst);
        let mut merged = Vec::new();
        let (mut i, mut j) = (0usize, 0usize);
        while let (Some(&a), Some(&b)) = (old_dst.get(i), src.get(j)) {
            if a.0 <= b.0 {
                merged.push(a);
                i += 1;
            } else {
                merged.push(b);
                j += 1;
            }
        }
        if let Some(rest) = old_dst.get(i..) {
            merged.extend_from_slice(rest);
        }
        if let Some(rest) = src.get(j..) {
            merged.extend_from_slice(rest);
        }
        *dst = merged;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PvGridSlot {
    Cell((i64, i64, i64)),
    Wide,
}

/// Computes the 3D uniform grid cell for `pos` when every coordinate is finite and within
/// `1e12 * cell` (guarantees `|floor(a) - floor(b)| <= 1` whenever `|px - qx| <= 0.5 * cell`,
/// with no `i64` overflow or precision loss).
fn pv_point_cell(pos: Point3, cell: f64) -> Option<(i64, i64, i64)> {
    let max_coord = 1e12 * cell;
    if !max_coord.is_finite() {
        return None;
    }
    let axis = |c: f64| -> Option<i64> {
        if !(c.is_finite() && c.abs() <= max_coord) {
            return None;
        }
        let q = (c / cell).floor();
        if !(q.is_finite() && q.abs() <= 1e13) {
            return None;
        }
        Some(q as i64)
    };
    Some((axis(pos.x)?, axis(pos.y)?, axis(pos.z)?))
}

fn pv_valid_cell_size(capture_distance: f64) -> Option<f64> {
    if !(capture_distance.is_finite() && capture_distance > 0.0) {
        return None;
    }
    let cell = 2.0 * capture_distance;
    cell.is_finite().then_some(cell)
}

/// Derived 3D spatial grid (`cell = 2 * capture_distance`) for listed `ProtoVertex`
/// queries (`find_proto_vertex`, `find_proto_vertex_within_if`,
/// `proto_vertex_not_apart_from`). Ignored by `PartialEq`.
#[derive(Debug, Clone, Default)]
struct PvSpatialIndex {
    /// Inactive while `pvs.len() <= PV_SPATIAL_THRESHOLD` (zero allocation on small cuts).
    active: bool,
    /// When `true`, `&self` queries fall back to scanning `self.pvs` directly.
    dirty: bool,
    capture_distance: f64,
    cell_size: Option<f64>,
    next_seq: u64,
    pv_seq: Vec<Option<u64>>,
    pv_slot: Vec<Option<PvGridSlot>>,
    cells: BTreeMap<(i64, i64, i64), Vec<ProtoVertexId>>,
    /// PVs whose `raw_tol` is non-finite / negative / `> capture_distance` or whose
    /// position is non-finite / exceeds `1e12 * cell`; always checked on every query.
    wide: Vec<ProtoVertexId>,
}

impl PartialEq for PvSpatialIndex {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl PvSpatialIndex {
    fn clear(&mut self) {
        self.active = false;
        self.dirty = false;
        self.capture_distance = 0.0;
        self.cell_size = None;
        self.next_seq = 0;
        self.pv_seq.clear();
        self.pv_slot.clear();
        self.cells.clear();
        self.wide.clear();
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.pv_seq.clear();
        self.pv_slot.clear();
        self.cells.clear();
        self.wide.clear();
    }

    fn reset_for_rebuild(&mut self, capture_distance: f64) {
        self.active = true;
        self.dirty = false;
        self.capture_distance = capture_distance;
        self.cell_size = pv_valid_cell_size(capture_distance);
        self.next_seq = 0;
        self.pv_seq.clear();
        self.pv_slot.clear();
        self.cells.clear();
        self.wide.clear();
    }

    fn seq(&self, pv: ProtoVertexId) -> Option<u64> {
        self.pv_seq.get(pv.0 as usize).copied().flatten()
    }

    fn is_listed(&self, pv: ProtoVertexId) -> bool {
        self.seq(pv).is_some()
    }

    fn classify_slot(&self, pos: Point3, raw_tol: f64) -> Option<PvGridSlot> {
        let cell = self.cell_size?;
        if !(raw_tol.is_finite() && raw_tol >= 0.0 && raw_tol <= self.capture_distance) {
            return Some(PvGridSlot::Wide);
        }
        match pv_point_cell(pos, cell) {
            Some(key) => Some(PvGridSlot::Cell(key)),
            None => Some(PvGridSlot::Wide),
        }
    }

    fn push_to_slot(&mut self, pv: ProtoVertexId, slot: PvGridSlot) {
        match slot {
            PvGridSlot::Cell(key) => {
                self.cells.entry(key).or_default().push(pv);
            }
            PvGridSlot::Wide => {
                self.wide.push(pv);
            }
        }
    }

    fn remove_from_slot(&mut self, pv: ProtoVertexId, slot: PvGridSlot) {
        match slot {
            PvGridSlot::Cell(key) => {
                let empty = if let Some(bucket) = self.cells.get_mut(&key) {
                    bucket.retain(|&x| x != pv);
                    bucket.is_empty()
                } else {
                    false
                };
                if empty {
                    self.cells.remove(&key);
                }
            }
            PvGridSlot::Wide => {
                self.wide.retain(|&x| x != pv);
            }
        }
    }

    fn insert(&mut self, pv: ProtoVertexId, pos: Point3, raw_tol: f64) {
        let idx = pv.0 as usize;
        if self.pv_seq.len() <= idx {
            self.pv_seq.resize(idx + 1, None);
        }
        if let Some(s) = self.pv_seq.get_mut(idx) {
            *s = Some(self.next_seq);
            self.next_seq = self.next_seq.wrapping_add(1);
        }
        if let Some(slot) = self.classify_slot(pos, raw_tol) {
            if self.pv_slot.len() <= idx {
                self.pv_slot.resize(idx + 1, None);
            }
            if let Some(s) = self.pv_slot.get_mut(idx) {
                *s = Some(slot);
            }
            self.push_to_slot(pv, slot);
        }
    }

    fn update(&mut self, pv: ProtoVertexId, pos: Point3, raw_tol: f64) {
        let Some(new_slot) = self.classify_slot(pos, raw_tol) else {
            return;
        };
        let idx = pv.0 as usize;
        let old_slot = self.pv_slot.get(idx).copied().flatten();
        if old_slot == Some(new_slot) {
            return;
        }
        if let Some(old) = old_slot {
            self.remove_from_slot(pv, old);
        }
        if self.pv_slot.len() <= idx {
            self.pv_slot.resize(idx + 1, None);
        }
        if let Some(s) = self.pv_slot.get_mut(idx) {
            *s = Some(new_slot);
        }
        self.push_to_slot(pv, new_slot);
    }

    fn remove(&mut self, pv: ProtoVertexId) {
        let idx = pv.0 as usize;
        if let Some(s) = self.pv_seq.get_mut(idx) {
            *s = None;
        }
        if let Some(old) = self.pv_slot.get_mut(idx).and_then(Option::take) {
            self.remove_from_slot(pv, old);
        }
    }

    /// Returns candidate listed PVs in exact `self.pvs` order for `position`, or `None`
    /// when the grid is inactive, dirty, has an invalid cell size, or `position` is
    /// non-finite / outside the representable grid range.
    fn query_candidates(&self, position: Point3) -> Option<Vec<ProtoVertexId>> {
        if !self.active || self.dirty {
            return None;
        }
        let cell = self.cell_size?;
        let (qx, qy, qz) = pv_point_cell(position, cell)?;
        let mut ranked: Vec<(u64, ProtoVertexId)> = Vec::new();
        for dx in -1i64..=1 {
            for dy in -1i64..=1 {
                for dz in -1i64..=1 {
                    if let Some(bucket) = self.cells.get(&(qx + dx, qy + dy, qz + dz)) {
                        for &pv in bucket {
                            if let Some(seq) = self.seq(pv) {
                                ranked.push((seq, pv));
                            }
                        }
                    }
                }
            }
        }
        for &pv in &self.wide {
            if let Some(seq) = self.seq(pv) {
                ranked.push((seq, pv));
            }
        }
        ranked.sort_unstable_by_key(|&(seq, _)| seq);
        ranked.dedup_by_key(|&mut (seq, _)| seq);
        Some(ranked.into_iter().map(|(_, pv)| pv).collect())
    }
}

/// Resolves an optional handle through `ClassGeometry::topology_entity`.
/// `Ok(None)` = `None` handle, `Ok(Some(e))` = resolved `EntityRef`, `Err(())` = `Some`
/// handle that `topology_entity` did not resolve (e.g. unit-test mock handles).
fn resolve_opt_entity<O: Copy>(
    geometry: &impl ClassGeometry<O>,
    obj: Option<O>,
) -> core::result::Result<Option<EntityRef>, ()> {
    match obj {
        None => Ok(None),
        Some(o) => match geometry.topology_entity(o) {
            Some((_, entity)) => Ok(Some(entity)),
            None => Err(()),
        },
    }
}

/// Derived `EntityRef`-keyed lookup index for listed `EdgeDefinition`s and
/// `VertexDefinition`s. Ignored by `PartialEq` so cache residency never changes logical
/// equality of [`ProtoTopologyManager`].
#[derive(Debug, Clone, Default)]
struct DefIndex {
    /// Monotonic insertion sequence for listed `ProtoEdgeId`s (`None` when unlisted).
    pe_order: Vec<Option<u64>>,
    next_pe_order: u64,
    /// When `true`, edge-def maps must be rebuilt from `pes` (or callers fall back to
    /// `all_edge_definitions()`).
    ed_dirty: bool,
    /// `(Option<EntityRef>, Option<EntityRef>)` -> candidate `EdgeDefId`s for
    /// `check_overlapping_proto_edges`.
    ed_by_pair: BTreeMap<(Option<EntityRef>, Option<EntityRef>), Vec<EdgeDefId>>,
    /// Single-side `EntityRef` -> candidate `EdgeDefId`s (`0`: side 1, `1`: side 2).
    ed_by_side: (
        BTreeMap<EntityRef, Vec<EdgeDefId>>,
        BTreeMap<EntityRef, Vec<EdgeDefId>>,
    ),
    /// Listed `ProtoEdgeId`s incident to a given `ProtoVertexId` (by `start_pv`/`end_pv`).
    pe_by_pv: BTreeMap<ProtoVertexId, Vec<ProtoEdgeId>>,
    /// Listed `EdgeDefId`s whose `Some(src_topo)` did not resolve for `ed_by_pair`.
    ed_unresolvable: Vec<EdgeDefId>,
    /// Listed `EdgeDefId`s whose `Some(src_topo(which))` did not resolve for `ed_by_side`.
    ed_side_unresolvable: (Vec<EdgeDefId>, Vec<EdgeDefId>),
    /// Newly attached / updated `EdgeDefId`s waiting to be resolved with `geometry`.
    ed_pending: Vec<EdgeDefId>,

    /// Monotonic insertion sequence for listed `ProtoVertexId`s (`None` when unlisted).
    pv_order: Vec<Option<u64>>,
    next_pv_order: u64,
    /// When `true`, vertex-def maps must be rebuilt from `pvs`.
    vd_dirty: bool,
    /// Single-side `EntityRef` -> candidate `VertexDefId`s (`0`: side 1, `1`: side 2).
    vd_by_side: (
        BTreeMap<EntityRef, Vec<VertexDefId>>,
        BTreeMap<EntityRef, Vec<VertexDefId>>,
    ),
    /// Listed `VertexDefId`s whose `Some(src_topo(which))` did not resolve.
    vd_side_unresolvable: (Vec<VertexDefId>, Vec<VertexDefId>),
    /// Newly attached / updated `VertexDefId`s waiting to be resolved with `geometry`.
    vd_pending: Vec<VertexDefId>,
}

impl PartialEq for DefIndex {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl DefIndex {
    fn clear(&mut self) {
        self.clear_ed();
        self.clear_vd();
    }

    fn ed_side(&self, which: i32) -> &BTreeMap<EntityRef, Vec<EdgeDefId>> {
        if which == 1 {
            &self.ed_by_side.0
        } else {
            &self.ed_by_side.1
        }
    }

    fn ed_side_mut(&mut self, which: i32) -> &mut BTreeMap<EntityRef, Vec<EdgeDefId>> {
        if which == 1 {
            &mut self.ed_by_side.0
        } else {
            &mut self.ed_by_side.1
        }
    }

    fn ed_side_unres(&self, which: i32) -> &[EdgeDefId] {
        if which == 1 {
            &self.ed_side_unresolvable.0
        } else {
            &self.ed_side_unresolvable.1
        }
    }

    fn ed_side_unres_mut(&mut self, which: i32) -> &mut Vec<EdgeDefId> {
        if which == 1 {
            &mut self.ed_side_unresolvable.0
        } else {
            &mut self.ed_side_unresolvable.1
        }
    }

    fn vd_side(&self, which: i32) -> &BTreeMap<EntityRef, Vec<VertexDefId>> {
        if which == 1 {
            &self.vd_by_side.0
        } else {
            &self.vd_by_side.1
        }
    }

    fn vd_side_mut(&mut self, which: i32) -> &mut BTreeMap<EntityRef, Vec<VertexDefId>> {
        if which == 1 {
            &mut self.vd_by_side.0
        } else {
            &mut self.vd_by_side.1
        }
    }

    fn vd_side_unres(&self, which: i32) -> &[VertexDefId] {
        if which == 1 {
            &self.vd_side_unresolvable.0
        } else {
            &self.vd_side_unresolvable.1
        }
    }

    fn vd_side_unres_mut(&mut self, which: i32) -> &mut Vec<VertexDefId> {
        if which == 1 {
            &mut self.vd_side_unresolvable.0
        } else {
            &mut self.vd_side_unresolvable.1
        }
    }

    fn clear_ed(&mut self) {
        self.pe_order.clear();
        self.next_pe_order = 0;
        self.ed_dirty = false;
        self.ed_by_pair.clear();
        self.ed_by_side.0.clear();
        self.ed_by_side.1.clear();
        self.pe_by_pv.clear();
        self.ed_unresolvable.clear();
        self.ed_side_unresolvable.0.clear();
        self.ed_side_unresolvable.1.clear();
        self.ed_pending.clear();
    }

    fn clear_vd(&mut self) {
        self.pv_order.clear();
        self.next_pv_order = 0;
        self.vd_dirty = false;
        self.vd_by_side.0.clear();
        self.vd_by_side.1.clear();
        self.vd_side_unresolvable.0.clear();
        self.vd_side_unresolvable.1.clear();
        self.vd_pending.clear();
    }

    fn pe_order(&self, pe: ProtoEdgeId) -> Option<u64> {
        self.pe_order.get(pe.0 as usize).copied().flatten()
    }

    fn set_pe_order(&mut self, pe: ProtoEdgeId) {
        let idx = pe.0 as usize;
        while self.pe_order.len() <= idx {
            self.pe_order.push(None);
        }
        if let Some(slot) = self.pe_order.get_mut(idx) {
            *slot = Some(self.next_pe_order);
            self.next_pe_order = self.next_pe_order.wrapping_add(1);
        }
    }

    fn clear_pe_order(&mut self, pe: ProtoEdgeId) {
        if let Some(slot) = self.pe_order.get_mut(pe.0 as usize) {
            *slot = None;
        }
    }

    fn note_pe_endpoints(
        &mut self,
        pe: ProtoEdgeId,
        start: Option<ProtoVertexId>,
        end: Option<ProtoVertexId>,
    ) {
        if let Some(s) = start {
            let list = self.pe_by_pv.entry(s).or_default();
            if list.last() != Some(&pe) {
                list.push(pe);
            }
        }
        if let Some(e) = end {
            if Some(e) != start {
                let list = self.pe_by_pv.entry(e).or_default();
                if list.last() != Some(&pe) {
                    list.push(pe);
                }
            }
        }
    }

    fn pv_order(&self, pv: ProtoVertexId) -> Option<u64> {
        self.pv_order.get(pv.0 as usize).copied().flatten()
    }

    fn set_pv_order(&mut self, pv: ProtoVertexId) {
        let idx = pv.0 as usize;
        while self.pv_order.len() <= idx {
            self.pv_order.push(None);
        }
        if let Some(slot) = self.pv_order.get_mut(idx) {
            *slot = Some(self.next_pv_order);
            self.next_pv_order = self.next_pv_order.wrapping_add(1);
        }
    }

    fn clear_pv_order(&mut self, pv: ProtoVertexId) {
        if let Some(slot) = self.pv_order.get_mut(pv.0 as usize) {
            *slot = None;
        }
    }

    fn index_edge_def_pair(
        &mut self,
        ed: EdgeDefId,
        r1: std::result::Result<Option<EntityRef>, ()>,
        r2: std::result::Result<Option<EntityRef>, ()>,
    ) {
        match (r1, r2) {
            (Ok(k1), Ok(k2)) => {
                let bucket = self.ed_by_pair.entry((k1, k2)).or_default();
                if bucket.last() != Some(&ed) {
                    bucket.push(ed);
                }
            }
            _ => {
                if self.ed_unresolvable.last() != Some(&ed) {
                    self.ed_unresolvable.push(ed);
                }
            }
        }
    }

    fn index_edge_def_side_only(
        &mut self,
        ed: EdgeDefId,
        which: i32,
        res: std::result::Result<Option<EntityRef>, ()>,
    ) {
        match res {
            Ok(Some(entity)) => {
                let bucket = self.ed_side_mut(which).entry(entity).or_default();
                if bucket.last() != Some(&ed) {
                    bucket.push(ed);
                }
            }
            Ok(None) => {}
            Err(()) => {
                let unres = self.ed_side_unres_mut(which);
                if unres.last() != Some(&ed) {
                    unres.push(ed);
                }
            }
        }
    }

    fn index_edge_def<O: ClassObject>(
        &mut self,
        ed: EdgeDefId,
        d: &EdgeDefinition<O>,
        geometry: &impl ClassGeometry<O>,
    ) {
        let r1 = resolve_opt_entity(geometry, d.src_topo(1));
        let r2 = resolve_opt_entity(geometry, d.src_topo(2));
        self.index_edge_def_pair(ed, r1, r2);
        self.index_edge_def_side_only(ed, 1, r1);
        self.index_edge_def_side_only(ed, 2, r2);
    }

    fn index_edge_def_side<O: ClassObject>(
        &mut self,
        ed: EdgeDefId,
        which: i32,
        d: &EdgeDefinition<O>,
        geometry: &impl ClassGeometry<O>,
    ) {
        let r1 = resolve_opt_entity(geometry, d.src_topo(1));
        let r2 = resolve_opt_entity(geometry, d.src_topo(2));
        self.index_edge_def_pair(ed, r1, r2);
        let res = if which == 1 { r1 } else { r2 };
        self.index_edge_def_side_only(ed, which, res);
    }

    fn index_vertex_def_side<O: ClassObject>(
        &mut self,
        vd: VertexDefId,
        which: i32,
        src: Option<O>,
        geometry: &impl ClassGeometry<O>,
    ) {
        match resolve_opt_entity(geometry, src) {
            Ok(Some(entity)) => {
                let bucket = self.vd_side_mut(which).entry(entity).or_default();
                if bucket.last() != Some(&vd) {
                    bucket.push(vd);
                }
            }
            Ok(None) => {}
            Err(()) => {
                let unres = self.vd_side_unres_mut(which);
                if unres.last() != Some(&vd) {
                    unres.push(vd);
                }
            }
        }
    }

    fn index_vertex_def<O: ClassObject>(
        &mut self,
        vd: VertexDefId,
        v: &VertexDefinition<O>,
        geometry: &impl ClassGeometry<O>,
    ) {
        self.index_vertex_def_side(vd, 1, v.src_topo(1), geometry);
        self.index_vertex_def_side(vd, 2, v.src_topo(2), geometry);
    }
}

/// Not upstream: a point a proto vertex took in on one face of a B-rep across that face's
/// seam from a definition of its own on the same objects
/// ([`ProtoTopologyManager::note_seam_straddle`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeamStraddle {
    /// The proto vertex.
    pub pv: ProtoVertexId,
    /// Its definition on the same objects, on the other side of the seam.
    pub vd: VertexDefId,
    /// The B-rep (1 or 2) whose face the two points lie on.
    pub side: i32,
    /// The point taken in.
    pub point: Point3,
}

/// Not upstream: a contact point that a rule of the intersector proves one point although
/// it spans more than the combined tolerance of the points in it (docs/booleans.md, "One
/// point or two"): every point within `radius` of the segment from `a` to `b`. Two points
/// both in it may share a proto vertex however far apart they are
/// ([`ProtoTopologyManager::find_proto_vertex_within`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeclaredContact {
    /// One end of the segment.
    pub a: Point3,
    /// The other end.
    pub b: Point3,
    /// How far from the segment its points reach.
    pub radius: f64,
}

impl DeclaredContact {
    /// The uncertainty region of a point `p` known to `tolerance` that a curve fixes on an
    /// edge of unit direction `along` there (docs/booleans.md, "One point or two"): across
    /// the edge the point is known to `tolerance`, along it only to the enclosed reach
    /// (the tolerance over the sine of the crossing angle:
    /// [`crate::curve::curve::Curve::crossing_reach`]; `limit`, the capture distance, how
    /// far proto vertices are looked for at all, where none is proved or it is longer).
    /// `reach` is that reach with how far the edge strays from the line through `p` along
    /// `along` within it ([`crate::curve::curve::Curve::stray_from_line`]), so the region is
    /// the segment that far either way along the edge, widened by the tolerance and the
    /// stray; a stray enclosed over a longer reach bounds it over `limit` too. With no
    /// enclosure of the edge (`None`) the region is the ball of `limit` and the tolerance:
    /// every point the lookup considers.
    #[must_use]
    pub fn of_crossing(
        p: Point3,
        tolerance: f64,
        along: Vec3,
        reach: Option<(f64, f64)>,
        limit: f64,
    ) -> Self {
        match reach {
            Some((reach, stray)) => {
                let reach = reach.min(limit);
                Self {
                    a: p - along * reach,
                    b: p + along * reach,
                    radius: (tolerance + stray) * (1.0 + gamma(1)),
                }
            }
            None => Self {
                a: p,
                b: p,
                radius: (tolerance + limit) * (1.0 + gamma(1)),
            },
        }
    }

    /// The region of a point with no crossing angle: the ball of its tolerance.
    #[must_use]
    pub const fn of_point(p: Point3, tolerance: f64) -> Self {
        Self {
            a: p,
            b: p,
            radius: tolerance,
        }
    }

    /// Whether this region and `other` are not proved apart: a lower bound of the distance
    /// between their segments is within the coincidence rule of their radii
    /// ([`within_coincidence_tol`]: the larger radius, at least the contact tolerance, and
    /// the rounding of the copies past it; docs/booleans.md, "One point or two"), where
    /// upstream's intersection tolerance would take their sum. The bound is the gap
    /// between the two segments' projections onto one direction, which no pair of their
    /// points is closer than whatever the direction, with the projections' rounding
    /// (`γ_4` of each point's distance from `other.a` times the direction's length)
    /// taken off. The direction is that of the closest pair found by clamping each
    /// segment's foot on the other in turn: only where to look, so a pair an ill-conditioned
    /// solve gets wrong (near-parallel segments) gives a smaller bound, never a larger one.
    /// The regions are taken for overlapping in doubt. A NaN is apart.
    #[must_use]
    pub fn overlaps(&self, k: &Kernel, other: &Self) -> bool {
        let (d1, d2, r) = (self.b - self.a, other.b - other.a, self.a - other.a);
        let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
        let unit = |x: f64| x.clamp(0.0, 1.0);
        let (s, t) = if a <= 0.0 && e <= 0.0 {
            (0.0, 0.0)
        } else if a <= 0.0 {
            (0.0, unit(f / e))
        } else {
            let c = d1.dot(r);
            if e <= 0.0 {
                (unit(-c / a), 0.0)
            } else {
                let b = d1.dot(d2);
                let denom = a * e - b * b;
                let mut s = if denom > 0.0 {
                    unit((b * f - c * e) / denom)
                } else {
                    0.0
                };
                let mut t = (b * s + f) / e;
                if t < 0.0 {
                    t = 0.0;
                    s = unit(-c / a);
                } else if t > 1.0 {
                    t = 1.0;
                    s = unit((b - c) / a);
                }
                (s, t)
            }
        };
        let w = self.a + d1 * s - (other.a + d2 * t);
        let width = w.length();
        // the points relative to `other.a`, each difference rounded once per coordinate
        let rb = self.b - other.a;
        let least = if width > 0.0 {
            let mine = (r.dot(w)).min(rb.dot(w));
            let theirs = d2.dot(w).max(0.0);
            let rounding = gamma(4) * width * (r.length() + rb.length() + d2.length());
            let gap = (mine - theirs) * (1.0 - gamma(1)) - rounding;
            if gap > 0.0 || gap.is_nan() {
                gap / width * (1.0 - gamma(4))
            } else {
                0.0
            }
        } else {
            width
        };
        let size = [self.a, self.b, other.a, other.b]
            .iter()
            .fold(0.0_f64, |m, p| m.max(largest_coordinate(*p)));
        within_coincidence_tol(k, least, self.radius, other.radius, size)
    }

    /// Whether `p` is within the radius of the segment, by an upper bound of its distance:
    /// the parameter of the nearest point is clamped to the segment, so any rounding of it
    /// only moves that point along the segment (the distance is at least the true one, as
    /// the true nearest point is no farther); the difference and the norm round by `γ_4`
    /// of `|p - a| + |b - a|`. A NaN distance is out.
    #[must_use]
    pub fn holds(&self, p: Point3) -> bool {
        let along = self.b - self.a;
        let w = p - self.a;
        let len2 = along.dot(along);
        let t = if len2 > 0.0 {
            (w.dot(along) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let distance = ((w - along * t).length() + gamma(4) * (w.length() + along.length()))
            * (1.0 + gamma(2));
        !(distance.is_nan() || distance > self.radius)
    }
}

/// The largest magnitude of `p`'s coordinates: the size whose rounding the coincidence rule
/// allows past its tolerance ([`within_coincidence_tol`]). A NaN coordinate is passed over
/// (`f64::max`); a NaN distance is apart whatever the size.
fn largest_coordinate(p: Point3) -> f64 {
    p.x.abs().max(p.y.abs()).max(p.z.abs())
}

fn push_store<T>(store: &mut Vec<Option<T>>, item: T) -> Result<u32> {
    let index = u32::try_from(store.len()).map_err(|_| dangling("store is full"))?;
    store.push(Some(item));
    Ok(index)
}

impl<O: ClassObject> ProtoTopologyManager<O> {
    /// `SmProtoTopologyManager(pBrep1, pBrep2, pTI, dCaptureDistance,
    /// dOverrideTol)`. Each B-rep is passed as its handle and its [`Brep`]. The
    /// tolerance is the topology intersector's approximation tolerance
    /// (`pTI->GetThisApproxTol3d()`, passed as `ti_approx_tol_3d`; the override is
    /// overwritten by it, as upstream); a tolerance below `SM_EFF_ZERO` becomes
    /// `min(1.25 * (tol1 + tol2), 0.5 * min(edge1, edge2))` from the B-reps'
    /// tolerances and smallest edge boxes ([`brep_p2::min_edge_bbox_size`]).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the edge box computation's unported callees;
    /// [`SolidError::NotFound`] for a dangling edge list.
    pub fn new(
        k: &Kernel,
        brep1: (O, &Brep),
        brep2: (O, &Brep),
        ti: O,
        ti_approx_tol_3d: f64,
        capture_distance: f64,
        override_tol: f64,
    ) -> Result<Self> {
        let _ = override_tol;
        let (brep1, b1) = brep1;
        let (brep2, b2) = brep2;
        // Get tol from pTI, which is from the SmMerge constructor.
        let mut tol = ti_approx_tol_3d;
        if tol < EFF_ZERO {
            let brep_tol = b1.tolerance() + b2.tolerance();
            // the edges found are unused, as upstream
            let (edge1_size, _) = brep_p2::min_edge_bbox_size(k, b1)?;
            let (edge2_size, _) = brep_p2::min_edge_bbox_size(k, b2)?;
            let edge_size = min2(edge1_size, edge2_size);
            tol = min2(brep_tol * 1.25, edge_size * 0.5);
        }
        Ok(Self {
            brep1,
            brep2,
            ti,
            tol,
            min_brep_tol: min2(b1.tolerance(), b2.tolerance()),
            max_brep_tol: max2(b1.tolerance(), b2.tolerance()),
            apart_vertex_crossings: 0,
            imprinted_edges1: Vec::new(),
            imprinted_edges2: Vec::new(),
            capture_distance,
            pvs: Vec::new(),
            pes: Vec::new(),
            pfs: Vec::new(),
            vertex_def_store: Vec::new(),
            edge_def_store: Vec::new(),
            pv_store: Vec::new(),
            pe_store: Vec::new(),
            pf_store: Vec::new(),
            skipped_speck_vertices: Vec::new(),
            declared_contacts: Vec::new(),
            regions: Vec::new(),
            seam_straddles: Vec::new(),
            coincident_edges: Vec::new(),
            self_loop_refusal: None,
            face_definitions: FaceDefinitions::default(),
            def_index: DefIndex::default(),
            pv_regions: PvRegionIndex::default(),
            pv_spatial: PvSpatialIndex::default(),
        })
    }

    /// Sets the coincident line edge pairs (B-rep 1's edge, B-rep 2's edge): two straight
    /// edges whose ends lie within their intersection tolerance of each other, end for end,
    /// are within it of each other everywhere (the vector between points at the same
    /// fraction along both is affine in it, so its length is convex and its ends bound it),
    /// one coincident interval.
    /// Where they cross is where two coincident pieces cross within their tolerance, not a
    /// feature: [`ProtoTopologyManager::find_or_create_proto_vertex_pcs`] makes no vertex
    /// definition for a point classified on one edge of a pair in each B-rep, unless it
    /// is the end of a face pair's curve that crosses both edges at a clear angle
    /// (`find_or_create_proto_vertex_crossing`). The
    /// Boolean's topology intersector sets them before intersecting. Not upstream
    /// (#15718).
    pub fn set_coincident_edges(&mut self, pairs: Vec<(O, O)>) {
        self.coincident_edges = pairs;
    }

    /// Whether `(edge1, edge2)` (of B-reps 1 and 2) is a coincident line edge pair
    /// ([`ProtoTopologyManager::set_coincident_edges`]). Not upstream.
    #[must_use]
    pub fn are_coincident_edges(&self, edge1: O, edge2: O) -> bool {
        self.coincident_edges.contains(&(edge1, edge2))
    }

    /// The coincident line edge pairs, `(B-rep 1's edge, B-rep 2's edge)`
    /// ([`ProtoTopologyManager::set_coincident_edges`]). Not upstream.
    #[must_use]
    pub(crate) fn coincident_edge_pairs(&self) -> &[(O, O)] {
        &self.coincident_edges
    }

    /// Final vertices `(vertex, max_gap, speck_start, speck_end)` whose collapsed speck
    /// definition `SmEdgeDefinition::Imprint` skipped (WR-619). Not upstream.
    #[must_use]
    pub fn skipped_speck_vertices(&self) -> &[(O, f64, Point3, Point3)] {
        &self.skipped_speck_vertices
    }

    /// Takes the refusal a proto edge from a proto vertex back to itself left
    /// (WR-214): its curve leaves its ends' reach of a definition on a vertex, so it can be
    /// neither split nor dropped. Not upstream. It also holds the refusal of a resolution
    /// that would grow a tolerance into another vertex definition (#18312,
    /// [`ProtoTopologyManager::refuse_growth_overlap`]), and the refusal of an overlapping
    /// proto edge group whose replacement failed part way (#18927,
    /// [`ProtoTopologyManager::resolve_overlapping_proto_edges`]).
    pub fn take_self_loop_refusal(&mut self) -> Option<SolidError> {
        self.self_loop_refusal.take()
    }

    /// Records the first such refusal (WR-214).
    pub(crate) fn note_self_loop_refusal(&mut self, refusal: SolidError) {
        if self.self_loop_refusal.is_none() {
            self.self_loop_refusal = Some(refusal);
        }
    }

    /// Records a final vertex whose collapsed speck definition was skipped at imprint.
    pub(crate) fn note_skipped_speck_vertex(
        &mut self,
        vertex: O,
        max_gap: f64,
        speck_start: Point3,
        speck_end: Point3,
    ) {
        self.skipped_speck_vertices
            .push((vertex, max_gap, speck_start, speck_end));
    }

    /// The destructor `~SmProtoTopologyManager`: first cuts the links between the
    /// listed proto edges and proto vertices (each listed edge's ends are cleared and
    /// each listed vertex's edge list emptied, so no destructor below unlists across
    /// them), then deletes the listed proto faces, then the listed proto edges (with their edge definitions, which delete the
    /// curves they own), then the listed proto vertices (with their vertex
    /// definitions). Returns the curve handles deleted. References to objects
    /// already deleted (a use after free upstream) are skipped. Objects that are not
    /// listed stay in the store (upstream allocates them from the context, not from
    /// the manager); the manager must not be used for anything else afterwards.
    #[must_use]
    pub fn destroy(&mut self) -> Vec<O> {
        // Cut the ProtoVertex <-> ProtoEdge links first: a ProtoVertex can still list a
        // ProtoEdge that has moved to another ProtoVertex, and its destructor would then
        // write into a deleted ProtoEdge.
        for &pe in &self.pes {
            if let Some(Some(e)) = self.pe_store.get_mut(pe.0 as usize) {
                e.set_start_proto_vertex(None);
                e.set_end_proto_vertex(None);
            }
        }
        for &pv in &self.pvs {
            if let Some(Some(v)) = self.pv_store.get_mut(pv.0 as usize) {
                v.proto_edges_mut().clear();
            }
        }

        let mut deleted = Vec::new();
        for pf in std::mem::take(&mut self.pfs) {
            if let Some(slot) = self.pf_store.get_mut(pf.0 as usize) {
                *slot = None;
            }
        }
        for pe in std::mem::take(&mut self.pes) {
            deleted.extend(self.delete_proto_edge(pe));
        }
        for pv in std::mem::take(&mut self.pvs) {
            self.delete_proto_vertex(pv);
        }
        self.skipped_speck_vertices.clear();
        self.imprinted_edges1.clear();
        self.imprinted_edges2.clear();
        self.def_index.clear();
        self.pv_regions.clear();
        self.pv_spatial.clear();
        deleted
    }

    /// `delete pPE` (`~SmProtoEdge`): deletes its edge definitions, unlists it from
    /// its end proto vertices (all occurrences, including closed edges); the curves
    /// deleted.
    fn delete_proto_edge(&mut self, pe: ProtoEdgeId) -> Vec<O> {
        let mut deleted = Vec::new();
        if self.def_index.pe_order(pe).is_some() {
            // Deleting a still-listed proto edge must preserve `all_edge_definitions`'s
            // dangling-PE error on subsequent queries.
            self.def_index.ed_dirty = true;
        }
        let Some(edge) = self.pe_store.get_mut(pe.0 as usize).and_then(Option::take) else {
            return deleted;
        };
        for ed in &edge.edge_defs {
            if let Some(d) = self
                .edge_def_store
                .get_mut(ed.0 as usize)
                .and_then(Option::take)
            {
                deleted.extend(d.destroy());
            }
        }
        for endpoint in [edge.start_pv, edge.end_pv].into_iter().flatten() {
            if let Some(Some(vertex)) = self.pv_store.get_mut(endpoint.0 as usize) {
                vertex.proto_edges.retain(|&incident| incident != pe);
            }
        }
        deleted
    }

    /// `delete pPV` (`~SmProtoVertex`): deletes its vertex definitions and clears it
    /// from the ends of the proto edges it lists.
    fn delete_proto_vertex(&mut self, pv: ProtoVertexId) {
        if self.def_index.pv_order(pv).is_some() {
            self.def_index.vd_dirty = true;
        }
        if self.pv_spatial.active && self.pv_spatial.is_listed(pv) {
            self.pv_spatial.mark_dirty();
        }
        let Some(vertex) = self.pv_store.get_mut(pv.0 as usize).and_then(Option::take) else {
            return;
        };
        for vd in &vertex.vertex_defs {
            if let Some(slot) = self.vertex_def_store.get_mut(vd.0 as usize) {
                *slot = None;
            }
        }
        for pe in &vertex.proto_edges {
            if let Some(Some(e)) = self.pe_store.get_mut(pe.0 as usize) {
                let _ = e.remove_proto_vertex(Some(pv));
            }
        }
    }

    /// Empties the three lists without deleting anything (`Reset`).
    pub fn reset(&mut self) {
        self.declared_contacts.clear();
        self.regions.clear();
        self.seam_straddles.clear();
        self.pvs.clear();
        self.pes.clear();
        self.pfs.clear();
        self.skipped_speck_vertices.clear();
        self.imprinted_edges1.clear();
        self.imprinted_edges2.clear();
        self.def_index.clear();
        self.pv_regions.clear();
        self.pv_spatial.clear();
    }

    /// Not upstream (#37090): records an edge newly created by `brep_make_edge_in_face` in
    /// B-rep `which` (1, else 2).
    pub(crate) fn note_imprinted_edge(&mut self, which: i32, edge: O) {
        let list = if which == 1 {
            &mut self.imprinted_edges1
        } else {
            &mut self.imprinted_edges2
        };
        if !list.contains(&edge) {
            list.push(edge);
        }
    }

    /// Not upstream (#37090): whether `edge` was newly created by `brep_make_edge_in_face`
    /// in B-rep `which` (1, else 2) during this imprint.
    #[must_use]
    pub(crate) fn is_imprinted_edge(&self, which: i32, edge: O) -> bool {
        let list = if which == 1 {
            &self.imprinted_edges1
        } else {
            &self.imprinted_edges2
        };
        list.contains(&edge)
    }

    /// Not upstream: notes that the proto vertex `straddle.pv` took in a point on one face of
    /// B-rep `straddle.side` across that face's seam from its definition `straddle.vd` on
    /// the same objects, which stands for both (the topology intersector's
    /// `seam_straddle` gives such a proto vertex a definition on the seam).
    pub fn note_seam_straddle(&mut self, straddle: SeamStraddle) {
        self.seam_straddles.push(straddle);
    }

    /// Not upstream: the points noted by [`ProtoTopologyManager::note_seam_straddle`],
    /// each at the proto vertex that holds it now.
    #[must_use]
    pub fn seam_straddles(&self) -> &[SeamStraddle] {
        &self.seam_straddles
    }

    /// Not upstream: notes `region`, the uncertainty region of a point `pv` was made of or
    /// took in, so that later points are compared with it.
    pub fn note_region(&mut self, pv: ProtoVertexId, region: DeclaredContact) {
        self.regions.push((pv, region));
        self.pv_regions.push(pv, region);
    }

    /// Not upstream: the contact points proved one point
    /// ([`DeclaredContact`]), set before the face pairs' proto vertices are made.
    pub fn set_declared_contacts(&mut self, contacts: Vec<DeclaredContact>) {
        self.declared_contacts = contacts;
    }

    // ---- simple access ---------------------------------------------------------------

    /// B-rep `which` (1, else 2) (`GetWhichBrep`).
    #[must_use]
    pub const fn which_brep(&self, which: i32) -> O {
        if which == 1 {
            self.brep1
        } else {
            self.brep2
        }
    }

    /// The topology intersector (`m_pTI`).
    #[must_use]
    pub const fn topology_intersector(&self) -> O {
        self.ti
    }

    /// The tolerance (`GetTolerance`, as an `SmZoneTol3d`).
    #[must_use]
    pub fn tolerance(&self, k: &Kernel) -> f64 {
        zone_tol3d(k, self.tol)
    }

    /// The raw tolerance `m_dTol` (read directly by the manager's own members).
    #[must_use]
    pub const fn raw_tolerance(&self) -> f64 {
        self.tol
    }

    /// Sets the tolerance (`SetTolerance`; the flags are unused).
    pub fn set_tolerance(&mut self, zone_tol_3d: f64) {
        self.tol = zone_tol_3d;
    }

    /// The capture distance (`GetCaptureDistance`).
    #[must_use]
    pub const fn capture_distance(&self) -> f64 {
        self.capture_distance
    }

    /// Sets the capture distance (`SetCaptureDistance`).
    pub fn set_capture_distance(&mut self, capture_distance: f64) {
        self.capture_distance = capture_distance;
        if self.pv_spatial.active {
            self.rebuild_pv_spatial();
        }
    }

    /// The listed proto vertices (`GetProtoVertices`).
    #[must_use]
    pub fn proto_vertices(&self) -> &[ProtoVertexId] {
        &self.pvs
    }

    /// The listed proto edges (`GetProtoEdges`).
    #[must_use]
    pub fn proto_edges(&self) -> &[ProtoEdgeId] {
        &self.pes
    }

    /// The listed proto faces (`GetProtoFaces`).
    #[must_use]
    pub fn proto_faces(&self) -> &[ProtoFaceId] {
        &self.pfs
    }

    /// Lists `pv` (`AddProtoVertex`).
    pub fn add_proto_vertex(&mut self, pv: ProtoVertexId) {
        if !self.def_index.vd_dirty {
            if self.def_index.pv_order(pv).is_some() {
                self.def_index.vd_dirty = true;
            } else if let Some(v) = self.pv_store.get(pv.0 as usize).and_then(Option::as_ref) {
                let mut valid = true;
                for &vd in &v.vertex_defs {
                    if self
                        .vertex_def_store
                        .get(vd.0 as usize)
                        .and_then(Option::as_ref)
                        .is_none_or(|d| d.proto_vertex != Some(pv))
                    {
                        valid = false;
                        break;
                    }
                }
                if valid {
                    self.def_index.set_pv_order(pv);
                    self.def_index.vd_pending.extend_from_slice(&v.vertex_defs);
                } else {
                    self.def_index.vd_dirty = true;
                }
            } else {
                self.def_index.vd_dirty = true;
            }
        }
        self.pvs.push(pv);
        // (its definitions are now ones a face split can move, `face_definitions`)
        let made = self.proto_vertex(pv).map(|v| v.vertex_defs.clone());
        for vd in made.unwrap_or_default() {
            self.face_definitions.note(Definition::Vertex(vd));
        }
        if self.pv_spatial.active {
            if !self.pv_spatial.dirty {
                if self.pv_spatial.is_listed(pv) {
                    self.pv_spatial.mark_dirty();
                } else if let Some(v) = self.pv_store.get(pv.0 as usize).and_then(Option::as_ref) {
                    self.pv_spatial.insert(pv, v.position, v.tol);
                } else {
                    self.pv_spatial.mark_dirty();
                }
            }
        } else if self.pvs.len() > PV_SPATIAL_THRESHOLD {
            self.rebuild_pv_spatial();
        }
    }

    /// Lists `pe` (`AddProtoEdge`).
    pub fn add_proto_edge(&mut self, pe: ProtoEdgeId) {
        if !self.def_index.ed_dirty {
            if self.def_index.pe_order(pe).is_some() {
                self.def_index.ed_dirty = true;
            } else if let Some(e) = self.pe_store.get(pe.0 as usize).and_then(Option::as_ref) {
                let mut valid = true;
                for &ed in &e.edge_defs {
                    if self
                        .edge_def_store
                        .get(ed.0 as usize)
                        .and_then(Option::as_ref)
                        .is_none_or(|d| d.proto_edge != Some(pe))
                    {
                        valid = false;
                        break;
                    }
                }
                if valid {
                    let (start_pv, end_pv) = (e.start_pv, e.end_pv);
                    self.def_index.set_pe_order(pe);
                    self.def_index.note_pe_endpoints(pe, start_pv, end_pv);
                    self.def_index.ed_pending.extend_from_slice(&e.edge_defs);
                } else {
                    self.def_index.ed_dirty = true;
                }
            } else {
                self.def_index.ed_dirty = true;
            }
        }
        self.pes.push(pe);
        // (as in `add_proto_vertex`)
        let made = self.proto_edge(pe).map(|e| e.edge_defs.clone());
        for ed in made.unwrap_or_default() {
            self.face_definitions.note(Definition::Edge(ed));
        }
    }

    /// Lists `pf` (`AddProtoFace`).
    pub fn add_proto_face(&mut self, pf: ProtoFaceId) {
        self.pfs.push(pf);
    }

    // ---- the store -------------------------------------------------------------------

    /// The vertex definition `vd`, if it exists.
    #[must_use]
    pub fn vertex_def(&self, vd: VertexDefId) -> Option<&VertexDefinition<O>> {
        self.vertex_def_store
            .get(vd.0 as usize)
            .and_then(Option::as_ref)
    }

    /// Mutable access to the vertex definition `vd`.
    pub fn vertex_def_mut(&mut self, vd: VertexDefId) -> Option<&mut VertexDefinition<O>> {
        self.face_definitions.note(Definition::Vertex(vd));
        self.def_index.vd_dirty = true;
        self.vertex_def_store
            .get_mut(vd.0 as usize)
            .and_then(Option::as_mut)
    }

    /// Internal mutable access to `vd` for callers that do not change `src_topo` or
    /// `proto_vertex`.
    pub(crate) fn vd_meta_mut(&mut self, vd: VertexDefId) -> Option<&mut VertexDefinition<O>> {
        self.face_definitions.note(Definition::Vertex(vd));
        self.vertex_def_store
            .get_mut(vd.0 as usize)
            .and_then(Option::as_mut)
    }

    /// The edge definition `ed`, if it exists.
    #[must_use]
    pub fn edge_def(&self, ed: EdgeDefId) -> Option<&EdgeDefinition<O>> {
        self.edge_def_store
            .get(ed.0 as usize)
            .and_then(Option::as_ref)
    }

    /// Mutable access to the edge definition `ed`.
    pub fn edge_def_mut(&mut self, ed: EdgeDefId) -> Option<&mut EdgeDefinition<O>> {
        self.face_definitions.note(Definition::Edge(ed));
        self.def_index.ed_dirty = true;
        self.edge_def_store
            .get_mut(ed.0 as usize)
            .and_then(Option::as_mut)
    }

    /// Internal mutable access to `ed` for callers that do not change `src_topo` or
    /// `proto_edge`.
    pub(crate) fn ed_meta_mut(&mut self, ed: EdgeDefId) -> Option<&mut EdgeDefinition<O>> {
        self.face_definitions.note(Definition::Edge(ed));
        self.edge_def_store
            .get_mut(ed.0 as usize)
            .and_then(Option::as_mut)
    }

    /// The proto vertex `pv`, if it exists.
    #[must_use]
    pub fn proto_vertex(&self, pv: ProtoVertexId) -> Option<&ProtoVertex> {
        self.pv_store.get(pv.0 as usize).and_then(Option::as_ref)
    }

    /// Mutable access to the proto vertex `pv`.
    pub fn proto_vertex_mut(&mut self, pv: ProtoVertexId) -> Option<&mut ProtoVertex> {
        self.def_index.vd_dirty = true;
        if self.pv_spatial.active {
            self.pv_spatial.mark_dirty();
        }
        self.pv_store
            .get_mut(pv.0 as usize)
            .and_then(Option::as_mut)
    }

    /// Internal mutable access to `pv` for callers that do not change `vertex_defs`.
    pub(crate) fn pv_meta_mut(&mut self, pv: ProtoVertexId) -> Option<&mut ProtoVertex> {
        self.pv_store
            .get_mut(pv.0 as usize)
            .and_then(Option::as_mut)
    }

    /// The proto edge `pe`, if it exists.
    #[must_use]
    pub fn proto_edge(&self, pe: ProtoEdgeId) -> Option<&ProtoEdge> {
        self.pe_store.get(pe.0 as usize).and_then(Option::as_ref)
    }

    /// Mutable access to the proto edge `pe`.
    pub fn proto_edge_mut(&mut self, pe: ProtoEdgeId) -> Option<&mut ProtoEdge> {
        self.def_index.ed_dirty = true;
        self.pe_store
            .get_mut(pe.0 as usize)
            .and_then(Option::as_mut)
    }

    /// Internal mutable access to `pe` for callers that do not change `edge_defs`,
    /// `start_pv`, or `end_pv`.
    pub(crate) fn pe_meta_mut(&mut self, pe: ProtoEdgeId) -> Option<&mut ProtoEdge> {
        self.pe_store
            .get_mut(pe.0 as usize)
            .and_then(Option::as_mut)
    }

    /// The proto face `pf`, if it exists.
    #[must_use]
    pub fn proto_face(&self, pf: ProtoFaceId) -> Option<&ProtoFace<O>> {
        self.pf_store.get(pf.0 as usize).and_then(Option::as_ref)
    }

    /// Mutable access to the proto face `pf`.
    pub fn proto_face_mut(&mut self, pf: ProtoFaceId) -> Option<&mut ProtoFace<O>> {
        self.pf_store
            .get_mut(pf.0 as usize)
            .and_then(Option::as_mut)
    }

    fn vd(&self, vd: VertexDefId) -> Result<&VertexDefinition<O>> {
        self.vertex_def(vd)
            .ok_or(dangling("vertex definition is deleted"))
    }

    fn ed(&self, ed: EdgeDefId) -> Result<&EdgeDefinition<O>> {
        self.edge_def(ed)
            .ok_or(dangling("edge definition is deleted"))
    }

    fn pv(&self, pv: Option<ProtoVertexId>) -> Result<&ProtoVertex> {
        pv.and_then(|pv| self.proto_vertex(pv))
            .ok_or(dangling("proto vertex is null or deleted"))
    }

    fn pv_mut(&mut self, pv: ProtoVertexId) -> Result<&mut ProtoVertex> {
        self.pv_meta_mut(pv)
            .ok_or(dangling("proto vertex is deleted"))
    }

    fn pe(&self, pe: Option<ProtoEdgeId>) -> Result<&ProtoEdge> {
        pe.and_then(|pe| self.proto_edge(pe))
            .ok_or(dangling("proto edge is null or deleted"))
    }

    fn pe_mut(&mut self, pe: ProtoEdgeId) -> Result<&mut ProtoEdge> {
        self.pe_meta_mut(pe)
            .ok_or(dangling("proto edge is deleted"))
    }

    /// Attaches `ed` to `pe` (`pe.edge_defs.push(ed)` and `ed.proto_edge = Some(pe)`)
    /// while keeping [`DefIndex`] in sync.
    pub(crate) fn pe_attach_edge_def(&mut self, pe: ProtoEdgeId, ed: EdgeDefId) -> Result<()> {
        if self.proto_edge(pe).is_none() {
            return Err(dangling("proto edge is deleted"));
        }
        if self.edge_def(ed).is_none() {
            return Err(dangling("edge definition is deleted"));
        }
        if let Some(e) = self.pe_meta_mut(pe) {
            e.edge_defs.push(ed);
        }
        if let Some(d) = self.ed_meta_mut(ed) {
            d.proto_edge = Some(pe);
        }
        if !self.def_index.ed_dirty && self.def_index.pe_order(pe).is_some() {
            self.def_index.ed_pending.push(ed);
        }
        Ok(())
    }

    /// Removes `ed` from `pe.edge_defs` without dirtying [`DefIndex`].
    pub(crate) fn pe_remove_edge_def(&mut self, pe: ProtoEdgeId, ed: EdgeDefId) -> Result<()> {
        self.pe_meta_mut(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .remove_edge_definition(ed)
    }

    /// Clears `pe.edge_defs` without dirtying [`DefIndex`].
    pub(crate) fn pe_clear_edge_defs(&mut self, pe: ProtoEdgeId) -> Result<()> {
        self.pe_meta_mut(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .clear_edge_definitions();
        Ok(())
    }

    /// Sets `pe.start_pv` and records the endpoint in [`DefIndex`] when `pe` is listed.
    pub(crate) fn pe_set_start_pv(
        &mut self,
        pe: ProtoEdgeId,
        pv: Option<ProtoVertexId>,
    ) -> Result<()> {
        self.pe_meta_mut(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .set_start_proto_vertex(pv);
        if !self.def_index.ed_dirty && self.def_index.pe_order(pe).is_some() {
            self.def_index.note_pe_endpoints(pe, pv, None);
        }
        Ok(())
    }

    /// Sets `pe.end_pv` and records the endpoint in [`DefIndex`] when `pe` is listed.
    pub(crate) fn pe_set_end_pv(
        &mut self,
        pe: ProtoEdgeId,
        pv: Option<ProtoVertexId>,
    ) -> Result<()> {
        self.pe_meta_mut(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .set_end_proto_vertex(pv);
        if !self.def_index.ed_dirty && self.def_index.pe_order(pe).is_some() {
            self.def_index.note_pe_endpoints(pe, None, pv);
        }
        Ok(())
    }

    /// Replaces endpoint `from` with `to` on `pe` and records `to` in [`DefIndex`].
    fn pe_replace_pv(
        &mut self,
        pe: ProtoEdgeId,
        from: ProtoVertexId,
        to: ProtoVertexId,
    ) -> Result<()> {
        let e = self
            .pe_meta_mut(pe)
            .ok_or(dangling("proto edge is deleted"))?;
        e.replace_proto_vertex(Some(from), Some(to));
        let (s, n) = (e.start_pv, e.end_pv);
        if !self.def_index.ed_dirty && self.def_index.pe_order(pe).is_some() {
            self.def_index.note_pe_endpoints(pe, s, n);
        }
        Ok(())
    }

    /// Updates `ed`'s source object on side `which` and indexes the updated entry in
    /// [`DefIndex`] immediately.
    pub(crate) fn set_edge_def_src_topo(
        &mut self,
        ed: EdgeDefId,
        which: i32,
        t: PointClassType,
        topo: O,
        geometry: &impl ClassGeometry<O>,
    ) -> Result<()> {
        self.ed_meta_mut(ed)
            .ok_or(dangling("edge definition is deleted"))?
            .set_src_topo(which, t, topo);
        if !self.def_index.ed_dirty {
            if let Some(d) = self
                .edge_def_store
                .get(ed.0 as usize)
                .and_then(Option::as_ref)
            {
                if d.proto_edge
                    .is_some_and(|pe| self.def_index.pe_order(pe).is_some())
                {
                    self.def_index.index_edge_def_side(ed, which, d, geometry);
                }
            }
        }
        Ok(())
    }

    /// Attaches `vd` to `pv` (`pv.vertex_defs.push(vd)` and `vd.proto_vertex = Some(pv)`)
    /// while keeping [`DefIndex`] in sync.
    pub(crate) fn pv_attach_vertex_def(
        &mut self,
        pv: ProtoVertexId,
        vd: VertexDefId,
    ) -> Result<()> {
        self.pv_meta_mut(pv)
            .ok_or(dangling("proto vertex is deleted"))?
            .vertex_defs
            .push(vd);
        let Some(d) = self.vd_meta_mut(vd) else {
            if self.def_index.pv_order(pv).is_some() {
                self.def_index.vd_dirty = true;
            }
            return Err(dangling("vertex definition is deleted"));
        };
        d.proto_vertex = Some(pv);
        if !self.def_index.vd_dirty && self.def_index.pv_order(pv).is_some() {
            self.def_index.vd_pending.push(vd);
        }
        Ok(())
    }

    /// Removes `vd` from `pv.vertex_defs` without dirtying [`DefIndex`].
    pub(crate) fn pv_remove_vertex_def(
        &mut self,
        pv: ProtoVertexId,
        vd: VertexDefId,
    ) -> Result<()> {
        self.pv_meta_mut(pv)
            .ok_or(dangling("proto vertex is deleted"))?
            .remove_vertex_definition(vd)
    }

    /// Replaces `pv.vertex_defs` with `vds` while keeping [`DefIndex`] in sync.
    pub(crate) fn pv_set_vertex_defs(
        &mut self,
        pv: ProtoVertexId,
        vds: Vec<VertexDefId>,
    ) -> Result<()> {
        let v = self
            .pv_meta_mut(pv)
            .ok_or(dangling("proto vertex is deleted"))?;
        v.vertex_defs = vds;
        if !self.def_index.vd_dirty && self.def_index.pv_order(pv).is_some() {
            if let Some(pv_ref) = self.pv_store.get(pv.0 as usize).and_then(Option::as_ref) {
                let mut valid = true;
                for &vd in &pv_ref.vertex_defs {
                    if self
                        .vertex_def_store
                        .get(vd.0 as usize)
                        .and_then(Option::as_ref)
                        .is_none_or(|d| d.proto_vertex != Some(pv))
                    {
                        valid = false;
                        break;
                    }
                }
                if valid {
                    self.def_index
                        .vd_pending
                        .extend_from_slice(&pv_ref.vertex_defs);
                } else {
                    self.def_index.vd_dirty = true;
                }
            }
        }
        Ok(())
    }

    /// Marks the vertex-definition side index dirty so the next query rebuilds it from
    /// `self.pvs`.
    pub(crate) fn mark_vd_index_dirty(&mut self) {
        self.def_index.vd_dirty = true;
    }

    /// Updates `vd`'s source object on side `which` and indexes the updated entry in
    /// [`DefIndex`] immediately.
    pub(crate) fn set_vertex_def_src_topo(
        &mut self,
        vd: VertexDefId,
        which: i32,
        t: PointClassType,
        topo: Option<O>,
        geometry: &impl ClassGeometry<O>,
    ) -> Result<()> {
        self.vd_meta_mut(vd)
            .ok_or(dangling("vertex definition is deleted"))?
            .set_src_topo(which, t, topo)?;
        if !self.def_index.vd_dirty {
            if let Some(v) = self
                .vertex_def_store
                .get(vd.0 as usize)
                .and_then(Option::as_ref)
            {
                if v.proto_vertex
                    .is_some_and(|pv| self.def_index.pv_order(pv).is_some())
                {
                    self.def_index
                        .index_vertex_def_side(vd, which, v.src_topo(which), geometry);
                }
            }
        }
        Ok(())
    }

    /// Ensures the edge-definition lookup index is synchronized with `self.pes`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted listed proto edge (matching
    /// [`Self::all_edge_definitions`]).
    pub(crate) fn sync_edge_def_index(&mut self, geometry: &impl ClassGeometry<O>) -> Result<()> {
        if self.def_index.ed_dirty {
            self.def_index.clear_ed();
            self.def_index.ed_dirty = true;
            let mut seen_pes: BTreeSet<ProtoEdgeId> = BTreeSet::new();
            let mut all_valid = true;
            for &pe in &self.pes {
                let e = self
                    .pe_store
                    .get(pe.0 as usize)
                    .and_then(Option::as_ref)
                    .ok_or(dangling("proto edge is null or deleted"))?;
                if !seen_pes.insert(pe) {
                    all_valid = false;
                    break;
                }
                let (start_pv, end_pv) = (e.start_pv, e.end_pv);
                self.def_index.set_pe_order(pe);
                self.def_index.note_pe_endpoints(pe, start_pv, end_pv);
                for &ed in &e.edge_defs {
                    match self
                        .edge_def_store
                        .get(ed.0 as usize)
                        .and_then(Option::as_ref)
                    {
                        Some(d) if d.proto_edge == Some(pe) => {
                            self.def_index.index_edge_def(ed, d, geometry);
                        }
                        _ => {
                            all_valid = false;
                            break;
                        }
                    }
                }
                if !all_valid {
                    break;
                }
            }
            if all_valid {
                self.def_index.ed_dirty = false;
            } else {
                self.def_index.clear_ed();
                self.def_index.ed_dirty = true;
            }
            return Ok(());
        }
        if !self.def_index.ed_pending.is_empty() {
            let pending = core::mem::take(&mut self.def_index.ed_pending);
            for ed in pending {
                let Some(d) = self
                    .edge_def_store
                    .get(ed.0 as usize)
                    .and_then(Option::as_ref)
                else {
                    continue;
                };
                let Some(pe) = d.proto_edge else {
                    continue;
                };
                if self.def_index.pe_order(pe).is_none() {
                    continue;
                }
                self.def_index.index_edge_def(ed, d, geometry);
            }
        }
        Ok(())
    }

    /// Ensures the vertex-definition lookup index is synchronized with `self.pvs`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted listed proto vertex (matching
    /// [`Self::all_vertex_definitions`]).
    pub(crate) fn sync_vertex_def_index(&mut self, geometry: &impl ClassGeometry<O>) -> Result<()> {
        if self.def_index.vd_dirty {
            self.def_index.clear_vd();
            self.def_index.vd_dirty = true;
            let mut seen_pvs: BTreeSet<ProtoVertexId> = BTreeSet::new();
            let mut all_valid = true;
            for &pv in &self.pvs {
                let v = self
                    .pv_store
                    .get(pv.0 as usize)
                    .and_then(Option::as_ref)
                    .ok_or(dangling("proto vertex is null or deleted"))?;
                if !seen_pvs.insert(pv) {
                    all_valid = false;
                    break;
                }
                self.def_index.set_pv_order(pv);
                for &vd in &v.vertex_defs {
                    match self
                        .vertex_def_store
                        .get(vd.0 as usize)
                        .and_then(Option::as_ref)
                    {
                        Some(d) if d.proto_vertex == Some(pv) => {
                            self.def_index.index_vertex_def(vd, d, geometry);
                        }
                        _ => {
                            all_valid = false;
                            break;
                        }
                    }
                }
                if !all_valid {
                    break;
                }
            }
            if all_valid {
                self.def_index.vd_dirty = false;
            } else {
                self.def_index.clear_vd();
                self.def_index.vd_dirty = true;
            }
            return Ok(());
        }
        if !self.def_index.vd_pending.is_empty() {
            let pending = core::mem::take(&mut self.def_index.vd_pending);
            for vd in pending {
                let Some(d) = self
                    .vertex_def_store
                    .get(vd.0 as usize)
                    .and_then(Option::as_ref)
                else {
                    continue;
                };
                let Some(pv) = d.proto_vertex else {
                    continue;
                };
                if self.def_index.pv_order(pv).is_none() {
                    continue;
                }
                self.def_index.index_vertex_def(vd, d, geometry);
            }
        }
        Ok(())
    }

    /// Orders candidate `EdgeDefId`s grouped by `(pe_order, pe)` into exact
    /// [`Self::all_edge_definitions`] order, enumerating each touched proto edge's
    /// definition list at most once (`O(|e.edge_defs|)` per owner instead of `O(N^2)`).
    fn order_grouped_edge_defs(
        &self,
        by_pe: BTreeMap<u64, (ProtoEdgeId, Option<Vec<EdgeDefId>>)>,
    ) -> Vec<EdgeDefId> {
        let mut out = Vec::new();
        for (_pe_ord, (pe, defs_opt)) in by_pe {
            let Some(e) = self.proto_edge(pe) else {
                continue;
            };
            match defs_opt {
                None => out.extend_from_slice(&e.edge_defs),
                Some(mut defs) if defs.len() == 1 => {
                    if let Some(ed) = defs.pop() {
                        if e.edge_defs.contains(&ed) {
                            out.push(ed);
                        }
                    }
                }
                Some(defs) => {
                    let wanted: BTreeSet<EdgeDefId> = defs.into_iter().collect();
                    for &ed in &e.edge_defs {
                        if wanted.contains(&ed) {
                            out.push(ed);
                        }
                    }
                }
            }
        }
        out
    }

    /// Orders candidate `VertexDefId`s grouped by `(pv_order, pv)` into exact
    /// [`Self::all_vertex_definitions`] order, enumerating each touched proto vertex's
    /// definition list at most once (`O(|p.vertex_defs|)` per owner instead of `O(N^2)`).
    fn order_grouped_vertex_defs(
        &self,
        by_pv: BTreeMap<u64, (ProtoVertexId, Vec<VertexDefId>)>,
    ) -> Vec<VertexDefId> {
        let mut out = Vec::new();
        for (_pv_ord, (pv, mut defs)) in by_pv {
            let Some(p) = self.proto_vertex(pv) else {
                continue;
            };
            if defs.len() == 1 {
                if let Some(vd) = defs.pop() {
                    if p.vertex_defs.contains(&vd) {
                        out.push(vd);
                    }
                }
            } else {
                let wanted: BTreeSet<VertexDefId> = defs.into_iter().collect();
                for &vd in &p.vertex_defs {
                    if wanted.contains(&vd) {
                        out.push(vd);
                    }
                }
            }
        }
        out
    }

    /// All listed `EdgeDefId`s that `update_edges` may act on: every definition of a
    /// proto edge ending at `calling_pv`, union every definition with
    /// `src_topo(which) == Some(old_edge)`, in exact [`Self::all_edge_definitions`] order.
    ///
    /// # Errors
    ///
    /// Those of [`Self::all_edge_definitions`] on fallback.
    pub(crate) fn edge_defs_for_update_edges(
        &mut self,
        geometry: &impl ClassGeometry<O>,
        which: i32,
        old_edge: O,
        calling_pv: Option<ProtoVertexId>,
    ) -> Result<Vec<EdgeDefId>> {
        self.sync_edge_def_index(geometry)?;
        let Some(cpv) = calling_pv else {
            return self.all_edge_definitions();
        };
        if self.def_index.ed_dirty {
            return self.all_edge_definitions();
        }
        let Ok(Some(entity)) = resolve_opt_entity(geometry, Some(old_edge)) else {
            return self.all_edge_definitions();
        };
        let mut by_pe: BTreeMap<u64, (ProtoEdgeId, Option<Vec<EdgeDefId>>)> = BTreeMap::new();
        if let Some(pes) = self.def_index.pe_by_pv.get(&cpv) {
            for &pe in pes {
                let Some(pe_ord) = self.def_index.pe_order(pe) else {
                    continue;
                };
                let Some(e) = self.proto_edge(pe) else {
                    continue;
                };
                if e.start_pv != Some(cpv) && e.end_pv != Some(cpv) {
                    continue;
                }
                by_pe.insert(pe_ord, (pe, None));
            }
        }
        let mut record_match = |ed: EdgeDefId| {
            let Some(d) = self.edge_def(ed) else {
                return;
            };
            if d.src_topo(which) != Some(old_edge) {
                return;
            }
            let Some(pe) = d.proto_edge else {
                return;
            };
            let Some(pe_ord) = self.def_index.pe_order(pe) else {
                return;
            };
            if let (_, Some(list)) = by_pe
                .entry(pe_ord)
                .or_insert_with(|| (pe, Some(Vec::new())))
            {
                list.push(ed);
            }
        };
        if let Some(bucket) = self.def_index.ed_side(which).get(&entity) {
            for &ed in bucket {
                record_match(ed);
            }
        }
        for &ed in self.def_index.ed_side_unres(which) {
            record_match(ed);
        }
        Ok(self.order_grouped_edge_defs(by_pe))
    }

    /// All listed `VertexDefId`s whose `src_topo(which) == Some(target)`, in exact
    /// [`Self::all_vertex_definitions`] order.
    ///
    /// # Errors
    ///
    /// Those of [`Self::all_vertex_definitions`] on fallback.
    pub(crate) fn vertex_defs_on_src_topo(
        &mut self,
        geometry: &impl ClassGeometry<O>,
        which: i32,
        target: O,
    ) -> Result<Vec<VertexDefId>> {
        self.sync_vertex_def_index(geometry)?;
        if self.def_index.vd_dirty {
            return self.all_vertex_definitions();
        }
        let Ok(Some(entity)) = resolve_opt_entity(geometry, Some(target)) else {
            return self.all_vertex_definitions();
        };
        let mut by_pv: BTreeMap<u64, (ProtoVertexId, Vec<VertexDefId>)> = BTreeMap::new();
        let mut record_match = |vd: VertexDefId| {
            let Some(v) = self.vertex_def(vd) else {
                return;
            };
            if v.src_topo(which) != Some(target) {
                return;
            }
            let Some(pv) = v.proto_vertex else {
                return;
            };
            let Some(pv_ord) = self.def_index.pv_order(pv) else {
                return;
            };
            by_pv
                .entry(pv_ord)
                .or_insert_with(|| (pv, Vec::new()))
                .1
                .push(vd);
        };
        if let Some(bucket) = self.def_index.vd_side(which).get(&entity) {
            for &vd in bucket {
                record_match(vd);
            }
        }
        for &vd in self.def_index.vd_side_unres(which) {
            record_match(vd);
        }
        Ok(self.order_grouped_vertex_defs(by_pv))
    }

    /// Rebuilds the 3D proto-vertex spatial grid from `self.pvs`. Leaves `dirty = true`
    /// if any listed PV is deleted or duplicated so `&self` queries preserve exact
    /// dangling-object errors.
    fn rebuild_pv_spatial(&mut self) {
        self.pv_spatial.reset_for_rebuild(self.capture_distance);
        let mut all_valid = true;
        for &pv in &self.pvs {
            if self.pv_spatial.is_listed(pv) {
                all_valid = false;
                break;
            }
            let Some(v) = self.pv_store.get(pv.0 as usize).and_then(Option::as_ref) else {
                all_valid = false;
                break;
            };
            self.pv_spatial.insert(pv, v.position, v.tol);
        }
        if !all_valid {
            self.pv_spatial.mark_dirty();
        }
    }

    /// Ensures the 3D proto-vertex spatial grid is synchronized when `self.pvs.len()`
    /// exceeds [`PV_SPATIAL_THRESHOLD`].
    pub(crate) fn ensure_pv_spatial_synced(&mut self) {
        if self.pvs.len() > PV_SPATIAL_THRESHOLD
            && (!self.pv_spatial.active || self.pv_spatial.dirty)
        {
            self.rebuild_pv_spatial();
        }
    }

    /// Updates `pv`'s grid cell after internal mutation of its `position` or `tol`.
    pub(crate) fn pv_spatial_update(&mut self, pv: ProtoVertexId) {
        if !self.pv_spatial.active || self.pv_spatial.dirty || !self.pv_spatial.is_listed(pv) {
            return;
        }
        if let Some(v) = self.pv_store.get(pv.0 as usize).and_then(Option::as_ref) {
            self.pv_spatial.update(pv, v.position, v.tol);
        }
    }

    /// Whether `pv` is currently in `self.pvs` (O(1) when `pv_spatial` is active & clean).
    fn is_listed_pv(&self, pv: ProtoVertexId) -> bool {
        if self.pv_spatial.active && !self.pv_spatial.dirty {
            self.pv_spatial.is_listed(pv)
        } else {
            self.pvs.contains(&pv)
        }
    }

    /// Listed `ProtoVertexId`s that hold a `VertexDefinition` with
    /// `(src_topo(1), src_topo(2)) == (topo1, topo2)`, keyed by `edge` on `edge_side`, in
    /// exact `self.pvs` order. Returns `Ok(None)` below [`PV_SPATIAL_THRESHOLD`] or when
    /// the index cannot resolve `edge` / is dirty (caller scans `self.pvs` directly).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted listed proto vertex.
    pub(crate) fn proto_vertices_matching_vds(
        &mut self,
        geometry: &impl ClassGeometry<O>,
        edge_side: i32,
        edge: O,
        topo1: Option<O>,
        topo2: Option<O>,
    ) -> Result<Option<Vec<ProtoVertexId>>> {
        if self.pvs.len() <= PV_SPATIAL_THRESHOLD {
            return Ok(None);
        }
        self.sync_vertex_def_index(geometry)?;
        if self.def_index.vd_dirty {
            return Ok(None);
        }
        let Ok(Some(entity)) = resolve_opt_entity(geometry, Some(edge)) else {
            return Ok(None);
        };
        let mut ranked: Vec<(u64, ProtoVertexId)> = Vec::new();
        let mut collect = |vds: &[VertexDefId]| {
            for &vd in vds {
                let Some(v) = self.vertex_def(vd) else {
                    continue;
                };
                if v.src_topo(1) != topo1 || v.src_topo(2) != topo2 {
                    continue;
                }
                let Some(pv) = v.proto_vertex else {
                    continue;
                };
                let Some(pv_ord) = self.def_index.pv_order(pv) else {
                    continue;
                };
                if self
                    .proto_vertex(pv)
                    .is_some_and(|p| p.vertex_defs.contains(&vd))
                {
                    ranked.push((pv_ord, pv));
                }
            }
        };
        if let Some(bucket) = self.def_index.vd_side(edge_side).get(&entity) {
            collect(bucket);
        }
        collect(self.def_index.vd_side_unres(edge_side));
        ranked.sort_unstable();
        ranked.dedup();
        Ok(Some(ranked.into_iter().map(|(_, pv)| pv).collect()))
    }

    /// Compacts `ed_by_side` for `old_obj` after `update_edges`/`update_faces` moved
    /// entries to a split child so repeated splits of one face do not accumulate stale ids.
    pub(crate) fn compact_ed_side_bucket(
        &mut self,
        which: i32,
        old_obj: O,
        geometry: &impl ClassGeometry<O>,
    ) {
        if self.def_index.ed_dirty {
            return;
        }
        let Ok(Some(entity)) = resolve_opt_entity(geometry, Some(old_obj)) else {
            return;
        };
        let Some(mut bucket) = self.def_index.ed_side_mut(which).remove(&entity) else {
            return;
        };
        bucket.retain(|&ed| {
            self.edge_def(ed).is_some_and(|d| {
                resolve_opt_entity(geometry, d.src_topo(which)) == Ok(Some(entity))
                    && d.proto_edge
                        .is_some_and(|pe| self.def_index.pe_order(pe).is_some())
            })
        });
        if !bucket.is_empty() {
            self.def_index.ed_side_mut(which).insert(entity, bucket);
        }
    }

    /// Compacts `vd_by_side` for `old_obj` after `update_edges`/`update_faces`.
    pub(crate) fn compact_vd_side_bucket(
        &mut self,
        which: i32,
        old_obj: O,
        geometry: &impl ClassGeometry<O>,
    ) {
        if self.def_index.vd_dirty {
            return;
        }
        let Ok(Some(entity)) = resolve_opt_entity(geometry, Some(old_obj)) else {
            return;
        };
        let Some(mut bucket) = self.def_index.vd_side_mut(which).remove(&entity) else {
            return;
        };
        bucket.retain(|&vd| {
            self.vertex_def(vd).is_some_and(|v| {
                resolve_opt_entity(geometry, v.src_topo(which)) == Ok(Some(entity))
                    && v.proto_vertex
                        .is_some_and(|pv| self.def_index.pv_order(pv).is_some())
            })
        });
        if !bucket.is_empty() {
            self.def_index.vd_side_mut(which).insert(entity, bucket);
        }
    }

    /// Stores a vertex definition (`new (pOwner) SmVertexDefinition(..)`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] when the store is full.
    pub fn insert_vertex_definition(&mut self, vd: VertexDefinition<O>) -> Result<VertexDefId> {
        let id = push_store(&mut self.vertex_def_store, vd).map(VertexDefId)?;
        self.face_definitions.note(Definition::Vertex(id));
        Ok(id)
    }

    /// Stores an edge definition (`new (pOwner) SmEdgeDefinition(..)`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] when the store is full.
    pub fn insert_edge_definition(&mut self, ed: EdgeDefinition<O>) -> Result<EdgeDefId> {
        let id = push_store(&mut self.edge_def_store, ed).map(EdgeDefId)?;
        self.face_definitions.note(Definition::Edge(id));
        Ok(id)
    }

    /// Stores a copy of the edge definition `ed` (the copy constructor
    /// `SmEdgeDefinition(const SmEdgeDefinition&)`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted definition or a full store.
    pub fn copy_edge_definition(&mut self, ed: EdgeDefId) -> Result<EdgeDefId> {
        let copy = self.ed(ed)?.copy_definition();
        self.insert_edge_definition(copy)
    }

    /// Deletes the vertex definition `vd` (`delete pVD`; `~SmVertexDefinition` does
    /// nothing else).
    pub fn delete_vertex_definition(&mut self, vd: VertexDefId) {
        if !self.def_index.vd_dirty {
            let still_listed = self
                .vertex_def_store
                .get(vd.0 as usize)
                .and_then(Option::as_ref)
                .and_then(|d| d.proto_vertex)
                .is_some_and(|pv| {
                    self.def_index.pv_order(pv).is_some()
                        && self
                            .pv_store
                            .get(pv.0 as usize)
                            .and_then(Option::as_ref)
                            .is_some_and(|v| v.vertex_defs.contains(&vd))
                });
            if still_listed {
                self.def_index.vd_dirty = true;
            }
        }
        if let Some(slot) = self.vertex_def_store.get_mut(vd.0 as usize) {
            *slot = None;
        }
    }

    /// Deletes the edge definition `ed` (`delete pED`): the curves deleted.
    pub fn delete_edge_definition(&mut self, ed: EdgeDefId) -> Vec<O> {
        if !self.def_index.ed_dirty {
            let still_listed = self
                .edge_def_store
                .get(ed.0 as usize)
                .and_then(Option::as_ref)
                .and_then(|d| d.proto_edge)
                .is_some_and(|pe| {
                    self.def_index.pe_order(pe).is_some()
                        && self
                            .pe_store
                            .get(pe.0 as usize)
                            .and_then(Option::as_ref)
                            .is_some_and(|e| e.edge_defs.contains(&ed))
                });
            if still_listed {
                self.def_index.ed_dirty = true;
            }
        }
        self.edge_def_store
            .get_mut(ed.0 as usize)
            .and_then(Option::take)
            .map(EdgeDefinition::destroy)
            .unwrap_or_default()
    }

    /// Deletes the proto edge `pe` (`delete pPE`, `~SmProtoEdge`): the curves deleted.
    pub fn delete_proto_edge_object(&mut self, pe: ProtoEdgeId) -> Vec<O> {
        self.delete_proto_edge(pe)
    }

    /// Drops every reference the listed proto faces (coincident proto edges) and
    /// proto edges (overlapping proto edges) hold to `pe`, before it is deleted.
    ///
    /// SolidCraft fix tangency-labs/smlib 93efd6d (UB-239), which does this in
    /// `RemoveProtoEdge` because every library caller deletes the edge next. Upstream
    /// keeps the references, and later passes over those lists
    /// (`GlueCoincidentBrepVertices`, `Resolve`) read the edge after the free. The port
    /// calls it at those library deletes, so `remove_proto_edge` and
    /// `delete_proto_edge_object` stay upstream's on their own.
    pub fn forget_proto_edge(&mut self, pe: ProtoEdgeId) {
        for i in 0..self.pfs.len() {
            if let Some(&pf) = self.pfs.get(i) {
                if let Some(Some(face)) = self.pf_store.get_mut(pf.0 as usize) {
                    face.coinc_proto_edges_mut().retain(|&x| x != pe);
                }
            }
        }
        for i in 0..self.pes.len() {
            if let Some(&other) = self.pes.get(i) {
                if let Some(Some(edge)) = self.pe_store.get_mut(other.0 as usize) {
                    edge.overlapping_pes.retain(|&x| x != pe);
                }
            }
        }
    }

    /// Deletes the proto vertex `pv` (`delete pPV`, `~SmProtoVertex`).
    pub fn delete_proto_vertex_object(&mut self, pv: ProtoVertexId) {
        self.delete_proto_vertex(pv);
    }

    // ---- constructors of the proto objects -------------------------------------------

    /// A proto vertex without vertex definitions (`SmProtoVertex(crPos, dTol,
    /// pOwner)`), not listed yet.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] when the store is full.
    pub fn new_proto_vertex(&mut self, position: Point3, tol: f64) -> Result<ProtoVertexId> {
        push_store(
            &mut self.pv_store,
            ProtoVertex {
                position,
                tol,
                vertex_defs: Vec::new(),
                proto_edges: Vec::new(),
                absorbed_proto_edge: false,
                absorbed_points: Vec::new(),
                absorbed_unbounded: false,
                joined_touch: false,
            },
        )
        .map(ProtoVertexId)
    }

    /// A proto vertex with one new vertex definition of `pc1`, `pc2` at `position`
    /// (gap computed) (`SmProtoVertex(crPC1, crPC2, rPosition, dTol, pOwner)`), not
    /// listed yet.
    ///
    /// # Errors
    ///
    /// Those of [`VertexDefinition::new`].
    pub fn new_proto_vertex_with_pcs(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pc1: &PointClassification<O>,
        pc2: &PointClassification<O>,
        position: Point3,
        tol: f64,
    ) -> Result<ProtoVertexId> {
        let id = ProtoVertexId(
            u32::try_from(self.pv_store.len()).map_err(|_| dangling("store is full"))?,
        );
        let vd = VertexDefinition::new(k, geometry, pc1, pc2, position, tol, -1.0, Some(id))?;
        let vd_id = self.insert_vertex_definition(vd)?;
        push_store(
            &mut self.pv_store,
            ProtoVertex {
                position,
                tol,
                vertex_defs: vec![vd_id],
                proto_edges: Vec::new(),
                absorbed_proto_edge: false,
                absorbed_points: Vec::new(),
                absorbed_unbounded: false,
                joined_touch: false,
            },
        )
        .map(ProtoVertexId)
    }

    /// A proto edge from `start` to `end` over `interval` with the manager's
    /// tolerance (`SmProtoEdge(pStartPV, pEndPV, crIvl, pOwner)`), not listed yet.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] when the store is full.
    pub fn new_proto_edge(
        &mut self,
        k: &Kernel,
        start: Option<ProtoVertexId>,
        end: Option<ProtoVertexId>,
        interval: Extent1d,
    ) -> Result<ProtoEdgeId> {
        let tol = self.tolerance(k);
        push_store(
            &mut self.pe_store,
            ProtoEdge {
                xsect_interval: interval,
                start_pv: start,
                end_pv: end,
                edge_defs: Vec::new(),
                tol,
                overlapping_pes: Vec::new(),
                coinc_pfs: Vec::new(),
            },
        )
        .map(ProtoEdgeId)
    }

    /// A copy of the proto edge `pe` without definitions, overlaps or proto faces
    /// (the copy constructor `SmProtoEdge(const SmProtoEdge&)`), not listed.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted proto edge or a full store.
    pub fn copy_proto_edge(&mut self, pe: ProtoEdgeId) -> Result<ProtoEdgeId> {
        let src = self.pe(Some(pe))?;
        let copy = ProtoEdge {
            xsect_interval: src.xsect_interval,
            start_pv: src.start_pv,
            end_pv: src.end_pv,
            edge_defs: Vec::new(),
            tol: src.tol,
            overlapping_pes: Vec::new(),
            coinc_pfs: Vec::new(),
        };
        push_store(&mut self.pe_store, copy).map(ProtoEdgeId)
    }

    /// A proto face of the coincident faces `face1`, `face2` bounded by `coinc_pes`
    /// (`SmProtoFace(pBrep1Face, pBrep2Face, crCoincPEs, pOwner)`), not listed.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] when the store is full.
    pub fn new_proto_face(
        &mut self,
        face1: Option<O>,
        face2: Option<O>,
        coinc_pes: &[ProtoEdgeId],
    ) -> Result<ProtoFaceId> {
        push_store(
            &mut self.pf_store,
            ProtoFace {
                brep1_face: face1,
                brep2_face: face2,
                coinc_pes: coinc_pes.to_vec(),
            },
        )
        .map(ProtoFaceId)
    }

    // ---- SmVertexDefinition members that reach the manager --------------------------

    /// The number of proto edges at the vertex definition's proto vertex
    /// (`GetNumProtoEdges`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a proto vertex.
    pub fn vertex_def_num_proto_edges(&self, vd: VertexDefId) -> Result<usize> {
        Ok(self.pv(self.vd(vd)?.proto_vertex)?.num_proto_edges())
    }

    /// Resolves the vertex definition `vd` (`Resolve`): when its two object points
    /// are farther apart than the manager's tolerance and either classification has
    /// a gap, the position moves between them, proportionally closer to the object
    /// with the smaller gap but within both objects' zone tolerances. The status
    /// output is always 0. Not upstream (WR-306): the move goes through
    /// [`VertexDefinition::set_position`], so the tolerance grows to keep every absorbed
    /// hull point covered.
    ///
    /// Not upstream (#18274): a definition on a vertex that ends
    /// a seam edge ([`vertex::seam_edge`]), or on a seam edge itself, is put onto that seam,
    /// at the seam's point under the position worked out as upstream ([`onto_seam`]). The
    /// seam edge's curve is the seam, an iso line of its face's surface, and its vertex ends
    /// that line; a definition on the seam edge makes a vertex that splits it and ends both
    /// pieces. A vertex off the seam leaves the seam edge's trims off the seam, which the
    /// face's seam test refuses (test 36, a suspicious edge near the seam) when another edge
    /// runs beside the seam there: two edges crossing within tolerance, one of them a seam,
    /// are blended halfway (`find_position_from_pcs`), which puts the crossing off the seam
    /// by half the other edge's offset across it (#18689). Along the seam the definition
    /// still moves as upstream's, sharing the gap with the other object. With both sides on
    /// seams the first's seam holds it.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a proto vertex; [`SolidError::Unported`]
    /// from the classifications (topology objects); [`SolidError::Failed`] (from
    /// `set_position`, the definition unchanged) when an absorbed hull point lies at no
    /// finite distance from the new position, and the refusal
    /// ([`ProtoTopologyManager::refuse_growth_overlap`], the definition unchanged) when the
    /// growth reaches another vertex definition
    /// ([`ProtoTopologyManager::growth_reaches_another`]).
    pub fn resolve_vertex_definition(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        vd: VertexDefId,
    ) -> Result<i32> {
        let v = self.vd(vd)?;
        let dist1 = v.pc1.gap_3d(k, geometry, None)?;
        let dist2 = v.pc2.gap_3d(k, geometry, None)?;

        // statuses ignored upstream; passed on as the fork does (bcc6f01), except for a
        // classification with no object point (#18927; see `definition_object_point`)
        let pt1 = definition_object_point(k, geometry, &v.pc1, v.position)?;
        let pt2 = definition_object_point(k, geometry, &v.pc2, v.position)?;

        let dist = pt1.distance(pt2);

        // the manager's tolerance (through the proto vertex back pointer)
        self.pv(v.proto_vertex)?;
        let tol = self.tolerance(k);

        // (#18274) the seam a definition on a seam's vertex or edge keeps to, and the B-rep
        // whose vertex is kept on it too: the other one, when it is on no seam of its own
        let (seam, kept_in) = match seam_curve(geometry, &v.pc1)? {
            Some(c) => (
                Some(c),
                seam_curve(geometry, &v.pc2)?.is_none().then_some(2),
            ),
            None => (seam_curve(geometry, &v.pc2)?, Some(1)),
        };

        if dist > tol && dist1 + dist2 > EFF_ZERO {
            // Put it proportionally closer to the topo object with the smaller gap,
            // but not out of Tolerance
            let vec = pt2 - pt1;
            let vec_length = vec.length();
            let tol1 = object_zone_tol_3d(k, geometry, v.pc1.object())?;
            let tol2 = object_zone_tol_3d(k, geometry, v.pc2.object())?;
            let frac_min = 1. - tol2 / vec_length;
            let frac_max = tol1 / vec_length;
            let mut frac_ivl = Extent1d::from_min_max(0.0, 1.0);
            let disjoint = frac_max < frac_min;
            if !disjoint {
                frac_ivl.set_min_max(frac_min, frac_max)?;
            }

            let frac = dist1 / (dist1 + dist2);
            let frac = frac_ivl.clamp_value(frac);
            let position = pt1 + frac * vec;
            // Not upstream (WR-306): through `set_position`, so a definition that absorbed
            // a self-loop grows to keep the curve's hull covered from the new position (a
            // definition with no hull is moved as upstream moves it). Not upstream
            // (#18312): a growth into another vertex definition its tolerance kept clear of
            // is refused, with the definition unchanged. The move is upstream's, so "clear
            // before" is judged at the new position, as the self-loop split judges its own.
            if let Some(v) = self.vertex_def(vd) {
                if let Some(cover) = v.covering_tolerance(k, position) {
                    if self.growth_reaches_another(
                        k,
                        position,
                        v.tolerance(k),
                        position,
                        cover,
                        v.proto_vertex,
                        &[vd],
                    )? {
                        return Err(self.refuse_growth_overlap(cover));
                    }
                }
            }
            if let Some(v) = self.vd_meta_mut(vd) {
                v.set_position(k, position)?;
            }
        }
        if let Some(curve) = seam {
            let position = onto_seam(k, curve, self.vd(vd)?.position)?;
            if let Some(v) = self.vd_meta_mut(vd) {
                v.position = position;
                v.seam_kept = kept_in.map(|which| (which, position));
            }
        }
        Ok(0)
    }

    // ---- SmEdgeDefinition members that reach the manager ----------------------------

    /// The start proto vertex of the definition's proto edge
    /// (`SmEdgeDefinition::GetStartProtoVertex`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a proto edge.
    pub fn edge_def_start_proto_vertex(&self, ed: EdgeDefId) -> Result<Option<ProtoVertexId>> {
        Ok(self.pe(self.ed(ed)?.proto_edge)?.start_pv)
    }

    /// The end proto vertex of the definition's proto edge
    /// (`SmEdgeDefinition::GetEndProtoVertex`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a proto edge.
    pub fn edge_def_end_proto_vertex(&self, ed: EdgeDefId) -> Result<Option<ProtoVertexId>> {
        Ok(self.pe(self.ed(ed)?.proto_edge)?.end_pv)
    }

    /// The 3d curve's point at the end of the definition bounded by `which_pv`
    /// (`SmEdgeDefinition::GetEndPosition(SmProtoVertex*, SmPoint3d&)`; the
    /// evaluation status is ignored upstream, passed on as the fork does, bcc6f01).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `which_pv` bounds neither end of the proto edge;
    /// [`SolidError::InvalidInput`] without a proto edge or curve.
    pub fn edge_def_end_position_at(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        ed: EdgeDefId,
        which_pv: Option<ProtoVertexId>,
    ) -> Result<Point3> {
        let d = self.ed(ed)?;
        let pe = self.pe(d.proto_edge)?;
        let t = if which_pv == pe.start_pv {
            d.xsect_interval.min()
        } else if which_pv == pe.end_pv {
            d.xsect_interval.max()
        } else {
            return Err(SolidError::topology(
                OP_END,
                TopologyFailure::ProtoVertexNotAnEnd,
            ));
        };
        curve_of(geometry, d.xsect_curve_3d)?.evaluate_point(k, t)
    }

    /// Whether the intersection interval `tgt_curve` over `tgt_domain` between
    /// `tgt_start`, `tgt_end` has the shape of the definition `ed`
    /// (`IsSameEdgeDefinition`), and whether it also comes from the same source
    /// objects (the midpoint classifications' objects).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a proto edge or curve;
    /// [`SolidError::Unported`] from the curve comparison.
    pub fn is_same_edge_definition(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        ed: EdgeDefId,
        tgt_start: Option<ProtoVertexId>,
        tgt_end: Option<ProtoVertexId>,
        mid_pc1: &PointClassification<O>,
        mid_pc2: &PointClassification<O>,
        tgt_curve: Option<O>,
        tgt_domain: &Extent1d,
    ) -> Result<(bool, bool)> {
        let d = self.ed(ed)?;
        let pe = self.pe(d.proto_edge)?;
        let (start, end) = (pe.start_pv, pe.end_pv);

        // First, it would have to have the same two ProtoVertices.
        let forward =
            (start == tgt_start && end == tgt_end) || (end == tgt_start && start == tgt_end);
        if !forward {
            return Ok((false, false));
        }

        // Not upstream (#34987): another piece of the intersection curve this definition
        // was cut from is another edge. Upstream's rule for one curve is the same interval
        // (`are_same_curve`), but a definition holds a trimmed copy of its curve, so the
        // rule never met the curve the copy came from and the midpoint drop below decided:
        // within the capture distance, and (#18475) within ten reaches, two pieces between
        // the same two proto vertices were one edge. A plane 1e-4 under the apex of a cone
        // leaning 5 degrees cuts an ellipse 1.5e-4 across that its own start and the cone's
        // seam cut into the arcs [0, 0.2385] and [0.2385, 1]; the first arc's midpoint is
        // 5.5e-5 from the second's end, under ten reaches (1e-4), so the second arc made
        // no edge and the loop stayed open (every plane less than 1.8e-4 under the apex).
        if tgt_curve.is_some() {
            let natural = curve_of(geometry, tgt_curve)?.natural_interval();
            if d.is_another_piece_of(tgt_curve, tgt_domain, &natural) {
                return Ok((false, false));
            }
        }

        // The 3d curves have to be roughly the same (use the stored larger
        // CaptureDistance).
        let tol = self.capture_distance;
        if !are_same_curve(
            k,
            geometry,
            d.xsect_curve_3d,
            &d.xsect_interval,
            tgt_curve,
            tgt_domain,
            tol,
        )? {
            return Ok((false, false));
        }

        // Not upstream (#39719): on one proto vertex, a scrap of a curve and a ring that starts
        // and ends beside it are two edges. The midpoint drop above asks only whether the
        // definition's midpoint is on the incoming curve, which holds for every scrap at the
        // ring's ends: the ring was listed as a second definition of the scrap's edge,
        // reparametrised onto its interval, and went where the scrap went.
        if start == end
            && self.midpoint_leaves_definition(k, geometry, d, start, tgt_curve, tgt_domain, tol)?
        {
            return Ok((false, false));
        }

        // when ED->SrcTopos are the same as the TgtInterval->MidPt->Objects
        let identical =
            mid_pc1.object() == Some(d.src_topo1) && mid_pc2.object() == Some(d.src_topo2);

        // Not upstream (#18475): two curves of one face pair between the same two proto
        // vertices are one edge unless they are plainly two branches. The capture distance above
        // only says where to look (docs/booleans.md, "One edge or two"): where two equal holes
        // cross with their axes 1e-5 apart, the walls meet in one loop that the second hole's
        // seam cuts into two arcs with the same two ends, one over the top of the first hole and
        // one under it, their midpoints 0.0085 apart on the first hole's far side. Taken for one
        // edge, the lower arc made no edge, the arc kept had ends of one edge each, and a piece
        // of the second hole's wall inside the first stayed in the result. A curve's midpoint
        // that lies farther than `TWO_BRANCHES_BEYOND_REACH` times the two curves' tolerances
        // (the stored definition's and the manager's, which the intersection curves are
        // approximated to) together from the incoming curve, farther than the smaller of the
        // two end proto vertices' tolerances, and outside both their balls, is another branch.
        // Nearer, two curves of one loop are one edge as before: the end chamfer of a shaft,
        // built twice, has its two circles 1.5e-5 apart along their whole lengths (a gap of
        // 1.5 reaches), and splitting them into two edges changed the volume of the solid. A
        // screw seated 3.9e-4 off its hole of the same radius has the two circles 39 reaches
        // apart under vertices of tolerance 5e-3: kept as two edges, the operands' edges were
        // related twice and the boolean failed (#24058).
        if identical && d.xsect_curve_3d != tgt_curve {
            let reach = d.tolerance(k) + self.tolerance(k);
            let gap = midpoint_drop_distance(
                k,
                geometry,
                d.xsect_curve_3d,
                &d.xsect_interval,
                tgt_curve,
                tgt_domain,
                tol,
            )?;
            // The end proto vertices are read only for a gap beyond the reach: curves that
            // coincide are one edge whatever the ends hold.
            if let Some(g) = gap.filter(|g| *g > TWO_BRANCHES_BEYOND_REACH * reach) {
                let ball = self.pv(start)?.tolerance(k).min(self.pv(end)?.tolerance(k));
                if g > ball && !self.midpoint_in_end_ball(k, geometry, d, start, end)? {
                    return Ok((false, false));
                }
            }
        }
        Ok((true, identical))
    }

    /// Not upstream (#39719): whether the midpoint of `tgt_curve` over `tgt_domain` is proved
    /// farther than `tol` from every point of the definition `d`, whose edge starts and ends at
    /// the proto vertex `pv`: farther from `pv`'s position than the definition's certified hull
    /// reaches, by more than `tol`. `false` for a curve without a hull and for a midpoint that
    /// cannot be evaluated.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a missing curve or a deleted proto vertex.
    fn midpoint_leaves_definition(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        d: &EdgeDefinition<O>,
        pv: Option<ProtoVertexId>,
        tgt_curve: Option<O>,
        tgt_domain: &Extent1d,
        tol: f64,
    ) -> Result<bool> {
        let centre = self.pv(pv)?.position();
        let curve = curve_of(geometry, d.xsect_curve_3d)?;
        let Some(hull) = curve.piece_hull_points(&d.xsect_interval) else {
            return Ok(false);
        };
        // (each hull point's error is per coordinate: twice it covers the distance's)
        let reach = hull.iter().fold(0.0, |far, (p, err)| {
            max2(far, p.distance(centre) * (1.0 + gamma(8)) + 2.0 * err)
        });
        let mid = eval_point_or_no(k, curve_of(geometry, tgt_curve)?, tgt_domain.mid())?;
        Ok(mid.is_some_and(|m| m.distance(centre) > reach + tol))
    }

    /// Not upstream (#18475): whether the midpoint of the definition `d`'s interval lies
    /// within the ball (tolerance) of one of its proto edge's end proto vertices `start`,
    /// `end`. `false` for a midpoint that cannot be evaluated.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a missing curve or a deleted proto vertex.
    fn midpoint_in_end_ball(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        d: &EdgeDefinition<O>,
        start: Option<ProtoVertexId>,
        end: Option<ProtoVertexId>,
    ) -> Result<bool> {
        let Some(mid) = eval_point_or_no(
            k,
            curve_of(geometry, d.xsect_curve_3d)?,
            d.xsect_interval.mid(),
        )?
        else {
            return Ok(false);
        };
        for pv in [start, end] {
            let v = self.pv(pv)?;
            if mid.distance(v.position()) <= v.tolerance(k) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // ---- SmProtoVertex members that reach the manager -------------------------------

    /// Lists the vertex definition `vd` at `pv` and makes `pv` its proto vertex
    /// (`AddVertexDefinition(SmVertexDefinition*)`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects.
    pub fn add_vertex_definition(&mut self, pv: ProtoVertexId, vd: VertexDefId) -> Result<()> {
        self.pv_attach_vertex_def(pv, vd)
    }

    /// The first vertex definition at `pv` with source objects `topo1`, `topo2`
    /// (`FindMatchingVertexDefinition`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects.
    pub fn find_matching_vertex_definition(
        &self,
        pv: ProtoVertexId,
        topo1: Option<O>,
        topo2: Option<O>,
    ) -> Result<Option<VertexDefId>> {
        for &vd in &self.pv(Some(pv))?.vertex_defs {
            let v = self.vd(vd)?;
            if v.src_topo(1) == topo1 && v.src_topo(2) == topo2 {
                return Ok(Some(vd));
            }
        }
        Ok(None)
    }

    /// All vertex definitions at `pv` whose source topology objects are `topo1` and `topo2`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects.
    pub(crate) fn matching_vertex_definitions(
        &self,
        pv: ProtoVertexId,
        topo1: Option<O>,
        topo2: Option<O>,
    ) -> Result<Vec<VertexDefId>> {
        let mut out = Vec::new();
        for &vd in &self.pv(Some(pv))?.vertex_defs {
            let v = self.vd(vd)?;
            if v.src_topo(1) == topo1 && v.src_topo(2) == topo2 {
                out.push(vd);
            }
        }
        Ok(out)
    }

    /// Not upstream (WR-410, tangency-labs/solidcore#1059; the SolidCraft fork's
    /// `SmProtoVertex::AddCrossing`): an intersection curve crosses an edge at `pv`
    /// (`pc1`, `pc2`, the crossing's classifications, with their parameters set, at angle
    /// `asin(crossing_sine)`; `curve`, the intersection curve and its parameter at the
    /// crossing). The vertex definition of the crossing's source objects takes its
    /// position from the certified crossing that fixes it best
    /// ([`VertexDefinition::place_by_crossing`]); placed again, it moves `pv` (the
    /// average of its definitions) with it and widens `pv`'s tolerance to its own.
    /// Nothing for an unknown angle or no matching definition.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects; those of
    /// [`VertexDefinition::place_by_crossing`].
    pub fn add_crossing(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pv: ProtoVertexId,
        pc1: &PointClassification<O>,
        pc2: &PointClassification<O>,
        crossing_sine: f64,
        curve: Option<(O, f64)>,
    ) -> Result<()> {
        // (upstream's `!(sine >= 0)`: a NaN sine is unknown)
        if crossing_sine.is_nan() || crossing_sine < 0.0 {
            return Ok(());
        }
        let topo1 = as_topology(pc1.object());
        let topo2 = as_topology(pc2.object());
        let matching = self.matching_vertex_definitions(pv, topo1, topo2)?;
        let Some(&first) = matching.first() else {
            return Ok(());
        };
        let vd = if matching.len() == 1 {
            first
        } else {
            let mut near = if let Some((c, t)) = curve {
                match geometry.curve(c) {
                    Some(crv) => Some(crv.evaluate_point(k, t)?),
                    None => None,
                }
            } else {
                None
            };
            if near.is_none() && pc1.are_parameters_set() {
                near = Some(pc1.find_obj_point_3d(k, geometry)?);
            }
            if near.is_none() && pc2.are_parameters_set() {
                near = Some(pc2.find_obj_point_3d(k, geometry)?);
            }
            let Some(target) = near else {
                return Ok(());
            };
            let mut chosen = first;
            let mut best = BIG_DOUBLE;
            for &cand in &matching {
                let dist = target.distance_squared(self.vd(cand)?.position);
                if dist < best {
                    best = dist;
                    chosen = cand;
                }
            }
            chosen
        };

        // Placed again by a crossing that fixes it more closely, it moves this
        // ProtoVertex, the average of its VertexDefinitions, with it.
        let old = self.vd(vd)?.position;
        let def = self
            .vd_meta_mut(vd)
            .ok_or(dangling("vertex definition is deleted"))?;
        let crossed = def.place_by_crossing(k, geometry, pc1, pc2, crossing_sine, curve)?;
        // (#3062) and then on its three faces' common point, where it has one
        let moved = def.place_on_three_surfaces(k, geometry)? || crossed;
        if moved {
            if !self.def_index.vd_dirty && self.def_index.pv_order(pv).is_some() {
                self.def_index.vd_pending.push(vd);
            }
            let (new, vd_tol) = {
                let v = self.vd(vd)?;
                (v.position, v.tolerance(k))
            };
            let count = self.pv(Some(pv))?.vertex_defs.len() as f64;
            let p = self.pv_mut(pv)?;
            // (#16637: through `set_position`, so a vertex that absorbed definitions keeps
            // covering them)
            p.set_position(p.position + (new - old) / count);
            p.tol = max2(p.tol, vd_tol);
            self.pv_spatial_update(pv);
        }
        Ok(())
    }

    /// The vertex definition at `pv` closest to `position`
    /// (`GetClosestVertexDefinition`; the first of equally close ones).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects.
    pub fn closest_vertex_definition(
        &self,
        pv: ProtoVertexId,
        position: Point3,
    ) -> Result<Option<VertexDefId>> {
        let mut ret = None;
        let mut min_dist = BIG_DOUBLE;
        for &vd in &self.pv(Some(pv))?.vertex_defs {
            let dist = position.distance_squared(self.vd(vd)?.position);
            if dist < min_dist {
                ret = Some(vd);
                min_dist = dist;
            }
        }
        Ok(ret)
    }

    /// The B-rep `which` vertex at `pv` connected to the source of the edge
    /// definition `ed` and closest to its start (or end) (`GetFinalVertex`). Not upstream
    /// (#34101): among vertices that are the same point to rounding, the one whose
    /// definition is also on the edge's other source.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects or a missing curve; those of
    /// the `geometry` topology walks.
    pub fn proto_vertex_final_vertex(
        &self,
        k: &Kernel,
        geometry: &(impl ClassGeometry<O> + ProtoTopology<O>),
        pv: ProtoVertexId,
        which: i32,
        ed: EdgeDefId,
        at_start: bool,
    ) -> Result<Option<O>> {
        let vds = &self.pv(Some(pv))?.vertex_defs;
        if vds.is_empty() {
            return Ok(None);
        }

        let d = self.ed(ed)?;
        let brep_topo_ed = d.src_topo(which);
        let other_topo_ed = d.src_topo(3 - which);
        let ed_pos = d.end_position(k, geometry, at_start)?;

        // (vertex, distance to the edge's end, whether the definition's vertex on the other
        // B-rep is connected to the edge's other source)
        let mut candidates = Vec::new();
        for &vd in vds {
            let Some(vtx) = self.vd(vd)?.final_vertex(which) else {
                continue;
            };
            if are_connected(geometry, brep_topo_ed, Some(vtx))? {
                let dist = ed_pos.distance(geometry.vertex_point(vtx)?);
                let other_side = match self.vd(vd)?.final_vertex(3 - which) {
                    Some(other) => are_connected(geometry, other_topo_ed, Some(other))?,
                    None => false,
                };
                candidates.push((vtx, dist, other_side));
            }
        }

        let mut ret_val = None;
        let mut max_dist = BIG_DOUBLE;
        let mut ret_other_side = false;
        for &(vtx, dist, other_side) in &candidates {
            if dist < max_dist {
                max_dist = dist;
                ret_val = Some(vtx);
                ret_other_side = other_side;
            }
        }

        // Not upstream (#34101): two definitions at one proto vertex (two shells of one
        // B-rep touching there) can each put a vertex on this side's face at the same point,
        // so the nearest is decided by rounding alone. Among vertices the same point to
        // rounding (`GAP_REMEASURE_ULPS` units in the last place of the largest coordinate),
        // the edge's own end is the one whose definition's vertex on the other B-rep is on the
        // edge's other source; vertices farther apart are still chosen by distance.
        if let (Some(nearest), false) = (ret_val, ret_other_side) {
            let at = geometry.vertex_point(nearest)?;
            let size = at.x.abs().max(at.y.abs()).max(at.z.abs());
            let same_point = GAP_REMEASURE_ULPS * (next_up(size) - size);
            let mut best = BIG_DOUBLE;
            for &(vtx, dist, other_side) in &candidates {
                if other_side
                    && dist < best
                    && at.distance(geometry.vertex_point(vtx)?) <= same_point
                {
                    best = dist;
                    ret_val = Some(vtx);
                }
            }
        }
        Ok(ret_val)
    }

    /// Merges `other` into `pv` (`CombineProtoVertex`): the larger tolerance, all of
    /// `other`'s vertex definitions (re-owned, still listed at `other`), the position
    /// averaged over the definitions (`other` contributing its own position once per
    /// definition), and `other`'s proto edges re-pointed and listed at `pv`. Not upstream:
    /// the uncertainty regions of `other`'s points, and (#16637) `other`'s absorbed points,
    /// which are listed at `pv` too, the averaged position covering all of them
    /// ([`ProtoVertex::set_position`]).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects.
    pub fn combine_proto_vertex(&mut self, pv: ProtoVertexId, other: ProtoVertexId) -> Result<()> {
        // If they're the same, do nothing.
        if other == pv {
            return Ok(());
        }
        let o = self.pv(Some(other))?.clone();
        let this = self.pv_mut(pv)?;
        this.tol = max2(this.tol, o.tol);
        this.absorbed_proto_edge = this.absorbed_proto_edge || o.absorbed_proto_edge;
        this.joined_touch = this.joined_touch || o.joined_touch;
        // Not upstream (#16637): the definitions `other` combined away are this one's
        // (covered where the position is written below).
        this.absorb(&o.absorbed_points, !o.absorbed_unbounded);

        // the average of all VDs, starting with what is here already
        let mut ave_pos = (this.vertex_defs.len() as f64) * this.position;
        self.pv_spatial_update(pv);

        for &vd in &o.vertex_defs {
            self.add_vertex_definition(pv, vd)?;
            ave_pos += o.position;
        }
        let this = self.pv_mut(pv)?;
        let num_vds = this.vertex_defs.len();
        this.set_position(ave_pos / num_vds as f64);
        self.pv_spatial_update(pv);

        // Replace pOtherPV with 'this' in all of pOtherPV's ProtoEdges.
        for &pe in &o.proto_edges {
            self.pe_replace_pv(pe, other, pv)?;
        }

        self.pv_mut(pv)?
            .proto_edges
            .extend_from_slice(&o.proto_edges);

        // Not upstream: `pv` now holds `other`'s points, so it keeps their uncertainty
        // regions ([`ProtoTopologyManager::find_proto_vertex_within`]).
        if !self.pv_regions.of(other).is_empty() {
            for (of, _) in &mut self.regions {
                if *of == other {
                    *of = pv;
                }
            }
            self.pv_regions.merge_into(pv, other);
        }
        for straddle in &mut self.seam_straddles {
            if straddle.pv == other {
                straddle.pv = pv;
            }
        }
        Ok(())
    }

    // ---- SmProtoEdge members that reach the manager ---------------------------------

    /// The unique group of proto edges overlapping `pe`, directly or through other
    /// members (`GetOverlappingPEGroup`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects.
    pub fn overlapping_pe_group(&self, pe: ProtoEdgeId) -> Result<Vec<ProtoEdgeId>> {
        // start with this PE's overlapping PEs
        let mut group = self.pe(Some(pe))?.overlapping_pes.clone();
        let mut this_iter_cnt = 0usize;

        // chase Overlapping PE associations until the whole group is found
        while this_iter_cnt < group.len() {
            let last_iter_cnt = this_iter_cnt;
            this_iter_cnt = group.len();

            for ii in last_iter_cnt..this_iter_cnt {
                let member = *group.get(ii).ok_or(dangling("group index"))?;
                for &o in &self.pe(Some(member))?.overlapping_pes {
                    if !group.contains(&o) {
                        group.push(o);
                    }
                }
            }
        }
        Ok(group)
    }

    /// The position of the end of `pe` bounded by `which_pv`
    /// (`SmProtoEdge::GetEndPosition(SmProtoVertex*, SmPoint3d&)`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `which_pv` bounds neither end; those of
    /// [`ProtoTopologyManager::proto_edge_end_position`].
    pub fn proto_edge_end_position_at(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pe: ProtoEdgeId,
        which_pv: Option<ProtoVertexId>,
    ) -> Result<Point3> {
        let e = self.pe(Some(pe))?;
        if which_pv == e.start_pv {
            self.proto_edge_end_position(k, geometry, pe, true)
        } else if which_pv == e.end_pv {
            self.proto_edge_end_position(k, geometry, pe, false)
        } else {
            Err(SolidError::topology(
                OP_END,
                TopologyFailure::ProtoVertexNotAnEnd,
            ))
        }
    }

    /// The start (or end) position of `pe` (`SmProtoEdge::GetEndPosition(SmBoolean,
    /// SmPoint3d&)`): the average of its definitions' end points, or its proto
    /// vertex's position without definitions.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a missing proto vertex, definition or curve.
    pub fn proto_edge_end_position(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pe: ProtoEdgeId,
        at_start: bool,
    ) -> Result<Point3> {
        let e = self.pe(Some(pe))?;
        if e.edge_defs.is_empty() {
            let pv = if at_start { e.start_pv } else { e.end_pv };
            return Ok(self.pv(pv)?.position);
        }

        // average position of all EdgeDefs
        let mut ave_pt = Vec3::new(0.0, 0.0, 0.0);
        for &ed in &e.edge_defs {
            ave_pt += self.ed(ed)?.end_position(k, geometry, at_start)?;
        }
        Ok(ave_pt / e.edge_defs.len() as f64)
    }

    /// The average point and/or tangent of the definitions of `pe` at `param`
    /// (`SmProtoEdge::Evaluate`).
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` without definitions; those of
    /// [`EdgeDefinition::evaluate`].
    pub fn proto_edge_evaluate(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pe: ProtoEdgeId,
        param: f64,
        want_pos: bool,
        want_tan: bool,
    ) -> Result<(Option<Point3>, Option<Vec3>)> {
        let e = self.pe(Some(pe))?;
        let num_eds = e.edge_defs.len();
        if num_eds == 0 {
            return Err(SolidError::topology(
                OP_EVALUATE,
                TopologyFailure::ProtoEdgeWithoutDefinitions,
            ));
        }

        let mut sum_pts = Vec3::new(0.0, 0.0, 0.0);
        let mut sum_tans = Vec3::new(0.0, 0.0, 0.0);
        for &ed in &e.edge_defs {
            let (p, t) = self
                .ed(ed)?
                .evaluate(k, geometry, param, want_pos, want_tan)?;
            if let Some(p) = p {
                sum_pts += p;
            }
            if let Some(t) = t {
                sum_tans += t;
            }
        }

        Ok((
            want_pos.then(|| sum_pts / num_eds as f64),
            want_tan.then(|| sum_tans / num_eds as f64),
        ))
    }

    /// [`ProtoTopologyManager::proto_edge_evaluate`] at the middle of the interval
    /// (`SmProtoEdge::EvaluateMid`).
    ///
    /// # Errors
    ///
    /// Those of [`ProtoTopologyManager::proto_edge_evaluate`].
    pub fn proto_edge_evaluate_mid(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pe: ProtoEdgeId,
        want_pos: bool,
        want_tan: bool,
    ) -> Result<(Option<Point3>, Option<Vec3>)> {
        let param = self.pe(Some(pe))?.xsect_interval.mid();
        self.proto_edge_evaluate(k, geometry, pe, param, want_pos, want_tan)
    }

    /// Whether the intersection interval has the shape of a definition of `pe`
    /// (`IsSameProtoEdge`); the second value (always `false` when the first is not
    /// `true` with an identical definition) tells whether that definition also comes
    /// from the same source objects.
    ///
    /// # Errors
    ///
    /// Those of [`ProtoTopologyManager::is_same_edge_definition`].
    pub fn is_same_proto_edge(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pe: ProtoEdgeId,
        tgt_start: Option<ProtoVertexId>,
        tgt_end: Option<ProtoVertexId>,
        mid_pc1: &PointClassification<O>,
        mid_pc2: &PointClassification<O>,
        tgt_curve: Option<O>,
        tgt_domain: &Extent1d,
    ) -> Result<(bool, bool)> {
        let e = self.pe(Some(pe))?;
        let mut found_same_shape_only = false;

        // does this PE run between the Tgt PVs
        let forward = (tgt_start == e.start_pv && tgt_end == e.end_pv)
            || (tgt_start == e.end_pv && tgt_end == e.start_pv);
        if !forward {
            return Ok((false, false));
        }

        for &ed in &e.edge_defs {
            let (same, identical) = self.is_same_edge_definition(
                k, geometry, ed, tgt_start, tgt_end, mid_pc1, mid_pc2, tgt_curve, tgt_domain,
            )?;
            if same {
                if identical {
                    return Ok((true, true));
                }
                found_same_shape_only = true;
            }
        }
        Ok((found_same_shape_only, false))
    }

    /// Relates `pe` and the coincident proto face `pf` both ways, each without
    /// duplicates (`SmProtoEdge::RelateCoincidentPF`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects.
    pub fn relate_coincident_pf(&mut self, pe: ProtoEdgeId, pf: ProtoFaceId) -> Result<()> {
        let e = self.pe_mut(pe)?;
        if !e.coinc_pfs.contains(&pf) {
            e.coinc_pfs.push(pf);
        }
        let f = self
            .proto_face_mut(pf)
            .ok_or(dangling("proto face is deleted"))?;
        if !f.coinc_pes.contains(&pe) {
            f.coinc_pes.push(pe);
        }
        Ok(())
    }

    // ---- SmProtoTopologyManager -----------------------------------------------------

    /// The vertex definitions of all listed proto vertices, in list order
    /// (`GetAllVertexDefinitions`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted listed proto vertex.
    pub fn all_vertex_definitions(&self) -> Result<Vec<VertexDefId>> {
        let mut out = Vec::new();
        for &pv in &self.pvs {
            out.extend_from_slice(&self.pv(Some(pv))?.vertex_defs);
        }
        Ok(out)
    }

    /// The edge definitions of all listed proto edges, in list order
    /// (`GetAllEdgeDefinitions`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted listed proto edge.
    pub fn all_edge_definitions(&self) -> Result<Vec<EdgeDefId>> {
        let mut out = Vec::new();
        for &pe in &self.pes {
            out.extend_from_slice(&self.pe(Some(pe))?.edge_defs);
        }
        Ok(out)
    }

    /// The closest listed proto vertex containing `position`, and its distance
    /// ([`BIG_DOUBLE`] for none) (`FindProtoVertex`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted listed proto vertex.
    pub fn find_proto_vertex(&self, position: Point3) -> Result<(Option<ProtoVertexId>, f64)> {
        // Init outputs.
        let mut ret_val = None;
        let mut min_dist = BIG_DOUBLE;

        // for every ProtoVertex - find the closest one to rPosition that's within
        // max(m_dTol, GetCaptureDistance())
        let cands = self.pv_spatial.query_candidates(position);
        let ids: &[ProtoVertexId] = cands.as_deref().unwrap_or(&self.pvs);
        for &id in ids {
            let pv = self.pv(Some(id))?;
            if face_p2::proto_vertex_contains_point(self, pv, position) {
                let this_dist = face_p2::proto_vertex_distance_to(pv, position);
                if this_dist < min_dist {
                    ret_val = Some(id);
                    min_dist = this_dist;
                }
            }
        }
        Ok((ret_val, min_dist))
    }

    /// Not upstream: the closest listed proto vertex containing `position` (as
    /// [`ProtoTopologyManager::find_proto_vertex`]) that is not provably farther from it than
    /// their combined tolerance: the proto vertex's tolerance plus `tolerance`, the point's
    /// (zone tolerance), unless a [`DeclaredContact`] holds both. The capture distance only
    /// says where to look; two points farther apart than their tolerances reach are two
    /// points (docs/booleans.md, "One point or two"), and a rule that proves them one
    /// contact point declares it ([`ProtoTopologyManager::set_declared_contacts`]). The
    /// distance is taken as at least its rounded value shrunk by `γ_4` (three differences,
    /// three squares, a sum and a root), so only pairs proved apart are refused; a NaN
    /// distance is apart.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted listed proto vertex.
    pub fn find_proto_vertex_within(
        &self,
        k: &Kernel,
        position: Point3,
        tolerance: f64,
        region: Option<&DeclaredContact>,
    ) -> Result<Option<ProtoVertexId>> {
        self.find_proto_vertex_within_if(k, position, tolerance, region, |_| Ok(true))
    }

    /// The closest reachable proto vertex satisfying an additional incidence predicate.
    pub(crate) fn find_proto_vertex_within_if(
        &self,
        k: &Kernel,
        position: Point3,
        tolerance: f64,
        region: Option<&DeclaredContact>,
        compatible: impl Fn(ProtoVertexId) -> Result<bool>,
    ) -> Result<Option<ProtoVertexId>> {
        let point = DeclaredContact::of_point(position, tolerance);
        let region = region.unwrap_or(&point);
        let mut ret_val = None;
        let mut min_dist = BIG_DOUBLE;
        let cands = self.pv_spatial.query_candidates(position);
        let ids: &[ProtoVertexId] = cands.as_deref().unwrap_or(&self.pvs);
        for &id in ids {
            let pv = self.pv(Some(id))?;
            if !face_p2::proto_vertex_contains_point(self, pv, position) {
                continue;
            }
            let this_dist = face_p2::proto_vertex_distance_to(pv, position);
            let size = largest_coordinate(pv.position).max(largest_coordinate(position));
            let apart = !within_coincidence_tol(
                k,
                this_dist * (1.0 - gamma(4)),
                pv.tolerance(k),
                tolerance,
                size,
            );
            // (the proto vertex's own ball, and the regions of the points it holds)
            let own = DeclaredContact::of_point(pv.position, pv.tolerance(k));
            let one_region = || {
                region.overlaps(k, &own)
                    || self
                        .pv_regions
                        .of(id)
                        .iter()
                        .any(|(_, r)| region.overlaps(k, r))
            };
            if apart
                && !one_region()
                && !self
                    .declared_contacts
                    .iter()
                    .any(|c| c.holds(position) && c.holds(pv.position))
            {
                continue;
            }
            if this_dist < min_dist && compatible(id)? {
                ret_val = Some(id);
                min_dist = this_dist;
            }
        }
        Ok(ret_val)
    }

    /// Not upstream: combines every two listed proto vertices that one point does not
    /// tell apart (docs/booleans.md, "One point or two"). A point is taken in by the
    /// closest proto vertex its region is not proved apart from
    /// ([`ProtoTopologyManager::find_proto_vertex_within`]); a proto vertex made after it,
    /// or a second one its region also reaches, stays another proto vertex although the
    /// point may lie at either, so the two are not proved two places. After the face pairs'
    /// proto vertices are made, each noted region is compared with every other listed proto
    /// vertex within the capture distance of the region's point, as that lookup does (the
    /// proto vertex's own ball and the regions of the points it holds), and the two are
    /// combined (as `SplitIntersectingProtoEdges` combines and deletes), until no region
    /// reaches a second proto vertex. A proto edge between the two becomes a self-loop,
    /// which [`ProtoTopologyManager::resolve_proto_edge`] drops within its ends' reach or
    /// refuses.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted listed proto vertex; those of
    /// [`ProtoTopologyManager::combine_proto_vertex`] and the removal (passed on, as the
    /// combine of `SplitIntersectingProtoEdges`).
    pub fn combine_proto_vertices_not_proved_apart(&mut self, k: &Kernel) -> Result<()> {
        self.combine_proto_vertices_if(k, |_, _, _| Ok(true))
    }

    /// Coalesces reachable events whose native vertex/face incidences are compatible.
    pub(crate) fn combine_proto_vertices_with_incidence(
        &mut self,
        k: &Kernel,
        geometry: &impl super::super::p2::ProtoBrep<O>,
    ) -> Result<()> {
        self.combine_proto_vertices_if(k, |this, of, id| {
            for &def in this.pv(Some(of))?.vertex_definitions() {
                let def = this.vd(def)?;
                if this.proto_vertex_incidence_conflicts(
                    k,
                    geometry,
                    id,
                    [def.brep_point_classif(1), def.brep_point_classif(2)],
                )? {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }

    fn combine_proto_vertices_if(
        &mut self,
        k: &Kernel,
        compatible: impl Fn(&Self, ProtoVertexId, ProtoVertexId) -> Result<bool>,
    ) -> Result<()> {
        self.ensure_pv_spatial_synced();
        // sweeps over the regions until one combines nothing (each combine removes a
        // listed proto vertex, so there are at most as many as proto vertices)
        let mut combined = true;
        while combined {
            combined = false;
            let mut i = 0;
            while let Some(&(of, region)) = self.regions.get(i) {
                let other = if self.is_listed_pv(of) {
                    self.proto_vertex_not_apart_from(k, of, &region, |id| compatible(self, of, id))?
                } else {
                    None
                };
                let Some(gone) = other else {
                    i += 1;
                    continue;
                };
                // (the same region is compared again: its proto vertex now holds more)
                self.combine_proto_vertex(of, gone)?;
                self.pv_mut(gone)?.clear_vertex_definitions();
                self.remove_proto_vertex(gone)?;
                self.delete_proto_vertex_object(gone);
                // (a region whose proto vertex is gone without a combine reaches nothing)
                if !self.pv_regions.of(gone).is_empty() {
                    self.regions.retain(|(at, _)| *at != gone);
                    self.pv_regions.clear_pv(gone);
                }
                combined = true;
            }
        }
        Ok(())
    }

    /// Not upstream: the unconditional `Test #82` vertex tolerance limit on a result of
    /// these two operand B-reps (`LARGE_SMALL_SIZE_RATIO * min(tol1, tol2)`).
    #[must_use]
    pub(crate) fn wide_vertex_limit(&self) -> f64 {
        crate::geom::tol::LARGE_SMALL_SIZE_RATIO * self.min_brep_tol
    }

    /// Not upstream: `Test #82`'s ratio limit at the coarser operand's tolerance
    /// (`LARGE_SMALL_SIZE_RATIO * max(tol1, tol2)`), used when deciding whether a second
    /// crossing on the same source topology can still reuse an existing vertex definition.
    #[must_use]
    pub(crate) fn result_wide_vertex_limit(&self) -> f64 {
        crate::geom::tol::LARGE_SMALL_SIZE_RATIO * self.max_brep_tol
    }

    /// Not upstream: whether `pv` has any self-loop proto edge (`start == end == pv`),
    /// whose distinct endpoint vertex definitions `resolve_proto_edge` (`WR-579`) needs
    /// preserved so it can split the self-loop at captured definitions.
    pub(crate) fn proto_vertex_has_self_loop(&self, pv: ProtoVertexId) -> bool {
        self.proto_vertex(pv).is_some_and(|p| {
            p.proto_edges().iter().any(|&pe| {
                self.proto_edge(pe).is_some_and(|e| {
                    e.start_proto_vertex() == Some(pv) && e.end_proto_vertex() == Some(pv)
                })
            })
        })
    }

    /// Not upstream: whether two points on the same proto vertex `pv` are connected by
    /// `pv`'s noted uncertainty regions (`self.regions`) or held by one [`DeclaredContact`]
    /// (`self.declared_contacts`), so [`ProtoTopologyManager::find_proto_vertex_within`] /
    /// [`ProtoTopologyManager::combine_proto_vertices_not_proved_apart`] did not prove them
    /// apart even though their point distance exceeds `VD_TOL_FACTOR * (t1 + t2)`.
    ///
    /// # Errors
    /// The kernel's cancellation.
    pub(crate) fn points_not_proved_apart_at(
        &self,
        k: &Kernel,
        pv: ProtoVertexId,
        p1: Point3,
        t1: f64,
        p2: Point3,
        t2: f64,
    ) -> Result<bool> {
        for contact in &self.declared_contacts {
            k.check_cancelled(OP)?;
            if contact.holds(p1) && contact.holds(p2) {
                return Ok(true);
            }
        }
        let pv_regs = self.pv_regions.of(pv);
        if pv_regs.is_empty() {
            if !self.regions.is_empty() {
                k.check_cancelled(OP)?;
            }
            return Ok(false);
        }
        for _ in pv_regs {
            k.check_cancelled(OP)?;
        }
        let b1 = DeclaredContact::of_point(p1, t1);
        let b2 = DeclaredContact::of_point(p2, t2);
        let mut visited = vec![false; pv_regs.len()];
        let mut stack = Vec::new();
        for (i, (_, r)) in pv_regs.iter().enumerate() {
            k.check_cancelled(OP)?;
            if r.overlaps(k, &b1) {
                if r.overlaps(k, &b2) {
                    return Ok(true);
                }
                if let Some(slot) = visited.get_mut(i) {
                    *slot = true;
                }
                stack.push(*r);
            }
        }
        while let Some(cur) = stack.pop() {
            for (i, (_, r)) in pv_regs.iter().enumerate() {
                k.check_cancelled(OP)?;
                if visited.get(i).copied().unwrap_or(true) {
                    continue;
                }
                if cur.overlaps(k, r) {
                    if r.overlaps(k, &b2) {
                        return Ok(true);
                    }
                    if let Some(slot) = visited.get_mut(i) {
                        *slot = true;
                    }
                    stack.push(*r);
                }
            }
        }
        Ok(false)
    }

    /// Not upstream: a listed proto vertex other than `of` that `region` is not proved
    /// apart from, looked for as [`ProtoTopologyManager::find_proto_vertex_within`] does
    /// (within the capture distance of the region's point; its own ball, or a region of a
    /// point it holds).
    fn proto_vertex_not_apart_from(
        &self,
        k: &Kernel,
        of: ProtoVertexId,
        region: &DeclaredContact,
        compatible: impl Fn(ProtoVertexId) -> Result<bool>,
    ) -> Result<Option<ProtoVertexId>> {
        let centre = region.a + (region.b - region.a) * 0.5;
        let cands = self.pv_spatial.query_candidates(centre);
        let ids: &[ProtoVertexId] = cands.as_deref().unwrap_or(&self.pvs);
        for &id in ids {
            if id == of {
                continue;
            }
            let pv = self.pv(Some(id))?;
            if !face_p2::proto_vertex_contains_point(self, pv, centre) {
                continue;
            }
            let own = DeclaredContact::of_point(pv.position, pv.tolerance(k));
            if region.overlaps(k, &own)
                || self
                    .pv_regions
                    .of(id)
                    .iter()
                    .any(|(_, r)| region.overlaps(k, r))
            {
                if !compatible(id)? {
                    continue;
                }
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// The first edge definition (of the listed proto edges) whose B-rep `which`
    /// source or final edge is `target_edge` (`FindEdgeDefinitionFromEdge`).
    ///
    /// # Errors
    ///
    /// Those of [`ProtoTopologyManager::all_edge_definitions`].
    pub fn find_edge_definition_from_edge(
        &self,
        target_edge: Option<O>,
        which: i32,
    ) -> Result<Option<EdgeDefId>> {
        for ed in self.all_edge_definitions()? {
            let d = self.ed(ed)?;
            if d.src_topo(which) == target_edge {
                return Ok(Some(ed));
            }
            if d.final_edge(which) == target_edge {
                return Ok(Some(ed));
            }
        }
        Ok(None)
    }

    /// Unlists the vertex definition `vd` from its proto vertex (not deleted), and
    /// with `remove_owner_if_empty` unlists and deletes that proto vertex when it has
    /// no definitions left (`RemoveVertexDefinition`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects or no proto vertex; the
    /// removals' `SM_ERR` (passed on as the fork does, bcc6f01).
    pub fn remove_vertex_definition(
        &mut self,
        vd: VertexDefId,
        remove_owner_if_empty: bool,
    ) -> Result<()> {
        let owner = self
            .vd(vd)?
            .proto_vertex
            .ok_or(dangling("vertex definition has no proto vertex"))?;

        // status ignored upstream; passed on as the fork does (bcc6f01)
        self.pv_mut(owner)?.remove_vertex_definition(vd)?;

        if remove_owner_if_empty && self.pv(Some(owner))?.vertex_defs.is_empty() {
            self.remove_proto_vertex(owner)?;
            self.delete_proto_vertex(owner);
        }
        Ok(())
    }

    /// Unlists the first entry `pv` (`RemoveProtoVertex`; nothing is deleted).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `pv` is not listed.
    pub fn remove_proto_vertex(&mut self, pv: ProtoVertexId) -> Result<()> {
        match self.pvs.iter().position(|&x| x == pv) {
            Some(i) => {
                self.pvs.remove(i);
                if !self.def_index.vd_dirty {
                    self.def_index.clear_pv_order(pv);
                }
                if self.pv_spatial.active && !self.pv_spatial.dirty {
                    self.pv_spatial.remove(pv);
                }
                Ok(())
            }
            None => Err(SolidError::topology(OP, TopologyFailure::NotOnOwnerList)),
        }
    }

    /// Unlists the first entry `pe` and unlists it at its end proto vertices
    /// (`RemoveProtoEdge`; nothing is deleted).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `pe` is not listed; [`SolidError::InvalidInput`] for deleted
    /// objects; the end proto vertices' `SM_ERR` when `pe` is not listed there (passed
    /// on as the fork does, bcc6f01).
    pub fn remove_proto_edge(&mut self, pe: ProtoEdgeId) -> Result<()> {
        match self.pes.iter().position(|&x| x == pe) {
            Some(i) => {
                self.pes.remove(i);
                if !self.def_index.ed_dirty {
                    self.def_index.clear_pe_order(pe);
                }
            }
            None => return Err(SolidError::topology(OP, TopologyFailure::NotOnOwnerList)),
        }

        // remove End PV->PE back pointers (statuses ignored upstream; passed on as the
        // fork does, bcc6f01)
        let e = self.pe(Some(pe))?;
        let (start, end) = (e.start_pv, e.end_pv);
        if let Some(s) = start {
            self.pv_mut(s)?.remove_proto_edge(pe)?;
        }
        if let Some(e) = end {
            self.pv_mut(e)?.remove_proto_edge(pe)?;
        }
        Ok(())
    }

    /// Adds `survivor` to the coincident proto edges of every listed proto face that
    /// has `removed` there and not `survivor` yet: the faces bounded by a proto edge
    /// combined away are bounded by the one it was combined into (SolidCraft change,
    /// tangency-labs/smlib 93efd6d, in `SplitIntersectingProtoEdges`).
    pub fn hand_over_coincident_proto_edge(&mut self, survivor: ProtoEdgeId, removed: ProtoEdgeId) {
        for i in 0..self.pfs.len() {
            if let Some(&pf) = self.pfs.get(i) {
                if let Some(Some(face)) = self.pf_store.get_mut(pf.0 as usize) {
                    let list = face.coinc_proto_edges_mut();
                    if list.contains(&removed) && !list.contains(&survivor) {
                        list.push(survivor);
                    }
                }
            }
        }
    }

    /// The proto edges with a definition from the same source objects as the
    /// interval pair's midpoints that overlaps `interval1` over a segment
    /// (`CheckOverlappingProtoEdges`; upstream appends them to `rOverlappingPEs`).
    /// Only intervals on a B-rep edge are checked. `classification1` is the
    /// classification `interval1` belongs to.
    ///
    /// # Errors
    ///
    /// Those of [`are_overlapping`]; [`SolidError::InvalidInput`] for deleted
    /// objects.
    pub fn check_overlapping_proto_edges(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        classification1: &CurveClassification<O>,
        interval1: &CurveInterval<O>,
        interval2: &CurveInterval<O>,
    ) -> Result<Vec<Option<ProtoEdgeId>>> {
        let mut out = Vec::new();
        let mid1 = &interval1.mid;
        let mid2 = &interval2.mid;
        if mid1.edge_object().is_none() && mid2.edge_object().is_none() {
            return Ok(out);
        }

        let obj1 = as_topology(mid1.object());
        let obj2 = as_topology(mid2.object());
        if !self.def_index.ed_dirty {
            if let (Ok(k1), Ok(k2)) = (
                resolve_opt_entity(geometry, obj1),
                resolve_opt_entity(geometry, obj2),
            ) {
                let bucket = self.def_index.ed_by_pair.get(&(k1, k2));
                if bucket.is_none()
                    && self.def_index.ed_unresolvable.is_empty()
                    && self.def_index.ed_pending.is_empty()
                {
                    return Ok(out);
                }
                let mut by_pe: BTreeMap<u64, (ProtoEdgeId, Option<Vec<EdgeDefId>>)> =
                    BTreeMap::new();
                let mut push_if_match = |ed: EdgeDefId| {
                    let Some(d) = self.edge_def(ed) else {
                        return;
                    };
                    if d.src_topo(1) != obj1 || d.src_topo(2) != obj2 {
                        return;
                    }
                    let Some(pe) = d.proto_edge else {
                        return;
                    };
                    let Some(pe_ord) = self.def_index.pe_order(pe) else {
                        return;
                    };
                    if let (_, Some(list)) = by_pe
                        .entry(pe_ord)
                        .or_insert_with(|| (pe, Some(Vec::new())))
                    {
                        list.push(ed);
                    }
                };
                if let Some(eds) = bucket {
                    for &ed in eds {
                        push_if_match(ed);
                    }
                }
                for &ed in &self.def_index.ed_unresolvable {
                    push_if_match(ed);
                }
                for &ed in &self.def_index.ed_pending {
                    push_if_match(ed);
                }
                for ed in self.order_grouped_edge_defs(by_pe) {
                    let d = self.ed(ed)?;
                    if are_overlapping(k, geometry, classification1, interval1, d)? {
                        out.push(d.proto_edge);
                    }
                }
                return Ok(out);
            }
        }
        for ed in self.all_edge_definitions()? {
            let d = self.ed(ed)?;
            if d.src_topo(1) != obj1 || d.src_topo(2) != obj2 {
                continue;
            }
            if are_overlapping(k, geometry, classification1, interval1, d)? {
                out.push(d.proto_edge);
            }
        }
        Ok(out)
    }

    /// Makes and lists a proto face (`CreateProtoFace`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] when the store is full.
    pub fn create_proto_face(
        &mut self,
        face1: Option<O>,
        face2: Option<O>,
        coinc_pes: &[ProtoEdgeId],
    ) -> Result<ProtoFaceId> {
        let pf = self.new_proto_face(face1, face2, coinc_pes)?;
        self.add_proto_face(pf);
        Ok(pf)
    }

    /// Whether two definitions of one proto edge can be combined, and which to
    /// delete (`CanCombineEdgeDefinitions`; 0 neither, 1 the first, 2 the second):
    /// the second when both come from the same source objects; otherwise, for
    /// connected source pairs with the same curve, the one on higher-dimensional
    /// topology.
    ///
    /// # Errors
    ///
    /// Those of the `geometry` topology walks and of [`find_ed_on_degen_face`] but its statuses
    /// (those too, passed on as the fork does, bcc6f01).
    pub fn can_combine_edge_definitions(
        &self,
        k: &Kernel,
        geometry: &(impl ClassGeometry<O> + ProtoTopology<O>),
        ed1: EdgeDefId,
        ed2: EdgeDefId,
    ) -> Result<u64> {
        self.can_combine_edge_definitions_within(k, geometry, ed1, ed2, ED_TOL_FACTOR)
    }

    /// [`ProtoTopologyManager::can_combine_edge_definitions`] with the distance allowed
    /// between the two curves `factor` times the definitions' summed tolerances
    /// (upstream's [`ED_TOL_FACTOR`], or 1 for exactly placed definitions; see
    /// `proto_topology::p2`).
    ///
    /// # Errors
    ///
    /// Those of [`ProtoTopologyManager::can_combine_edge_definitions`].
    pub fn can_combine_edge_definitions_within(
        &self,
        k: &Kernel,
        geometry: &(impl ClassGeometry<O> + ProtoTopology<O>),
        ed1: EdgeDefId,
        ed2: EdgeDefId,
        factor: f64,
    ) -> Result<u64> {
        let d1 = self.ed(ed1)?;
        let d2 = self.ed(ed2)?;
        let (t11, t12, t21, t22) = (d1.src_topo1, d1.src_topo2, d2.src_topo1, d2.src_topo2);

        // If they're sitting on the same topology in both Breps, combine.
        if t11 == t21 && t12 == t22 {
            return Ok(2);
        }

        // If either pair is not connected in their Brep, can't combine.
        if !are_connected(geometry, Some(t11), Some(t21))?
            || !are_connected(geometry, Some(t12), Some(t22))?
        {
            return Ok(0);
        }

        // Check distance: if they're too far apart, we can't combine them. (Upstream
        // compares the second curve over the first definition's interval.)
        let domain1 = d1.xsect_interval;
        let tol = (d1.tolerance(k) + d2.tolerance(k)) * factor;
        let same = if factor == EXACT_TOL_FACTOR {
            // Not upstream (#15718): at the exact radius both definitions are lines
            // (`edge_combine_factor`), and the decision is a certificate over both whole
            // pieces, not upstream's one midpoint.
            exact_lines_coincide(k, geometry, d1, d2, tol)?
        } else {
            are_same_curve(
                k,
                geometry,
                d1.xsect_curve_3d,
                &domain1,
                d2.xsect_curve_3d,
                &domain1,
                tol,
            )?
        };
        if !same {
            return Ok(0);
        }

        // Check dimensionality - [vertex:0, edge:1, face:2]
        let dim11 = topo_dimension(t11);
        let dim12 = topo_dimension(t12);
        let dim21 = topo_dimension(t21);
        let dim22 = topo_dimension(t22);

        let mut can_delete = 0;
        if dim11 < dim21 && dim12 <= dim22 {
            can_delete = 2;
        }
        if dim21 < dim11 && dim22 <= dim12 {
            can_delete = 1;
        }
        if dim12 < dim22 && dim11 <= dim21 {
            can_delete = 2;
        }
        if dim22 < dim12 && dim21 <= dim11 {
            can_delete = 1;
        }

        // check for coincident edges (e.g. unstitched edges or degenerate faces)
        let is_edge = |t: O| t.class_kind() == ClassObjectKind::Edge;
        if is_edge(t11) && is_edge(t12) && is_edge(t21) && is_edge(t22) {
            if t11 != t21 && t12 == t22 {
                let n = find_ed_on_degen_face(geometry, t11, t21)?;
                if n != 0 {
                    return Ok(n);
                }
            } else if t11 == t21 && t12 != t22 {
                let n = find_ed_on_degen_face(geometry, t12, t22)?;
                if n != 0 {
                    return Ok(n);
                }
            }
        }
        Ok(can_delete)
    }

    /// Removes the proto vertex `pv` when it has no proto edges and lies on the curve
    /// of `pe` (the first definition's curve over the proto edge's interval, within
    /// twice the proto edge's tolerance) (`RemoveCoincidentNoEdgeProtoVertex`; the
    /// proto vertex is unlisted, not deleted). When the point solve fails or finds
    /// nothing the answer is `false`, nothing removed (WR-73: upstream returns
    /// `SM_SUCCESS` from its `SmBoolean` function there, which reads as `true`). A proto
    /// vertex that has proto edges is `false` without its point solve (not upstream: no
    /// outcome of the solve gives another answer).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for deleted objects or a missing curve;
    /// [`SolidError::Unported`] and [`SolidError::Cancelled`] from the point solve, where it
    /// runs (it runs for every proto vertex under an already-fired cancel token).
    pub fn remove_coincident_no_edge_proto_vertex(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        pe: ProtoEdgeId,
        pv: ProtoVertexId,
    ) -> Result<bool> {
        let e = self.pe(Some(pe))?;

        // no work - ProtoEdge is already terminated by ProtoVertex.
        if e.start_pv == Some(pv) || e.end_pv == Some(pv) {
            return Ok(false);
        }

        // no work - ProtoEdge does not have any EdgeDefinitions
        let Some(&first_ed) = e.edge_defs.first() else {
            return Ok(false);
        };

        let p = self.pv(Some(pv))?;
        let vertex_pos = p.position;
        let edge_zone_tol = e.tolerance(k);
        let xsect_tol = xsect_tol3d(k, edge_zone_tol + edge_zone_tol);

        let crv_handle = self.ed(first_ed)?.xsect_curve_3d;
        let crv = curve_of(geometry, crv_handle)?;
        let crv_ivl = e.xsect_interval;

        // (not upstream) a proto vertex with proto edges is never removed, and a miss is
        // FALSE as well (WR-73): the answer is FALSE whatever the point solve finds, so it
        // is not run. A boolean of N tools in one call ran 4 N^2 - 2 N of these solves for
        // nothing.
        //
        // Under an already-fired cancel token the solve runs as it did (it is where this
        // test notices the cancel, when it builds a curve's cache; a line's or a circle's
        // solve does not), so from the same caches the call returns what it returned. A
        // skipped solve leaves its curve's cache cold, which a later cancelled call can
        // show as another label or outcome; the boolean asks the token again after this
        // step.
        if !p.proto_edges.is_empty() && k.check_cancelled(OP_REMOVE_COINCIDENT).is_ok() {
            return Ok(false);
        }

        // XSect ProtoEdgeCurve/ProtoVertexPosition
        let opts = GlobalPointSolveOptions {
            handle: Some(CurveHandle(crv.natural_interval())),
            ..GlobalPointSolveOptions::default()
        };
        k.work_counters.add_proto_vertex_point_solve();
        let sols = ignored(crv.global_point_solve(
            k,
            &crv_ivl,
            SolverOperation::Intersect,
            vertex_pos,
            xsect_tol,
            SolutionRequested::All,
            &opts,
        ))?;
        // upstream returns SM_SUCCESS here, which reads as TRUE (the proto vertex is
        // not removed): WR-73; the port answers FALSE
        // (tangency-labs/solidcore#848)
        let Some(sols) = sols else {
            return Ok(false);
        };
        if sols.is_empty() {
            return Ok(false);
        }

        // When the ProtoVertex is Edgeless and XSects a ProtoEdge - remove it
        if p.proto_edges.is_empty() {
            let removed = self.remove_proto_vertex(pv);
            // fork bcc6f01: a vertex it could not remove was not removed
            if removed.is_err() {
                return Ok(false);
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// The proto vertex to combine at a proto edge split (`sm_WhichPVToCombine`):
    /// `split_pv` when the edge was split, else the end proto vertex containing the
    /// edge's point at `split_param`, if any.
    ///
    /// # Errors
    ///
    /// Without `split_pv`: [`SolidError::InvalidInput`] for a deleted proto edge or a
    /// proto edge without start or end proto vertex (upstream dereferences them), and
    /// those of [`ProtoTopologyManager::proto_edge_evaluate`] upstream does not ignore
    /// ([`SolidError::Unported`], [`SolidError::InvalidInput`]).
    pub fn which_pv_to_combine(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        orig_pe: ProtoEdgeId,
        split_param: f64,
        split_pv: Option<ProtoVertexId>,
    ) -> Result<Option<ProtoVertexId>> {
        if split_pv.is_some() {
            return Ok(split_pv);
        }

        // locals
        let e = self.pe(Some(orig_pe))?;
        let start_pv = e.start_pv;
        let end_pv = e.end_pv;

        // Eval PE at SplitParam (status ignored: the point stays `SmPoint3d()`)
        let split_pt =
            match self.proto_edge_evaluate(k, geometry, orig_pe, split_param, true, false) {
                Ok((Some(p), _)) => p,
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }
                    | SolidError::InvalidInput { .. }
                    | SolidError::PortInvariant { .. }),
                ) => return Err(e),
                // fork bcc6f01: no value, no evidence
                Err(_) => return Ok(None),
                Ok((None, _)) => Vec3::UNDEF,
            };

        // return matching End PV or NULL for none
        if face_p2::proto_vertex_contains_point(self, self.pv(start_pv)?, split_pt) {
            Ok(start_pv)
        } else if face_p2::proto_vertex_contains_point(self, self.pv(end_pv)?, split_pt) {
            Ok(end_pv)
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct H(usize, ClassObjectKind);

    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            self.1
        }
    }

    fn manager(k: &Kernel) -> ProtoTopologyManager<H> {
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        ProtoTopologyManager::new(k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap()
    }

    /// Unlisting what is not listed is an `SM_ERR` that says so.
    #[test]
    fn unlisting_a_missing_entry_is_a_typed_failure() {
        let k = Kernel::default();
        let mut m = manager(&k);
        let pv = m.new_proto_vertex(Point3::ZERO, 1e-5).unwrap();
        let e = m
            .proto_vertex_mut(pv)
            .unwrap()
            .remove_vertex_definition(VertexDefId::from_index(7))
            .unwrap_err();
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.topology_failure(), Some(&TopologyFailure::NotOnOwnerList));
        let e = m
            .remove_proto_vertex(ProtoVertexId::from_index(99))
            .unwrap_err();
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.topology_failure(), Some(&TopologyFailure::NotOnOwnerList));
    }

    /// An entry the caller names that is not on the list, or a proto vertex that is
    /// neither end of the proto edge, is the caller's argument: class `invalid_input`,
    /// with the status upstream reports (`SM_ERR`).
    #[test]
    fn a_list_entry_or_end_the_caller_names_wrongly_is_invalid_input() {
        use crate::error::{ErrorKind, SM_ERR};
        let k = Kernel::default();
        let mut m = manager(&k);
        let pv = m.new_proto_vertex(Point3::ZERO, 1e-5).unwrap();
        let other = m.new_proto_vertex(Point3::X, 1e-5).unwrap();
        let pe = m
            .new_proto_edge(&k, Some(pv), None, Extent1d::from_raw(0.0, 1.0))
            .unwrap();
        let unlisted = TopologyFailure::NotOnOwnerList;
        let errors = [
            (
                m.proto_vertex_mut(pv)
                    .unwrap()
                    .remove_vertex_definition(VertexDefId::from_index(7))
                    .unwrap_err(),
                unlisted,
            ),
            (
                m.proto_vertex_mut(pv)
                    .unwrap()
                    .remove_proto_edge(ProtoEdgeId::from_index(7))
                    .unwrap_err(),
                unlisted,
            ),
            (
                m.proto_edge_mut(pe)
                    .unwrap()
                    .remove_edge_definition(EdgeDefId::from_index(7))
                    .unwrap_err(),
                unlisted,
            ),
            (
                m.proto_edge_mut(pe)
                    .unwrap()
                    .remove_proto_vertex(Some(other))
                    .unwrap_err(),
                TopologyFailure::ProtoVertexNotAnEnd,
            ),
            (
                m.remove_proto_vertex(ProtoVertexId::from_index(99))
                    .unwrap_err(),
                unlisted,
            ),
            (
                m.remove_proto_edge(ProtoEdgeId::from_index(99))
                    .unwrap_err(),
                unlisted,
            ),
        ];
        for (e, cause) in errors {
            assert_eq!(e.topology_failure(), Some(&cause), "{e}");
            assert_eq!(e.kind(), ErrorKind::InvalidInput, "{e}");
            assert_eq!(e.upstream_status(), Some(SM_ERR), "{e}");
            assert!(!e.is_defect(), "{e}");
        }
    }

    #[test]
    fn deleting_a_closed_proto_edge_unlinks_both_incident_entries() {
        let k = Kernel::default();
        let mut m = manager(&k);
        let vertex = m.new_proto_vertex(Point3::ZERO, 1e-5).unwrap();
        let interval = Extent1d::from_raw(0.0, 1.0);
        let gone = m
            .new_proto_edge(&k, Some(vertex), Some(vertex), interval)
            .unwrap();
        let kept = m.new_proto_edge(&k, Some(vertex), None, interval).unwrap();
        let incident = m.proto_vertex_mut(vertex).unwrap();
        incident.add_proto_edge(gone);
        incident.add_proto_edge(kept);
        incident.add_proto_edge(gone);

        assert!(m.delete_proto_edge_object(gone).is_empty());
        assert!(m.proto_edge(gone).is_none());
        assert_eq!(m.proto_vertex(vertex).unwrap().proto_edges(), &[kept]);
        assert!(m.proto_edge(kept).is_some());
        // Repeated cleanup cannot disturb the remaining live edge.
        assert!(m.delete_proto_edge_object(gone).is_empty());
        assert_eq!(m.proto_vertex(vertex).unwrap().proto_edges(), &[kept]);
        m.delete_proto_vertex_object(vertex);
        assert_eq!(m.proto_edge(kept).unwrap().start_proto_vertex(), None);
    }

    #[test]
    fn deleting_a_proto_edge_after_vertex_combination_unlinks_every_entry() {
        let k = Kernel::default();
        let mut m = manager(&k);
        let start = m.new_proto_vertex(Point3::ZERO, 1e-5).unwrap();
        let end = m.new_proto_vertex(Point3::X, 1e-5).unwrap();
        let gone = m
            .new_proto_edge(&k, Some(start), Some(end), Extent1d::from_raw(0.0, 1.0))
            .unwrap();
        m.proto_vertex_mut(start).unwrap().add_proto_edge(gone);
        m.proto_vertex_mut(end).unwrap().add_proto_edge(gone);
        m.combine_proto_vertex(start, end).unwrap();
        assert_eq!(m.proto_vertex(start).unwrap().proto_edges(), &[gone, gone]);

        m.delete_proto_edge_object(gone);
        assert!(m.proto_vertex(start).unwrap().proto_edges().is_empty());
    }

    /// Two segments crossing at an angle of 1e-9 (their determinant rounds to zero, and the
    /// closest pair the clamped solve finds is 1e-9 apart) are not proved apart, however
    /// small the radii. Regions are one place by the coincidence rule
    /// (`within_coincidence_tol`): within the larger radius, never under the contact
    /// tolerance (the system zone tolerance, 1e-5 here), and the rounding of the copies
    /// past it (`γ_32` of the coordinates' size, 1.5: 5.3e-15). Parallel segments 1.5e-5
    /// apart with radii of 1e-5 are proved apart (upstream's intersection tolerance, the
    /// radii's sum of 2e-5, took them for one); 0.9e-5 apart they are one. A radius of
    /// 3e-5 takes in a segment 2.5e-5 off whatever the other's; radii of 1e-7 still reach
    /// the contact tolerance (0.9e-5 apart: one; 1.1e-5: two). A NaN is apart.
    #[test]
    fn near_parallel_crossing_regions_are_not_proved_apart() {
        let k = Kernel::default();
        let seg = |a: Point3, b: Point3, radius: f64| DeclaredContact { a, b, radius };
        let one = seg(
            Point3::new(-1.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            1e-12,
        );
        let other = seg(
            Point3::new(-0.5, -1e-9, 0.0),
            Point3::new(1.5, 1e-9, 0.0),
            1e-12,
        );
        assert!(one.overlaps(&k, &other));
        assert!(other.overlaps(&k, &one));
        let at = |off: f64, radius: f64| {
            seg(
                Point3::new(-0.5, off, 0.0),
                Point3::new(1.5, off, 0.0),
                radius,
            )
        };
        let one = at(0.0, 1e-5);
        for (off, radius, overlaps) in [
            (1.5e-5, 1e-5, false),
            (0.9e-5, 1e-5, true),
            (2.5e-5, 3e-5, true),
            (3.1e-5, 3e-5, false),
        ] {
            let parallel = at(off, radius);
            assert_eq!(one.overlaps(&k, &parallel), overlaps, "{off:e} {radius:e}");
            assert_eq!(parallel.overlaps(&k, &one), overlaps, "{off:e} {radius:e}");
        }
        let small = at(0.0, 1e-7);
        assert!(small.overlaps(&k, &at(0.9e-5, 1e-7)));
        assert!(!small.overlaps(&k, &at(1.1e-5, 1e-7)));
        let ball = DeclaredContact::of_point(Point3::new(0.3, 1.5e-5, 0.0), 1e-5);
        assert!(!one.overlaps(&k, &ball));
        assert!(DeclaredContact::of_point(Point3::new(0.3, 0.9e-5, 0.0), 1e-5).overlaps(&k, &one));
        let nan = DeclaredContact::of_point(Point3::new(f64::NAN, 0.0, 0.0), 1.0);
        assert!(!one.overlaps(&k, &nan));
    }

    /// Two points are one proto vertex within the larger of their tolerances (the coincidence
    /// rule), not their sum: with tolerances of 1e-5 (the contact tolerance too), a point
    /// 1.5e-5 from a proto vertex is past both balls, so it is two points (the sum, 2e-5,
    /// made them one); 0.9e-5 away it is one. A proto vertex with a tolerance of 2e-5 takes a
    /// point of tolerance 1e-5 1.5e-5 away (within its own ball); 2.1e-5 away it does not.
    #[test]
    fn two_points_are_one_proto_vertex_within_the_larger_tolerance() {
        let k = Kernel::default();
        let mut m = manager(&k);
        let tol = 1e-5;
        let pv = m.new_proto_vertex(Point3::new(1.0, 2.0, 3.0), tol).unwrap();
        m.add_proto_vertex(pv);
        let at = |x: f64| Point3::new(1.0 + x, 2.0, 3.0);
        assert_eq!(
            m.find_proto_vertex_within(&k, at(1.5e-5), tol, None)
                .unwrap(),
            None
        );
        assert_eq!(
            m.find_proto_vertex_within(&k, at(0.9e-5), tol, None)
                .unwrap(),
            Some(pv)
        );
        m.proto_vertex_mut(pv).unwrap().set_raw_tolerance(2e-5);
        assert_eq!(
            m.find_proto_vertex_within(&k, at(1.5e-5), tol, None)
                .unwrap(),
            Some(pv)
        );
        assert_eq!(
            m.find_proto_vertex_within(&k, at(2.1e-5), tol, None)
                .unwrap(),
            None
        );
    }

    /// A proto vertex combined into another hands over the uncertainty regions of its
    /// points: a point that only the combined-away proto vertex's region reached is found
    /// at the survivor after the combine, as before it.
    #[test]
    fn a_combined_proto_vertex_keeps_the_regions_of_its_points() {
        let k = Kernel::default();
        let mut m = manager(&k);
        let tol = 1e-6;
        let kept = m.new_proto_vertex(Point3::ZERO, tol).unwrap();
        let gone = m
            .new_proto_vertex(Point3::new(1e-4, 0.0, 0.0), tol)
            .unwrap();
        m.add_proto_vertex(kept);
        m.add_proto_vertex(gone);
        // a crossing at `gone` known only to 4e-4 along x
        m.note_region(
            gone,
            DeclaredContact::of_crossing(
                Point3::new(1e-4, 0.0, 0.0),
                tol,
                Vec3::X,
                Some((4e-4, 0.0)),
                1e-3,
            ),
        );
        let query = Point3::new(4.5e-4, 0.0, 0.0);
        assert_eq!(
            m.find_proto_vertex_within(&k, query, tol, None).unwrap(),
            Some(gone)
        );
        m.combine_proto_vertex(kept, gone).unwrap();
        m.remove_proto_vertex(gone).unwrap();
        m.delete_proto_vertex_object(gone);
        // (no vertex definitions to average: the survivor keeps its own position)
        m.proto_vertex_mut(kept).unwrap().set_position(Point3::ZERO);
        assert_eq!(
            m.find_proto_vertex_within(&k, query, tol, None).unwrap(),
            Some(kept)
        );
        // a point the region does not reach stays apart
        let off = Point3::new(4.5e-4, 1e-4, 0.0);
        assert_eq!(
            m.find_proto_vertex_within(&k, off, tol, None).unwrap(),
            None
        );
    }

    #[test]
    fn a_forgotten_proto_edge_leaves_every_face_and_overlap_list() {
        // 93efd6d (#369): SplitIntersectingProtoEdges deleted a combined-away proto
        // edge that proto faces and other proto edges still listed
        let k = Kernel::default();
        let mut m = manager(&k);
        let ivl = Extent1d::from_raw(0.0, 1.0);
        let [kept, gone, other] = [(); 3].map(|()| m.new_proto_edge(&k, None, None, ivl).unwrap());
        for pe in [kept, gone, other] {
            m.add_proto_edge(pe);
        }
        let f1 = m.new_proto_face(None, None, &[gone, other, gone]).unwrap();
        let f2 = m.new_proto_face(None, None, &[kept, gone]).unwrap();
        m.add_proto_face(f1);
        m.add_proto_face(f2);
        m.proto_edge_mut(other).unwrap().add_overlapping_pe(gone);
        m.proto_edge_mut(kept).unwrap().add_overlapping_pe(gone);
        m.proto_edge_mut(kept).unwrap().add_overlapping_pe(other);
        let coinc = |m: &ProtoTopologyManager<H>, pf| {
            m.proto_face(pf).unwrap().coinc_proto_edges().to_vec()
        };

        // the faces gone bounded are bounded by kept, once
        m.hand_over_coincident_proto_edge(kept, gone);
        assert_eq!(coinc(&m, f1), vec![gone, other, gone, kept]);
        assert_eq!(coinc(&m, f2), vec![kept, gone]);
        // unlisting alone keeps upstream's lists
        m.remove_proto_edge(gone).unwrap();
        assert_eq!(coinc(&m, f2), vec![kept, gone]);
        assert_eq!(m.proto_edges(), &[kept, other]);
        // the library's delete drops every reference first
        m.forget_proto_edge(gone);
        let _ = m.delete_proto_edge_object(gone);
        assert_eq!(coinc(&m, f1), vec![other, kept]);
        assert_eq!(coinc(&m, f2), vec![kept]);
        assert!(m.proto_edge(other).unwrap().overlapping_pes().is_empty());
        assert_eq!(m.proto_edge(kept).unwrap().overlapping_pes(), &[other]);
    }

    /// A cylinder of radius 5.25 touching the plane z = 0 along the x axis (a web running into
    /// its bend): 1.7e-6 off that line, still within a tolerance of 2.2e-4, the normals differ
    /// by 1.7e-6 / 5.25 = 3.2e-7, under the 2.2e-4 / 5.25 = 4.2e-5 a point that close can see:
    /// tangent. Two planes at right angles, and the cylinder cut by a plane through its axis's
    /// height, cross.
    #[test]
    fn a_crossing_of_a_flat_and_the_round_it_runs_into_is_not_a_crease() {
        use crate::surface::implicit::Implicit;
        let r = 5.25;
        let flat = Implicit::Plane {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let round = Implicit::Cone {
            origin: Point3::new(0.0, 0.0, r),
            axis: Vec3::new(1.0, 0.0, 0.0),
            radius: r,
            tan_angle: 0.0,
        };
        let near = Point3::new(10.0, 1.7e-6, 0.0);
        assert_eq!(
            implicits_tangent_within(&flat, &round, near, 2.2e-4),
            Some(true)
        );
        let side = Implicit::Plane {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(1.0, 0.0, 0.0),
        };
        assert_eq!(
            implicits_tangent_within(&flat, &side, Point3::new(0.0, 3.0, 0.0), 2.2e-4),
            Some(false)
        );
        let across = Implicit::Plane {
            origin: Point3::new(0.0, 0.0, r),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        assert_eq!(
            implicits_tangent_within(&across, &round, Point3::new(10.0, r, r), 2.2e-4),
            Some(false)
        );
        let torus = Implicit::Torus {
            centre: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            major: 10.0,
            minor: 1.0,
        };
        assert_eq!(implicits_tangent_within(&flat, &torus, near, 2.2e-4), None);
    }

    #[test]
    fn absorbed_reach_handles_empty_unbounded_nonfinite_and_finite_points() {
        let k = Kernel::default();
        let mut m = manager(&k);
        let o = Point3::new(0.0, 0.0, 0.0);
        let pv = m.new_proto_vertex(o, 1e-5).unwrap();
        m.add_proto_vertex(pv);

        assert_eq!(m.proto_vertex(pv).unwrap().absorbed_reach(o), 0.0);

        m.proto_vertex_mut(pv)
            .unwrap()
            .absorb(&[Point3::new(7e-5, 0.0, 0.0)], true);
        assert!((m.proto_vertex(pv).unwrap().absorbed_reach(o) - 7e-5).abs() < 1e-18);

        let pv_unbounded = m.new_proto_vertex(o, 1e-5).unwrap();
        m.add_proto_vertex(pv_unbounded);
        m.proto_vertex_mut(pv_unbounded)
            .unwrap()
            .absorb(&[Point3::new(7e-5, 0.0, 0.0)], false);
        assert_eq!(m.proto_vertex(pv_unbounded).unwrap().absorbed_reach(o), 0.0);

        let pv_nan = m.new_proto_vertex(o, 1e-5).unwrap();
        m.add_proto_vertex(pv_nan);
        m.proto_vertex_mut(pv_nan)
            .unwrap()
            .absorb(&[Point3::new(f64::NAN, 0.0, 0.0)], true);
        assert_eq!(m.proto_vertex(pv_nan).unwrap().absorbed_reach(o), 0.0);
    }

    #[test]
    fn def_index_preserves_order_mutations_partial_eq_and_dangling_errors() {
        use crate::curve::line::Line;
        use crate::topology::FaceId;

        struct TestGeom {
            brep: Brep,
            curve: Curve,
        }
        impl ClassGeometry<H> for TestGeom {
            fn curve(&self, o: H) -> Option<&Curve> {
                (o.1 == ClassObjectKind::Curve).then_some(&self.curve)
            }
            fn surface(&self, _: H) -> Option<&Surface> {
                None
            }
            fn volume(&self, _: H) -> Option<&crate::surface::volume::Volume> {
                None
            }
            fn point(&self, _: H) -> Option<Point3> {
                None
            }
            fn topology_entity(&self, o: H) -> Option<(&Brep, EntityRef)> {
                let entity = match o.1 {
                    ClassObjectKind::Edge => {
                        EntityRef::Edge(EdgeId::from_index(u32::try_from(o.0).ok()?))
                    }
                    ClassObjectKind::Face => {
                        EntityRef::Face(FaceId::from_index(u32::try_from(o.0).ok()?))
                    }
                    ClassObjectKind::Vertex => {
                        EntityRef::Vertex(VertexId::from_index(u32::try_from(o.0).ok()?))
                    }
                    _ => return None,
                };
                Some((&self.brep, entity))
            }
        }

        let k = Kernel::default();
        let line = Line::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0), 3);
        let geom = TestGeom {
            brep: Brep::new(),
            curve: Curve::from(line),
        };
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let c_h = H(0, ClassObjectKind::Curve);
        let e1 = H(1, ClassObjectKind::Edge);
        let e2 = H(2, ClassObjectKind::Edge);
        let f1 = H(10, ClassObjectKind::Face);
        let f2 = H(11, ClassObjectKind::Face);

        let mut m = manager(&k);
        let pv0 = m
            .new_proto_vertex(Point3::new(0.0, 0.0, 0.0), 1e-5)
            .unwrap();
        let pv1 = m
            .new_proto_vertex(Point3::new(10.0, 0.0, 0.0), 1e-5)
            .unwrap();
        m.add_proto_vertex(pv0);
        m.add_proto_vertex(pv1);

        // no proto edge ends at it: `edge_defs_for_update_edges` then reads the sides' index alone
        let lone = m
            .new_proto_vertex(Point3::new(0.0, 10.0, 0.0), 1e-5)
            .unwrap();
        m.add_proto_vertex(lone);

        let pe0 = m.new_proto_edge(&k, Some(pv0), Some(pv1), ivl).unwrap();
        let pe1 = m.new_proto_edge(&k, Some(pv0), Some(pv1), ivl).unwrap();
        m.add_proto_edge(pe0);
        m.add_proto_edge(pe1);

        // Attach ed1 to pe1 first, then ed0 to earlier pe0 -> index must still return [ed0, ed1].
        let ed1 = m
            .insert_edge_definition(EdgeDefinition::new(
                Some(c_h),
                ivl,
                e1,
                f1,
                1e-5,
                None,
                None,
                None,
            ))
            .unwrap();
        m.pe_attach_edge_def(pe1, ed1).unwrap();
        let ed0 = m
            .insert_edge_definition(EdgeDefinition::new(
                Some(c_h),
                ivl,
                e1,
                f1,
                1e-5,
                None,
                None,
                None,
            ))
            .unwrap();
        m.pe_attach_edge_def(pe0, ed0).unwrap();

        let unsynced = m.clone();
        assert_eq!(
            m.edge_defs_for_update_edges(&geom, 1, e1, Some(lone))
                .unwrap(),
            vec![ed0, ed1]
        );
        assert_eq!(
            m.edge_defs_for_update_edges(&geom, 2, f1, Some(lone))
                .unwrap(),
            vec![ed0, ed1]
        );
        assert_eq!(
            m.edge_defs_for_update_edges(&geom, 2, f2, Some(lone))
                .unwrap(),
            Vec::<EdgeDefId>::new()
        );
        // Cache sync must not affect logical PartialEq.
        assert_eq!(m, unsynced);

        // Move ed0 from f1 to f2 and compact old bucket.
        m.set_edge_def_src_topo(ed0, 2, PointClassType::Face, f2, &geom)
            .unwrap();
        m.compact_ed_side_bucket(2, f1, &geom);
        assert_eq!(
            m.edge_defs_for_update_edges(&geom, 2, f1, Some(lone))
                .unwrap(),
            vec![ed1]
        );
        assert_eq!(
            m.edge_defs_for_update_edges(&geom, 2, f2, Some(lone))
                .unwrap(),
            vec![ed0]
        );

        // VertexDef indexing & src_topo move.
        let mut pc1 = PointClassification::new(1e-5);
        pc1.set_class_object(PointClassType::Face, Some(f1));
        let mut pc2 = PointClassification::new(1e-5);
        pc2.set_class_object(PointClassType::Edge, Some(e2));
        let vd0 = m
            .insert_vertex_definition(
                VertexDefinition::new(&k, &geom, &pc1, &pc2, Point3::ZERO, 1e-5, 0.0, None)
                    .unwrap(),
            )
            .unwrap();
        m.add_vertex_definition(pv0, vd0).unwrap();
        assert_eq!(m.vertex_defs_on_src_topo(&geom, 1, f1).unwrap(), vec![vd0]);
        m.set_vertex_def_src_topo(vd0, 1, PointClassType::Face, Some(f2), &geom)
            .unwrap();
        m.compact_vd_side_bucket(1, f1, &geom);
        assert!(m.vertex_defs_on_src_topo(&geom, 1, f1).unwrap().is_empty());
        assert_eq!(m.vertex_defs_on_src_topo(&geom, 1, f2).unwrap(), vec![vd0]);

        // Raw `edge_def_mut` marks dirty; rebuild recovers exact updated state.
        m.edge_def_mut(ed1)
            .unwrap()
            .set_src_topo(1, PointClassType::Edge, e2);
        assert_eq!(
            m.edge_defs_for_update_edges(&geom, 1, e1, Some(lone))
                .unwrap(),
            vec![ed0]
        );
        assert_eq!(
            m.edge_defs_for_update_edges(&geom, 1, e2, Some(lone))
                .unwrap(),
            vec![ed1]
        );

        // Deleting a still-listed proto edge preserves dangling-PE InvalidInput error.
        let _ = m.delete_proto_edge_object(pe1);
        assert!(m
            .edge_defs_for_update_edges(&geom, 1, e1, Some(lone))
            .is_err());
    }

    #[test]
    fn pv_spatial_index_handles_nan_wide_ties_mutations_and_dangling_errors() {
        let k = Kernel::default();
        let mut m = manager(&k);
        m.set_capture_distance(0.01);

        // Add enough spaced PVs to cross PV_SPATIAL_THRESHOLD and activate the 3D grid.
        let mut pvs = Vec::new();
        for i in 0..32usize {
            let pv = m
                .new_proto_vertex(Point3::new(i as f64 * 10.0, 0.0, 0.0), 1e-5)
                .unwrap();
            m.add_proto_vertex(pv);
            pvs.push(pv);
        }
        assert!(m.pv_spatial.active && !m.pv_spatial.dirty);

        // Two equidistant PVs around x = 500.0: earlier in `self.pvs` must win tie-breaking.
        let tie_a = m
            .new_proto_vertex(Point3::new(500.0 - 0.004, 0.0, 0.0), 1e-5)
            .unwrap();
        let tie_b = m
            .new_proto_vertex(Point3::new(500.0 + 0.004, 0.0, 0.0), 1e-5)
            .unwrap();
        m.add_proto_vertex(tie_a);
        m.add_proto_vertex(tie_b);
        let (found, _) = m.find_proto_vertex(Point3::new(500.0, 0.0, 0.0)).unwrap();
        assert_eq!(found, Some(tie_a));

        // Wide PV (`raw_tol > capture_distance`) at x = 800.0 must be found from x = 800.5.
        let wide_pv = m
            .new_proto_vertex(Point3::new(800.0, 0.0, 0.0), 1.0)
            .unwrap();
        m.add_proto_vertex(wide_pv);
        assert_eq!(
            m.find_proto_vertex(Point3::new(800.5, 0.0, 0.0)).unwrap().0,
            Some(wide_pv)
        );

        // NaN raw tolerance PV: `max2(NaN, capture_distance) == capture_distance`, and it is
        // placed in `wide` so queries within `capture_distance` still find it safely.
        let nan_tol_pv = m
            .new_proto_vertex(Point3::new(900.0, 0.0, 0.0), f64::NAN)
            .unwrap();
        m.add_proto_vertex(nan_tol_pv);
        assert_eq!(
            m.find_proto_vertex(Point3::new(900.005, 0.0, 0.0))
                .unwrap()
                .0,
            Some(nan_tol_pv)
        );
        assert_eq!(
            m.find_proto_vertex(Point3::new(900.05, 0.0, 0.0))
                .unwrap()
                .0,
            None
        );

        // Infinite raw tolerance PV goes in `wide` and matches from arbitrarily far away.
        let inf_tol_pv = m
            .new_proto_vertex(Point3::new(950.0, 0.0, 0.0), f64::INFINITY)
            .unwrap();
        m.add_proto_vertex(inf_tol_pv);
        assert_eq!(
            m.find_proto_vertex(Point3::new(950.5, 0.0, 0.0)).unwrap().0,
            Some(inf_tol_pv)
        );
        // Remove `inf_tol_pv` so later distance-bounded checks are unaffected.
        m.remove_proto_vertex(inf_tol_pv).unwrap();

        // NaN query point falls back cleanly without panicking.
        let nan_q = m
            .find_proto_vertex(Point3::new(f64::NAN, 0.0, 0.0))
            .unwrap();
        assert_eq!(nan_q.0, None);

        // Huge coordinate PV (> 1e12 * cell) goes to `wide` and still matches.
        let huge_pv = m
            .new_proto_vertex(Point3::new(1e15, 0.0, 0.0), 1e-5)
            .unwrap();
        m.add_proto_vertex(huge_pv);
        assert_eq!(
            m.find_proto_vertex(Point3::new(1e15, 0.0, 0.0)).unwrap().0,
            Some(huge_pv)
        );

        // `set_capture_distance` rebuilds grid for the new radius.
        m.set_capture_distance(0.2);
        assert_eq!(
            m.find_proto_vertex(Point3::new(10.15, 0.0, 0.0)).unwrap().0,
            Some(pvs[1])
        );

        // `proto_vertex_mut` dirties the grid and preserves exact results; `PartialEq` ignores cache.
        let before_mut = m.clone();
        m.proto_vertex_mut(pvs[2])
            .unwrap()
            .set_position(Point3::new(777.0, 0.0, 0.0));
        assert!(m.pv_spatial.dirty);
        assert_eq!(
            m.find_proto_vertex(Point3::new(777.05, 0.0, 0.0))
                .unwrap()
                .0,
            Some(pvs[2])
        );
        m.ensure_pv_spatial_synced();
        assert!(!m.pv_spatial.dirty);
        assert_eq!(
            m.find_proto_vertex(Point3::new(777.05, 0.0, 0.0))
                .unwrap()
                .0,
            Some(pvs[2])
        );
        assert_ne!(m, before_mut);
        // Remove the NaN-tol PV before checking `PartialEq` (IEEE `NaN != NaN` on `pv_store`).
        m.remove_proto_vertex(nan_tol_pv).unwrap();
        m.delete_proto_vertex_object(nan_tol_pv);
        let mut same = m.clone();
        same.pv_spatial.mark_dirty();
        assert_eq!(m, same);

        // Deleting a still-listed PV preserves `find_proto_vertex` dangling-PV error.
        m.delete_proto_vertex_object(pvs[0]);
        assert!(m.find_proto_vertex(Point3::new(500.0, 0.0, 0.0)).is_err());
    }

    #[test]
    fn pv_regions_preserve_chronological_region_seq_order_across_combines() {
        let k = Kernel::default();
        let mut m = manager(&k);
        let a = m
            .new_proto_vertex(Point3::new(0.0, 0.0, 0.0), 1e-5)
            .unwrap();
        let b = m
            .new_proto_vertex(Point3::new(0.0, 0.0, 0.0), 1e-5)
            .unwrap();
        let c = m
            .new_proto_vertex(Point3::new(0.0, 0.0, 0.0), 1e-5)
            .unwrap();
        for pv in [a, b, c] {
            m.add_proto_vertex(pv);
        }
        let r0 = DeclaredContact::of_point(Point3::new(0.0, 0.0, 0.0), 0.1);
        let r1 = DeclaredContact::of_point(Point3::new(0.08, 0.0, 0.0), 0.1);
        let r2 = DeclaredContact::of_point(Point3::new(0.16, 0.0, 0.0), 0.1);
        let r3 = DeclaredContact::of_point(Point3::new(0.24, 0.0, 0.0), 0.1);
        // Interleave region insertion across a, b, c, a.
        m.note_region(a, r0);
        m.note_region(b, r1);
        m.note_region(c, r2);
        m.note_region(a, r3);

        m.combine_proto_vertex(a, c).unwrap();
        m.combine_proto_vertex(a, b).unwrap();

        let expected: Vec<DeclaredContact> = m
            .regions
            .iter()
            .filter_map(|&(pv, reg)| (pv == a).then_some(reg))
            .collect();
        let actual: Vec<DeclaredContact> = m.pv_regions.of(a).iter().map(|&(_, reg)| reg).collect();
        assert_eq!(actual, expected);
        assert_eq!(actual, vec![r0, r1, r2, r3]);
        assert!(m.pv_regions.of(b).is_empty());
        assert!(m.pv_regions.of(c).is_empty());
        assert!(m
            .points_not_proved_apart_at(
                &k,
                a,
                Point3::new(0.0, 0.0, 0.0),
                1e-5,
                Point3::new(0.24, 0.0, 0.0),
                1e-5
            )
            .unwrap());

        // Empty region bucket for `c` still polls cancellation when `self.regions` is non-empty.
        let mut k_cancel = Kernel::default();
        let cancel = crate::kernel::CancelToken::new();
        cancel.cancel();
        k_cancel.set_cancel_token(cancel);
        assert!(matches!(
            m.points_not_proved_apart_at(
                &k_cancel,
                c,
                Point3::new(0.0, 0.0, 0.0),
                1e-5,
                Point3::new(0.1, 0.0, 0.0),
                1e-5,
            ),
            Err(SolidError::Cancelled { .. })
        ));
    }

    #[test]
    fn failed_def_index_rebuild_stays_dirty_and_recovers_after_dangling_owner_removed() {
        struct RetryGeom {
            brep: Brep,
        }
        impl ClassGeometry<H> for RetryGeom {
            fn curve(&self, _: H) -> Option<&Curve> {
                None
            }
            fn surface(&self, _: H) -> Option<&Surface> {
                None
            }
            fn volume(&self, _: H) -> Option<&crate::surface::volume::Volume> {
                None
            }
            fn point(&self, _: H) -> Option<Point3> {
                None
            }
            fn topology_entity(&self, o: H) -> Option<(&Brep, EntityRef)> {
                let entity = match o.1 {
                    ClassObjectKind::Face => {
                        EntityRef::Face(FaceId::from_index(u32::try_from(o.0).ok()?))
                    }
                    _ => return None,
                };
                Some((&self.brep, entity))
            }
        }
        let k = Kernel::default();
        let mut m = manager(&k);
        let geo = RetryGeom { brep: Brep::new() };
        let f1 = H(10, ClassObjectKind::Face);
        let f2 = H(20, ClassObjectKind::Face);
        let pv_bad = m
            .new_proto_vertex(Point3::new(0.0, 0.0, 0.0), 1e-5)
            .unwrap();
        let pv_good = m
            .new_proto_vertex(Point3::new(1.0, 0.0, 0.0), 1e-5)
            .unwrap();
        m.add_proto_vertex(pv_bad);
        m.add_proto_vertex(pv_good);
        let mut pc1 = PointClassification::new(1e-5);
        pc1.set_class_object(PointClassType::Face, Some(f1));
        let mut pc2 = PointClassification::new(1e-5);
        pc2.set_class_object(PointClassType::Face, Some(f2));
        let vd_good = m
            .insert_vertex_definition(
                VertexDefinition::new(
                    &k,
                    &geo,
                    &pc1,
                    &pc2,
                    Point3::new(1.0, 0.0, 0.0),
                    1e-5,
                    1e-6,
                    None,
                )
                .unwrap(),
            )
            .unwrap();
        m.add_vertex_definition(pv_good, vd_good).unwrap();
        // Force a dirty rebuild that errors on the dangling first owner `pv_bad`.
        m.delete_proto_vertex_object(pv_bad);
        m.mark_vd_index_dirty();
        assert!(m.sync_vertex_def_index(&geo).is_err());
        assert!(m.def_index.vd_dirty);

        // Once the dangling owner is unlisted, the next lookup must rebuild and find `vd_good`.
        m.remove_proto_vertex(pv_bad).unwrap();
        assert_eq!(
            m.vertex_defs_on_src_topo(&geo, 1, f1).unwrap(),
            vec![vd_good]
        );
    }
}
