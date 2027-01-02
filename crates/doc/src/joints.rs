//! Joints between occurrences: joint origins (snap frames on component geometry, re-found on
//! every solve so they follow edits), joints (rigid, revolute, slider, cylindrical, pin-slot,
//! planar, ball, and relations that tie only part of a placement, `joints_relations.rs`) with
//! their motion values and limits, motion links (gears, racks and screws are
//! links whose ratio comes from radii or a pitch; a cam's follower follows a table worked out from
//! its profile, `joints_cam.rs`), and the solver that places occurrences from the joint graph.
//!
//! A joint makes B's joint frame coincide with A's frame moved by the joint's motion:
//! `T_B · F_b = T_A · F_a · M(q) · Flip · Tail(q)`, so `T_B = T_A · F_a · M(q) · Flip · Tail(q) · F_b⁻¹`
//! (`Tail` is a relation's tilt and turns after the mate; the identity for the others), where `T`
//! are occurrence world transforms, `F` the joint frames in each component's own frame, and `q`
//! the joint's values (angles in radians, distances in mm). The solver walks the graph from
//! grounded occurrences (and the root, which never moves). Joints that close a loop (a four-bar
//! linkage, a slider-crank) are met by moving the values of the other joints around the loop;
//! those that still disagree are reported.

use cad_geom::det;
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::Aabb3;

use solidcraft_sketch::linalg;

use crate::construct::{ConstructGeom, DatumRef, GeoRef};
use crate::{DocError, Document, IDENTITY, Mat, ModelState, PlaneRef, Result, apply_point, apply_vector, mat_inverse, mat_mul};

#[path = "joints_handles.rs"]
mod handles;
pub use handles::{MotionAxis, motion_axes};

/// Joints the solver (and the URDF export) reads at most.
pub const MAX_JOINTS: usize = 10_000;

/// A reference to an axis for a joint origin (component coordinates): an origin axis (X, Y, Z),
/// a named construction axis, a placement's origin datum, or an axis from model geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AxisRef {
    Target(AxisTarget),
    /// Name shorthand: "X", "Y", "Z" for the side's own origin axes. A design saved before
    /// #28953 could name a construction axis here; it opens as a [`AxisTarget::Construction`].
    Name(String),
}

/// A structured reference to an axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AxisTarget {
    /// An origin axis: "X", "Y", or "Z" (the side's own component's).
    Origin { axis: String },
    /// A construction axis feature, by id (#28953), bound to the component that owns it.
    Construction { feature: crate::FeatureId },
    /// An origin datum of an exact placement (`o:2/3/origin/X`), re-resolved at every solve.
    Datum { datum: DatumRef },
    /// An axis from model or sketch geometry.
    Geo { geo: crate::construct::GeoRef },
}

impl AxisRef {
    pub fn origin(axis: impl Into<String>) -> Self {
        AxisRef::Target(AxisTarget::Origin { axis: axis.into() })
    }

    pub fn construction(feature: impl Into<crate::FeatureId>) -> Self {
        AxisRef::Target(AxisTarget::Construction { feature: feature.into() })
    }

    pub fn datum(datum: DatumRef) -> Self {
        AxisRef::Target(AxisTarget::Datum { datum })
    }

    /// The placement datum the reference names, when it names one.
    pub fn datum_mut(&mut self) -> Option<&mut DatumRef> {
        match self {
            AxisRef::Target(AxisTarget::Datum { datum }) => Some(datum),
            _ => None,
        }
    }

    pub fn geo(geo: crate::construct::GeoRef) -> Self {
        AxisRef::Target(AxisTarget::Geo { geo })
    }
}

/// A between-faces pair in the order its frame is built from, whichever order the walls were
/// picked in: by face name, then by pick. The second wall gives the frame's z.
pub(super) fn walls_in_order<'p>(a: &'p FacePick, b: &'p FacePick) -> (&'p FacePick, &'p FacePick) {
    let order = a
        .face
        .cmp(&b.face)
        .then_with(|| a.pick.x.total_cmp(&b.pick.x))
        .then_with(|| a.pick.y.total_cmp(&b.pick.y))
        .then_with(|| a.pick.z.total_cmp(&b.pick.z));
    if order.is_gt() { (b, a) } else { (a, b) }
}

/// One face of a between-faces pair: its persistent name and a pick in component coordinates
/// to distinguish copies of the same face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FacePick {
    pub pick: Vec3,
    pub face: String,
}

/// Where a joint origin sits on a component's geometry (component coordinates).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Snap {
    /// An explicit frame (origin, z axis, x axis).
    Frame {
        origin: Vec3,
        z: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<Vec3>,
    },
    /// The centre of the planar face nearest `pick`, z along its outward normal. `face` is the
    /// face's persistent name: when it names a planar face, that face's own plane and centre are
    /// taken (the pick only tells the pieces of a split face apart).
    FaceCenter {
        pick: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        face: Option<String>,
        /// What turns the frame about z (default: any direction square to z).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<XRef>,
        /// The centre of a face with curved edges is read from its mesh, as builds before #34711
        /// read it: set on the origins of a design they saved, as it is read
        /// (`Assembly::keep_mesh_centres`), so its parts stay where they were saved. An origin
        /// made or picked again has the exact centre.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mesh_centre: bool,
    },
    /// The centre of a circular end of the cylindrical face at `pick`, z along its axis
    /// (pointing out of the face's end). `face` is the face's persistent name: when it names a
    /// cylindrical face, that face's own axis, radius and extent are taken. `end` is the name of
    /// the face across the rim at the chosen end (the plate's face a hole opens onto), so the
    /// end stays the same when the design changes; without it (or when neither end has that
    /// face any more), the end nearer `pick` along the axis.
    CircleCenter {
        pick: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        face: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<String>,
        /// Reach the named flat end across widening internal cones from the cylindrical wall.
        /// Without this field, the seat stays at the round face's own end as before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        past_chamfer: bool,
        /// What turns the frame about z (default: any direction square to z).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<XRef>,
    },
    /// A point on an edge of a planar face: the edge's middle, or the corner where it meets the
    /// edge `corner` names (`joints_edge.rs`). `edge` and `face` are the persistent names of the
    /// edge and the face (found first); `pick` is a point on the edge as it was picked.
    Edge {
        pick: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edge: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        face: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        corner: Option<String>,
        /// The frame's z when it isn't the face's normal (an edge or a corner picked as it is,
        /// not on a face): the point still follows the edge, found by name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis: Option<EdgeAxis>,
    },
    /// A point, z along `z` (default +Z) and x toward `x` laid square to z (default: one chosen
    /// from z alone).
    Point {
        /// The exact face around a slot opening and its two round walls, in that order.
        /// Keep the original point and z so older readers still place it on the picked rim.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slot_faces: Option<Box<[String; 3]>>,
        point: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        z: Option<Vec3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<Vec3>,
    },
    /// A plane (the root's origin planes, a construction plane feature, or a placement's origin
    /// datum): z along its normal, x along the plane's x axis (or `x` if given). Origin at `pick`
    /// projected onto the plane, or the plane's own origin when `pick` is omitted.
    Plane {
        plane: Box<PlaneRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pick: Option<Vec3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<XRef>,
    },
    /// The plane midway between two planar faces of the origin's own component (a slot's walls):
    /// z along the normal of a deterministically chosen wall, independent of pick order. When
    /// `snap` is given, its resolved origin on the same component is projected onto the midplane
    /// (so a hole centre, face centre, edge midpoint, sketch point or vertex stays centred between
    /// the two walls as the part changes, #22615); otherwise the midpoint of the saved picks is
    /// projected onto the midplane. Both faces (and `snap`, when present) are found again by
    /// persistent identity on every solve.
    BetweenFaces {
        a: FacePick,
        b: FacePick,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        snap: Option<Box<Snap>>,
    },
    /// An axis (the side's own origin axis "X"|"Y"|"Z", a construction axis, a placement's origin
    /// datum, or model edge/axis): z along the axis, x square to z (or `x` if given). Origin at
    /// `pick` projected onto the axis line, or the axis origin when `pick` is None.
    Axis {
        axis: Box<AxisRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pick: Option<Vec3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<XRef>,
    },
    /// A point on a sketch of the origin's component (`origin`, `p1`, `c1.center`, `l1.end`, ...):
    /// origin at the solved sketch point, z along the sketch plane's normal, x along `x` (or the
    /// sketch plane's x axis when `x` is omitted). Re-resolved on every solve so the joint follows
    /// sketch and parameter edits.
    SketchPoint {
        sketch: u64,
        point: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<XRef>,
    },
}

/// The z of an edge origin that isn't its face's normal (component coordinates); its x follows
/// from z alone, as a point origin's does.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeAxis {
    /// Along a straight edge, the way this points: a hinge on the edge turns about it as it moves.
    Along(Vec3),
    /// This direction.
    Fixed(Vec3),
}

impl EdgeAxis {
    pub fn dir(self) -> Vec3 {
        match self {
            EdgeAxis::Along(d) | EdgeAxis::Fixed(d) => d,
        }
    }
}

/// What sets a joint origin's x axis (its turn about z): a direction, or a face found by its
/// persistent name, so a round origin keeps its turn when the design changes.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum XRef {
    /// A direction (component coordinates); its part square to z is taken.
    Dir(Vec3),
    Reference {
        reference: AlignmentRef,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reverse: bool,
    },
    /// A secondary alignment face. Unlike legacy x references it must remain one planar
    /// face on the origin's component, with a nonzero projection square to its axis.
    Planar {
        planar_face: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reverse: bool,
    },
    /// A face: a plane's outward normal, a cylinder's way from the origin to its axis (another
    /// hole), any other face's way from the origin to the point of it nearest `pick` (component
    /// coordinates; it also tells the pieces of a split face apart, default the origin).
    Face {
        face: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pick: Option<Vec3>,
    },
}

/// A strict typed secondary reference; legacy face and direction forms keep their meaning.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecondaryAlignmentX {
    pub reference: AlignmentRef,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse: bool,
}

/// Compatibility name for the typed secondary-axis request.
pub type SecondaryAxisRef = AlignmentRef;

impl<'de> Deserialize<'de> for XRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let value = crate::json_budget::deserialize_bounded_value(d, crate::json_budget::MAX_SMALL_VALUE_BYTES)?;
        if value.get("reference").is_some() {
            let typed: SecondaryAlignmentX = serde_json::from_value(value).map_err(D::Error::custom)?;
            return Ok(Self::Reference { reference: typed.reference, reverse: typed.reverse });
        }
        if value.get("planar_face").is_some() {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Planar {
                planar_face: String,
                #[serde(default)]
                reverse: bool,
            }
            let p: Planar = serde_json::from_value(value).map_err(D::Error::custom)?;
            return Ok(Self::Planar { planar_face: p.planar_face, reverse: p.reverse });
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Legacy {
            Dir(Vec3),
            Face {
                face: String,
                #[serde(default)]
                pick: Option<Vec3>,
            },
        }
        match serde_json::from_value::<Legacy>(value).map_err(D::Error::custom)? {
            Legacy::Dir(v) => Ok(Self::Dir(v)),
            Legacy::Face { face, pick } => Ok(Self::Face { face, pick }),
        }
    }
}

/// A directional or positional identity, resolved in the origin component on every solve. There is no
/// nearest-geometry or captured-vector fallback when one disappears or changes its kind.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AlignmentRef {
    Edge {
        name: String,
    },
    Cylinder {
        name: String,
    },
    /// Centre of the named rim of a cylindrical face; supplies a positional clocking reference.
    CircleCenter(Box<CircleCenterRef>),
    Construction {
        feature: u64,
    },
    ConstructionPlane {
        feature: u64,
    },
    SketchLine {
        sketch: u64,
        curve: String,
    },
    OriginAxis {
        axis: String,
    },
    OriginPlane {
        plane: String,
    },
}

/// A circle centre's persistent face and rim identities. Boxing this payload keeps the
/// common reference and origin types compact when they contain existing direction refs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CircleCenterRef {
    pub name: String,
    pub end: String,
}

impl XRef {
    /// Whether the reference's stored values form a bounded, finite identity.
    pub fn is_finite(&self) -> bool {
        let name = |n: &str| !n.is_empty() && n.len() <= 512;
        match self {
            Self::Dir(d) => d.is_finite(),
            Self::Face { pick, .. } => pick.is_none_or(|p| p.is_finite()),
            Self::Planar { planar_face, .. } => name(planar_face),
            Self::Reference { reference, .. } => match reference {
                AlignmentRef::Edge { name: n } | AlignmentRef::Cylinder { name: n } => name(n),
                AlignmentRef::CircleCenter(r) => name(&r.name) && name(&r.end),
                AlignmentRef::Construction { feature } | AlignmentRef::ConstructionPlane { feature } => *feature != 0,
                AlignmentRef::SketchLine { sketch, curve } => *sketch != 0 && name(curve),
                AlignmentRef::OriginAxis { axis } => matches!(axis.as_str(), "X" | "Y" | "Z"),
                AlignmentRef::OriginPlane { plane } => matches!(plane.as_str(), "XY" | "XZ" | "YZ"),
            },
        }
    }

    pub(crate) fn geometry_names(&self) -> Vec<&String> {
        match self {
            Self::Face { face, .. }
            | Self::Planar { planar_face: face, .. }
            | Self::Reference { reference: AlignmentRef::Edge { name: face } | AlignmentRef::Cylinder { name: face }, .. } => vec![face],
            Self::Reference { reference: AlignmentRef::CircleCenter(rim), .. } => vec![&rim.name, &rim.end],
            _ => Vec::new(),
        }
    }

    fn geometry_names_mut(&mut self) -> Vec<&mut String> {
        match self {
            Self::Face { face, .. }
            | Self::Planar { planar_face: face, .. }
            | Self::Reference { reference: AlignmentRef::Edge { name: face } | AlignmentRef::Cylinder { name: face }, .. } => vec![face],
            Self::Reference { reference: AlignmentRef::CircleCenter(rim), .. } => {
                let rim = rim.as_mut();
                vec![&mut rim.name, &mut rim.end]
            }
            _ => Vec::new(),
        }
    }
}

impl Snap {
    pub fn secondary_axis_feature_mut(&mut self) -> Option<&mut u64> {
        let x = match self {
            Self::FaceCenter { x, .. }
            | Self::CircleCenter { x, .. }
            | Self::Plane { x, .. }
            | Self::Axis { x, .. }
            | Self::SketchPoint { x, .. } => x,
            Self::BetweenFaces { snap: Some(inner), .. } => return inner.secondary_axis_feature_mut(),
            _ => return None,
        };
        match x {
            Some(XRef::Reference {
                reference:
                    AlignmentRef::Construction { feature }
                    | AlignmentRef::ConstructionPlane { feature }
                    | AlignmentRef::SketchLine { sketch: feature, .. },
                ..
            }) => Some(feature),
            _ => None,
        }
    }

    /// The sketch feature id of a sketch-point snap, to rewrite it when copying a component.
    pub fn sketch_feature_mut(&mut self) -> Option<&mut u64> {
        match self {
            Self::SketchPoint { sketch, .. } => Some(sketch),
            Self::BetweenFaces { snap: Some(inner), .. } => inner.sketch_feature_mut(),
            _ => None,
        }
    }

    fn strict_alignment(&self) -> bool {
        match self {
            Self::FaceCenter { x: Some(XRef::Reference { .. } | XRef::Planar { .. }), .. }
            | Self::CircleCenter { x: Some(XRef::Reference { .. } | XRef::Planar { .. }), .. }
            | Self::Plane { x: Some(XRef::Reference { .. } | XRef::Planar { .. }), .. }
            | Self::Axis { x: Some(XRef::Reference { .. } | XRef::Planar { .. }), .. }
            | Self::SketchPoint { x: Some(XRef::Reference { .. } | XRef::Planar { .. }), .. } => true,
            Self::BetweenFaces { snap: Some(inner), .. } => inner.strict_alignment(),
            _ => false,
        }
    }

    fn helper_alignment(&self) -> bool {
        if let Self::BetweenFaces { snap: Some(inner), .. } = self {
            return inner.helper_alignment();
        }
        let x = match self {
            Self::FaceCenter { x, .. }
            | Self::CircleCenter { x, .. }
            | Self::Plane { x, .. }
            | Self::Axis { x, .. }
            | Self::SketchPoint { x, .. } => x.as_ref(),
            _ => None,
        };
        matches!(
            x,
            Some(XRef::Reference {
                reference: AlignmentRef::Construction { .. } | AlignmentRef::ConstructionPlane { .. } | AlignmentRef::SketchLine { .. },
                ..
            })
        )
    }

    /// Whether the snap depends solely on the component's solid bodies (so `ModelState::origin_frames`
    /// can cache its resolved frame by body identities).
    fn uses_body_only_cache(&self) -> bool {
        match self {
            Snap::FaceCenter { .. } | Snap::Edge { .. } | Snap::CircleCenter { .. } | Snap::Point { slot_faces: Some(_), .. } => true,
            Snap::BetweenFaces { snap: None, .. } => true,
            Snap::BetweenFaces { snap: Some(inner), .. } => {
                matches!(
                    inner.as_ref(),
                    Snap::FaceCenter { .. } | Snap::Edge { .. } | Snap::CircleCenter { .. } | Snap::Frame { .. } | Snap::Point { .. }
                )
            }
            _ => false,
        }
    }

    /// The persistent face and edge names the snap refers to (its face, its end's, its x reference's;
    /// an edge origin's edge, face and corner edge).
    pub fn face_names(&self) -> Vec<&String> {
        let mut out = Vec::new();
        if let Snap::FaceCenter { face, x, .. } | Snap::CircleCenter { face, x, .. } = self {
            out.extend(face.iter());
            out.extend(x.as_ref().into_iter().flat_map(XRef::geometry_names));
        }
        if let Snap::CircleCenter { end: Some(end), .. } = self {
            out.push(end);
        }
        if let Snap::Point { slot_faces: Some(names), .. } = self {
            out.extend(names.iter());
        }
        if let Snap::Axis { axis, .. } = self
            && let AxisRef::Target(AxisTarget::Geo { geo: crate::construct::GeoRef::Face { name, .. } }) = axis.as_ref()
        {
            out.extend(name.iter());
        }
        if let Snap::Edge { edge, face, corner, .. } = self {
            out.extend(edge.iter().chain(face.iter()).chain(corner.iter()));
        }
        if let Snap::BetweenFaces { a, b, snap } = self {
            out.extend([&a.face, &b.face]);
            if let Some(inner) = snap {
                out.extend(inner.face_names());
            }
        }
        if let Snap::Plane { x, .. } | Snap::Axis { x, .. } | Snap::SketchPoint { x, .. } = self {
            out.extend(x.as_ref().into_iter().flat_map(XRef::geometry_names));
        }
        out
    }

    /// [`Snap::face_names`], to rewrite them (a copied component's faces have new names).
    pub fn face_names_mut(&mut self) -> Vec<&mut String> {
        let mut out = Vec::new();
        match self {
            Snap::FaceCenter { face, x, .. } => {
                out.extend(face.iter_mut());
                out.extend(x.as_mut().into_iter().flat_map(XRef::geometry_names_mut));
            }
            Snap::CircleCenter { face, end, x, .. } => {
                out.extend(face.iter_mut());
                out.extend(end.iter_mut());
                out.extend(x.as_mut().into_iter().flat_map(XRef::geometry_names_mut));
            }
            Snap::Point { slot_faces: Some(names), .. } => out.extend(names.iter_mut()),
            Snap::Edge { edge, face, corner, .. } => out.extend(edge.iter_mut().chain(face.iter_mut()).chain(corner.iter_mut())),
            Snap::BetweenFaces { a, b, snap } => {
                out.extend([&mut a.face, &mut b.face]);
                if let Some(inner) = snap {
                    out.extend(inner.face_names_mut());
                }
            }
            Snap::Axis { axis, x, .. } => {
                if let AxisRef::Target(AxisTarget::Geo { geo: crate::construct::GeoRef::Face { name, .. } }) = axis.as_mut() {
                    out.extend(name.iter_mut());
                }
                out.extend(x.as_mut().into_iter().flat_map(XRef::geometry_names_mut));
            }
            Snap::Plane { x, .. } | Snap::SketchPoint { x, .. } => {
                out.extend(x.as_mut().into_iter().flat_map(XRef::geometry_names_mut));
            }
            _ => {}
        }
        out
    }

    /// The direction a face, circle, plane, axis or sketch-point snap keeps as its frame's x
    /// (`XRef::Dir`), in the component's coordinates; `None` for a face reference or none.
    pub fn frame_x(&self) -> Option<Vec3> {
        match self {
            Snap::FaceCenter { x: Some(XRef::Dir(d)), .. }
            | Snap::CircleCenter { x: Some(XRef::Dir(d)), .. }
            | Snap::Plane { x: Some(XRef::Dir(d)), .. }
            | Snap::Axis { x: Some(XRef::Dir(d)), .. }
            | Snap::SketchPoint { x: Some(XRef::Dir(d)), .. } => Some(*d),
            Snap::BetweenFaces { snap: Some(inner), .. } => inner.frame_x(),
            _ => None,
        }
    }

    /// A face, circle, plane or axis snap given no x reference keeps `x` (the frame's x as it is
    /// now): each solve lays it onto the face, or square to the axis, as the geometry is then, so
    /// a part on a face that tilts keeps its turn about z. A snap with a reference keeps it.
    pub fn with_frame_x(mut self, x: Vec3) -> Snap {
        if let Snap::FaceCenter { x: slot @ None, .. }
        | Snap::CircleCenter { x: slot @ None, .. }
        | Snap::Plane { x: slot @ None, .. }
        | Snap::Axis { x: slot @ None, .. } = &mut self
        {
            *slot = Some(XRef::Dir(x));
        }
        self
    }

    /// A datum plane or axis side given no `pick` keeps the origin it resolved to when the joint
    /// was made (the side's own coordinates, as `pick`): the datum is re-resolved at every solve,
    /// and the stored point is laid onto it again, so the side follows the datum's orientation
    /// and rides it across its normal - and none of that reads the side's own placement back.
    /// Without the pin, a side on one placement of a component naming another placement's datum
    /// would map the datum through its own current frame each solve (`in_occurrence`), and the
    /// solve would move that placement again: the joint drifts by the datum's offset every time
    /// the assembly is solved.
    pub fn with_datum_pick(mut self, origin: Vec3) -> Snap {
        let pinned = match &self {
            Snap::Plane { plane, pick, .. } => matches!(plane.as_ref(), PlaneRef::Datum { .. }) && pick.is_none(),
            Snap::Axis { axis, pick, .. } => matches!(axis.as_ref(), AxisRef::Target(AxisTarget::Datum { .. })) && pick.is_none(),
            _ => false,
        };
        if pinned && let Snap::Plane { pick: slot @ None, .. } | Snap::Axis { pick: slot @ None, .. } = &mut self {
            *slot = Some(origin);
        }
        self
    }

    /// Whether every point and direction in the snap is finite.
    pub fn is_finite(&self) -> bool {
        let x_ok = |x: &Option<XRef>| x.as_ref().is_none_or(XRef::is_finite);
        match self {
            Snap::Frame { origin, z, x } => origin.is_finite() && z.is_finite() && x.is_none_or(|x| x.is_finite()),
            Snap::FaceCenter { pick, x, .. } | Snap::CircleCenter { pick, x, .. } => pick.is_finite() && x_ok(x),
            Snap::Point { point, z, x, .. } => point.is_finite() && z.is_none_or(|z| z.is_finite()) && x.is_none_or(|x| x.is_finite()),
            Snap::Edge { pick, axis, .. } => pick.is_finite() && axis.is_none_or(|a| a.dir().is_finite()),
            Snap::Plane { pick, x, .. } | Snap::Axis { pick, x, .. } => pick.is_none_or(|p| p.is_finite()) && x_ok(x),
            Snap::BetweenFaces { a, b, snap } => {
                a.pick.is_finite()
                    && b.pick.is_finite()
                    && snap.as_ref().is_none_or(|s| !matches!(s.as_ref(), Snap::BetweenFaces { .. }) && s.is_finite())
            }
            Snap::SketchPoint { sketch, point, x } => *sketch != 0 && !point.is_empty() && point.len() <= 512 && x_ok(x),
        }
    }
}

/// A joint origin: a snap on an occurrence's component (occurrence 0 = the root design).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointOrigin {
    /// What the origin is on: the occurrence a joint at it holds or moves.
    pub occurrence: u64,
    /// The occurrences below `occurrence`, one per level, down to the part whose geometry `snap`
    /// names (its [`JointOrigin::part`]). Set when that part sits in a sub-assembly placed more
    /// than once and the origin was picked on another copy than the first: the part's own
    /// occurrence is shared by every copy, so the origin is on the copy instead (#11426).
    /// Empty: the snap is on `occurrence`'s own component.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inside: Vec<u64>,
    pub snap: Snap,
}

impl JointOrigin {
    /// An origin on `occurrence`'s own component.
    pub fn new(occurrence: u64, snap: Snap) -> Self {
        JointOrigin { occurrence, inside: Vec::new(), snap }
    }

    /// The occurrence whose component the snap's geometry and face names belong to.
    pub fn part(&self) -> u64 {
        self.inside.last().copied().unwrap_or(self.occurrence)
    }

    /// Every occurrence the origin needs: it is lost when any of them goes.
    pub fn occurrences(&self) -> impl Iterator<Item = u64> + '_ {
        std::iter::once(self.occurrence).chain(self.inside.iter().copied())
    }
}

impl Snap {
    /// The persistent names of the faces the snap itself is on (a face's, a hole's, an edge's
    /// face, a between-faces pick's two walls), not those that only turn it.
    fn own_faces(&self) -> Vec<&String> {
        match self {
            Snap::Point { slot_faces: Some(names), .. } => names.iter().collect(),
            Snap::FaceCenter { face, .. } | Snap::CircleCenter { face, .. } | Snap::Edge { face, .. } => face.iter().collect(),
            Snap::BetweenFaces { a, b, snap } => {
                let mut out = vec![&a.face, &b.face];
                out.extend(snap.iter().flat_map(|inner| inner.own_faces()));
                out
            }
            _ => Vec::new(),
        }
    }
}

impl ModelState {
    /// The bodies of this state a joint origin's own faces are on, by name (#23542): what a
    /// Combine's placement checks its references against. A face whose name no one body has (a
    /// name several share, or one saved before format 14) adds none; nor does an origin on no
    /// body's face (a plane, an axis, a sketch point, a frame).
    pub fn origin_bodies(&self, o: &JointOrigin) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for name in o.snap.own_faces() {
            if let Some(b) = crate::name_lookup::face_body(self, name)
                && !out.contains(&b.name.as_str())
            {
                out.push(b.name.as_str());
            }
        }
        if let Snap::Axis { axis, .. } = &o.snap
            && let AxisRef::Target(AxisTarget::Geo { geo }) = axis.as_ref()
        {
            let body_name: Option<&str> = match geo {
                crate::construct::GeoRef::Edge { at, name } => name
                    .as_deref()
                    .and_then(|n| crate::construct::named_edge_pick(self, *at, n).map(|(b, ..)| b))
                    .or_else(|| crate::construct::saved_edge(self, *at, name).map(|(b, _)| b))
                    .and_then(|b| self.body(&b))
                    .map(|b| b.name.as_str()),
                crate::construct::GeoRef::Face { .. } => crate::construct::face_pick(self, geo).ok().map(|(b, _)| b.name.as_str()),
                crate::construct::GeoRef::PlacedEdge { body, .. } => self.body(body).map(|b| b.name.as_str()),
                _ => None,
            };
            if let Some(name) = body_name
                && !out.contains(&name)
            {
                out.push(name);
            }
        }
        out
    }
}

/// A named joint origin (Joint Origin command), referenced by joints by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NamedOrigin {
    pub name: String,
    pub origin: JointOrigin,
    /// Robot exports write it as a frame of its own (a tool tip, a sensor mount).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub export_frame: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JointKind {
    Rigid,
    Revolute,
    Slider,
    Cylindrical,
    PinSlot,
    Planar,
    Ball,
    /// B's z stays parallel to A's (against it unless flipped); B moves and turns about z freely.
    Parallel,
    /// B's z stays square to A's; B moves freely and turns about either z.
    Perpendicular,
    /// B's z stays at the joint's `angle` from mated (about their common x); B moves freely and
    /// turns about either z.
    Angle,
    /// B's origin stays on A's xy plane (`offset` off it); B slides on it and turns any way.
    PointOnPlane,
    /// B's origin stays on A's z axis; B slides along it and turns any way.
    PointOnLine,
    /// B's z axis lies in A's xy plane (`offset` off it: a cylinder's radius makes it tangent);
    /// B slides on the plane, turns about A's z and about its own axis.
    LineOnPlane,
}

impl JointKind {
    pub fn parse(s: &str) -> Option<JointKind> {
        Some(match s.to_ascii_lowercase().replace([' ', '_', '-'], "").as_str() {
            "rigid" => JointKind::Rigid,
            "revolute" | "rotate" => JointKind::Revolute,
            "slider" | "slide" => JointKind::Slider,
            "cylindrical" => JointKind::Cylindrical,
            "pinslot" => JointKind::PinSlot,
            "planar" => JointKind::Planar,
            "ball" => JointKind::Ball,
            "parallel" => JointKind::Parallel,
            "perpendicular" | "square" => JointKind::Perpendicular,
            "angle" => JointKind::Angle,
            "pointonplane" | "pointonface" => JointKind::PointOnPlane,
            "pointonline" | "pointonaxis" => JointKind::PointOnLine,
            "lineonplane" | "lineonface" => JointKind::LineOnPlane,
            _ => return None,
        })
    }
    /// Names of the joint's values, in order (angles in radians, distances in mm).
    pub fn dofs(self) -> &'static [&'static str] {
        match self {
            JointKind::Rigid => &[],
            JointKind::Revolute => &["angle"],
            JointKind::Slider => &["distance"],
            JointKind::Cylindrical => &["angle", "distance"],
            JointKind::PinSlot => &["angle", "slide"],
            JointKind::Planar => &["x", "y", "angle"],
            JointKind::Ball => &["yaw", "pitch", "roll"],
            JointKind::Parallel => &["x", "y", "z", "angle"],
            JointKind::Perpendicular | JointKind::Angle => &["x", "y", "z", "turn", "spin"],
            JointKind::PointOnPlane => &["x", "y", "yaw", "pitch", "roll"],
            JointKind::PointOnLine => &["slide", "yaw", "pitch", "roll"],
            JointKind::LineOnPlane => &["x", "y", "turn", "spin"],
        }
    }
    pub fn is_angle(self, i: usize) -> bool {
        matches!(self.dofs().get(i), Some(&("angle" | "yaw" | "pitch" | "roll" | "turn" | "spin")))
    }
    /// The value of type `now` that takes over value `i` of this type when a joint changes from
    /// one to the other. A slider, a revolute and a cylindrical joint move along and about one
    /// axis, so it is the value of the same name, wherever it stands. Between other types it is the
    /// value at the same place, when both are angles or both distances. `None`: there is none.
    pub fn value_in(self, now: JointKind, i: usize) -> Option<usize> {
        let on_one_axis = |kind| matches!(kind, JointKind::Slider | JointKind::Revolute | JointKind::Cylindrical);
        if on_one_axis(self) && on_one_axis(now) {
            let name = self.dofs().get(i)?;
            return now.dofs().iter().position(|value| value == name);
        }
        (i < self.dofs().len() && i < now.dofs().len() && self.is_angle(i) == now.is_angle(i)).then_some(i)
    }
    /// `values` of a joint of this type as a joint of type `now` has them ([`JointKind::value_in`]):
    /// 0 for a value this type has not got, as on a new joint. A relation starts where its parts
    /// are, so the values after the last one carried over are left out. `None` when none is.
    pub fn values_in(self, now: JointKind, values: &[f64]) -> Option<Vec<f64>> {
        let mut out = vec![0.0; now.dofs().len()];
        let mut last = None;
        for (i, value) in values.iter().enumerate() {
            if let Some(at) = self.value_in(now, i)
                && let Some(slot) = out.get_mut(at)
            {
                *slot = *value;
                last = last.max(Some(at));
            }
        }
        let last = last?;
        if now.is_relation() {
            out.truncate(last + 1);
        }
        Some(out)
    }
    /// A relation that only ties some directions or points (parallel, on a plane…): made where
    /// the parts are, its values start as the nearest that meet it, so B moves no more than it
    /// must.
    pub fn is_relation(self) -> bool {
        matches!(
            self,
            JointKind::Parallel
                | JointKind::Perpendicular
                | JointKind::Angle
                | JointKind::PointOnPlane
                | JointKind::PointOnLine
                | JointKind::LineOnPlane
        )
    }
}

/// The assembly constraint a joint was made as (`assembly.constraint.create`): the rule in the
/// words of the Constrain dialog. The joint itself is an ordinary joint of the kind the rule needs
/// (a mate is planar, a concentric constraint cylindrical); the solver never reads this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Constraint {
    /// Two planes against each other (planar), `offset` apart.
    Mate,
    /// Two planes facing the same way (planar, flipped), `offset` apart.
    Flush,
    /// A plane `offset` from a plane (planar) or a point `offset` from a plane (point on plane).
    Distance,
    /// Two axes on one line (cylindrical): B slides and turns along it.
    Concentric,
    /// Two round edges at one centre on one axis (revolute): B only turns.
    Insert,
    /// Two planes or axes parallel.
    Parallel,
    /// Two planes or axes square to each other.
    Perpendicular,
    /// Two planes or axes at `angle`.
    Angle,
    /// A cylinder resting on a plane (line on plane, `offset` its radius).
    Tangent,
    /// A point on an axis (point on line).
    PointOnAxis,
    /// A part midway between two parallel faces (planar): one side a between-faces reference,
    /// the other a plane — its datum, its own face pair, or a plain face or plane.
    Center,
}

impl Constraint {
    /// Rules that can be offered from reference shapes alone, likeliest first. Center is picked
    /// separately: a plane shape alone does not say whether it came from a pair of faces.
    pub const ALL: [Constraint; 10] = [
        Constraint::Mate,
        Constraint::Flush,
        Constraint::Concentric,
        Constraint::Insert,
        Constraint::Tangent,
        Constraint::PointOnAxis,
        Constraint::Distance,
        Constraint::Parallel,
        Constraint::Perpendicular,
        Constraint::Angle,
    ];

    /// The rule's command name (`mate`, `point_on_axis`).
    pub fn name(self) -> &'static str {
        match self {
            Constraint::Mate => "mate",
            Constraint::Flush => "flush",
            Constraint::Distance => "distance",
            Constraint::Concentric => "concentric",
            Constraint::Insert => "insert",
            Constraint::Parallel => "parallel",
            Constraint::Perpendicular => "perpendicular",
            Constraint::Angle => "angle",
            Constraint::Tangent => "tangent",
            Constraint::PointOnAxis => "point_on_axis",
            Constraint::Center => "center",
        }
    }

    /// How the rule is kept as a joint between references of shapes `a` and `b`; `None` when they
    /// don't fit it. The one table of which rules fit which references: the commands refuse what it
    /// refuses, and the Constrain dialog offers what it fits.
    pub fn fit(self, a: RefShape, b: RefShape) -> Option<Fit> {
        use RefShape::*;
        let fixed = |kind, flip| Some(Fit { kind, flip: Some(flip), swap: false });
        let facing = |kind| Some(Fit { kind, flip: None, swap: false });
        // A line: a round face's or edge's axis, or an axis itself.
        let axial = |s: RefShape| matches!(s, Round | Axis);
        // A position: a point, or an edge's middle.
        let spot = |s: RefShape| matches!(s, Point | Edge);
        // An orientation rule turns b by both references' directions: a point has none (its frame's
        // z is only a default), so it fits none of them.
        let directed = a != Point && b != Point;
        // A rule between one plane or axis and something else: the plane or axis on side a.
        let onto = |kind, want: &dyn Fn(RefShape) -> bool, other_ok: &dyn Fn(RefShape) -> bool| {
            if want(a) && other_ok(b) {
                Some(Fit { kind, flip: Some(false), swap: false })
            } else if want(b) && other_ok(a) {
                Some(Fit { kind, flip: Some(false), swap: true })
            } else {
                None
            }
        };
        match (self, a, b) {
            (Constraint::Mate, Plane, Plane) => fixed(JointKind::Planar, false),
            (Constraint::Center, Plane, Plane) => facing(JointKind::Planar),
            (Constraint::Flush, Plane, Plane) => fixed(JointKind::Planar, true),
            (Constraint::Distance, Plane, Plane) => facing(JointKind::Planar),
            (Constraint::Distance, ..) => onto(JointKind::PointOnPlane, &|s| s == Plane, &|s| s == Round || spot(s)),
            (Constraint::Concentric, ..) if axial(a) && axial(b) => facing(JointKind::Cylindrical),
            (Constraint::Insert, Round, Round) => facing(JointKind::Revolute),
            (Constraint::Parallel, ..) if directed => facing(JointKind::Parallel),
            (Constraint::Perpendicular, ..) if directed => fixed(JointKind::Perpendicular, false),
            (Constraint::Angle, ..) if directed => fixed(JointKind::Angle, false),
            (Constraint::Tangent, ..) => onto(JointKind::LineOnPlane, &|s| s == Plane, &|s| s == Round),
            (Constraint::PointOnAxis, ..) => onto(JointKind::PointOnLine, &axial, &spot),
            _ => None,
        }
    }

    /// The rules references of shapes `a` and `b` fit, the likeliest first.
    pub fn fitting(a: RefShape, b: RefShape) -> Vec<Constraint> {
        Constraint::ALL.into_iter().filter(|c| c.fit(a, b).is_some()).collect()
    }

    /// Case, spaces, `_` and `-` are ignored; `coincident` and `axis` are also taken.
    pub fn parse(s: &str) -> Option<Constraint> {
        let key = s.to_ascii_lowercase().replace([' ', '_', '-'], "");
        match key.as_str() {
            "coincident" => Some(Constraint::Mate),
            "axis" => Some(Constraint::Concentric),
            "center" | "centered" => Some(Constraint::Center),
            _ => Constraint::ALL.into_iter().find(|c| c.name().replace('_', "") == key),
        }
    }
}

/// What an assembly constraint's reference is, for the rules that need one kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefShape {
    /// A planar face, a frame or a datum plane: its plane and normal.
    Plane,
    /// A round face's or edge's centre and axis.
    Round,
    /// A point (a vertex, a sketch point): its position only.
    Point,
    /// A datum or construction axis: a line, with no rim or radius.
    Axis,
    /// A straight or curved edge that is not round: its middle (or a corner), and the direction of
    /// the face it bounds.
    Edge,
}

impl RefShape {
    /// The shape of a joint origin's snap.
    pub fn of(snap: &Snap) -> RefShape {
        match snap {
            Snap::FaceCenter { .. } | Snap::Frame { .. } | Snap::Plane { .. } | Snap::BetweenFaces { .. } => RefShape::Plane,
            Snap::Axis { .. } => RefShape::Axis,
            Snap::CircleCenter { .. } => RefShape::Round,
            Snap::Edge { .. } => RefShape::Edge,
            Snap::Point { .. } | Snap::SketchPoint { .. } => RefShape::Point,
        }
    }

    /// The shape of a joint origin's snap against the current model state: a circular or arc edge
    /// axis carrying a rim centre (`pick: Some(_)`) counts as [`RefShape::Round`] so `Insert`
    /// accepts it while continuing to reject datum axes and straight edges.
    pub fn of_in(st: &ModelState, snap: &Snap) -> RefShape {
        if cylindrical_wall(st, snap).is_some() {
            return RefShape::Round;
        }
        if let Snap::Axis { axis, pick: Some(_), .. } = snap
            && let AxisRef::Target(AxisTarget::Geo { geo: crate::construct::GeoRef::Edge { at, name } }) = axis.as_ref()
        {
            let found = name
                .as_deref()
                .and_then(|n| crate::construct::named_edge_pick(st, *at, n).map(|(b, e, _)| (b, e)))
                .or_else(|| crate::construct::saved_edge(st, *at, name));
            if let Some((body, edge)) = found
                && let Some(b) = st.body(&body)
                && solidcraft_kernel::edge_circle(&b.body, edge).is_some()
            {
                return RefShape::Round;
            }
        }
        RefShape::of(snap)
    }
}

/// How a rule is kept as a joint: its kind, whether b faces along a (`flip`), and whether the two
/// references go the other way round (the plane or axis on side a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fit {
    pub kind: JointKind,
    /// `Some` where the rule fixes the facing; `None` keeps the parts' facing now.
    pub flip: Option<bool>,
    pub swap: bool,
}

/// A joint between two occurrences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    pub id: u64,
    pub name: String,
    pub kind: JointKind,
    pub a: JointOrigin,
    pub b: JointOrigin,
    /// Current values of the joint's degrees of freedom.
    #[serde(default)]
    pub values: Vec<f64>,
    /// Per value: (min, max) limits.
    #[serde(default)]
    pub limits: Vec<Option<(f64, f64)>>,
    /// Don't mate: B's z along A's instead of against it (by default the origins mate, as two
    /// faces meeting).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
    /// Distance from A's frame to B's along z, and a turn about it (radians).
    #[serde(default)]
    pub offset: f64,
    /// Offsets along A's frame x and y, applied before the joint's motion.
    /// Older designs keep their saved A frame and have no additional lateral offset.
    #[serde(default)]
    pub offset_xy: [f64; 2],
    #[serde(default)]
    pub angle: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suppressed: bool,
    /// The expressions the offset, the angle and the values were typed as: they are worked out
    /// again whenever the design changes, so a joint follows the parameters it is defined by.
    #[serde(default, skip_serializing_if = "JointExprs::is_empty")]
    pub exprs: JointExprs,
    /// The values Capture Position saved, which Revert Position puts the joint back to. None in
    /// files from before captured joint values: such a joint keeps its values on Revert Position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured: Option<Vec<f64>>,
    /// Baseline DOF values before timeline `CapturePosition` features are applied.
    /// `None` in legacy designs and for joints never captured or overridden by `CapturePosition`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_values: Option<Vec<f64>>,
    /// Baseline DOF expressions before timeline `CapturePosition` features are applied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_exprs: Vec<Option<String>>,
    /// The `CapturePosition` marker the joint holds from (#26617): the timeline before it builds
    /// with the joint's parts where they stood before it was made. `None` (older designs, joints
    /// that moved nothing as they were made) and a marker that is gone or suppressed hold it from
    /// the start of the timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_at: Option<u64>,
    /// The assembly constraint it was made as; `None` for a joint made as a joint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint: Option<Constraint>,
    /// A mate between two planar faces asked to centre them: the two faces' centres meet, as a
    /// Planar joint puts them, so the part moves sideways as well as across the gap. Off by
    /// default: a mate only closes the gap along the faces' normal and keeps the part's in-plane
    /// position (#14939).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub center_faces: bool,
    /// Per value: what a simulator reads (`JointDynamics`). The joint solver does not use them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dynamics: Vec<Option<JointDynamics>>,
    /// A revolute joint turns B the other way round for the same value (#33564). Off by default:
    /// a larger value turns B anticlockwise seen against A's z. Read through [`Joint::turns_back`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse: bool,
}

impl Joint {
    /// Whether larger values turn B clockwise about A's z: a revolute joint with `reverse`.
    pub fn turns_back(&self) -> bool {
        self.reverse && self.kind == JointKind::Revolute
    }

    /// The placement whose assembly holds this joint: the deepest occurrence both its sides are
    /// inside, or 0 for the design itself. A joint between two parts inside a subassembly is the
    /// subassembly's; one from the design to a part inside it is the design's.
    ///
    /// A side's way down from the design is its occurrence's parent placements, each through its
    /// component's first placement ([`Document::first_path`], as a side is placed), then the
    /// occurrences the side names ([`JointOrigin::occurrences`]: its own and the copies inside a
    /// linked subassembly). When the two ways are one, that placement holds both ends on its own
    /// bodies, and the one above it owns the joint.
    pub fn owner(&self, doc: &Document) -> u64 {
        self.owner_path(doc).last().copied().unwrap_or(0)
    }

    /// The placement path down to [`Joint::owner`]: empty for a joint of the design itself.
    pub fn owner_path(&self, doc: &Document) -> Vec<u64> {
        self.attaches(doc).0
    }

    /// [`Joint::owner_path`], and on each side the placement one level below the owner that the
    /// joint attaches: a part or subassembly placed in the owning assembly. `None` for a side on
    /// the owner's own bodies.
    pub fn attaches(&self, doc: &Document) -> (Vec<u64>, Option<u64>, Option<u64>) {
        let (mut a, b) = self.side_paths(doc);
        let mut shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        if shared == a.len() && shared == b.len() {
            shared = shared.saturating_sub(1);
        }
        let (at_a, at_b) = (a.get(shared).copied(), b.get(shared).copied());
        a.truncate(shared);
        (a, at_a, at_b)
    }

    /// Each side's way down from the design, as [`Joint::owner_path`] reads it: its occurrence's
    /// parent placements (each through its component's first placement), then the occurrences
    /// the side names. Empty for a side on the design's own bodies.
    fn side_paths(&self, doc: &Document) -> (Vec<u64>, Vec<u64>) {
        let way = |side: &JointOrigin| -> Vec<u64> {
            let mut path = doc.occurrences.iter().find(|o| o.id == side.occurrence).map(|o| doc.first_path(o.parent)).unwrap_or_default();
            path.extend(side.occurrences().filter(|o| *o != 0));
            path
        };
        (way(&self.a), way(&self.b))
    }

    /// Whether either side of the joint refers to one of these occurrences.
    pub fn uses_any_occurrence(&self, occurrences: &BTreeSet<u64>) -> bool {
        !occurrences.is_empty() && self.a.occurrences().chain(self.b.occurrences()).any(|o| occurrences.contains(&o))
    }

    /// Whether its values start where its parts are when it is made or changed, so B moves no
    /// further than the joint needs: a relation, or any joint made as an assembly constraint.
    pub fn starts_where_it_is(&self) -> bool {
        self.kind.is_relation() || self.constraint.is_some()
    }

    /// A's attachment frame with its lateral offsets, in the frame's coordinate space.
    /// Applying the offset here keeps its origin fixed while a revolute joint turns.
    pub fn lateral_frame_a(&self, frame: Mat) -> Mat {
        if self.offset_xy == [0.0; 2] {
            return frame;
        }
        let mut offset = IDENTITY;
        offset[3][0] = self.offset_xy[0];
        offset[3][1] = self.offset_xy[1];
        mat_mul(&frame, &offset)
    }

    /// The frame the joint's values turn and move B about and along: [`Joint::lateral_frame_a`],
    /// turned over ([`half_turn_x`]) for a joint that turns the other way. [`flip_of`] turns it back
    /// before the offset, the angle and the mate, so whatever reads the two together (the solve,
    /// drags, motion, exports) has the direction, and at 0 B is where it is without it.
    pub fn offset_frame_a(&self, frame: Mat) -> Mat {
        let frame = self.lateral_frame_a(frame);
        if self.turns_back() { cad_geom::affine::concat(&half_turn_x(), &frame) } else { frame }
    }
}

/// The largest effort, velocity, damping or friction a joint can hold.
pub const MAX_DYNAMICS: f64 = 1e9;

/// What a simulator needs to know about one joint value, in SI: effort in N or N m, velocity in
/// m/s or rad/s, damping in N s/m or N m s/rad, friction in N or N m.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct JointDynamics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damping: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction: Option<f64>,
    /// The rotor inertia a motor adds at the joint, seen through its gearing: kg m² (a turning
    /// value) or kg (a sliding one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armature: Option<f64>,
    /// A position drive: a motor holding the value at its target, its output limited by `effort`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drive: Option<JointDrive>,
}

/// A position drive on one joint value, in SI: its output is `stiffness · (target − value) −
/// damping · speed`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct JointDrive {
    /// N m/rad or N/m.
    pub stiffness: f64,
    /// N m s/rad or N s/m.
    #[serde(default)]
    pub damping: f64,
    /// rad or m.
    #[serde(default)]
    pub target: f64,
}

impl JointDynamics {
    /// Without the values a hand-edited file could hold that no command accepts.
    pub fn sane(&self) -> JointDynamics {
        let positive = |x: &f64| x.is_finite() && *x > 0.0 && *x <= MAX_DYNAMICS;
        let not_negative = |x: &f64| x.is_finite() && *x >= 0.0 && *x <= MAX_DYNAMICS;
        JointDynamics {
            effort: self.effort.filter(positive),
            velocity: self.velocity.filter(positive),
            damping: self.damping.filter(not_negative),
            friction: self.friction.filter(not_negative),
            armature: self.armature.filter(not_negative),
            drive: self
                .drive
                .filter(|d| not_negative(&d.stiffness) && not_negative(&d.damping) && d.target.is_finite() && d.target.abs() <= MAX_DYNAMICS),
        }
    }
}

/// Expressions a joint's numbers follow (over the design's parameters): the lateral offsets, the
/// axial offset (lengths), the angle and each value (angles or lengths as the joint's values are).
/// A number typed in place of one drops it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct JointExprs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_x: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_y: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<String>,
    /// By value index, as in `Joint::values`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<Option<String>>,
    /// The minimum and maximum of each value's limits, by value index as in `Joint::limits`
    /// (in the units of the value: angles or lengths).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<[Option<String>; 2]>,
}

impl JointExprs {
    pub fn is_empty(&self) -> bool {
        self.offset_x.is_none()
            && self.offset_y.is_none()
            && self.offset.is_none()
            && self.angle.is_none()
            && self.values.iter().all(Option::is_none)
            && self.limits.iter().all(|l| l == &[None, None])
    }

    /// The expressions the minimum and maximum of value `i`'s limits follow.
    pub fn limit(&self, i: usize) -> [Option<&str>; 2] {
        self.limits.get(i).map_or([None, None], |[lo, hi]| [lo.as_deref(), hi.as_deref()])
    }

    /// Value `i`'s limits follow `e` (or nothing).
    pub fn set_limit(&mut self, i: usize, e: [Option<String>; 2]) {
        if e != [None, None] && self.limits.len() <= i {
            self.limits.resize(i + 1, [None, None]);
        }
        if let Some(slot) = self.limits.get_mut(i) {
            *slot = e;
        }
        while self.limits.last().is_some_and(|l| l == &[None, None]) {
            self.limits.pop();
        }
    }

    /// The expression value `i` follows.
    pub fn value(&self, i: usize) -> Option<&str> {
        self.values.get(i).and_then(Option::as_deref)
    }

    /// Value `i` follows `e` (or nothing).
    pub fn set_value(&mut self, i: usize, e: Option<String>) {
        if e.is_some() && self.values.len() <= i {
            self.values.resize(i + 1, None);
        }
        if let Some(slot) = self.values.get_mut(i) {
            *slot = e;
        }
        while self.values.last().is_some_and(Option::is_none) {
            self.values.pop();
        }
    }
}

/// Largest offset or value an expression may give a joint (mm, or radians for an angle).
pub(crate) const MAX_EXPR_VALUE: f64 = 1e9;

#[cfg(test)]
thread_local! {
    /// Test counters: asks of [`Params::values`] (each was a `param_values()` before) and evaluations.
    pub(crate) static PARAM_USES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static PARAM_EVALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter: joint origins on a part's bodies looked up and not found.
    pub(crate) static FAILED_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test counter: motion links followed from one value or joint to the next ([`link_chains`],
    /// [`add_driven_joints`]).
    static LINKS_FOLLOWED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

thread_local! {
    /// While a capture step solves its joints ([`keep_failures`]): the digest of what a failed
    /// origin lookup reads of the design besides the model ([`lookup_digest`]).
    static FAILURE_SCOPE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// Whether an origin resolved on this thread looked for a face on every body of the model, as
    /// it does for a name the side's own component lacks (`face::named_face`), and the components of the
    /// bodies it was found on then: where they stand decides the origin's place.
    static LOOKED_EVERYWHERE: std::cell::RefCell<Option<Vec<u64>>> = const { std::cell::RefCell::new(None) };
    /// Whether an origin resolved on this thread was found on a body only because this solve keeps the
    /// side's part still ([`kept_still`]): another solve can keep another part, so it is not kept.
    static FOUND_FOR_THIS_SOLVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many origins resolved on this thread were found on another component's body, whose place in
    /// the design then gives theirs ([`face::seen_from`]), looked for or kept from when they were: a
    /// layout made with one reads where the parts stand ([`KeptLayout`]).
    static FOUND_ON_ANOTHER_PART: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// While a solve runs: the occurrences it keeps still though they aren't grounded ([`kept_still`]),
    /// once they were asked for.
    static KEPT_STILL: std::cell::RefCell<Option<Option<std::rc::Rc<BTreeSet<u64>>>>> = const { std::cell::RefCell::new(None) };
    /// Whether the solves on this thread may keep their failed lookups with the model states.
    static KEEP_FAILURES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Lets the solves on this thread keep the origins they fail to find with the model state they
/// read ([`ModelState::origin_failures`]), until the guard is dropped. Only for states no one
/// changes in place: a capture step's, which the evaluation holds shared.
pub(crate) fn keep_failures() -> KeepFailures {
    KeepFailures(KEEP_FAILURES.replace(true))
}

/// The guard [`keep_failures`] returns.
pub(crate) struct KeepFailures(bool);

impl Drop for KeepFailures {
    fn drop(&mut self) {
        KEEP_FAILURES.set(self.0);
    }
}

/// Puts back the failure scope a solve found when it ends.
struct FailureScope(Option<u64>);

impl Drop for FailureScope {
    fn drop(&mut self) {
        FAILURE_SCOPE.set(self.0);
    }
}

/// While it lives, [`kept_still`] works its answer out once: for the design of one solve.
struct KeptStillScope(Option<Option<std::rc::Rc<BTreeSet<u64>>>>);

impl KeptStillScope {
    /// `known`: the answer, where the solve has it already.
    fn new(known: Option<BTreeSet<u64>>) -> Self {
        KeptStillScope(KEPT_STILL.replace(Some(known.map(std::rc::Rc::new))))
    }
}

impl Drop for KeptStillScope {
    fn drop(&mut self) {
        KEPT_STILL.set(self.0.take());
    }
}

/// What a failed origin lookup reads of `doc` besides the model and the origin's own key: the
/// component of each occurrence and feature, which occurrences are grounded and which the joints join,
/// the bodies moved to other components and their offsets, and the linked components
/// (`face::named_face` looks on the whole model for a name its component lacks).
fn lookup_digest(doc: &Document) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for o in &doc.occurrences {
        (o.id, o.component, o.parent, o.grounded).hash(&mut h);
    }
    for j in &doc.assembly.joints {
        (j.id, j.a.occurrence, j.b.occurrence, j.suppressed).hash(&mut h);
    }
    for f in &doc.features {
        (f.id, f.component).hash(&mut h);
    }
    doc.body_components.hash(&mut h);
    for (name, m) in &doc.body_offsets {
        name.hash(&mut h);
        m.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
    }
    for (c, link) in &doc.links {
        (c, link.feature).hash(&mut h);
    }
    h.finish()
}

/// A design's parameter values, worked out the first time an expression names one and kept for
/// the next: a pass over the joints works out every joint's expressions again, and each would
/// otherwise evaluate every parameter of the design anew.
pub struct Params<'a> {
    doc: &'a Document,
    vals: std::cell::OnceCell<BTreeMap<String, crate::expr::Value>>,
    /// The values features are evaluated with, which add the design's length unit: a plane is read
    /// with these, as the rebuild reads it (`1 - w` in an inch design is in inches).
    feature_vals: std::cell::OnceCell<BTreeMap<String, crate::expr::Value>>,
}

impl<'a> Params<'a> {
    pub fn new(doc: &'a Document) -> Params<'a> {
        Params { doc, vals: std::cell::OnceCell::new(), feature_vals: std::cell::OnceCell::new() }
    }

    /// Every parameter's value, as `doc.param_values()` gives them, worked out once (`doc` is
    /// borrowed for as long as `self` lives, so it cannot change in between).
    pub(crate) fn values(&self) -> &BTreeMap<String, crate::expr::Value> {
        #[cfg(test)]
        PARAM_USES.with(|n| n.set(n.get() + 1));
        self.once()
    }

    /// Every parameter's value as the features read them ([`Document::evaluation_values`]), worked
    /// out once: for planes, whose offsets a bare number beside a parameter gives in the design's unit.
    pub(crate) fn plane_values(&self) -> &BTreeMap<String, crate::expr::Value> {
        self.feature_vals.get_or_init(|| self.doc.evaluation_values())
    }

    fn once(&self) -> &BTreeMap<String, crate::expr::Value> {
        self.vals.get_or_init(|| {
            #[cfg(test)]
            PARAM_EVALS.with(|n| n.set(n.get() + 1));
            self.doc.param_values().0
        })
    }

    /// What [`Document::eval`] gives for `e`.
    pub fn eval(&self, e: &str, kind: crate::expr::Kind) -> Result<f64> {
        crate::expr::eval_with(e, &|n| self.once().get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))))?.to_kind(kind)
    }

    /// Evaluate `e` to `kind` with extra local bindings (e.g. `step`, `t`) shadowing parameters.
    pub fn eval_with_vars(&self, e: &str, kind: crate::expr::Kind, vars: &[(&str, crate::expr::Value)]) -> Result<f64> {
        crate::expr::eval_with_vars(e, vars, &|n| self.once().get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))))?
            .to_kind(kind)
    }
}

/// A joint's lateral offsets, axial offset, angle and values worked out from its expressions
/// (those without one keep their numbers), or why one can't be: an unknown name, a wrong unit, or
/// a number too large.
pub fn expressed(params: &Params, j: &Joint) -> Result<([f64; 2], f64, f64, Vec<f64>)> {
    let eval = |e: &str, kind: crate::expr::Kind, what: &str| -> Result<f64> {
        let v = params.eval(e, kind).map_err(|err| DocError::Invalid(format!("joint {}: {what} `{e}`: {err}", j.name)))?;
        if v.is_finite() && v.abs() < MAX_EXPR_VALUE { Ok(v) } else { Err(DocError::Invalid(format!("joint {}: {what} `{e}` gives {v}", j.name))) }
    };
    let x = &j.exprs;
    let offset_x = match &x.offset_x {
        Some(e) => eval(e, crate::expr::Kind::Length, "offset_x")?,
        None => j.offset_xy[0],
    };
    let offset_y = match &x.offset_y {
        Some(e) => eval(e, crate::expr::Kind::Length, "offset_y")?,
        None => j.offset_xy[1],
    };
    let offset = match &x.offset {
        Some(e) => eval(e, crate::expr::Kind::Length, "offset")?,
        None => j.offset,
    };
    let angle = match &x.angle {
        Some(e) => eval(e, crate::expr::Kind::Angle, "angle")?,
        None => j.angle,
    };
    let mut values = j.values.clone();
    for (i, e) in x.values.iter().enumerate().take(j.kind.dofs().len()) {
        let Some(e) = e else { continue };
        let kind = if j.kind.is_angle(i) { crate::expr::Kind::Angle } else { crate::expr::Kind::Length };
        let name = j.kind.dofs().get(i).copied().unwrap_or("value");
        let v = eval(e, kind, name)?;
        if values.len() <= i {
            values.resize(i + 1, 0.0);
        }
        if let Some(slot) = values.get_mut(i) {
            *slot = v;
        }
    }
    Ok(([offset_x, offset_y], offset, angle, values))
}

/// A joint's limits worked out from their expressions (an end without one keeps its number), or
/// why they can't be: an unknown name, a wrong unit, a number too large, or a minimum that comes
/// out above the maximum.
pub fn expressed_limits(params: &Params, j: &Joint) -> Result<Vec<Option<(f64, f64)>>> {
    let mut limits = j.limits.clone();
    for (i, ends) in j.exprs.limits.iter().enumerate().take(j.kind.dofs().len()) {
        if ends == &[None, None] {
            continue;
        }
        let kind = if j.kind.is_angle(i) { crate::expr::Kind::Angle } else { crate::expr::Kind::Length };
        let name = j.kind.dofs().get(i).copied().unwrap_or("value");
        let (lo, hi) = limits.get(i).copied().flatten().unwrap_or((0.0, 0.0));
        let mut ends_now = [lo, hi];
        for ((e, slot), which) in ends.iter().zip(ends_now.iter_mut()).zip(["minimum", "maximum"]) {
            let Some(e) = e else { continue };
            let v = params.eval(e, kind).map_err(|err| DocError::Invalid(format!("joint {}: {name} {which} `{e}`: {err}", j.name)))?;
            if !(v.is_finite() && v.abs() < MAX_EXPR_VALUE) {
                return Err(DocError::Invalid(format!("joint {}: {name} {which} `{e}` gives {v}", j.name)));
            }
            *slot = v;
        }
        let [lo, hi] = ends_now;
        if lo > hi {
            return Err(DocError::Invalid(format!("joint {}: {name} limits: the minimum comes out above the maximum", j.name)));
        }
        if limits.len() <= i {
            limits.resize(i + 1, None);
        }
        if let Some(slot) = limits.get_mut(i) {
            *slot = Some((lo, hi));
        }
    }
    Ok(limits)
}

/// Values the loop solver leaves alone: those a motion link sets and those an expression does.
fn set_values(asm: &Assembly) -> BTreeSet<(u64, usize)> {
    let mut set: BTreeSet<(u64, usize)> = asm.links.iter().map(|l| (l.b, l.ib)).collect();
    for j in &asm.joints {
        set.extend(j.exprs.values.iter().enumerate().filter(|(_, e)| e.is_some()).map(|(i, _)| (j.id, i)));
    }
    set
}

/// Value of joint `b` (index `ib`) = ratio · value of joint `a` (index `ia`) + offset, or for a
/// cam, its `lift` table at a's value + offset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionLink {
    pub a: u64,
    #[serde(default)]
    pub ia: usize,
    pub b: u64,
    #[serde(default)]
    pub ib: usize,
    pub ratio: f64,
    #[serde(default)]
    pub offset: f64,
    /// The expression the offset was typed as (over the design's parameters, in b's units: an
    /// angle or a length), so the offset follows a parameter change; `None` for a number. Only a
    /// plain link (no coupling) has one: a coupling's offset is where its gears met.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_expr: Option<String>,
    /// Gears, a rack and pinion, a screw or a cam: what the ratio (or a cam's table) comes from.
    /// It is worked out from it again whenever the design changes (`coupling_values`), so it
    /// follows the radii, the pitch and the cam's profile; the last one worked out is kept in
    /// `ratio` and `lift`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coupling: Option<Coupling>,
    /// A cam's follower values over one turn of a (`cam::CAM_SAMPLES` of them, in b's units, the
    /// offset left out); empty for every other link.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lift: Vec<f64>,
    /// The link is a cam of a linked design, between the joints a flexible occurrence of that
    /// design has here: b follows `lift`, the table that design worked out. It has no `coupling`
    /// in this design, since the cam's profile is that design's geometry, so the table is not
    /// worked out again here: Update Links reads it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carried_cam: bool,
}

impl MotionLink {
    /// The follower's value is `ratio · a + offset`; a cam's comes from its table.
    pub fn coupling_is_linear(&self) -> bool {
        !self.is_cam()
    }

    /// Whether b follows a table: a cam of this design, or one carried from a linked design.
    pub fn is_cam(&self) -> bool {
        self.carried_cam || matches!(self.coupling, Some(Coupling::Cam(_)))
    }

    /// b's value for a's value `x` (before b's limits). A cam's table that is not whole (a
    /// hand-edited file) gives no value, so b keeps where it is; a table on any other link is
    /// not read.
    pub fn follow(&self, x: f64) -> f64 {
        match self.is_cam() {
            true if self.lift.len() == cam::CAM_SAMPLES => cam::lift_at(&self.lift, x) + self.offset,
            true => f64::NAN,
            false => self.ratio * x + self.offset,
        }
    }
}

/// A length a coupling's ratio comes from: millimetres, an expression over the design's
/// parameters, or the radius of the round face picked on an occurrence (a circle-centre snap,
/// found again on every solve like a joint origin).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Size {
    Length(f64),
    Expr(String),
    Circle(JointOrigin),
}

/// The geometry a motion link's ratio comes from. `reverse` turns the follower the other way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Coupling {
    /// Two gears on revolute joints, `ra` on a's and `rb` on b's (pitch radii, or any two lengths
    /// in their proportion such as tooth counts): b turns ra/rb as far as a, the other way round,
    /// or the same way when one is an internal (ring) gear.
    Gear {
        ra: Size,
        rb: Size,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        internal: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reverse: bool,
    },
    /// A pinion of pitch radius `radius` on a revolute joint and a rack on a slider: the rack
    /// travels the radius times the pinion's turn in radians (either joint may drive).
    RackPinion {
        radius: Size,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reverse: bool,
    },
    /// A screw: the travel advances `pitch` per turn (a cylindrical joint's angle and distance,
    /// or a revolute joint and a slider). Right-handed unless reversed.
    Screw {
        pitch: Size,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reverse: bool,
    },
    /// A cam on a revolute joint (a) and its follower (b, a slider or a revolute): b rides the
    /// cam's profile (`joints_cam.rs`).
    Cam(cam::Cam),
}

impl Coupling {
    /// The lengths the ratio comes from: a's gear and b's, the pinion's radius, the pitch, or a
    /// cam's roller radius.
    pub fn sizes(&self) -> Vec<&Size> {
        match self {
            Coupling::Gear { ra, rb, .. } => vec![ra, rb],
            Coupling::RackPinion { radius: s, .. } | Coupling::Screw { pitch: s, .. } => vec![s],
            Coupling::Cam(c) => match &c.follower {
                cam::Follower::Roller { radius } => vec![radius],
                _ => Vec::new(),
            },
        }
    }

    pub fn sizes_mut(&mut self) -> Vec<&mut Size> {
        match self {
            Coupling::Gear { ra, rb, .. } => vec![ra, rb],
            Coupling::RackPinion { radius: s, .. } | Coupling::Screw { pitch: s, .. } => vec![s],
            Coupling::Cam(c) => match &mut c.follower {
                cam::Follower::Roller { radius } => vec![radius],
                _ => Vec::new(),
            },
        }
    }
}

/// Largest length a coupling takes (mm).
const MAX_SIZE: f64 = 1e7;

/// A coupling length in millimetres: positive and finite.
fn size_of(doc: &Document, st: &ModelState, s: &Size) -> Result<f64> {
    let v = match s {
        Size::Length(v) => *v,
        Size::Expr(e) => doc.eval(e, crate::expr::Kind::Length)?,
        Size::Circle(o) => circle_at(doc, st, o)?.radius,
    };
    if v.is_finite() && v > 1e-9 && v <= MAX_SIZE {
        Ok(v)
    } else {
        Err(DocError::Invalid(format!("a gear, rack, screw or roller needs a positive length, not {v}")))
    }
}

/// The ratio a link's coupling gives it (b's value per a's, in radians and mm) and a cam's table
/// (`MotionLink::lift`; empty for the others), worked out from the geometry and parameters it is
/// defined by; `None` for a plain link.
pub fn coupling_values(doc: &Document, st: &ModelState, l: &MotionLink) -> Option<Result<(f64, Vec<f64>)>> {
    l.coupling.as_ref().map(|c| match c {
        Coupling::Cam(c) => cam::table(doc, st, l, c).map(|t| (1.0, t)),
        c => coupled(doc, st, l, c).map(|r| (r, Vec::new())),
    })
}

fn coupled(doc: &Document, st: &ModelState, l: &MotionLink, c: &Coupling) -> Result<f64> {
    let angle = |id: u64, i: usize| doc.assembly.joints.iter().find(|j| j.id == id).is_some_and(|j| j.kind.is_angle(i));
    let (turn_a, turn_b) = (angle(l.a, l.ia), angle(l.b, l.ib));
    // Travel per radian, for a turn coupled to a travel either way round.
    let travel = |k: f64| match (turn_a, turn_b) {
        (true, false) => Ok(k),
        (false, true) => Ok(1.0 / k),
        _ => Err(DocError::Invalid("a rack or a screw couples a turn and a travel".into())),
    };
    let sign = |reverse: bool| if reverse { -1.0 } else { 1.0 };
    match c {
        Coupling::Gear { ra, rb, internal, reverse } => {
            if !(turn_a && turn_b) {
                return Err(DocError::Invalid("gears couple two turns".into()));
            }
            Ok(size_of(doc, st, ra)? / size_of(doc, st, rb)? * sign(!internal) * sign(*reverse))
        }
        Coupling::RackPinion { radius, reverse } => Ok(travel(size_of(doc, st, radius)?)? * sign(*reverse)),
        Coupling::Screw { pitch, reverse } => Ok(travel(size_of(doc, st, pitch)? / std::f64::consts::TAU)? * sign(*reverse)),
        // A cam's follower follows its table (`coupling_values`), not a ratio.
        Coupling::Cam(_) => Ok(1.0),
    }
}

/// Joints, joint origins and motion links of a design.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Assembly {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joints: Vec<Joint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<NamedOrigin>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<MotionLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contact_sets: Vec<crate::motion::ContactSet>,
    /// Pairs of parts that touch or overlap by design (#32248).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intended_contacts: Vec<crate::motion::IntendedContact>,
    /// The clashes still to be dealt with, and the last saved check (#39281).
    #[serde(default, skip_serializing_if = "crate::clash_review::ClashReview::is_empty")]
    pub clash_review: crate::clash_review::ClashReview,
    /// Contact sets take effect.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub contact_enabled: bool,
    /// Every occurrence is in contact with every other (Enable All Contact).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub contact_all: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub studies: Vec<crate::motion::MotionStudy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traces: Vec<crate::motion::MotionTrace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exploded: Vec<crate::motion::ExplodedView>,
    /// The parts an import placed, each group held where they are by one record rather than a
    /// rigid joint per placement (`rigid-groups`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rigid_groups: Vec<RigidGroup>,
    /// The bill of materials views numbered, with their saved item numbers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub item_numbers: Vec<crate::bom::ItemNumbers>,
    /// Where the flexible occurrences of linked subassemblies have their own copies of the
    /// occurrences inside them ([`placed`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub poses: Vec<PlacedPose>,
    /// Occurrences placed as the mirror image of others, following them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mirrors: Vec<crate::occurrence_mirror::OccurrenceMirror>,
}

impl Snap {
    /// Have a face's centre read from its mesh (`Snap::FaceCenter`'s `mesh_centre`), also where it
    /// is the inner snap of a between-faces origin.
    fn keep_mesh_centre(&mut self) {
        match self {
            Snap::FaceCenter { mesh_centre, .. } => *mesh_centre = true,
            Snap::BetweenFaces { snap: Some(inner), .. } => inner.keep_mesh_centre(),
            _ => {}
        }
    }
}

impl Assembly {
    /// Keep every origin at a face's centre where a build before #34711 had it: on a face with
    /// curved edges it took the centre from the face's mesh, short of the exact one by the chords'
    /// error (0.44 mm on a half disc of radius 500, #39653). For a design such a build saved, as it
    /// is read.
    pub(crate) fn keep_mesh_centres(&mut self) {
        let sides = self.joints.iter_mut().flat_map(|j| [&mut j.a, &mut j.b]);
        let named = self.origins.iter_mut().map(|o| &mut o.origin);
        let tips = self.links.iter_mut().filter_map(|l| match &mut l.coupling {
            Some(Coupling::Cam(cam)) => cam.tip.as_mut(),
            _ => None,
        });
        let traced = self.traces.iter_mut().map(|t| &mut t.point);
        for origin in sides.chain(named).chain(tips).chain(traced) {
            origin.snap.keep_mesh_centre();
        }
    }

    /// Every expression the joints, motion links, traces and motion studies keep, with the joint
    /// (or the driven joint of a link) and what it sets: `offset`, `angle`, a value's name, a
    /// coupling's length, a trace bound, or a motion study step.
    pub fn exprs(&self) -> Vec<(u64, String, &str)> {
        let mut out = Vec::new();
        for j in &self.joints {
            let x = &j.exprs;
            out.extend(x.offset_x.as_deref().map(|e| (j.id, "offset_x".to_string(), e)));
            out.extend(x.offset_y.as_deref().map(|e| (j.id, "offset_y".to_string(), e)));
            out.extend(x.offset.as_deref().map(|e| (j.id, "offset".to_string(), e)));
            out.extend(x.angle.as_deref().map(|e| (j.id, "angle".to_string(), e)));
            for (i, e) in x.values.iter().enumerate() {
                if let Some(e) = e {
                    out.push((j.id, j.kind.dofs().get(i).copied().unwrap_or("value").to_string(), e.as_str()));
                }
            }
            for (i, ends) in x.limits.iter().enumerate() {
                let name = j.kind.dofs().get(i).copied().unwrap_or("value");
                for (e, which) in ends.iter().zip(["minimum", "maximum"]) {
                    if let Some(e) = e {
                        out.push((j.id, format!("{name} {which}"), e.as_str()));
                    }
                }
            }
            for (i, e) in j.base_exprs.iter().enumerate() {
                if let Some(e) = e
                    && x.value(i) != Some(e.as_str())
                {
                    out.push((j.id, format!("{} (before capture)", j.kind.dofs().get(i).copied().unwrap_or("value")), e.as_str()));
                }
            }
        }
        for l in &self.links {
            out.extend(l.offset_expr.as_deref().map(|e| (l.b, "link offset".to_string(), e)));
            for s in l.coupling.as_ref().map(Coupling::sizes).unwrap_or_default() {
                if let Size::Expr(e) = s {
                    out.push((l.b, "coupling".to_string(), e.as_str()));
                }
            }
        }
        for trace in &self.traces {
            if let crate::motion::TraceMotion::Joint { joint, from, to, .. } = &trace.motion {
                for (label, value) in [("from", from), ("to", to)] {
                    if let serde_json::Value::String(e) = value {
                        out.push((*joint, format!("trace {} {label}", trace.sketch), e.as_str()));
                    }
                }
            }
        }
        for study in &self.studies {
            for key in &study.keys {
                for ((step, _), expr) in key.points.iter().zip(&key.exprs) {
                    if let Some(e) = expr.as_deref() {
                        out.push((key.joint, format!("motion study {} step {step}", study.name), e));
                    }
                }
            }
        }
        out
    }

    /// The expressions of `exprs`, to rewrite (a renamed parameter).
    pub fn exprs_mut(&mut self) -> Vec<&mut String> {
        let mut out = Vec::new();
        for j in &mut self.joints {
            let x = &mut j.exprs;
            out.extend(x.offset_x.as_mut());
            out.extend(x.offset_y.as_mut());
            out.extend(x.offset.as_mut());
            out.extend(x.angle.as_mut());
            out.extend(x.values.iter_mut().flatten());
            out.extend(x.limits.iter_mut().flatten().flatten());
            out.extend(j.base_exprs.iter_mut().flatten());
        }
        for l in &mut self.links {
            out.extend(l.offset_expr.as_mut());
            for s in l.coupling.as_mut().map(Coupling::sizes_mut).unwrap_or_default() {
                if let Size::Expr(e) = s {
                    out.push(e);
                }
            }
        }
        for trace in &mut self.traces {
            if let crate::motion::TraceMotion::Joint { from, to, .. } = &mut trace.motion {
                for value in [from, to] {
                    if let serde_json::Value::String(e) = value {
                        out.push(e);
                    }
                }
            }
        }
        for study in &mut self.studies {
            for key in &mut study.keys {
                out.extend(key.exprs.iter_mut().flatten());
            }
        }
        out
    }

    /// Segment curve formulas across all motion studies (local `step` / `t` variables are excluded
    /// when checking parameter usage or renaming parameters named `step` / `t`).
    pub fn study_curve_exprs(&self) -> Vec<&str> {
        self.studies.iter().flat_map(|s| &s.keys).flat_map(|k| k.curves.iter().flatten()).map(String::as_str).collect()
    }

    /// Mutable references to all segment curve formulas across motion studies.
    pub fn study_curve_exprs_mut(&mut self) -> Vec<&mut String> {
        self.studies.iter_mut().flat_map(|s| &mut s.keys).flat_map(|k| k.curves.iter_mut().flatten()).collect()
    }

    /// Whether there is nothing here to save: `Document::assembly` is left out of a design file
    /// then. Every field has to be asked, or a design that has only that one loses it on save.
    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
            && self.origins.is_empty()
            && self.links.is_empty()
            && self.contact_sets.is_empty()
            && self.intended_contacts.is_empty()
            && self.clash_review.is_empty()
            && !self.contact_enabled
            && !self.contact_all
            && self.studies.is_empty()
            && self.traces.is_empty()
            && self.exploded.is_empty()
            && self.rigid_groups.is_empty()
            && self.item_numbers.is_empty()
            && self.poses.is_empty()
            && self.mirrors.is_empty()
    }
}

/// A frame: origin and orthonormal axes, as a transform (local → parent).
fn frame(o: Vec3, z: Vec3, x: Option<Vec3>) -> Option<Mat> {
    frame_with_x_policy(o, z, x, false)
}

fn frame_with_x_policy(o: Vec3, z: Vec3, x: Option<Vec3>, strict_x: bool) -> Option<Mat> {
    let z = z.normalized()?;
    let projected_x = x.and_then(|x| (x - z * x.dot(z)).normalized());
    let x = if strict_x { projected_x? } else { projected_x.unwrap_or_else(|| z.any_perp()) };
    let y = z.cross(x).normalized()?;
    Some([[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [o.x, o.y, o.z, 1.0]])
}

fn rot_z(a: f64) -> Mat {
    let (s, c) = a.det_sin_cos();
    [[c, s, 0.0, 0.0], [-s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
}
fn rot_x(a: f64) -> Mat {
    let (s, c) = a.det_sin_cos();
    [[1.0, 0.0, 0.0, 0.0], [0.0, c, s, 0.0], [0.0, -s, c, 0.0], [0.0, 0.0, 0.0, 1.0]]
}
fn rot_y(a: f64) -> Mat {
    let (s, c) = a.det_sin_cos();
    [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]]
}
fn shift(x: f64, y: f64, z: f64) -> Mat {
    let mut m = IDENTITY;
    m[3] = [x, y, z, 1.0];
    m
}

/// The joint's motion in A's frame for its values.
pub fn motion(kind: JointKind, q: &[f64]) -> Mat {
    let v = |i: usize| q.get(i).copied().unwrap_or(0.0);
    match kind {
        JointKind::Rigid => IDENTITY,
        JointKind::Revolute => rot_z(v(0)),
        JointKind::Slider => shift(0.0, 0.0, v(0)),
        JointKind::Cylindrical => mat_mul(&rot_z(v(0)), &shift(0.0, 0.0, v(1))),
        JointKind::PinSlot => mat_mul(&shift(v(1), 0.0, 0.0), &rot_z(v(0))),
        JointKind::Planar => mat_mul(&shift(v(0), v(1), 0.0), &rot_z(v(2))),
        JointKind::Ball => mat_mul(&mat_mul(&rot_z(v(0)), &rot_y(v(1))), &rot_z(v(2))),
        JointKind::Parallel => mat_mul(&shift(v(0), v(1), v(2)), &rot_z(v(3))),
        JointKind::Perpendicular | JointKind::Angle => mat_mul(&shift(v(0), v(1), v(2)), &rot_z(v(3))),
        // Their turn is about B's origin, after the offset (`tail`).
        JointKind::PointOnPlane => shift(v(0), v(1), 0.0),
        JointKind::PointOnLine => shift(0.0, 0.0, v(0)),
        JointKind::LineOnPlane => mat_mul(&shift(v(0), v(1), 0.0), &rot_z(v(2))),
    }
}

fn turn_zyx(yaw: f64, pitch: f64, roll: f64) -> Mat {
    mat_mul(&mat_mul(&rot_z(yaw), &rot_y(pitch)), &rot_x(roll))
}

/// What follows the mate (`flip_of`) in a joint's link: for a relation that tilts B's z, the tilt
/// and B's turn about its own z (`spin`); for a point relation, B's turn about its origin (yaw,
/// pitch and roll about z, y and x: free of gimbal lock at the start, all 0); nothing for the
/// other joints.
fn tail(j: &Joint, q: &[f64]) -> Mat {
    let v = |i: usize| q.get(i).copied().unwrap_or(0.0);
    match j.kind {
        JointKind::Perpendicular => mat_mul(&rot_x(std::f64::consts::FRAC_PI_2), &rot_z(v(4))),
        JointKind::Angle => mat_mul(&rot_x(j.angle), &rot_z(v(4))),
        JointKind::LineOnPlane => mat_mul(&rot_y(std::f64::consts::FRAC_PI_2), &rot_z(v(3))),
        JointKind::PointOnPlane => turn_zyx(v(2), v(3), v(4)),
        JointKind::PointOnLine => turn_zyx(v(1), v(2), v(3)),
        _ => IDENTITY,
    }
}

/// B's joint frame in A's for the joint's values: `M(q) · Flip · tail`.
fn link_of(j: &Joint, q: &[f64]) -> Mat {
    mat_mul(&mat_mul(&motion(j.kind, q), &flip_of(j)), &tail(j, q))
}

/// One factor of a joint's link (`link_of`): a fixed transform, or a turn about or a move along
/// one of the frame's axes (0, 1, 2: x, y, z) by one of the joint's values.
#[derive(Clone, Copy)]
enum LinkFactor {
    Fixed(Mat),
    Turn(usize, usize),
    Move(usize, usize),
}

/// The link's factors in order, their product `link_of` (a move along several axes split into
/// one per axis, which leaves the product as it is).
fn link_factors(j: &Joint) -> Vec<LinkFactor> {
    use LinkFactor::{Fixed, Move, Turn};
    let mut f = match j.kind {
        JointKind::Rigid => vec![],
        JointKind::Revolute => vec![Turn(2, 0)],
        JointKind::Slider => vec![Move(2, 0)],
        JointKind::Cylindrical => vec![Turn(2, 0), Move(2, 1)],
        JointKind::PinSlot => vec![Move(0, 1), Turn(2, 0)],
        JointKind::Planar | JointKind::LineOnPlane => vec![Move(0, 0), Move(1, 1), Turn(2, 2)],
        JointKind::Ball => vec![Turn(2, 0), Turn(1, 1), Turn(2, 2)],
        JointKind::Parallel | JointKind::Perpendicular | JointKind::Angle => vec![Move(0, 0), Move(1, 1), Move(2, 2), Turn(2, 3)],
        JointKind::PointOnPlane => vec![Move(0, 0), Move(1, 1)],
        JointKind::PointOnLine => vec![Move(2, 0)],
    };
    f.push(Fixed(flip_of(j)));
    f.extend(match j.kind {
        JointKind::Perpendicular => vec![Fixed(rot_x(std::f64::consts::FRAC_PI_2)), Turn(2, 4)],
        JointKind::Angle => vec![Fixed(rot_x(j.angle)), Turn(2, 4)],
        JointKind::LineOnPlane => vec![Fixed(rot_y(std::f64::consts::FRAC_PI_2)), Turn(2, 3)],
        JointKind::PointOnPlane => vec![Turn(2, 2), Turn(1, 3), Turn(0, 4)],
        JointKind::PointOnLine => vec![Turn(2, 1), Turn(1, 2), Turn(0, 3)],
        _ => vec![],
    });
    f
}

/// A factor's transform for the values `q`, and, when it turns or moves by value `i`, its
/// derivative by that value.
fn link_factor(f: LinkFactor, q: &[f64], i: usize) -> (Mat, Option<Mat>) {
    let v = |k: usize| q.get(k).copied().unwrap_or(0.0);
    match f {
        LinkFactor::Fixed(m) => (m, None),
        LinkFactor::Turn(axis, k) => {
            let a = v(k);
            let (s, c) = a.det_sin_cos();
            let o = [0.0; 4];
            // The turn (as `rot_x`, `rot_y`, `rot_z` build it) and its rate: each cosine's place
            // taken by minus the sine, each sine's by the cosine, the axis's own row and column 0.
            let (m, d) = match axis {
                0 => (rot_x(a), [o, [0.0, -s, c, 0.0], [0.0, -c, -s, 0.0], o]),
                1 => (rot_y(a), [[-s, 0.0, -c, 0.0], o, [c, 0.0, -s, 0.0], o]),
                _ => (rot_z(a), [[-s, c, 0.0, 0.0], [-c, -s, 0.0, 0.0], o, o]),
            };
            (m, (k == i).then_some(d))
        }
        LinkFactor::Move(axis, k) => {
            let mut m = IDENTITY;
            let mut d = [[0.0; 4]; 4];
            if let (Some(t), Some(dt)) = (m[3].get_mut(axis), d[3].get_mut(axis)) {
                *t = v(k);
                *dt = 1.0;
            }
            (m, (k == i).then_some(d))
        }
    }
}

/// The derivative of the joint's link (`link_of`) by its value `i`, by the product rule over its
/// factors.
fn link_slope(j: &Joint, q: &[f64], i: usize) -> Mat {
    let factors: Vec<(Mat, Option<Mat>)> = link_factors(j).into_iter().map(|f| link_factor(f, q, i)).collect();
    let mut sum = [[0.0; 4]; 4];
    for (k, (_, d)) in factors.iter().enumerate() {
        let Some(d) = d else { continue };
        let mut term = IDENTITY;
        for (l, (m, _)) in factors.iter().enumerate() {
            term = mat_mul(&term, if l == k { d } else { m });
        }
        for (s, t) in sum.iter_mut().flatten().zip(term.iter().flatten()) {
            *s += t;
        }
    }
    sum
}

/// Bodies of a component in the model (its own frame).
fn component_bodies<'a>(doc: &Document, st: &'a ModelState, component: u64) -> Vec<&'a crate::ModelBody> {
    st.bodies.iter().filter(|b| doc.model_body_component(b) == component).collect()
}

/// [`component_bodies`] of every component at once, in model order: the timeline is looked up
/// once, not once per body for each side that needs a component's bodies.
fn bodies_by_component<'a>(doc: &Document, st: &'a ModelState) -> HashMap<u64, Vec<&'a crate::ModelBody>> {
    let mut groups: HashMap<u64, Vec<&crate::ModelBody>> = HashMap::new();
    for (body, owner) in st.bodies.iter().zip(doc.model_body_components(st)) {
        groups.entry(owner).or_default().push(body);
    }
    groups
}

/// The component an occurrence places (0 for the root).
fn component_of(doc: &Document, occ: u64) -> Result<u64> {
    if occ == 0 {
        return Ok(0);
    }
    doc.occurrences.iter().find(|o| o.id == occ).map(|o| o.component).ok_or_else(|| DocError::Unknown(format!("occurrence {occ}")))
}

impl Document {
    /// Can a different occurrence move without changing any of these solved origins?
    /// This checks the frame on each part. The caller must also keep the parts' own
    /// placements and the model geometry fixed.
    pub fn joint_origins_are_local(&self, st: &ModelState) -> bool {
        let owners = LazyCell::new(|| self.occurrences.iter().map(|o| (o.id, o.component)).chain([(0, 0)]).collect::<HashMap<_, _>>());
        let groups = LazyCell::new(|| bodies_by_component(self, st));
        let bodies = |comp| groups.get(&comp).into_iter().flatten().copied();
        let mut checked = HashSet::new();
        self.assembly.joints.iter().flat_map(|j| [&j.a, &j.b]).all(|o| {
            if !o.inside.is_empty() {
                return false;
            }
            match &o.snap {
                Snap::Point { .. } | Snap::Frame { .. } | Snap::Edge { .. } => true,
                Snap::SketchPoint { x, .. } => !matches!(x, Some(XRef::Face { .. })) && !o.snap.helper_alignment(),
                Snap::FaceCenter { face: None, x: None | Some(XRef::Dir(_)), .. }
                | Snap::CircleCenter { face: None, x: None | Some(XRef::Dir(_)), .. } => true,
                Snap::FaceCenter { .. } | Snap::CircleCenter { .. } => {
                    // A named face (including an alignment face) can be found on another
                    // part. Only a hit under the component's own bodies rules that out.
                    // A missing, evicted or whole-model entry cannot prove independence.
                    let Some(&comp) = owners.get(&o.occurrence) else { return false };
                    !checked.insert((comp, format!("{:?}", o.snap)))
                        || local_origin_key(self, comp, o, &bodies)
                            .is_some_and(|(key, kept)| matches!(st.origin_frames.get(&key, &kept), Some(Ok(_))))
                }
                _ => false,
            }
        })
    }
}

/// A snap's pick point moved onto its named face of `component` (an error when the face is gone:
/// a joint must not quietly attach elsewhere).
fn named_pick(doc: &Document, st: &ModelState, component: u64, pick: Vec3, face: Option<&str>) -> Result<Vec3> {
    match face {
        Some(n) => face::named_face(doc, st, component, pick, n).map(|f| f.point),
        None => Ok(pick),
    }
}

/// The centre (`face::flat_centre`, with `mesh_centre` as the snap has it) and outward normal of
/// the planar face nearest `pick` (component coordinates; a body moved in from another component
/// placed by its offset, as a named face is).
fn nearest_plane(doc: &Document, st: &ModelState, o: &JointOrigin, pick: Vec3, mesh_centre: bool) -> Result<(Vec3, Vec3)> {
    let comp = component_of(doc, o.part())?;
    let mut best: Option<(f64, &crate::ModelBody, solidcraft_kernel::FaceInfo, Vec3)> = None;
    for b in component_bodies(doc, st, comp) {
        let offset = doc.model_body_offset(b);
        for f in b.joint_faces()?.iter() {
            let Some(own) = f.plane_normal else { continue };
            let (c, n) = match offset {
                Some(m) => (apply_point(m, f.centroid), apply_vector(m, own)),
                None => (f.centroid, own),
            };
            let d = (pick - c).dot(n).abs() + 1e-3 * (pick - c).len();
            if best.as_ref().is_none_or(|(bd, ..)| d < *bd) {
                best = Some((d, b, f.clone(), own));
            }
        }
    }
    let (_, b, f, n) = best.ok_or_else(|| DocError::Invalid("joint origin: no planar face there".into()))?;
    let c = face::flat_centre(b, &f, n, mesh_centre)?;
    Ok(match doc.model_body_offset(b) {
        Some(m) => (apply_point(m, c), apply_vector(m, n)),
        None => (c, n),
    })
}

/// The design seen from the part a side is on (`occurrence`, and the occurrences `inside` it
/// down to the part): the inverse of that part's world frame (identity for the root), where the
/// design itself has the part. A datum is found where the design has it too
/// ([`crate::construct::resolve_datum`]), so a part's own datum is the same on it whatever pose
/// a flexible occurrence of a linked subassembly shows its copy of the part in.
fn in_side(doc: &Document, occurrence: u64, inside: &[u64]) -> Result<Mat> {
    if occurrence == 0 && inside.is_empty() {
        return Ok(IDENTITY);
    }
    let world = mat_mul(&occurrence_world_as_designed(doc, occurrence), &inside_transform(doc, occurrence, inside, true)?);
    mat_inverse(&world).ok_or_else(|| DocError::Invalid("joint origin: the occurrence's placement is singular".into()))
}

/// Resolve an axis reference to a line (origin, unit direction) in the side's component
/// coordinates. `occurrence` is the joint origin's occurrence: a construction axis resolves only
/// in the component that owns it (no cross-component fallback), and a placement's datum resolves
/// in the world ([`crate::construct::resolve_datum`]) and is mapped into the side's frame.
pub fn resolve_axis_ref(doc: &Document, st: &ModelState, occurrence: u64, axis: &AxisRef) -> Result<(Vec3, Vec3)> {
    axis_ref(doc, st, occurrence, (occurrence, &[]), axis, &Params::new(doc))
}

/// [`resolve_axis_ref`] for `occurrence`, the part of a joint side that is on `side`: its
/// occurrence and the occurrences inside it down to the part, which is where a placement's
/// datum is mapped into the part's frame from ([`in_side`]).
fn axis_ref(doc: &Document, st: &ModelState, occurrence: u64, side: (u64, &[u64]), axis: &AxisRef, params: &Params) -> Result<(Vec3, Vec3)> {
    let comp = component_of(doc, occurrence)?;
    match axis {
        AxisRef::Target(AxisTarget::Origin { axis }) => {
            let d = match axis.to_ascii_uppercase().as_str() {
                "X" => Vec3::X,
                "Y" => Vec3::Y,
                "Z" => Vec3::Z,
                _ => return Err(DocError::Unknown(format!("axis `{axis}`"))),
            };
            Ok((Vec3::ZERO, d))
        }
        AxisRef::Name(axis) if axis.eq_ignore_ascii_case("X") => Ok((Vec3::ZERO, Vec3::X)),
        AxisRef::Name(axis) if axis.eq_ignore_ascii_case("Y") => Ok((Vec3::ZERO, Vec3::Y)),
        AxisRef::Name(axis) if axis.eq_ignore_ascii_case("Z") => Ok((Vec3::ZERO, Vec3::Z)),
        AxisRef::Target(AxisTarget::Construction { feature }) => {
            // Named as the design knows it (#28953): a deleted axis by the name it had.
            let label = doc.feature_label(feature.0);
            let c = st.construct.iter().find(|c| c.feature == feature.0).ok_or_else(|| DocError::Unknown(format!("construction axis `{label}`")))?;
            let ConstructGeom::Axis { origin, dir } = &c.geom else {
                return Err(DocError::Invalid(format!("construction `{label}` is not an axis")));
            };
            // Only in the component that owns it: no reach into another component.
            if doc.feature(c.feature).map_or(0, |f| f.component) != comp {
                return Err(DocError::Unknown(format!("construction axis `{label}` in this component")));
            }
            Ok((*origin, *dir))
        }
        AxisRef::Name(name) => Err(DocError::Unknown(format!("axis `{name}`"))),
        AxisRef::Target(AxisTarget::Datum { datum }) => {
            // Through the core: the datum in the world (its exact placement), then into the
            // side's frame. `resolve_datum_in`'s component mapping is not used here: it goes
            // through a component's FIRST placement, while a joint side is an exact occurrence,
            // which may be a later placement of its component.
            let inv = in_side(doc, side.0, side.1)?;
            match crate::construct::resolve_datum(doc, datum)? {
                ConstructGeom::Axis { origin, dir } => Ok((apply_point(&inv, origin), apply_vector(&inv, dir))),
                _ => Err(DocError::Invalid("the datum is not an axis (pick the X, Y or Z of a component)".into())),
            }
        }
        AxisRef::Target(AxisTarget::Geo { geo }) => {
            // An edge or a face is picked in the part's own coordinates, where a body of another
            // part can have one at the same place: it is looked for on the part's own bodies first.
            let own = matches!(geo, crate::construct::GeoRef::Edge { .. } | crate::construct::GeoRef::Face { .. }).then(|| {
                let mut own = ModelState::default();
                own.bodies = component_bodies(doc, st, comp).into_iter().cloned().collect();
                own
            });
            let on_own = |own: &&ModelState| {
                let ctx = crate::construct::Ctx { doc, vals: params.values(), st: own, depth: 0, component: comp };
                crate::construct::line(&ctx, geo).is_ok()
            };
            let st = own.as_ref().filter(on_own).unwrap_or(st);
            let ctx = crate::construct::Ctx { doc, vals: params.values(), st, depth: 0, component: comp };
            let (origin, dir) = crate::construct::line(&ctx, geo)?;
            let offset = match geo {
                crate::construct::GeoRef::Edge { at, name } => name
                    .as_deref()
                    .and_then(|n| crate::construct::named_edge_pick(st, *at, n).map(|(b, ..)| b))
                    .or_else(|| crate::construct::saved_edge(st, *at, name).map(|(b, _)| b))
                    .and_then(|b| st.body(&b))
                    .and_then(|b| doc.model_body_offset(b)),
                crate::construct::GeoRef::Face { .. } => crate::construct::face_pick(st, geo).ok().and_then(|(b, _)| doc.model_body_offset(b)),
                _ => None,
            };
            Ok(match offset {
                Some(m) => (apply_point(m, origin), apply_vector(m, dir)),
                None => (origin, dir),
            })
        }
    }
}

/// Resolve a joint origin to a frame in its component's coordinates (its `occurrence`'s: an
/// origin with occurrences `inside` is resolved on its part and carried up through them).
pub fn resolve_origin(doc: &Document, st: &ModelState, o: &JointOrigin) -> Result<Mat> {
    origin_frame(doc, st, o, false, &|comp| component_bodies(doc, st, comp), &Params::new(doc))
}

/// [`resolve_origin`] with the occurrences `inside` where the design itself has them, whatever
/// pose a flexible occurrence of a linked subassembly shows its copies of them in: what a
/// feature reads, so that what it builds does not depend on where a joint stands.
pub fn resolve_origin_as_designed(doc: &Document, st: &ModelState, o: &JointOrigin) -> Result<Mat> {
    origin_frame(doc, st, o, true, &|comp| component_bodies(doc, st, comp), &Params::new(doc))
}

/// [`resolve_origin`] with `bodies_for` giving a component's bodies: the solver groups them once
/// per solve, so checking one joint side does not search the timeline for every unrelated body.
fn resolve_origin_with<'a, B: IntoIterator<Item = &'a crate::ModelBody>>(
    doc: &Document,
    st: &ModelState,
    o: &JointOrigin,
    bodies_for: &impl Fn(u64) -> B,
) -> Result<Mat> {
    origin_frame(doc, st, o, false, bodies_for, &Params::new(doc))
}

/// [`resolve_origin`] for many origins of one model state, as the solver resolves them: the
/// bodies grouped by component once (when an origin first needs them) and the parameter values
/// worked out once, rather than the whole model searched again for every origin.
pub struct OriginResolver<'a> {
    doc: &'a Document,
    st: &'a ModelState,
    by_component: std::cell::OnceCell<HashMap<u64, Vec<&'a crate::ModelBody>>>,
    worlds: std::cell::OnceCell<placed::Worlds<'a>>,
    params: Params<'a>,
}

impl<'a> OriginResolver<'a> {
    pub fn new(doc: &'a Document, st: &'a ModelState) -> OriginResolver<'a> {
        OriginResolver { doc, st, by_component: Default::default(), worlds: Default::default(), params: Params::new(doc) }
    }

    /// What [`Document::origin_world`] gives for `o`, the placements looked up once for all the
    /// origins asked.
    pub fn world(&self, o: &JointOrigin) -> Result<Mat> {
        let on_part = self.resolve(o)?;
        let placed = if o.occurrence == 0 { IDENTITY } else { self.worlds.get_or_init(|| placed::Worlds::of(self.doc)).world(o.occurrence) };
        Ok(mat_mul(&placed, &on_part))
    }

    /// What [`resolve_origin`] gives for `o`: the same bodies in the same order, the same values.
    pub fn resolve(&self, o: &JointOrigin) -> Result<Mat> {
        let bodies_for = |comp| self.by_component.get_or_init(|| bodies_by_component(self.doc, self.st)).get(&comp).into_iter().flatten().copied();
        origin_frame(self.doc, self.st, o, false, &bodies_for, &self.params)
    }
}

/// What `resolve_origin`, `resolve_origin_as_designed` and `resolve_origin_with` share: the
/// origin's frame on its part (`resolve_on_part`), carried up through the occurrences `inside` as
/// `inside_transform` has them for `designed`.
fn origin_frame<'a, B: IntoIterator<Item = &'a crate::ModelBody>>(
    doc: &Document,
    st: &ModelState,
    o: &JointOrigin,
    designed: bool,
    bodies_for: &impl Fn(u64) -> B,
    params: &Params,
) -> Result<Mat> {
    let on_part = resolve_on_part_with(doc, st, o, bodies_for, params)?;
    if o.inside.is_empty() {
        return Ok(on_part);
    }
    Ok(mat_mul(&inside_transform(doc, o.occurrence, &o.inside, designed)?, &on_part))
}

/// A joint origin as a frame in the coordinates of its part ([`JointOrigin::part`]): the
/// occurrence its geometry is on, which is the last of the occurrences `inside` when it has any.
pub(crate) fn resolve_on_part<'a, B: IntoIterator<Item = &'a crate::ModelBody>>(
    doc: &Document,
    st: &ModelState,
    side: &JointOrigin,
    bodies_for: &impl Fn(u64) -> B,
) -> Result<Mat> {
    resolve_on_part_with(doc, st, side, bodies_for, &Params::new(doc))
}

/// [`resolve_on_part`] with the design's parameter values shared with the caller's other origins.
fn resolve_on_part_with<'a, B: IntoIterator<Item = &'a crate::ModelBody>>(
    doc: &Document,
    st: &ModelState,
    side: &JointOrigin,
    bodies_for: &impl Fn(u64) -> B,
    params: &Params,
) -> Result<Mat> {
    let part;
    let o = if side.inside.is_empty() {
        side
    } else {
        part = JointOrigin::new(side.part(), side.snap.clone());
        &part
    };
    // Geometry snaps search the component's bodies, but their frames do not depend on the
    // joint's values: kept for as long as the component's bodies are the same. A face on none of
    // them (its body was made a part since) is looked for on every body: such a frame is kept for
    // as long as all of them are the same (#41805) and the components they are in stand where they did (#41827).
    if o.snap.uses_body_only_cache() {
        let kept = origin_key(doc, o, bodies_for);
        // Whether a joint can move the part decides whether a face on them counts (`face::held_in_place`).
        let everywhere = |owners: &[u64]| {
            let (mut key, bodies) = origin_key(doc, o, &|_| &st.bodies)?;
            key.2.push(u64::from(face::held_in_place(doc, key.1)));
            for owner in owners {
                key.2.extend(face::seen_from(doc, key.1, *owner)?.iter().flatten().map(|v| v.to_bits()));
            }
            Some((key, bodies))
        };
        match kept.as_ref().and_then(|(key, bodies)| st.origin_frames.get(key, bodies)) {
            Some(Ok(found)) => return Ok(found),
            Some(Err(owners)) => {
                if let Some((key, bodies)) = everywhere(&owners)
                    && let Some(Ok(found)) = st.origin_frames.get(&key, &bodies)
                {
                    FOUND_ON_ANOTHER_PART.set(FOUND_ON_ANOTHER_PART.get() + owners.len());
                    return Ok(found);
                }
            }
            None => {}
        }
        // A failure depends on every body of the model (a name its component lacks is looked
        // for on all of them): a capture step's solve keeps it with this very model.
        let scope = FAILURE_SCOPE.get();
        if let (Some(scope), Some((key, _))) = (scope, &kept)
            && let Some(failed) = st.origin_failures.get(key, scope)
        {
            return Err(failed);
        }
        LOOKED_EVERYWHERE.set(None);
        FOUND_FOR_THIS_SOLVE.set(false);
        let made = match resolve_snap(doc, st, o, side, params, false) {
            Ok(made) => made,
            Err(e) => {
                #[cfg(test)]
                FAILED_LOOKUPS.with(|n| n.set(n.get() + 1));
                if let (Some(scope), Some((key, _))) = (scope, kept)
                    && !face::kept_in_place(doc, st, key.1)
                {
                    st.origin_failures.put(key, scope, e.clone());
                }
                return Err(e);
            }
        };
        st.origin_frames.note_resolved();
        if let Some((key, bodies)) = kept {
            if let Some(owners) = LOOKED_EVERYWHERE.take() {
                if !FOUND_FOR_THIS_SOLVE.get()
                    && let Some((key, bodies)) = everywhere(&owners)
                {
                    st.origin_frames.put(key, Ok(made), bodies);
                }
                st.origin_frames.put(key, Err(owners), bodies);
            } else {
                st.origin_frames.put(key, Ok(made), bodies);
            }
        }
        return Ok(made);
    }
    resolve_snap(doc, st, o, side, params, false)
}

/// What [`ModelState::origin_frames`] keys an origin by: its definition, its component, and each
/// body of the component's identity, owner and offset, with the bodies themselves to check a hit
/// against. `None` when a body has no identity to key by. An origin looked for on every body is
/// keyed by them all: `bodies_for` gives them then.
fn origin_key<'a, B: IntoIterator<Item = &'a crate::ModelBody>>(
    doc: &Document,
    o: &JointOrigin,
    bodies_for: &impl Fn(u64) -> B,
) -> Option<((String, u64, Vec<u64>), Vec<solidcraft_kernel::Body>)> {
    local_origin_key(doc, component_of(doc, o.part()).ok()?, o, bodies_for)
}

fn local_origin_key<'a, B: IntoIterator<Item = &'a crate::ModelBody>>(
    doc: &Document,
    comp: u64,
    o: &JointOrigin,
    bodies_for: &impl Fn(u64) -> B,
) -> Option<((String, u64, Vec<u64>), Vec<solidcraft_kernel::Body>)> {
    use std::hash::{Hash, Hasher};
    if o.snap.helper_alignment() {
        return None;
    }
    let (mut bodies, mut kept) = (Vec::new(), Vec::new());
    for b in bodies_for(comp) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&b.name, b.component, b.transferred).hash(&mut h);
        doc.model_body_offset(b).iter().flat_map(|m| m.iter().flatten()).for_each(|v| v.to_bits().hash(&mut h));
        bodies.push(b.geometry_key()?);
        bodies.push(h.finish());
        kept.push(b.body.clone());
    }
    Some(((format!("{:?}", o.snap), comp, bodies), kept))
}

/// Resolve both directions for Align. A legacy joint may substitute an
/// arbitrary perpendicular when an explicit secondary direction is parallel.
/// Bypass that cache so a frame match can reject the same pick. Body features
/// use the designed placement, assembly picks the current world placement.
pub fn resolve_for_align(doc: &Document, st: &ModelState, side: &JointOrigin, world: bool) -> Result<Mat> {
    let part = JointOrigin::new(side.part(), side.snap.clone());
    let mut m = resolve_snap(doc, st, &part, side, &Params::new(doc), true)?;
    if !side.inside.is_empty() {
        m = mat_mul(&inside_transform(doc, side.occurrence, &side.inside, !world)?, &m);
    }
    if world && side.occurrence != 0 {
        m = mat_mul(&occurrence_world(doc, side.occurrence), &m);
    }
    Ok(m)
}

/// [`resolve_origin`] of an origin on one part, from the bodies.
fn resolve_snap(doc: &Document, st: &ModelState, o: &JointOrigin, side: &JointOrigin, params: &Params, matching: bool) -> Result<Mat> {
    let strict = |x: &Option<XRef>| o.snap.strict_alignment() || (matching && x.is_some());
    let bad = || {
        DocError::Invalid(
            if matching || o.snap.strict_alignment() {
                "secondary alignment: the direction is parallel to the primary axis or the frame is degenerate"
            } else {
                "joint origin: degenerate frame"
            }
            .into(),
        )
    };
    match &o.snap {
        Snap::Frame { origin, z, x } => frame_with_x_policy(*origin, *z, *x, matching && x.is_some()).ok_or_else(bad),
        Snap::Point { point, z, x, slot_faces } => {
            let (at, normal) = match slot_faces {
                Some(names) => face::slot_middle(doc, st, component_of(doc, o.occurrence)?, names)?,
                None => (*point, z.unwrap_or(Vec3::Z)),
            };
            frame_with_x_policy(at, normal, *x, matching && x.is_some()).ok_or_else(bad)
        }
        Snap::FaceCenter { pick, face, x, mesh_centre } => {
            // A named planar face gives its own centre and normal; a named round face (e.g. from
            // a design saved before cylindrical `face` picks became `circle_center`) gives its
            // round end; an unnamed pick takes the planar face nearest the point.
            let comp = component_of(doc, o.occurrence)?;
            let (c, n) = match face.as_deref() {
                Some(n) => {
                    let nf = face::named_face(doc, st, comp, *pick, n)?;
                    if let Some(cn) = nf.plane(*mesh_centre)? {
                        cn
                    } else if let Some(r) = nf.round(*pick) {
                        (r.centre, r.z)
                    } else {
                        return Err(DocError::Invalid(format!("joint origin: face `{n}` is not planar or round")));
                    }
                }
                None => nearest_plane(doc, st, o, *pick, *mesh_centre)?,
            };
            frame_with_x_policy(c, n, face::x_axis(doc, st, comp, x.as_ref(), c)?, strict(x)).ok_or_else(bad)
        }
        Snap::Edge { .. } => edge::edge_frame(doc, st, component_of(doc, o.occurrence)?, &o.snap),
        Snap::CircleCenter { x, .. } => {
            let r = round_of(doc, st, o)?;
            frame_with_x_policy(r.centre, r.z, face::x_axis(doc, st, component_of(doc, o.occurrence)?, x.as_ref(), r.centre)?, strict(x))
                .ok_or_else(bad)
        }
        Snap::Plane { plane, pick, x } => {
            let comp = component_of(doc, o.occurrence)?;
            // A construction plane is kept evaluated in its owning component's frame and stays
            // bound to it: a plane of another component is refused, and the side reads its own
            // component's as it is. Every other kind resolves in the world (the root's origin
            // planes, a placement's datum) and is mapped into the side's frame — through the
            // side's exact occurrence, not `resolve_datum_in`'s first-placement mapping.
            let pl = match plane.as_ref() {
                PlaneRef::Construction { feature, .. } => {
                    if doc.feature(feature.0).map(|f| f.component) != Some(comp) {
                        return Err(DocError::Unknown(format!("construction plane is not on this component (occurrence {})", o.occurrence)));
                    }
                    doc.resolve_plane_in(params.plane_values(), plane, 0, comp, Some(st))?
                }
                _ => {
                    let inv = in_side(doc, side.occurrence, &side.inside)?;
                    let world = doc.resolve_plane_in(params.plane_values(), plane, 0, 0, Some(st))?;
                    Plane::new(apply_point(&inv, world.origin), apply_vector(&inv, world.x), apply_vector(&inv, world.y)).ok_or_else(bad)?
                }
            };
            let n = pl.normal().normalized().ok_or_else(bad)?;
            let origin = match pick {
                Some(p) => *p - n * (*p - pl.origin).dot(n),
                None => pl.origin,
            };
            let x_axis = match x {
                Some(_) => face::x_axis(doc, st, comp, x.as_ref(), origin)?,
                None => Some(pl.x),
            };
            frame_with_x_policy(origin, n, x_axis, strict(x)).ok_or_else(bad)
        }
        Snap::BetweenFaces { a, b, snap } => {
            let comp = component_of(doc, o.occurrence)?;
            // Use a stable wall as the normal source, including for faces parallel only within
            // tolerance. Reversing the pick order must leave the whole joint frame unchanged.
            let (a, b) = walls_in_order(a, b);
            let fa = face::between_face(doc, st, comp, a)?;
            let fb = face::between_face(doc, st, comp, b)?;
            if std::ptr::eq(fa.body, fb.body) && fa.face == fb.face {
                return Err(DocError::Invalid("center takes two different faces".into()));
            }
            let (pa, na) = fa.wall_plane(&a.face)?;
            let (pb, z) = fb.wall_plane(&b.face)?;
            let (at, x_axis, strict_x) = match snap {
                Some(inner) => {
                    if matches!(inner.as_ref(), Snap::BetweenFaces { .. }) {
                        return Err(DocError::Invalid("between-faces snap cannot nest another between-faces reference".into()));
                    }
                    let inner_origin = JointOrigin::new(o.occurrence, inner.as_ref().clone());
                    let inner_frame = resolve_snap(doc, st, &inner_origin, side, params, matching)?;
                    let at = Vec3::new(inner_frame[3][0], inner_frame[3][1], inner_frame[3][2]);
                    let inner_x = Vec3::new(inner_frame[0][0], inner_frame[0][1], inner_frame[0][2]);
                    (at, Some(inner_x), matching || inner.strict_alignment())
                }
                None => (Vec3::new(a.pick.x.midpoint(b.pick.x), a.pick.y.midpoint(b.pick.y), a.pick.z.midpoint(b.pick.z)), None, false),
            };
            let mid = crate::construct::midway((pa, na), (pb, z), at).ok_or_else(|| {
                DocError::Invalid(
                    "center takes two parallel faces; for faces that meet at an angle, construct.plane.midplane makes the bisector".into(),
                )
            })?;
            frame_with_x_policy(mid, z, x_axis, strict_x).ok_or_else(bad)
        }
        Snap::Axis { axis, pick, x } => {
            let comp = component_of(doc, o.occurrence)?;
            let (line_origin, line_dir) = axis_ref(doc, st, o.occurrence, (side.occurrence, &side.inside), axis, params)?;
            let z = line_dir.normalized().ok_or_else(bad)?;
            let origin = match pick {
                Some(p) => line_origin + z * (*p - line_origin).dot(z),
                None => line_origin,
            };
            let x_axis = face::x_axis(doc, st, comp, x.as_ref(), origin)?;
            frame_with_x_policy(origin, z, x_axis, strict(x)).ok_or_else(bad)
        }
        Snap::SketchPoint { sketch, point, x } => {
            let comp = component_of(doc, o.occurrence)?;
            let Some(feat) = doc.feature(*sketch) else {
                return Err(DocError::Unknown(format!("sketch {sketch} is gone")));
            };
            if feat.component != comp {
                return Err(DocError::Unknown(format!("sketch `{}` is not on this component (occurrence {})", feat.name, o.occurrence)));
            }
            let ss = st.sketch(*sketch).ok_or_else(|| DocError::Unknown(format!("sketch `{}` has no solved geometry", feat.name)))?;
            let pt_idx = ss.sketch.resolve_point(point).ok_or_else(|| DocError::Unknown(format!("sketch `{}` has no point `{point}`", feat.name)))?;
            let p2 = ss.sketch.point(pt_idx).ok_or_else(|| DocError::Unknown(format!("sketch `{}` has no point `{point}`", feat.name)))?;
            let origin = ss.plane.to_world(p2);
            let z = ss.plane.normal().normalized().ok_or_else(bad)?;
            let x_axis = match x {
                Some(_) => face::x_axis(doc, st, comp, x.as_ref(), origin)?,
                None => Some(ss.plane.x),
            };
            frame_with_x_policy(origin, z, x_axis, strict(x)).ok_or_else(bad)
        }
    }
}

/// The transform from an origin's part to its `occurrence`, through the occurrences `inside`
/// (each placed in the one before): as the world shows them, or, `designed`, where the design
/// itself has them. An error when they no longer lead from one to the next.
fn inside_transform(doc: &Document, occurrence: u64, inside: &[u64], designed: bool) -> Result<Mat> {
    let lost = || DocError::Invalid("joint origin: its part is no longer in that sub-assembly".into());
    if inside.len() > crate::MAX_PLACEMENT_DEPTH {
        return Err(lost());
    }
    // Where an occurrence above has its own copy of an occurrence (a pose), that is where the
    // world shows it.
    let poses = placed::Poses::of(doc).filter(|_| !designed);
    let mut path: Vec<u64> = match &poses {
        Some(_) => placed::first_chain(doc, occurrence).iter().map(|x| x.id).collect(),
        None => Vec::new(),
    };
    let (mut m, mut component) = (IDENTITY, component_of(doc, occurrence)?);
    for id in inside {
        let x = doc.occurrences.iter().find(|x| x.id == *id && x.parent == component).ok_or_else(lost)?;
        m = match &poses {
            Some(poses) => {
                path.push(*id);
                mat_mul(&m, &poses.local(&path, x))
            }
            None => mat_mul(&m, &x.transform),
        };
        component = x.component;
    }
    Ok(m)
}

/// A circle-centre snap's cylinder and the end it takes (component coordinates): through its
/// named face when it names a cylinder, else the cylindrical face at its pick and the end nearer
/// it, as older builds found them. Any other snap is refused.
fn round_of(doc: &Document, st: &ModelState, o: &JointOrigin) -> Result<face::Round> {
    let Snap::CircleCenter { pick, face, end, past_chamfer, .. } = &o.snap else { return Err(DocError::Invalid("pick a round face".into())) };
    let comp = component_of(doc, o.part())?;
    if let Some(n) = face.as_deref()
        && let Some(r) = face::named_round_support(doc, st, comp, *pick, n, end.as_deref(), *past_chamfer)?
    {
        return Ok(r);
    }
    let pick = named_pick(doc, st, comp, *pick, face.as_deref())?;
    // A body moved in from another component: looked at in its own coordinates, its cylinder
    // placed by its offset (as a named face is).
    let cyl = component_bodies(doc, st, comp)
        .into_iter()
        .filter_map(|b| match doc.model_body_offset(b) {
            Some(m) => solidcraft_kernel::cylinder_face_at(&b.body, apply_point(&mat_inverse(m)?, pick)).map(|c| face::placed(m, c)),
            None => solidcraft_kernel::cylinder_face_at(&b.body, pick),
        })
        .min_by(|a, b| {
            let off = |c: &solidcraft_kernel::CylinderFace| {
                let v = pick - c.axis_point;
                ((v - c.axis * v.dot(c.axis)).len() - c.radius).abs()
            };
            off(a).total_cmp(&off(b))
        });
    if let Some(cyl) = cyl {
        let s = (pick - cyl.axis_point).dot(cyl.axis);
        let (at, dir) = if (s - cyl.start).abs() <= (cyl.end - s).abs() { (cyl.start, -1.0) } else { (cyl.end, 1.0) };
        return Ok(face::Round { cylinder: Some(cyl), centre: cyl.axis_point + cyl.axis * at, z: cyl.axis * dir });
    }
    if let Some(r) = face::cone_round_at(doc, st, comp, pick) {
        return Ok(r);
    }
    if let Some(r) = face::torus_round_at(doc, st, comp, pick) {
        return Ok(r);
    }
    Err(DocError::Invalid("joint origin: no cylindrical face there".into()))
}

/// The cylindrical face of a circle-centre snap (component coordinates).
fn circle_at(doc: &Document, st: &ModelState, o: &JointOrigin) -> Result<solidcraft_kernel::CylinderFace> {
    round_of(doc, st, o)?.cylinder.ok_or_else(|| DocError::Invalid("joint origin: a torus face has no single cylinder radius".into()))
}

/// The radius of the round face a circle-centre origin names, found by that name alone (`None`:
/// another snap, no name, or the named face is gone or neither a cylinder nor a cone). Unlike
/// [`resolve_origin`], it never looks for a cylinder beside the named face.
pub fn named_round_radius(doc: &Document, st: &ModelState, o: &JointOrigin) -> Option<f64> {
    let Snap::CircleCenter { pick, face: Some(name), .. } = &o.snap else { return None };
    let comp = component_of(doc, o.part()).ok()?;
    // The end does not change the radius: none is looked for.
    face::named_round(doc, st, comp, *pick, name, None).ok().flatten().and_then(|r| r.cylinder).map(|c| c.radius)
}

/// Whether a circle-centre origin still takes the end it names: `Some(true)` when a rim of its
/// named round face meets the face its `end` names (over widening cones for `past_chamfer`),
/// `Some(false)` when neither rim does (it then takes the end nearer its pick, which can be
/// another edge of the hole). `None`: another snap,
/// no face or no end named, or the named face is gone or not round. By the names alone, as
/// [`named_round_radius`].
pub fn named_end_kept(doc: &Document, st: &ModelState, o: &JointOrigin) -> Option<bool> {
    let Snap::CircleCenter { pick, face: Some(name), end: Some(end), past_chamfer, .. } = &o.snap else { return None };
    let comp = component_of(doc, o.part()).ok()?;
    face::named_end_meets(doc, st, comp, *pick, name, end, *past_chamfer)
}

/// Where a joint origin picked on the placement `path` (occurrence ids from the root) goes: the
/// deepest occurrence of the path that [`occurrence_world`] places there (every occurrence above
/// it is its component's first), and the occurrences below it, which the origin is `inside`. A
/// path through first occurrences only gives its last occurrence and nothing inside, as an
/// origin was before; an empty path, the root.
pub fn origin_anchor(doc: &Document, path: &[u64]) -> (u64, Vec<u64>) {
    let first = |id: &u64| {
        let component = doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.component);
        component.and_then(|c| doc.occurrence_of(c)).is_some_and(|f| f.id == *id)
    };
    let last = path.len().saturating_sub(1);
    let k = path.iter().take(last).position(|id| !first(id)).unwrap_or(last);
    match path.get(k) {
        Some(anchor) => (*anchor, path.get(k + 1..).unwrap_or_default().to_vec()),
        None => (0, Vec::new()),
    }
}

/// World transform of an occurrence (through its parents), as the world shows it: an occurrence
/// inside a flexible occurrence of a linked subassembly is where that occurrence has its copy.
pub fn occurrence_world(doc: &Document, occ: u64) -> Mat {
    if let Some(poses) = placed::Poses::of(doc) {
        return poses.along(&placed::first_chain(doc, occ));
    }
    occurrence_world_as_designed(doc, occ)
}

/// [`occurrence_world`] where the design itself has the occurrence, whatever pose a flexible
/// occurrence of a linked subassembly above it shows its copy of it in.
pub(crate) fn occurrence_world_as_designed(doc: &Document, occ: u64) -> Mat {
    let mut m = IDENTITY;
    let mut cur = doc.occurrences.iter().find(|o| o.id == occ);
    for _ in 0..1000 {
        let Some(o) = cur else { break };
        m = mat_mul(&o.transform, &m);
        if o.parent == 0 {
            break;
        }
        cur = doc.occurrence_of(o.parent);
    }
    m
}

/// Clamp values to the joint's limits.
pub fn clamp(j: &Joint, q: &mut [f64]) {
    for (i, v) in q.iter_mut().enumerate() {
        if let Some(Some((lo, hi))) = j.limits.get(i) {
            *v = v.clamp(lo.min(*hi), hi.max(*lo));
        }
    }
}

/// Work requested after placing occurrences and checking their joint constraints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Analysis {
    /// Placement, loop closure, conflicts and errors only; `Solution::dof` is empty.
    Placement,
    /// As [`Analysis::Placement`], and the loop behind each conflict, for a reply that names it
    /// without the degrees of freedom.
    Conflicts,
    /// Also count each occurrence's remaining motion, including nearby singular poses.
    DegreesOfFreedom,
    /// Also count how each pair of parts a moving joint joins moves against each other.
    PairFreedom,
}

/// Why a joint is reported as a conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    /// The joint joins two held parts (grounded, or the root), so nothing can move to close it.
    BothPartsHeld,
    /// The joint closes a loop of joints that places its parts elsewhere: the loop is over-constrained.
    OverConstrainedLoop,
    /// The loop meets at the values but would have to come apart on the way to them.
    LoopCannotStayClosed,
}

/// An origin on a joint of a conflicting loop, with the persistent names (faces, edges) it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct ConflictOrigin {
    /// The joint the origin belongs to.
    pub joint: u64,
    /// Its side of the joint: "a" or "b".
    pub side: &'static str,
    /// The occurrence the origin is on.
    pub occurrence: u64,
    /// That occurrence's name (`root` for the root).
    pub occurrence_name: String,
    /// The persistent names the origin holds, each with the feature that made it when found.
    pub references: Vec<String>,
}

/// The loop behind one conflict, from the solver's own joint graph.
#[derive(Clone, Debug, PartialEq)]
pub struct ConflictDetail {
    /// The conflicting joint (the one that closes the loop).
    pub joint: u64,
    pub kind: ConflictKind,
    /// The joints of the loop (id, name), around it, the closing joint last.
    pub joints: Vec<(u64, String)>,
    /// The occurrences of the loop (id, name), around it.
    pub occurrences: Vec<(u64, String)>,
    /// The origins of the loop's joints that hold persistent names.
    pub origins: Vec<ConflictOrigin>,
    /// The loop in words, with why it conflicts.
    pub message: String,
}

/// The result of placing occurrences by their joints.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Solution {
    /// New world transforms of occurrences the joints place.
    #[serde(skip)]
    pub world: BTreeMap<u64, Mat>,
    /// New values of the joints that moved to close loops (joint id → values).
    #[serde(skip)]
    pub values: BTreeMap<u64, Vec<f64>>,
    /// Joints that disagree with the placement found through others: (joint id, name, why).
    pub conflicts: Vec<(u64, String, String)>,
    /// What each conflict is made of: the joints and occurrences of its loop and the origins that
    /// close it (one entry per conflicting joint, in the order of `conflicts`). Empty for a
    /// placement-only solve, which names nothing.
    #[serde(skip)]
    pub conflict_details: Vec<ConflictDetail>,
    /// Joints that could not be applied (bad origin…): (joint id, name, why).
    pub errors: Vec<(u64, String, String)>,
    /// Remaining degrees of freedom per occurrence (6 = free, 0 = fixed): how many independent
    /// values still move it, from the fixed occurrences, with loops kept closed and a value a
    /// motion link sets moving with the values its link chain starts from (a driven gear has its
    /// driving gear's one, a screw's travel its turn's). Empty for [`Analysis::Placement`] and
    /// [`Analysis::Conflicts`].
    pub dof: BTreeMap<u64, usize>,
    /// Remaining degrees of freedom of each pair of occurrences a moving joint joins, lowest id
    /// first, against each other: a part locked to one that moves has 0 here and its partner's
    /// count in `dof`. Only for [`Analysis::PairFreedom`], and without a pair over the caps.
    #[serde(skip)]
    pub pair_dof: BTreeMap<(u64, u64), usize>,
    /// Occurrences fixed in place (grounded, or the root's).
    pub fixed: Vec<u64>,
    /// Occurrences the solve places only through a hold of a joined group nothing fixed reaches:
    /// afloat, however their group's joints place them, so asking whether driving them moves
    /// anything still answers as before (#26373). Solver ids; [`placed`'s fold] maps the copies
    /// of linked subassemblies to their occurrence.
    #[serde(skip)]
    pub ungrounded: BTreeSet<u64>,
    /// New world transforms of the copies that flexible occurrences of linked subassemblies have
    /// of the occurrences inside them: the flexible occurrence, the inner occurrence, and where
    /// the joints place that copy ([`placed`]).
    #[serde(skip)]
    pub placed: Vec<PlacedCopy>,
    /// A loop that a held value moves was not followed to the end because the solve ran out of
    /// work (`MAX_LOOP_WORK`, grown with the travel): its conflict says it can't stay closed, but
    /// the loop may close all the way, so a drive reports the budget rather than a stop.
    #[serde(skip)]
    pub loop_work_ran_out: bool,
    /// Component-pattern copies placed by an explicit joint (reached via the joint spanning tree
    /// rather than inherited from their seed). Post-solve pattern reconciliation preserves these
    /// transforms so explicit joints keep precedence over pattern placement.
    #[serde(skip)]
    pub jointed_copies: BTreeSet<u64>,
}

impl Solution {
    /// Whether the solve placed `occurrence` or holds it still: itself, or, for an occurrence of
    /// a linked subassembly, one of its own copies of the occurrences inside it.
    pub fn reaches(&self, occurrence: u64) -> bool {
        // `fixed` is in order, as the solve leaves it.
        occurrence == 0
            || self.world.contains_key(&occurrence)
            || self.fixed.binary_search(&occurrence).is_ok()
            || self.placed.iter().any(|copy| copy.occurrence == occurrence)
    }

    /// Whether the solve places `occurrence` from anything fixed — the root or a grounded part —
    /// rather than through a hold of a joined group nothing fixed reaches ([#26373]): an afloat
    /// part is placed, but driving it moves nothing but its own group.
    pub fn reaches_ground(&self, occurrence: u64) -> bool {
        occurrence == 0 || (self.reaches(occurrence) && !self.ungrounded.contains(&occurrence))
    }

    /// The same solve with the placements of the joined groups nothing fixed reaches left out: a
    /// drive moves nothing there, though any other solve places the groups ([#26373]). What the
    /// solve says of them stays (`ungrounded`, and their `dof`), so a reply reads the solve's
    /// answer, not the drive's.
    pub fn grounded_placements(&self) -> Solution {
        let mut sol = self.clone();
        sol.world.retain(|occ, _| !self.ungrounded.contains(occ));
        sol.placed.retain(|copy| !self.ungrounded.contains(&copy.occurrence));
        sol
    }
}

/// What a solve of a design with linked subassemblies takes from the design's joints as they
/// are, where the joints it solves no longer say it ([`placed::expand`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Start {
    /// The occurrence to hold when nothing joined is fixed, or the joined one it sits in. `None`:
    /// the first joint's A side.
    pub(crate) anchor: Option<u64>,
    /// The reference occurrence to keep at its current placement for a new face match.
    pub(crate) preferred_anchor: Option<u64>,
    /// Whether a joint has a datum plane or axis side. `None`: as the joints solved have.
    pub(crate) datum: Option<bool>,
}

/// Joint values by joint id.
type Values = BTreeMap<u64, Vec<f64>>;

/// How far two placements differ: (translation mm, rotation rad).
fn mismatch(a: &Mat, b: &Mat) -> (f64, f64) {
    let t = Vec3::new(a[3][0] - b[3][0], a[3][1] - b[3][1], a[3][2] - b[3][2]).len();
    // The turn between them from both its cosine and its sine: the cosine alone loses small
    // angles to rounding.
    let c = |i: usize, k: usize| (0..3).map(|n| a[i][n] * b[k][n]).sum::<f64>();
    let sin2 = Vec3::new(c(1, 2) - c(2, 1), c(2, 0) - c(0, 2), c(0, 1) - c(1, 0)).len();
    (t, sin2.det_atan2(c(0, 0) + c(1, 1) + c(2, 2) - 1.0))
}

/// What stops a revolute joint that closes a loop from closing, when it is not the open gap
/// itself (#31965): its two origins apart along the pin axis, which no joint in the loop can take
/// up, and pin axes pointing opposite ways, which is Flip the other way round from the other
/// joints' (a half turn about the pin itself is a joint angle, not a Flip). `want` is the frame the other joints give, `got` the one the joint's own part has.
fn unclosable_hint(kind: JointKind, want: &Mat, got: &Mat) -> Option<String> {
    if kind != JointKind::Revolute {
        return None;
    }
    // The pin axis is the frame's z axis, the third row of the matrix.
    let axial: f64 = (0..3).map(|n| (got[3][n] - want[3][n]) * want[2][n]).sum();
    let mut hints = Vec::new();
    if axial.abs() > CONFLICT_MM {
        hints.push(format!(
            "the origins are {:.4} mm apart along the pin axis, which no joint in the loop can take up (move an origin or change Offset)",
            axial.abs()
        ));
    }
    let facing: f64 = (0..3).map(|n| want[2][n] * got[2][n]).sum();
    if facing < -1.0 + 1e-6 {
        hints.push("the pin axes point opposite ways: Flip is the other way round from the other joints'".to_string());
    }
    (!hints.is_empty()).then(|| hints.join("; "))
}

/// Passes over the motion links at most. Links taken in order ([`links_in_order`]) settle in one, however
/// long their chain: only the links of a hand-edited design can take more, and those of a cycle stop here.
const MAX_LINK_PASSES: usize = 64;

/// The motion links in an order that carries a value down a chain in one pass: each after the link that
/// sets the value it reads. `joint.motion_link` refuses links that form a cycle and a second link onto one
/// value; in a hand-edited design that has either, what follows what depends on the order the links are
/// stored in, so they are taken as stored.
fn links_in_order(asm: &Assembly) -> Vec<&MotionLink> {
    links_from_their_starts(asm).unwrap_or_else(|| asm.links.iter().collect())
}

/// Motion links from the values no link sets, down, each after the one it follows; `None` where that
/// order does not exist or a value has no one source: links that form a cycle, or two onto one value.
fn links_from_their_starts(asm: &Assembly) -> Option<Vec<&MotionLink>> {
    let set: BTreeSet<(u64, usize)> = asm.links.iter().map(|l| (l.b, l.ib)).collect();
    if set.len() < asm.links.len() {
        return None;
    }
    let mut reading: BTreeMap<(u64, usize), Vec<&MotionLink>> = BTreeMap::new();
    for l in &asm.links {
        reading.entry((l.a, l.ia)).or_default().push(l);
    }
    // From the values no link sets, down: each link once, as only one sets the value that leads to it.
    let mut ordered: Vec<&MotionLink> = asm.links.iter().filter(|l| !set.contains(&(l.a, l.ia))).collect();
    let mut done = 0;
    while let Some(l) = ordered.get(done) {
        let next = reading.get(&(l.b, l.ib));
        ordered.extend(next.into_iter().flatten().copied());
        done += 1;
    }
    // The links of a cycle are reached from no such value.
    (ordered.len() == asm.links.len()).then_some(ordered)
}

/// Motion links, each after the one it follows ([`links_in_order`]), pass after pass until nothing
/// changes, each linked value within its joint's limits as it is set. The result is the same
/// whatever the values were before and however the links are stored, so applying them again
/// changes nothing (links that form a cycle stop after `MAX_LINK_PASSES`).
fn apply_links(asm: &Assembly, vals: &mut Values) {
    let limits: BTreeMap<(u64, usize), (f64, f64)> = asm
        .links
        .iter()
        .filter_map(|l| {
            let (lo, hi) = asm.joints.iter().find(|j| j.id == l.b)?.limits.get(l.ib).copied().flatten()?;
            Some(((l.b, l.ib), (lo.min(hi), hi.max(lo))))
        })
        .collect();
    // The linked values, to see whether a pass changed any (several links writing one value
    // change it within a pass, but settle from one pass to the next).
    let linked = |vals: &Values| -> Vec<Option<f64>> { asm.links.iter().map(|l| vals.get(&l.b).and_then(|q| q.get(l.ib)).copied()).collect() };
    let links = links_in_order(asm);
    for _ in 0..MAX_LINK_PASSES {
        let before = linked(vals);
        for l in &links {
            let Some(src) = vals.get(&l.a).and_then(|q| q.get(l.ia)).copied() else { continue };
            let mut next = l.follow(src);
            // A hand-edited table (or source) that gives no number leaves b where it is.
            if !next.is_finite() {
                continue;
            }
            if let Some((lo, hi)) = limits.get(&(l.b, l.ib)) {
                next = next.max(*lo).min(*hi);
            }
            if let Some(v) = vals.get_mut(&l.b).and_then(|q| q.get_mut(l.ib)) {
                *v = next;
            }
        }
        if linked(vals) == before {
            break;
        }
    }
}

/// Effective values of every joint after motion links and limits.
pub fn joint_values(asm: &Assembly) -> BTreeMap<u64, Vec<f64>> {
    joint_values_storing(asm, &Values::new())
}

/// [`joint_values`] with `stored` in place of the values those joints store ([`Prepared`]).
fn joint_values_storing(asm: &Assembly, stored: &Values) -> Values {
    let mut vals: Values = asm
        .joints
        .iter()
        .map(|j| {
            let mut q = stored.get(&j.id).unwrap_or(&j.values).clone();
            q.resize(j.kind.dofs().len(), 0.0);
            (j.id, q)
        })
        .collect();
    apply_links(asm, &mut vals);
    for j in &asm.joints {
        if let Some(q) = vals.get_mut(&j.id) {
            clamp(j, q);
        }
    }
    vals
}

/// The half turn about x, which turns a frame's z over: y and z the other way, exactly.
fn half_turn_x() -> Mat {
    cad_geom::affine::scaling([0.0; 3], [1.0, -1.0, -1.0], None)
}

/// The turn and offset from A's joint frame ([`Joint::offset_frame_a`]) to B's: mated (B's z against A's, as faces meet)
/// unless flipped. Two datum references (a plane or an axis on each side) both point along the
/// geometry's own normal rather than out of a body, so they mate aligned - each part keeps its
/// side of the datum - and `flip` asks for the mated relation.
pub fn flip_of(j: &Joint) -> Mat {
    // An angle relation's `angle` is its tilt (`tail`); a perpendicular one has none.
    let turn = if matches!(j.kind, JointKind::Angle | JointKind::Perpendicular) { 0.0 } else { j.angle };
    let mut m = rot_z(turn);
    m[3][2] = j.offset;
    let datums = matches!(j.a.snap, Snap::Plane { .. } | Snap::Axis { .. }) && matches!(j.b.snap, Snap::Plane { .. } | Snap::Axis { .. });
    let m = if datums == j.flip { mat_mul(&m, &half_turn_x()) } else { m };
    if j.turns_back() { cad_geom::affine::concat(&m, &half_turn_x()) } else { m }
}

/// Component-space frames stay fixed throughout one solve. Cache their inverses without
/// regrouping products: reversed joints still invert the value-dependent link as before.
#[derive(Clone)]
struct JointFrames {
    a: Mat,
    b: Mat,
    inverse_a: Option<Mat>,
    inverse_b: Option<Mat>,
}

impl JointFrames {
    fn new(a: Mat, b: Mat) -> Self {
        Self { a, b, inverse_a: mat_inverse(&a), inverse_b: mat_inverse(&b) }
    }

    fn through(&self, joint: &Joint, values: &[f64], from_a: bool, t: &Mat) -> Option<Mat> {
        let link = mat_mul(&link_of(joint, values), self.inverse_b.as_ref()?);
        if from_a { Some(mat_mul(&mat_mul(t, &self.a), &link)) } else { Some(mat_mul(&mat_mul(t, &mat_inverse(&link)?), self.inverse_a.as_ref()?)) }
    }
}

/// B's world transform from A's (or A's from B's, going the other way) for the joint's values.
fn through(j: &Joint, (fa, fb): &(Mat, Mat), q: &[f64], from_a: bool, t: &Mat) -> Option<Mat> {
    JointFrames::new(*fa, *fb).through(j, q, from_a, t)
}

/// The spanning tree the solver places occurrences along, out from the fixed ones.
struct Tree<'a> {
    joints: BTreeMap<u64, &'a Joint>,
    /// Joint frames in component coordinates (A's, B's). Shared, as are the three after it, with a
    /// layout kept to serve again ([`SharedLayout`]): a tree served is not copied, and one that
    /// changes after it is laid out (a component-pattern copy placed again) changes its own copy.
    frames: Arc<BTreeMap<u64, JointFrames>>,
    fixed: Arc<BTreeMap<u64, Mat>>,
    /// Placed occurrence → (the occurrence it is placed from, the joint, from the joint's A side).
    parent: Arc<BTreeMap<u64, (u64, u64, bool)>>,
    /// Placed occurrences in placement order.
    order: Arc<Vec<u64>>,
    /// Values in place of the ones these joints store: a tree laid out once and solved for other
    /// stored values of the joints a drive moves ([`Prepared`]). Empty for a tree laid out on the
    /// design it solves.
    stored: Values,
}

impl Tree<'_> {
    /// The values the design stores for `j`: its own, or the ones in their place.
    fn stored<'j>(&'j self, j: &'j Joint) -> &'j [f64] {
        self.stored.get(&j.id).unwrap_or(&j.values)
    }

    fn step(&self, joint: u64, from_a: bool, t: &Mat, vals: &Values) -> Option<Mat> {
        #[cfg(test)]
        tests::PLACEMENT_STEPS.with(|steps| steps.set(steps.get() + 1));
        let q = vals.get(&joint).map(Vec::as_slice).unwrap_or(&[]);
        self.frames.get(&joint)?.through(self.joints.get(&joint)?, q, from_a, t)
    }

    /// Where every placed occurrence is for these values.
    fn place(&self, vals: &Values) -> BTreeMap<u64, Mat> {
        let mut placed = BTreeMap::clone(&self.fixed);
        for occ in self.order.iter() {
            let Some(&(from, joint, from_a)) = self.parent.get(occ) else { continue };
            if let Some(m) = placed.get(&from).and_then(|t| self.step(joint, from_a, t, vals)) {
                placed.insert(*occ, m);
            }
        }
        placed
    }

    /// The fixed occurrence an occurrence is placed from, and the tree joints from it up to that one.
    fn path(&self, mut occ: u64) -> (u64, Vec<(u64, bool)>) {
        let mut up = Vec::new();
        while let Some(&(from, joint, from_a)) = self.parent.get(&occ) {
            if up.len() > self.order.len() {
                break;
            }
            up.push((joint, from_a));
            occ = from;
        }
        (occ, up)
    }

    /// One occurrence's world placement for these values.
    fn world(&self, occ: u64, vals: &Values) -> Option<Mat> {
        let (root, up) = self.path(occ);
        let mut t = *self.fixed.get(&root)?;
        for (joint, from_a) in up.iter().rev() {
            t = self.step(*joint, *from_a, &t, vals)?;
        }
        Some(t)
    }
}

/// Storage shared by one residual callback's evaluations, scoped to its immutable tree.
/// Keep map nodes and path capacity, but invalidate every placement before reading new values.
struct PlacementWorkspace<'tree, 'doc> {
    tree: &'tree Tree<'doc>,
    placed: BTreeMap<u64, Option<Mat>>,
    path: Vec<(u64, u64, bool)>,
}

impl<'tree, 'doc> PlacementWorkspace<'tree, 'doc> {
    fn new(tree: &'tree Tree<'doc>) -> Self {
        Self { tree, placed: BTreeMap::new(), path: Vec::new() }
    }

    fn at<'values>(&'values mut self, values: &'values Values) -> Placements<'values, 'tree, 'doc> {
        for placed in self.placed.values_mut() {
            *placed = None;
        }
        Placements { workspace: self, values }
    }
}

/// Only this guard can read placements. Its values stay immutable until it is dropped;
/// obtaining the next guard clears validity while retaining the allocated storage.
struct Placements<'values, 'tree, 'doc> {
    workspace: &'values mut PlacementWorkspace<'tree, 'doc>,
    values: &'values Values,
}

impl Placements<'_, '_, '_> {
    fn world(&mut self, mut occurrence: u64) -> Option<Mat> {
        self.workspace.path.clear();
        let mut t = loop {
            if let Some(t) = self.workspace.placed.get(&occurrence).and_then(Option::as_ref).or_else(|| self.workspace.tree.fixed.get(&occurrence)) {
                break *t;
            }
            if self.workspace.path.len() >= self.workspace.tree.order.len() {
                return None;
            }
            let &(from, joint, from_a) = self.workspace.tree.parent.get(&occurrence)?;
            self.workspace.path.push((occurrence, joint, from_a));
            occurrence = from;
        };
        while let Some((occurrence, joint, from_a)) = self.workspace.path.pop() {
            t = self.workspace.tree.step(joint, from_a, &t, self.values)?;
            #[cfg(test)]
            if !self.workspace.placed.contains_key(&occurrence) {
                tests::PLACEMENT_INSERTS.with(|inserts| inserts.set(inserts.get() + 1));
            }
            self.workspace.placed.insert(occurrence, Some(t));
        }
        Some(t)
    }

    fn closure_gaps(&mut self, closing: &[u64], scale: f64, out: &mut Vec<f64>) -> Option<()> {
        for id in closing {
            let (joint, frames) = (self.workspace.tree.joints.get(id)?, self.workspace.tree.frames.get(id)?);
            let tb = self.world(joint.b.occurrence)?;
            let ta = self.world(joint.a.occurrence)?;
            let want = self.workspace.tree.step(*id, true, &ta, self.values)?;
            for p in [Vec3::ZERO, Vec3::X * scale, Vec3::Y * scale] {
                let at = apply_point(&frames.b, p);
                let d = apply_point(&want, at) - apply_point(&tb, at);
                out.extend([d.x, d.y, d.z]);
            }
        }
        Some(())
    }

    /// How each of the values `vars` the mask `sloped` marks moves what a tree joint places: for
    /// a value of a tree joint, the world rate `D` with d(world)/d(value) = `D` · world for every
    /// occurrence placed through that joint (a point fixed to one moves at `D` applied to it: the
    /// joint's axis crossed with the point's offset from it for a turn, the axis for a move).
    /// `None` for a value of any other joint, and for one not marked.
    fn rates(&mut self, vars: &[(u64, usize)], sloped: &[bool]) -> Option<Vec<Option<Mat>>> {
        let tree = self.workspace.tree;
        let wanted: BTreeSet<u64> = vars.iter().zip(sloped).filter(|(_, s)| **s).map(|((id, _), _)| *id).collect();
        // The occurrence each of those joints places.
        let placed_by: BTreeMap<u64, u64> =
            tree.parent.iter().filter(|(_, (_, joint, _))| wanted.contains(joint)).map(|(occ, (_, joint, _))| (*joint, *occ)).collect();
        let mut rates = Vec::with_capacity(vars.len());
        for ((id, i), s) in vars.iter().zip(sloped) {
            let Some(child) = placed_by.get(id).filter(|_| *s) else {
                rates.push(None);
                continue;
            };
            let &(from, _, from_a) = tree.parent.get(child)?;
            let (parent, placed) = (self.world(from)?, self.world(*child)?);
            let (joint, frames) = (tree.joints.get(id)?, tree.frames.get(id)?);
            let q = self.values.get(id).map(Vec::as_slice).unwrap_or(&[]);
            let inverse_b = frames.inverse_b.as_ref()?;
            // The step's derivative, the step as `JointFrames::through` takes it.
            let slope = mat_mul(&link_slope(joint, q, *i), inverse_b);
            let step = if from_a {
                mat_mul(&mat_mul(&parent, &frames.a), &slope)
            } else {
                // d(L⁻¹) = −L⁻¹ · dL · L⁻¹.
                let back = mat_inverse(&mat_mul(&link_of(joint, q), inverse_b))?;
                let mut d = mat_mul(&mat_mul(&back, &slope), &back);
                for v in d.iter_mut().flatten() {
                    *v = -*v;
                }
                mat_mul(&mat_mul(&parent, &d), frames.inverse_a.as_ref()?)
            };
            rates.push(Some(mat_mul(&step, &mat_inverse(&placed)?)));
        }
        Some(rates)
    }

    /// The Jacobian of `closure_gaps` over the values `vars`, times `weight`, into the rows from
    /// `row` on of `jac` (row-major, `vars.len()` columns): the columns `sloped` marks, from the
    /// joints' motion at these values (`rates`), the others left as they are. A gap is a point
    /// of the closing joint's B frame where the joint puts it from A less where the tree puts B:
    /// a value on A's path moves the first, one on B's the second, a closing joint's own value
    /// only the first through its link.
    fn closure_slopes(
        &mut self,
        closing: &[u64],
        scale: f64,
        vars: &[(u64, usize)],
        sloped: &[bool],
        rates: &[Option<Mat>],
        weight: f64,
        row: usize,
        jac: &mut [f64],
    ) -> Option<()> {
        let n = vars.len();
        let tree = self.workspace.tree;
        for (c, id) in closing.iter().enumerate() {
            let (joint, frames) = (tree.joints.get(id)?, tree.frames.get(id)?);
            let tb = self.world(joint.b.occurrence)?;
            let ta = self.world(joint.a.occurrence)?;
            let want = tree.step(*id, true, &ta, self.values)?;
            let on = |occ: u64| -> BTreeSet<u64> { tree.path(occ).1.iter().map(|(k, _)| *k).collect() };
            let (on_a, on_b) = (on(joint.a.occurrence), on(joint.b.occurrence));
            let q = self.values.get(id).map(Vec::as_slice).unwrap_or(&[]);
            for (p, point) in [Vec3::ZERO, Vec3::X * scale, Vec3::Y * scale].into_iter().enumerate() {
                let at = apply_point(&frames.b, point);
                let (wanted, there) = (apply_point(&want, at), apply_point(&tb, at));
                for (k, (((var, i), s), rate)) in vars.iter().zip(sloped).zip(rates).enumerate() {
                    if !*s {
                        continue;
                    }
                    let d = if var == id {
                        let slope = mat_mul(&mat_mul(&mat_mul(&ta, &frames.a), &link_slope(joint, q, *i)), frames.inverse_b.as_ref()?);
                        apply_point(&slope, at)
                    } else if let Some(rate) = rate {
                        let a = if on_a.contains(var) { apply_point(rate, wanted) } else { Vec3::ZERO };
                        let b = if on_b.contains(var) { apply_point(rate, there) } else { Vec3::ZERO };
                        a - b
                    } else {
                        Vec3::ZERO
                    };
                    for (axis, v) in [d.x, d.y, d.z].into_iter().enumerate() {
                        *jac.get_mut((row + c * 9 + p * 3 + axis) * n + k)? = v * weight;
                    }
                }
            }
        }
        Some(())
    }
}

/// The values among `vars` whose Jacobian columns come from the joints' motion: all but the ones
/// a motion link reads (they move the values the link sets as well), which are taken by central
/// differences.
fn sloped_values(asm: &Assembly, vars: &[(u64, usize)]) -> Vec<bool> {
    vars.iter().map(|(id, i)| !asm.links.iter().any(|l| l.a == *id && l.ia == *i)).collect()
}

/// Values the loop solver moves at most in one group of loops, and loop-closing joints it takes
/// on at most: larger ones are only checked (a group with more values moves only those of its
/// loops that need to move, `moving_loops_values`).
const MAX_LOOP_VALUES: usize = 64;
/// Values a group of loops is solved with when it cannot be narrowed to the loops that need to
/// move (`moving_loops_values`): a ring of links, where every loop of the group runs through the
/// value that moves, is one group of them all and cannot be narrowed. The group is solved whole,
/// as long as it is this big, so that closing such a ring does not lock the model up (#18880).
const MAX_LOOP_VALUES_WHOLE: usize = 256;
const MAX_LOOPS: usize = 100;
/// Loop-closing joints one solve takes on at most, over all its groups: a part placed by several
/// relations closes a loop with each one after the first, so a panel of parts has many small
/// groups.
const MAX_CLOSING: usize = 5_000;
/// Residual evaluations one solve may spend on all its loops, before what a held value's travel
/// adds (`LoopWork::allow_travel`).
const MAX_LOOP_WORK: usize = 200_000;
/// Follow steps (`close_group_by`: no loop value moves more than 5° or a twentieth of the loops'
/// size) that each further `MAX_LOOP_WORK` pays for: a half turn of a driven crank.
const TRAVEL_STEPS_PER_WORK: f64 = 36.0;
/// The most `MAX_LOOP_WORK`s one solve may spend however far its held values travel: the solve's
/// own and fifteen half turns' more. A longer drive fails rather than running on.
const MAX_LOOP_WORK_TRAVEL: usize = 16;
/// Residual evaluations between two looks at whether the solve's watcher cancelled it.
const CANCEL_CHECK_EVERY: usize = 1024;

/// The residual evaluations one solve of the loops has spent, of the ones it may spend. The work
/// a held value's path needs grows with how far it travels: a crank followed a full turn from
/// where it is needs twice the follow steps of a half turn, so the budget grows with the travel
/// (`allow_travel`), up to a cap. Running out is remembered (`ran_out`), so a drive can tell a
/// loop that would not close from one that was not followed to the end.
struct LoopWork {
    spent: std::cell::Cell<usize>,
    limit: std::cell::Cell<usize>,
    ran_out: std::cell::Cell<bool>,
    /// The solve's watcher cancelled it: no budget is left, however much was allowed.
    cancelled: std::cell::Cell<bool>,
}

impl LoopWork {
    fn new() -> Self {
        Self {
            spent: std::cell::Cell::new(0),
            limit: std::cell::Cell::new(MAX_LOOP_WORK),
            ran_out: std::cell::Cell::new(false),
            cancelled: std::cell::Cell::new(false),
        }
    }

    /// Spend one evaluation: false once the budget is gone. A watched solve that was cancelled
    /// (`crate::progress::cancelled`, a Motion Study step solving beside the window) has no
    /// budget left either: it stops at the next check rather than following the loops to the end.
    fn spend(&self) -> bool {
        self.spent.set(self.spent.get().saturating_add(1));
        if self.spent.get().is_multiple_of(CANCEL_CHECK_EVERY) && crate::progress::cancelled() {
            self.cancelled.set(true);
        }
        let ok = self.left();
        if !ok {
            self.ran_out.set(true);
        }
        ok
    }

    /// Whether there is budget left.
    fn left(&self) -> bool {
        !self.cancelled.get() && self.spent.get() <= self.limit.get()
    }

    /// Raise the budget for a path of `steps` follow steps: one `MAX_LOOP_WORK` for the solve and
    /// one more for each `TRAVEL_STEPS_PER_WORK` of them, never past `MAX_LOOP_WORK_TRAVEL`.
    fn allow_travel(&self, steps: f64) {
        let mut units = 1;
        // Counted up rather than cast: `steps` may be huge (a drive of millions of degrees).
        while units < MAX_LOOP_WORK_TRAVEL && steps > (units - 1) as f64 * TRAVEL_STEPS_PER_WORK {
            units += 1;
        }
        self.limit.set(self.limit.get().max(MAX_LOOP_WORK.saturating_mul(units)));
    }

    /// Run `look`, a search a stuck solve ends with, on work of its own: what it spends, and
    /// whether it runs out, is not the solve's, so neither this path nor a later group of loops
    /// runs out where it did not before.
    fn beside_the_budget<T>(&self, look: impl FnOnce() -> Option<T>) -> Option<T> {
        if !self.left() {
            return None;
        }
        let (limit, spent, ran_out) = (self.limit.get(), self.spent.get(), self.ran_out.get());
        self.limit.set(spent.saturating_add(MAX_LOOP_WORK));
        let found = look();
        self.limit.set(limit);
        self.spent.set(spent);
        self.ran_out.set(ran_out);
        found
    }
}

/// Held joint values by (joint, value index): the value each moves from.
pub type Held = BTreeMap<(u64, usize), f64>;

/// The values that set the `around` joints' values through motion links, followed back through
/// every link to them (several links may write one value; `apply_links`' order decides which
/// wins on the way): all the values reached, and those that no link sets (the ones a solve can move).
/// `linked` holds at least the values links set. Each link is followed once, however long the chains.
fn link_chains(asm: &Assembly, tree: &Tree, around: &BTreeSet<u64>, linked: &BTreeSet<(u64, usize)>) -> (BTreeSet<(u64, usize)>, Vec<(u64, usize)>) {
    let (mut feeds, mut starts) = (BTreeSet::new(), Vec::new());
    let mut frontier: BTreeSet<(u64, usize)> =
        around.iter().filter_map(|id| tree.joints.get(id)).flat_map(|j| (0..j.kind.dofs().len()).map(|i| (j.id, i))).collect();
    if !frontier.iter().any(|v| linked.contains(v)) {
        return (feeds, starts);
    }
    // The links by the value they set.
    let mut onto: Vec<&MotionLink> = asm.links.iter().collect();
    onto.sort_unstable_by_key(|l| (l.b, l.ib));
    let links_onto = |v: (u64, usize)| {
        let first = onto.partition_point(|l| (l.b, l.ib) < v);
        onto[first..].iter().take_while(move |l| (l.b, l.ib) == v)
    };
    let mut seen = frontier.clone();
    // Each round follows the links onto values not seen before, so it ends.
    loop {
        let mut next: BTreeSet<(u64, usize)> = BTreeSet::new();
        for l in frontier.iter().flat_map(|v| links_onto(*v)) {
            #[cfg(test)]
            LINKS_FOLLOWED.with(|n| n.set(n.get() + 1));
            if !seen.contains(&(l.a, l.ia)) {
                next.insert((l.a, l.ia));
            }
        }
        if next.is_empty() {
            break;
        }
        for &(id, i) in &next {
            feeds.insert((id, i));
            if !linked.contains(&(id, i)) && tree.joints.get(&id).is_some_and(|j| i < j.kind.dofs().len()) {
                starts.push((id, i));
            }
        }
        seen.extend(next.iter().copied());
        frontier = next;
    }
    (feeds, starts)
}

/// Adds to `joints` those that motion links carry any of their values into, down every chain: each link
/// followed once.
fn add_driven_joints(asm: &Assembly, joints: &mut BTreeSet<u64>) {
    let mut driven: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for l in &asm.links {
        driven.entry(l.a).or_default().push(l.b);
    }
    let mut ahead: Vec<u64> = joints.iter().copied().collect();
    while let Some(j) = ahead.pop() {
        for b in driven.get(&j).into_iter().flatten() {
            #[cfg(test)]
            LINKS_FOLLOWED.with(|n| n.set(n.get() + 1));
            if joints.insert(*b) {
                ahead.push(*b);
            }
        }
    }
}

/// The values that move each value a motion link sets: the values its link chain starts from,
/// which no link sets (none for a chain that comes back round on itself, which only a hand-edited
/// design has). A driven gear's turn is its driving gear's: one degree of freedom, not two.
fn link_sources(asm: &Assembly) -> BTreeMap<(u64, usize), BTreeSet<(u64, usize)>> {
    let mut into: BTreeMap<(u64, usize), Vec<(u64, usize)>> = BTreeMap::new();
    for l in &asm.links {
        into.entry((l.b, l.ib)).or_default().push((l.a, l.ia));
    }
    let mut sources = BTreeMap::new();
    if into.is_empty() {
        return sources;
    }
    // A link from a value its joint doesn't have (a hand-edited design) moves nothing.
    let real: BTreeSet<(u64, usize)> = asm.joints.iter().flat_map(|j| (0..j.kind.dofs().len()).map(|i| (j.id, i))).collect();
    // Down each chain from its start, a linked value starts from what the one before it does: one step
    // a link, where looking back from every value takes the square of a chain's length.
    if let Some(links) = links_from_their_starts(asm) {
        for l in links {
            let a = (l.a, l.ia);
            let from = sources.get(&a).cloned().unwrap_or_else(|| real.contains(&a).then_some(a).into_iter().collect());
            sources.insert((l.b, l.ib), from);
        }
        return sources;
    }
    for &v in into.keys() {
        // Back along the links, as far as such links carry a value (`MAX_LINK_PASSES`).
        let (mut from, mut seen) = (BTreeSet::new(), BTreeSet::from([v]));
        let mut frontier = vec![v];
        for _ in 0..MAX_LINK_PASSES {
            let mut next = Vec::new();
            for w in frontier.iter().filter_map(|w| into.get(w)).flatten() {
                if !seen.insert(*w) {
                    continue;
                }
                if into.contains_key(w) {
                    next.push(*w);
                } else if real.contains(w) {
                    from.insert(*w);
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        sources.insert(v, from);
    }
    sources
}

/// The held values among `touches` that move: (joint, index, from, to), `from` within the
/// joint's limits. A suppressed joint still sets values through its motion links.
fn held_moves(asm: &Assembly, held: &Held, touches: &BTreeSet<(u64, usize)>, vals: &Values) -> Vec<(u64, usize, f64, f64)> {
    let mut moves = Vec::new();
    for ((id, i), from) in held.iter().filter(|(v, _)| touches.contains(v)) {
        let (Some(j), Some(to)) = (asm.joints.iter().find(|j| j.id == *id), vals.get(id).and_then(|q| q.get(*i))) else { continue };
        let from = match j.limits.get(*i).copied().flatten() {
            Some((lo, hi)) => from.max(lo.min(hi)).min(hi.max(lo)),
            None => *from,
        };
        if from != *to {
            moves.push((*id, *i, from, *to));
        }
    }
    moves
}

/// Close the loops, each group of loops that share joints on its own: see `close_group`.
/// Returns the moved joints' new stored values (and updates `vals`), and the closing joints of
/// the groups whose held values moved but which can't stay closed on the way (nothing in those
/// moves; a group that can't close without moving is left to the conflict check).
/// The third value is whether a group got stuck because the solve ran out of work
/// (`LoopWork`), not because its loops came apart.
/// `kept`: the loops' groups where the layout worked them out already ([`groups_of`]).
fn close_loops(
    tree: &Tree,
    closing: &[u64],
    asm: &Assembly,
    held: &Held,
    vals: &mut Values,
    kept: Option<&[Group]>,
) -> (Values, BTreeSet<u64>, bool) {
    let (mut changed, mut stuck) = (BTreeMap::new(), BTreeSet::new());
    if closing.len() > MAX_CLOSING {
        return (Values::new(), stuck, false);
    }
    let linked = set_values(asm);
    let groups = groups_of(kept, tree, closing, asm, &linked);
    let work = LoopWork::new();
    let mut ran_out = false;
    for (group, around, touches) in groups.iter().filter(|(c, _, _)| c.len() <= MAX_LOOPS) {
        let moves = held_moves(asm, held, touches, vals);
        match close_group(tree, group, around, &moves, asm, held, &linked, &work, vals) {
            Some(m) => changed.extend(m),
            None if !moves.is_empty() => {
                ran_out |= work.ran_out.get();
                stuck.extend(group.iter().copied());
            }
            None => {}
        }
    }
    // The stored values with what each group moved (groups may move different values of one
    // joint).
    let mut moved = Values::new();
    for ((id, i), v) in changed {
        let Some(j) = tree.joints.get(&id) else { continue };
        let q = moved.entry(id).or_insert_with(|| {
            let mut q = tree.stored(j).to_vec();
            q.resize(j.kind.dofs().len(), 0.0);
            q
        });
        if let Some(slot) = q.get_mut(i) {
            *slot = v;
        }
    }
    (moved, stuck, ran_out)
}

/// A group of loops solved together: its closing joints, the joints around them, and the values
/// it touches.
type Group = (Vec<u64>, BTreeSet<u64>, BTreeSet<(u64, usize)>);

/// The loops' groups. Each loop: its closing joint and the joints on the tree paths between its
/// sides; loops that share a value (of a joint, or one feeding them through links) are solved
/// together.
fn loop_groups(tree: &Tree, closing: &[u64], asm: &Assembly, linked: &BTreeSet<(u64, usize)>) -> Vec<Group> {
    group_loops(closing.iter().filter_map(|id| one_loop(tree, *id, asm, linked).map(|(around, touches)| (*id, around, touches))).collect())
}

/// The loops' groups ([`loop_groups`]): `kept`, where the layout the tree and its closing joints
/// come from worked them out on the same assembly ([`Built::groups`]), else worked out here.
fn groups_of<'g>(
    kept: Option<&'g [Group]>,
    tree: &Tree,
    closing: &[u64],
    asm: &Assembly,
    linked: &BTreeSet<(u64, usize)>,
) -> std::borrow::Cow<'g, [Group]> {
    match kept {
        Some(groups) => std::borrow::Cow::Borrowed(groups),
        None => std::borrow::Cow::Owned(loop_groups(tree, closing, asm, linked)),
    }
}

/// Group loops (closing joint, joints around, values touched) taken in order: each one joins every
/// earlier group it shares a value with. A group lists its newest loop's closing joint, then those
/// of the groups that loop joined, oldest first; the groups come in the order of their newest
/// loop. The newest loop stands for its group: each value leads to the first loop that touched it
/// and each loop to a later one of its group, so a loop finds the groups it shares a value with
/// without testing every group, and each loop's sets join its group's once, at the end (#27953).
fn group_loops(loops: Vec<(u64, BTreeSet<u64>, BTreeSet<(u64, usize)>)>) -> Vec<Group> {
    /// The newest loop of `k`'s group, pointing each loop on the way two steps further.
    fn newest(up: &mut [usize], mut k: usize) -> usize {
        while let Some(&next) = up.get(k).filter(|&&next| next != k) {
            let skip = up.get(next).copied().unwrap_or(next);
            if let Some(slot) = up.get_mut(k) {
                *slot = skip;
            }
            k = skip;
        }
        k
    }
    // Each loop's later loop of its group (itself when it is the newest), the newest loops of the
    // groups each loop joined (oldest first), and the first loop to touch each value.
    let mut up: Vec<usize> = (0..loops.len()).collect();
    let mut joined: Vec<Vec<usize>> = vec![Vec::new(); loops.len()];
    let mut first: HashMap<(u64, usize), usize> = HashMap::new();
    for (k, (_, _, touches)) in loops.iter().enumerate() {
        let mut heads = BTreeSet::new();
        for v in touches {
            #[cfg(test)]
            tests::PROBES.with(|n| n.set(n.get() + 1));
            match first.entry(*v) {
                std::collections::hash_map::Entry::Occupied(m) => {
                    heads.insert(newest(&mut up, *m.get()));
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(k);
                }
            }
        }
        for h in &heads {
            if let Some(slot) = up.get_mut(*h) {
                *slot = k;
            }
        }
        if let Some(slot) = joined.get_mut(k) {
            *slot = heads.into_iter().collect();
        }
    }
    // Each group from its newest loop down through the groups each loop joined.
    let mut groups = Vec::new();
    for k in 0..loops.len() {
        if up.get(k) != Some(&k) {
            continue;
        }
        let (mut members, mut around, mut touches) = (Vec::new(), BTreeSet::new(), BTreeSet::new());
        let mut stack = vec![k];
        while let Some(m) = stack.pop() {
            let Some((id, a, t)) = loops.get(m) else { continue };
            #[cfg(test)]
            tests::COPIES.with(|n| n.set(n.get() + 1 + a.len() + t.len()));
            members.push(*id);
            // Each element inserted on its own: `append` would rebuild the group's growing sets
            // for every loop of a long chain.
            around.extend(a.iter().copied());
            touches.extend(t.iter().copied());
            if let Some(next) = joined.get(m) {
                stack.extend(next.iter().rev());
            }
        }
        groups.push((members, around, touches));
    }
    groups
}

/// One loop: the closing joint `id` and the joints on the tree paths between its sides, and the
/// values it depends on (its joints' and those its links read). Loops tie together through a
/// shared value only (a rigid joint on both paths has none; two values of one joint can feed two
/// independent loops). None for a joint between an occurrence and itself (only a hand-edited file
/// has one), which is only checked.
fn one_loop(tree: &Tree, id: u64, asm: &Assembly, linked: &BTreeSet<(u64, usize)>) -> Option<(BTreeSet<u64>, BTreeSet<(u64, usize)>)> {
    let j = tree.joints.get(&id)?;
    if j.a.occurrence == j.b.occurrence {
        return None;
    }
    let side = |occ: u64| -> BTreeSet<u64> { tree.path(occ).1.iter().map(|(k, _)| *k).collect() };
    let mut around: BTreeSet<u64> = side(j.a.occurrence).symmetric_difference(&side(j.b.occurrence)).copied().collect();
    around.insert(id);
    let mut touches = link_chains(asm, tree, &around, linked).0;
    touches.extend(around.iter().filter_map(|id| tree.joints.get(id)).flat_map(|j| (0..j.kind.dofs().len()).map(|i| (j.id, i))));
    Some((around, touches))
}

/// The values to move in a group of loops with more than the solver moves at once (a frame of
/// profiles held by many planar joints, #9687): those of the loops that need to move, open at the
/// start (beyond what the conflict check lets pass) or reading a held value that moves, and the
/// closing joints' of the closed loops those values move, when they are few enough. Every loop of
/// the group is still kept closed. None when no loop needs to move, or those that do have too
/// many values themselves. A solve that needs other values of a closed loop (one whose closing
/// joint is rigid) is not found: that group stays a conflict, as a group this size was before.
fn moving_loops_values(
    tree: &Tree,
    closing: &[u64],
    moves: &[(u64, usize, f64, f64)],
    asm: &Assembly,
    held: &Held,
    linked: &BTreeSet<(u64, usize)>,
    vals: &Values,
    scale: f64,
) -> Option<Vec<(u64, usize)>> {
    let moved: BTreeSet<(u64, usize)> = moves.iter().map(|(id, i, ..)| (*id, *i)).collect();
    let mut gaps = Vec::with_capacity(closing.len() * 9);
    closure_gaps(&mut PlacementWorkspace::new(tree), closing, vals, scale, &mut gaps)?;
    let loose = loose_gap(scale);
    let (mut around, mut others) = (BTreeSet::new(), Vec::new());
    for (id, gap) in closing.iter().zip(gaps.chunks(9)) {
        let Some((joints, touches)) = one_loop(tree, *id, asm, linked) else { continue };
        if largest(gap) > loose || !touches.is_disjoint(&moved) {
            around.extend(joints);
        } else {
            others.push((*id, touches));
        }
    }
    let mut vars = unknowns(tree, &around, asm, linked, held);
    if vars.is_empty() {
        return None;
    }
    // A closed loop through a value that moves stays closed by its own closing joint's values
    // (a part slid on one planar joint slides on its second): they are on no tree path, so no other
    // loop runs through them, but a motion link setting one moves the value its chain starts from,
    // and the loops through that follow the same way.
    while vars.len() <= MAX_LOOP_VALUES {
        let moving: BTreeSet<(u64, usize)> = vars.iter().copied().collect();
        let follow: BTreeSet<u64> = others.iter().filter(|(_, touches)| !touches.is_disjoint(&moving)).map(|(id, _)| *id).collect();
        others.retain(|(id, _)| !follow.contains(id));
        let before = vars.len();
        for v in unknowns(tree, &follow, asm, linked, held) {
            if !vars.contains(&v) {
                vars.push(v);
            }
        }
        if vars.len() == before {
            break;
        }
    }
    (vars.len() <= MAX_LOOP_VALUES).then_some(vars)
}

/// The values a solve of the loops `around` moves: every value of their joints but the `held`
/// ones and motion-link targets, and the values the targets' link chains start from.
fn unknowns(tree: &Tree, around: &BTreeSet<u64>, asm: &Assembly, linked: &BTreeSet<(u64, usize)>, held: &Held) -> Vec<(u64, usize)> {
    let mut vars: Vec<(u64, usize)> = Vec::new();
    for j in around.iter().filter_map(|id| tree.joints.get(id)) {
        vars.extend((0..j.kind.dofs().len()).map(|i| (j.id, i)).filter(|v| !linked.contains(v) && !held.contains_key(v)));
    }
    for v in link_chains(asm, tree, around, linked).1 {
        if !held.contains_key(&v) && !vars.contains(&v) {
            vars.push(v);
        }
    }
    vars
}

/// Each value's limits, or none.
fn limit_bounds(tree: &Tree, vars: &[(u64, usize)]) -> Vec<(f64, f64)> {
    vars.iter()
        .map(|(id, i)| match tree.joints.get(id).and_then(|j| j.limits.get(*i).copied().flatten()) {
            Some((lo, hi)) => (lo.min(hi), hi.max(lo)),
            None => (f64::NEG_INFINITY, f64::INFINITY),
        })
        .collect()
}

/// The loops' size: the diagonal of the box around their joints' A frames, 1 mm to 1 km. Points
/// that far apart weigh turns like moves.
fn loop_scale(tree: &Tree, around: &BTreeSet<u64>, vals: &Values) -> f64 {
    let joints: Aabb3 = around
        .iter()
        .filter_map(|id| {
            let (j, frames) = (tree.joints.get(id)?, tree.frames.get(id)?);
            Some(apply_point(&mat_mul(&tree.world(j.a.occurrence, vals)?, &frames.a), Vec3::ZERO))
        })
        .collect();
    if joints.is_empty() { 1.0 } else { joints.diagonal().clamp(1.0, 1e6) }
}

/// How far each closing joint is from meeting: three points of B's joint frame, `scale` apart,
/// where the joint wants them against where the tree puts them (appended to `out`).
fn closure_gaps(workspace: &mut PlacementWorkspace, closing: &[u64], vals: &Values, scale: f64, out: &mut Vec<f64>) -> Option<()> {
    workspace.at(vals).closure_gaps(closing, scale, out)
}

/// How far a closing joint may be off before it is a conflict: its frames apart by more than
/// this many millimetres or turned by more than this many radians (a micrometre over a metre).
/// Holes picked on parts are rarely exactly in line: axes a few hundredths of a microradian
/// apart (#6211) are not a conflict, and the loop through them still moves.
const CONFLICT_MM: f64 = 1e-4;
const CONFLICT_RAD: f64 = 1e-6;

/// The largest gap (`closure_gaps`, for loops of size `scale`) that still passes the conflict
/// check, with room to spare.
fn loose_gap(scale: f64) -> f64 {
    CONFLICT_MM.min(CONFLICT_RAD * scale) / 4.0
}

/// Close loops whose gaps `f` gives from `x`, and the tolerance to keep them closed to from here
/// on: `tol`, or, where they come no closer than that but within `loose`, a little more than they
/// do come. Faces modelled a few nanometres apart along parallel axes, or axes a hair out of
/// parallel, leave a gap no value of a planar loop takes out (the second one that grows as the
/// loop turns); the loop still moves, as closed as it comes. `None` when they can't close.
fn close_within(f: &mut dyn FnMut(&[f64]) -> Option<Vec<f64>>, x: &mut Vec<f64>, bounds: &[(f64, f64)], tol: f64, loose: f64) -> Option<f64> {
    close_within_by(&mut |y, _| f(y), x, bounds, tol, loose, false)
}

/// `close_within` on a residual that gives the columns of its Jacobian it can (`sloped`).
fn close_within_by(f: &mut Sloped, x: &mut Vec<f64>, bounds: &[(f64, f64)], tol: f64, loose: f64, sloped: bool) -> Option<f64> {
    if least_squares_by(f, x, bounds, tol, sloped) {
        return Some(tol);
    }
    let left = largest(&f(x, None)?);
    (left <= loose).then(|| (4.0 * left).clamp(tol, loose.max(tol)))
}

/// A free closing pin can turn without moving the tree. A held angle or a
/// motion link target is absent from `vars`. A link source could move other
/// joints, so it cannot be seated on its own either.
fn closing_pin(tree: &Tree, asm: &Assembly, closing: &[u64], vars: &[(u64, usize)]) -> Option<usize> {
    let [id] = closing else { return None };
    let j = tree.joints.get(id)?;
    if j.kind != JointKind::Revolute || j.exprs.value(0).is_some() || asm.links.iter().any(|link| link.a == *id) {
        return None;
    }
    vars.iter().position(|v| *v == (*id, 0))
}

/// At a half turn about a pin the squared point gaps are largest, but their
/// slope is zero. If the initial fit stalls there, fit just the closing pin
/// from the other side, keeping the tree where it started. Never restart
/// during a drive or drag: the loop must stay closed along the whole path.
fn close_at_start(f: &mut Sloped, x: &mut Vec<f64>, bounds: &[(f64, f64)], tol: f64, loose: f64, sloped: bool, pin: Option<usize>) -> Option<f64> {
    let Some(i) = pin else { return close_within_by(f, x, bounds, tol, loose, sloped) };
    let mut start = x.clone();
    if let Some(t) = close_within_by(f, x, bounds, tol, loose, sloped) {
        return Some(t);
    }
    let &(lo, hi) = bounds.get(i)?;
    let from = *start.get(i)?;
    for turn in [std::f64::consts::PI, -std::f64::consts::PI] {
        let to = from + turn;
        if !(lo..=hi).contains(&to) {
            continue;
        }
        let mut angle = vec![to];
        let mut gaps = |q: &[f64]| {
            *start.get_mut(i)? = *q.first()?;
            f(&start, None)
        };
        if let Some(t) = close_within(&mut gaps, &mut angle, &[(lo, hi)], tol, loose) {
            *start.get_mut(i)? = *angle.first()?;
            *x = start;
            return Some(t);
        }
    }
    None
}

/// Occurrences whose degrees of freedom are worked out through their loops, at most; the rest
/// keep the tree's count.
const MAX_DOF_OCCURRENCES: usize = 256;

/// How far `nearby_pose` moves each value: radians for an angle, a share of the loops' size for a
/// distance. Far enough for a part's motion that vanishes at a dead point to show in a rank, near
/// enough to stay on the mechanism's branch.
const NUDGE: f64 = 1e-3;

/// A pose of the loops near `vals`: each value they move nudged by an amount of its own within
/// its limits (so the nudge points in no special direction), then each group of loops closed
/// again. A group that can't close again, or only further away than a few nudges (on another
/// branch), keeps its values. It has a work budget of its own.
fn nearby_pose(tree: &Tree, groups: &[Group], asm: &Assembly, linked: &BTreeSet<(u64, usize)>, vals: &Values) -> Values {
    let mut near = vals.clone();
    let mut spent = 0usize;
    for (closing, around, _) in groups {
        let vars = unknowns(tree, around, asm, linked, &Held::new());
        if vars.is_empty() || vars.len() > MAX_LOOP_VALUES {
            continue;
        }
        let scale = loop_scale(tree, around, vals);
        let step: Vec<f64> =
            vars.iter().map(|(id, i)| NUDGE * if tree.joints.get(id).is_some_and(|j| j.kind.is_angle(*i)) { 1.0 } else { scale }).collect();
        let bounds = limit_bounds(tree, &vars);
        let x0: Vec<f64> = vars.iter().map(|(id, i)| near.get(id).and_then(|q| q.get(*i)).copied().unwrap_or(0.0)).collect();
        let mut x: Vec<f64> = x0
            .iter()
            .zip(step.iter().zip(&bounds))
            .enumerate()
            .map(|(k, (v, (d, (lo, hi))))| {
                // 0.5 to 1.5 nudges, alternately up and down.
                let w = 0.5 + (k as f64 * 0.618_034).fract();
                (v + d * if k % 2 == 0 { w } else { -w }).max(*lo).min(*hi)
            })
            .collect();
        let mut workspace = PlacementWorkspace::new(tree);
        let mut work = near.clone();
        let mut gaps = |x: &[f64]| -> Option<Vec<f64>> {
            spent += 1;
            if spent > MAX_LOOP_WORK {
                return None;
            }
            for ((id, i), v) in vars.iter().zip(x) {
                if let Some(slot) = work.get_mut(id).and_then(|q| q.get_mut(*i)) {
                    *slot = *v;
                }
            }
            apply_links(asm, &mut work);
            let mut out = Vec::with_capacity(closing.len() * 9);
            closure_gaps(&mut workspace, closing, &work, scale, &mut out)?;
            out.iter().all(|v| v.is_finite()).then_some(out)
        };
        if close_within(&mut gaps, &mut x, &bounds, (1e-10 * scale).min(1e-7), loose_gap(scale)).is_some()
            && x.iter().zip(&x0).zip(&step).all(|((a, b), d)| (a - b).abs() <= 4.0 * d)
            && gaps(&x).is_some()
        {
            near = work;
        }
    }
    near
}

/// The degrees of freedom of the occurrences loops constrain: how many independent ways each can
/// still move with every loop kept closed, the rank of its placement over the joint values once
/// the loops' closure is taken out (rank [J_loops; J_placement] - rank J_loops). An occurrence's
/// values are those on its tree path and the unknowns of the loops on that path. It is counted at
/// the pose and at a pose nearby, and the larger count stands: at a dead point of its loop (an
/// actuator in line with the path of its tip pin) a part's motion vanishes to first order, so the
/// pose alone counts 0. The tree's count stands where a loop group is over the solver's caps or
/// the work runs out.
/// `kept`: the loops' groups where the layout worked them out already ([`groups_of`]).
fn loop_dof(tree: &Tree, closing: &[u64], asm: &Assembly, vals: &Values, dof: &mut BTreeMap<u64, usize>, kept: Option<&[Group]>) -> BTreeSet<u64> {
    let mut recomputed = BTreeSet::new();
    if closing.len() > MAX_CLOSING {
        return recomputed;
    }
    let linked = set_values(asm);
    let all_groups = groups_of(kept, tree, closing, asm, &linked);
    // The joints loops depend on: those around them, those whose values they read, and those a
    // motion link carries any of these values into. Built from all groups (including oversized
    // ones) so occurrences in large merged groups still enter the local fallback below.
    let mut relevant: BTreeSet<u64> = all_groups.iter().flat_map(|(_, a, t)| a.iter().copied().chain(t.iter().map(|(j, _)| *j))).collect();
    add_driven_joints(asm, &mut relevant);
    let groups: Vec<Group> = all_groups.iter().filter(|(c, _, _)| c.len() <= MAX_LOOPS).cloned().collect();
    // The occurrences a loop may hold or move: placed by such a joint, or below one that is
    // (worked out down the tree, parents first). The others keep the tree's count.
    let mut candidates: BTreeSet<u64> = BTreeSet::new();
    for occ in tree.order.iter() {
        if let Some(&(from, joint, _)) = tree.parent.get(occ)
            && (relevant.contains(&joint) || candidates.contains(&from))
        {
            candidates.insert(*occ);
        }
    }
    // Tree occurrences that have children, and closing joints incident to each occurrence.
    let has_children: BTreeSet<u64> = tree.parent.values().map(|&(from, _, _)| from).collect();
    let mut incident_closing: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for &cid in closing {
        if let Some(j) = tree.joints.get(&cid) {
            incident_closing.entry(j.a.occurrence).or_default().push(cid);
            if j.b.occurrence != j.a.occurrence {
                incident_closing.entry(j.b.occurrence).or_default().push(cid);
            }
        }
    }
    let linked_joints: BTreeSet<u64> = asm.links.iter().flat_map(|l| [l.a, l.b]).collect();
    let mut single_loops_cache: Option<Vec<SingleLoop>> = None;
    let (mut spent, mut counted) = (0usize, 0usize);
    // A pose nearby, when one differs.
    let near = (!candidates.is_empty()).then(|| nearby_pose(tree, &groups, asm, &linked, vals)).filter(|n| n != vals);
    for occ in tree.order.iter().filter(|o| candidates.contains(o)) {
        if spent > MAX_LOOP_WORK {
            break;
        }
        let incident = incident_closing.get(occ).map(Vec::as_slice).unwrap_or_default();
        // Fast, exact path for a leaf occurrence whose parent and every incident closing joint's
        // other end are already fixed (dof == 0) and free of motion links: only its own incident
        // joints can move or constrain it, avoiding oversized ancestor loop groups.
        if !has_children.contains(occ)
            && let Some(&(from, parent_joint, _)) = tree.parent.get(occ)
            && let Some(leaf_reach) = fixed_leaf_reach(tree, (*occ, from, parent_joint), incident, dof, &linked, &linked_joints)
        {
            let scale = loop_scale(tree, &leaf_reach.around, vals);
            if let Some(free) = free_motion(tree, asm, vals, near.as_ref(), &mut spent, &leaf_reach, scale, Watched::Occurrence(*occ)) {
                dof.insert(*occ, free.min(6));
                recomputed.insert(*occ);
                continue;
            }
        }
        let path: Vec<u64> = tree.path(*occ).1.iter().map(|(k, _)| *k).collect();
        let full = loop_reach(tree, asm, &groups, &linked, &path);
        if let Some(reach) = full.as_ref().filter(|r| !r.closers.is_empty() && r.values.len() <= MAX_LOOP_VALUES) {
            counted += 1;
            if counted > MAX_DOF_OCCURRENCES || spent > MAX_LOOP_WORK {
                break;
            }
            let scale = loop_scale(tree, &reach.around, vals);
            if let Some(free) = free_motion(tree, asm, vals, near.as_ref(), &mut spent, reach, scale, Watched::Occurrence(*occ)) {
                dof.insert(*occ, free.min(6));
                recomputed.insert(*occ);
            }
            continue;
        }
        // Full reach exceeded the caps (e.g. many fasteners merged into one loop group) or its
        // group had > MAX_LOOPS: solve a focused subset of loops touching this occurrence/path,
        // and also apply any local parallel-joint bound relative to its parent.
        let need_fallback =
            full.as_ref().is_none_or(|r| r.values.len() > MAX_LOOP_VALUES) || !incident.is_empty() || path.iter().any(|k| relevant.contains(k));
        if !need_fallback {
            continue;
        }
        counted += 1;
        if counted > MAX_DOF_OCCURRENCES || spent > MAX_LOOP_WORK {
            break;
        }
        let single_loops = single_loops_cache.get_or_insert_with(|| {
            closing
                .iter()
                .filter_map(|&cid| {
                    let (around, _) = one_loop(tree, cid, asm, &linked)?;
                    let vars = unknowns(tree, &around, asm, &linked, &Held::new());
                    Some((cid, around, vars))
                })
                .collect()
        });
        if let Some(local) = local_loop_reach(tree, asm, &linked, *occ, &path, single_loops, &has_children) {
            let scale = loop_scale(tree, &local.around, vals);
            if let Some(free) = free_motion(tree, asm, vals, near.as_ref(), &mut spent, &local, scale, Watched::Occurrence(*occ)) {
                let bound = free.min(6);
                if dof.get(occ).is_none_or(|&d| bound <= d) {
                    dof.insert(*occ, bound);
                    recomputed.insert(*occ);
                }
            }
        }
        if let Some(&(from, parent_joint, _)) = tree.parent.get(occ)
            && let Some(&parent_dof) = dof.get(&from)
            && let Some(pair_reach) = parallel_pair_reach(tree, asm, from, *occ, parent_joint, incident, &linked)
        {
            let scale = loop_scale(tree, &pair_reach.around, vals);
            if let Some(rel) = free_motion(tree, asm, vals, near.as_ref(), &mut spent, &pair_reach, scale, Watched::Pair(from, *occ)) {
                let bound = parent_dof.saturating_add(rel).min(6);
                dof.entry(*occ).and_modify(|d| *d = (*d).min(bound)).or_insert(bound);
            }
        }
    }
    // An occurrence can never have more DOF than its tree parent plus its parent joint's own DOFs.
    for occ in tree.order.iter() {
        if let Some(&(from, joint, _)) = tree.parent.get(occ)
            && let (Some(&parent_dof), Some(j)) = (dof.get(&from), tree.joints.get(&joint))
        {
            let bound = parent_dof.saturating_add(j.kind.dofs().len()).min(6);
            dof.entry(*occ).and_modify(|d| *d = (*d).min(bound)).or_insert(bound);
        }
    }
    recomputed
}

/// One closing joint's single loop: `(closing_joint, joints_around, unknown_values)`.
type SingleLoop = (u64, BTreeSet<u64>, Vec<(u64, usize)>);

/// For a leaf occurrence `occ` whose parent `from` and every incident closing joint's other end
/// are already fixed (`dof == 0`), with none of those joints coupled to motion links: its world
/// DOF depends solely on its own incident joints.
fn fixed_leaf_reach(
    tree: &Tree,
    (occ, from, parent_joint): (u64, u64, u64),
    incident_closers: &[u64],
    dof: &BTreeMap<u64, usize>,
    linked: &BTreeSet<(u64, usize)>,
    linked_joints: &BTreeSet<u64>,
) -> Option<LoopReach> {
    if incident_closers.is_empty() || dof.get(&from) != Some(&0) || linked_joints.contains(&parent_joint) {
        return None;
    }
    for cid in incident_closers {
        let j = tree.joints.get(cid)?;
        let other = if j.a.occurrence == occ {
            j.b.occurrence
        } else if j.b.occurrence == occ {
            j.a.occurrence
        } else {
            return None;
        };
        if dof.get(&other) != Some(&0) || linked_joints.contains(cid) {
            return None;
        }
    }
    let mut around = BTreeSet::from([parent_joint]);
    around.extend(incident_closers.iter().copied());
    let mut values = Vec::new();
    for j in around.iter().filter_map(|id| tree.joints.get(id)) {
        values.extend((0..j.kind.dofs().len()).map(|i| (j.id, i)).filter(|v| !linked.contains(v)));
    }
    (values.len() <= MAX_LOOP_VALUES && incident_closers.len() <= MAX_LOOPS).then(|| LoopReach { values, closers: incident_closers.to_vec(), around })
}

/// A focused subset of loops for `occ` fitting within `MAX_LOOP_VALUES` and `MAX_LOOPS`, used when
/// the full connected loop group exceeds the solver caps. Omitting other loops only relaxes the
/// mechanism, so the count is always a sound upper bound (`>= true_dof`) and exact whenever the
/// omitted loops do not further constrain `occ`.
fn local_loop_reach(
    tree: &Tree,
    asm: &Assembly,
    linked: &BTreeSet<(u64, usize)>,
    occ: u64,
    path: &[u64],
    single_loops: &[SingleLoop],
    has_children: &BTreeSet<u64>,
) -> Option<LoopReach> {
    let (mut values, mut have): (Vec<(u64, usize)>, BTreeSet<(u64, usize)>) = (Vec::new(), BTreeSet::new());
    for j in path.iter().filter_map(|k| tree.joints.get(k)) {
        for v in (0..j.kind.dofs().len()).map(|i| (j.id, i)).filter(|v| !linked.contains(v)) {
            if have.insert(v) {
                values.push(v);
            }
        }
        if values.len() > MAX_LOOP_VALUES {
            return None;
        }
    }
    let on_path: BTreeSet<u64> = path.iter().copied().collect();
    for v in link_chains(asm, tree, &on_path, linked).1 {
        if have.insert(v) {
            values.push(v);
        }
        if values.len() > MAX_LOOP_VALUES {
            return None;
        }
    }
    // Prefer loops directly incident to `occ` and backbone loops along `path` before unrelated
    // leaf occurrences' loops (so many fasteners on a plate do not crowd out plate constraints).
    let other_leaf = |o: u64| o != occ && !tree.fixed.contains_key(&o) && !has_children.contains(&o);
    let mut picks: Vec<(u8, usize, usize)> = single_loops
        .iter()
        .enumerate()
        .filter_map(|(idx, (cid, around, vars))| {
            let j = tree.joints.get(cid)?;
            let incident = j.a.occurrence == occ || j.b.occurrence == occ;
            let touches = incident || path.iter().any(|k| around.contains(k));
            if !touches {
                return None;
            }
            let touches_other_leaf = other_leaf(j.a.occurrence) || other_leaf(j.b.occurrence);
            let tier = match (incident, touches_other_leaf) {
                (true, false) => 0,
                (false, false) => 1,
                (true, true) => 2,
                (false, true) => 3,
            };
            Some((tier, vars.len(), idx))
        })
        .collect();
    picks.sort_unstable();
    let (mut closers, mut around) = (Vec::new(), BTreeSet::new());
    for (_, _, idx) in picks {
        if closers.len() >= MAX_LOOPS {
            break;
        }
        let Some((cid, loop_around, loop_vars)) = single_loops.get(idx) else { continue };
        let extra = loop_vars.iter().filter(|v| !have.contains(v)).count();
        if values.len() + extra > MAX_LOOP_VALUES {
            continue;
        }
        closers.push(*cid);
        around.extend(loop_around.iter().copied());
        for &v in loop_vars {
            if have.insert(v) {
                values.push(v);
            }
        }
    }
    (!closers.is_empty()).then_some(LoopReach { values, closers, around })
}

/// Loop reach for closing joints directly between `from` and `occ` (parallel constraints on one
/// pair, such as concentric + flush), used for the sound upper bound `dof(from) + rel_dof`.
fn parallel_pair_reach(
    tree: &Tree,
    asm: &Assembly,
    from: u64,
    occ: u64,
    parent_joint: u64,
    incident_closers: &[u64],
    linked: &BTreeSet<(u64, usize)>,
) -> Option<LoopReach> {
    let parallel: Vec<u64> = incident_closers
        .iter()
        .copied()
        .filter(|cid| {
            tree.joints
                .get(cid)
                .is_some_and(|j| (j.a.occurrence == from && j.b.occurrence == occ) || (j.a.occurrence == occ && j.b.occurrence == from))
        })
        .collect();
    if parallel.is_empty() || parallel.len() > MAX_LOOPS {
        return None;
    }
    let mut around = BTreeSet::from([parent_joint]);
    around.extend(parallel.iter().copied());
    let values = unknowns(tree, &around, asm, linked, &Held::new());
    (!values.is_empty() && values.len() <= MAX_LOOP_VALUES).then_some(LoopReach { values, closers: parallel, around })
}

/// The values that move what a tree path leads to, and the loops those values are held by.
struct LoopReach {
    values: Vec<(u64, usize)>,
    closers: Vec<u64>,
    around: BTreeSet<u64>,
}

/// What [`free_motion`] counts the motion of.
#[derive(Clone, Copy)]
enum Watched {
    Occurrence(u64),
    /// The second occurrence against the first.
    Pair(u64, u64),
}

/// What moves the joints on `path`: their values and the unknowns of the loops on it. `None` when
/// the path alone has more values than a count takes on.
fn loop_reach(tree: &Tree, asm: &Assembly, groups: &[Group], linked: &BTreeSet<(u64, usize)>, path: &[u64]) -> Option<LoopReach> {
    let (mut values, mut have): (Vec<(u64, usize)>, BTreeSet<(u64, usize)>) = (Vec::new(), BTreeSet::new());
    let mut add = |values: &mut Vec<(u64, usize)>, v: (u64, usize)| {
        if have.insert(v) {
            values.push(v);
        }
    };
    for j in path.iter().filter_map(|k| tree.joints.get(k)) {
        for v in (0..j.kind.dofs().len()).map(|i| (j.id, i)).filter(|v| !linked.contains(v)) {
            add(&mut values, v);
        }
        if values.len() > MAX_LOOP_VALUES {
            break;
        }
    }
    if values.len() > MAX_LOOP_VALUES {
        return None;
    }
    // A value on the path a motion link sets moves with the values its link chain starts from.
    let on_path: BTreeSet<u64> = path.iter().copied().collect();
    for v in link_chains(asm, tree, &on_path, linked).1 {
        add(&mut values, v);
    }
    // The loops on the path, and every loop whose values those reach (a linked source may be
    // held by a loop of its own), each once.
    let (mut closers, mut around) = (Vec::new(), BTreeSet::new());
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    loop {
        let more: Vec<usize> = groups
            .iter()
            .enumerate()
            .filter(|(g, _)| !taken.contains(g))
            .filter(|(_, (_, a, t))| path.iter().any(|k| a.contains(k)) || t.iter().any(|v| values.contains(v)))
            .map(|(g, _)| g)
            .collect();
        if more.is_empty() {
            break;
        }
        for (c, a, _) in more.iter().filter_map(|g| groups.get(*g)) {
            closers.extend(c.iter().copied());
            around.extend(a.iter().copied());
            for v in unknowns(tree, a, asm, linked, &Held::new()) {
                add(&mut values, v);
            }
        }
        taken.extend(more);
    }
    Some(LoopReach { values, closers, around })
}

/// How many ways `watched` can still move with every loop kept closed, the rank of its placement
/// over the values once the loops' closure is taken out, at the pose and at the pose `near`; the
/// larger count stands. `scale` is the size of the mechanism, in mm.
fn free_motion(
    tree: &Tree,
    asm: &Assembly,
    vals: &Values,
    near: Option<&Values>,
    spent: &mut usize,
    reach: &LoopReach,
    scale: f64,
    watched: Watched,
) -> Option<usize> {
    let LoopReach { values, closers, .. } = reach;
    let (n, gaps) = (values.len(), closers.len() * 9);
    // How many ways it moves at a pose, with the loops kept closed.
    let mut free_at = |at: &Values| -> Option<usize> {
        let mut workspace = PlacementWorkspace::new(tree);
        let mut work = at.clone();
        // The loops' gaps, then three points of what is watched `scale` apart.
        let mut f = |x: &[f64]| -> Option<Vec<f64>> {
            *spent += 1;
            for ((id, i), v) in values.iter().zip(x) {
                if let Some(slot) = work.get_mut(id).and_then(|q| q.get_mut(*i)) {
                    *slot = *v;
                }
            }
            apply_links(asm, &mut work);
            let mut out = Vec::with_capacity(closers.len() * 9 + 9);
            let mut placed = workspace.at(&work);
            placed.closure_gaps(closers, scale, &mut out)?;
            let t = match watched {
                Watched::Occurrence(occ) => placed.world(occ)?,
                Watched::Pair(a, b) => {
                    let against = placed.world(a)?;
                    mat_mul(&crate::mat_inverse(&against)?, &placed.world(b)?)
                }
            };
            for p in [Vec3::ZERO, Vec3::X * scale, Vec3::Y * scale] {
                let q = apply_point(&t, p);
                out.extend([q.x, q.y, q.z]);
            }
            out.iter().all(|v| v.is_finite()).then_some(out)
        };
        let x0: Vec<f64> = values.iter().map(|(id, i)| at.get(id).and_then(|q| q.get(*i)).copied().unwrap_or(0.0)).collect();
        let jac = jacobian(&mut f, &x0, gaps + 9)?;
        let rank = |rows: usize| {
            let mut a = linalg::Mat::zeros(rows, n);
            let mut big = 0.0f64;
            for r in 0..rows {
                for c in 0..n {
                    let v = jac.get(r * n + c).copied().unwrap_or(0.0);
                    big = big.max(v.abs());
                    a.set(r, c, v);
                }
            }
            linalg::rref(&mut a, 1e-6 * big.max(1.0)).len()
        };
        Some(rank(gaps + 9).saturating_sub(rank(gaps)))
    };
    let here = free_at(vals);
    let there = near.and_then(&mut free_at);
    here.max(there)
}

/// How many ways each pair of occurrences can still move against each other, with every loop kept
/// closed: 0 when the joints have locked them together, however they move as one against the
/// fixed parts. A pair with an unplaced side or over the solver's caps is left out.
/// `kept`: the loops' groups where the layout worked them out already ([`groups_of`]).
fn pair_dof(
    tree: &Tree,
    closing: &[u64],
    asm: &Assembly,
    vals: &Values,
    pairs: &BTreeSet<(u64, u64)>,
    kept: Option<&[Group]>,
) -> BTreeMap<(u64, u64), usize> {
    let mut out = BTreeMap::new();
    if closing.len() > MAX_CLOSING {
        return out;
    }
    let linked = set_values(asm);
    let groups: Vec<Group> = groups_of(kept, tree, closing, asm, &linked).iter().filter(|(c, _, _)| c.len() <= MAX_LOOPS).cloned().collect();
    let near = (!groups.is_empty()).then(|| nearby_pose(tree, &groups, asm, &linked, vals)).filter(|n| n != vals);
    let mut spent = 0usize;
    for (a, b) in pairs.iter().copied().take(MAX_DOF_OCCURRENCES) {
        if spent > MAX_LOOP_WORK {
            break;
        }
        let (root_a, path_a) = tree.path(a);
        let (root_b, path_b) = tree.path(b);
        if !tree.fixed.contains_key(&root_a) || !tree.fixed.contains_key(&root_b) {
            continue;
        }
        let mut path: Vec<u64> = path_a.into_iter().map(|(k, _)| k).collect();
        for (k, _) in path_b {
            if !path.contains(&k) {
                path.push(k);
            }
        }
        let Some(reach) = loop_reach(tree, asm, &groups, &linked, &path).filter(|r| r.values.len() <= MAX_LOOP_VALUES) else { continue };
        let scale = loop_scale(tree, &reach.around.iter().copied().chain(path.iter().copied()).collect(), vals);
        if let Some(free) = free_motion(tree, asm, vals, near.as_ref(), &mut spent, &reach, scale, Watched::Pair(a, b)) {
            out.insert((a, b), free.min(6));
        }
    }
    out
}

/// Close one group of loops: move the values of the joints `around` them (all but the `held`
/// values, motion-link targets and rigid joints, within their limits; a linked value moves
/// through the start of its link chain) until every loop-closing joint meets. A loop open at the
/// start is closed first, from where it is. Then the held values `moves` go from the values they
/// are held from to their current ones in small steps, each solved from the last, so the mechanism
/// stays on its branch (an open four-bar does not flip crossed). Returns the values that changed
/// from what is stored, by (joint, index), and updates `vals` (empty when there is nothing to do
/// or the group is too big to solve), or `None` when the loops can't close, or can't stay closed
/// on the way.
fn close_group(
    tree: &Tree,
    closing: &[u64],
    around: &BTreeSet<u64>,
    moves: &[(u64, usize, f64, f64)],
    asm: &Assembly,
    held: &Held,
    linked: &BTreeSet<(u64, usize)>,
    work: &LoopWork,
    vals: &mut Values,
) -> Option<BTreeMap<(u64, usize), f64>> {
    let scale = loop_scale(tree, around, vals);
    let vars = unknowns(tree, around, asm, linked, held);
    if vars.len() <= MAX_LOOP_VALUES {
        return close_group_by(tree, closing, around, moves, asm, work, vals, scale, vars);
    }
    // Too many to move at once: only the loops that need to move, or none.
    let whole = vars.len() <= MAX_LOOP_VALUES_WHOLE;
    match moving_loops_values(tree, closing, moves, asm, held, linked, vals, scale) {
        // The loops that need to move, kept closed by their own values and the closing joints'
        // of the closed loops those values move. Where that can't follow a held value's motion,
        // the group is solved whole as below: in a ring of hinged parts (#18880) a hinge turned at
        // one place folds the ring at another, through values of loops that are closed and stay so.
        Some(few) => match close_group_by(tree, closing, around, moves, asm, work, vals, scale, few) {
            None if whole && !moves.is_empty() && work.left() => close_group_by(tree, closing, around, moves, asm, work, vals, scale, vars),
            done => done,
        },
        // The group cannot be narrowed: every loop of it runs through the value that moves (a
        // ring of links), or none of them needs to move. It is solved whole when it is small
        // enough to solve, so that closing such a ring moves the model instead of locking it up
        // (#18880).
        None if whole => close_group_by(tree, closing, around, moves, asm, work, vals, scale, vars),
        None => Some(BTreeMap::new()),
    }
}

/// `close_group` moving the values `vars` (and the held ones), at the loops' size `scale`.
fn close_group_by(
    tree: &Tree,
    closing: &[u64],
    around: &BTreeSet<u64>,
    moves: &[(u64, usize, f64, f64)],
    asm: &Assembly,
    work: &LoopWork,
    vals: &mut Values,
    scale: f64,
    vars: Vec<(u64, usize)>,
) -> Option<BTreeMap<(u64, usize), f64>> {
    let bounds = limit_bounds(tree, &vars);
    // Closer than the conflict check needs: 1e-7 mm, and turns of 1e-10 rad across the loop.
    let tol = (1e-10 * scale).min(1e-7);
    let stored: Vec<f64> = vars.iter().map(|(id, i)| vals.get(id).and_then(|q| q.get(*i)).copied().unwrap_or(0.0)).collect();
    // A ball joint moves by a turn from where it starts, as in a reach (`BallTurn`), not by its
    // angles: at pitch 0, where a ball made as built starts, they can't tilt it about its x, and a
    // loop that needs that tilt can't move (#14852).
    let balls = reach::ball_turns(tree, &vars, &stored, &bounds);
    let (mut x0, mut free) = (stored, bounds.clone());
    for k in balls.iter().flat_map(|b| b.at..b.at + 3) {
        if let (Some(x), Some(b)) = (x0.get_mut(k), free.get_mut(k)) {
            (*x, *b) = (0.0, (f64::NEG_INFINITY, f64::INFINITY));
        }
    }
    // The values for the solve's `x`.
    let values = |x: &[f64]| -> Vec<f64> {
        let mut v = x.to_vec();
        for b in &balls {
            if let (Some(q), Some(slot)) = (b.values(x), v.get_mut(b.at..b.at + 3)) {
                slot.copy_from_slice(&q);
            }
        }
        v
    };
    // The values with the held ones `t` of the way along (and the unknowns at `x`).
    let place = |into: &mut Values, x: &[f64], t: f64| {
        for (id, i, from, to) in moves {
            if let Some(slot) = into.get_mut(id).and_then(|q| q.get_mut(*i)) {
                *slot = from + (to - from) * t;
            }
        }
        for ((id, i), (v, (lo, hi))) in vars.iter().zip(values(x).iter().zip(&bounds)) {
            if let Some(slot) = into.get_mut(id).and_then(|q| q.get_mut(*i)) {
                *slot = v.max(*lo).min(*hi);
            }
        }
        apply_links(asm, into);
    };
    // Steps that move no value around the loops (links included) more than 5 degrees or a
    // twentieth of the loops' size.
    // How many such steps apart two sets of values are, over the loops' values.
    let stride = |a: &Values, b: &Values| -> f64 {
        let mut most = 0.0f64;
        for j in around.iter().filter_map(|id| tree.joints.get(id)) {
            if j.kind == JointKind::Ball {
                // A ball joint by how far it turns.
                let three = |v: &Values| v.get(&j.id).and_then(|q| Some([*q.first()?, *q.get(1)?, *q.get(2)?]));
                if let (Some(p), Some(q)) = (three(a), three(b)) {
                    most = most.max(reach::ball_turn_between(p, q) / 5f64.to_radians());
                }
                continue;
            }
            for i in 0..j.kind.dofs().len() {
                let (Some(p), Some(q)) = (a.get(&j.id).and_then(|v| v.get(i)), b.get(&j.id).and_then(|v| v.get(i))) else { continue };
                let step = if j.kind.is_angle(i) { 5f64.to_radians() } else { 0.05 * scale };
                most = most.max((q - p).abs() / step);
            }
        }
        most
    };
    let effective = |x: &[f64], t: f64| {
        let mut v = vals.clone();
        place(&mut v, x, t);
        v
    };
    let mut first = 1.0f64;
    if !moves.is_empty() {
        first = first.min(1.0 / stride(&effective(&x0, 0.0), &effective(&x0, 1.0)));
        // A held value followed a long way (a crank turned a full turn from where it is) takes
        // as many steps as its travel: the work it may spend grows with it.
        work.allow_travel(1.0 / first);
    }
    let mut workspace = PlacementWorkspace::new(tree);
    let mut placing = vals.clone();
    // The Jacobian's columns taken from the joints' motion: not a ball joint's turn (`balls`),
    // nor a value a motion link reads.
    let mut sloped = sloped_values(asm, &vars);
    for k in balls.iter().flat_map(|b| b.at..b.at + 3) {
        if let Some(s) = sloped.get_mut(k) {
            *s = false;
        }
    }
    let slopes = sloped.iter().filter(|s| **s).count();
    // How far each closing joint is from meeting with the held values `t` of the way along:
    // three points of B's joint frame, where the joint wants them against where the tree puts them.
    // Asked for the Jacobian too, it spends the work the central differences of those columns
    // would have spent, so the solve's budget runs out where it did.
    let mut gaps = |x: &[f64], t: f64, jac: Option<&mut [f64]>| -> Option<Vec<f64>> {
        if !work.spend() {
            return None;
        }
        place(&mut placing, x, t);
        let mut out = Vec::with_capacity(closing.len() * 9);
        let mut placed = workspace.at(&placing);
        placed.closure_gaps(closing, scale, &mut out)?;
        if let Some(jac) = jac {
            #[cfg(test)]
            tests::SLOPED_JACOBIANS.with(|n| n.set(n.get() + 1));
            if let Some(rates) = placed.rates(&vars, &sloped) {
                // Columns it can't work out stay NaN, and are taken by differences.
                if placed.closure_slopes(closing, scale, &vars, &sloped, &rates, 1.0, 0, jac).is_none() {
                    jac.fill(f64::NAN);
                }
            }
            for _ in 1..2 * slopes {
                if !work.spend() {
                    return None;
                }
            }
        }
        out.iter().all(|v| v.is_finite()).then_some(out)
    };
    // Already closed, with no held value moving. (A moving one is followed all the way: a
    // rocker driven a full turn ends where it started, but can't get there.)
    if moves.is_empty() && gaps(&x0, 1.0, None).is_some_and(|r| largest(&r) <= tol) {
        return Some(BTreeMap::new());
    }
    // A loop open at the start closes first. One that comes only to within the conflict check
    // (`close_within`) moves on as closed as it is; with nothing held moving, one that started
    // that close is left as it is.
    let mut x = x0;
    let start = largest(&gaps(&x, 0.0, None)?);
    let loose = loose_gap(scale);
    let pin = if start > loose { closing_pin(tree, asm, closing, &vars) } else { None };
    let tol = match close_at_start(&mut |x, jac| gaps(x, 0.0, jac), &mut x, &free, tol, loose, slopes > 0, pin)? {
        t if t > tol && moves.is_empty() && start <= t => return Some(BTreeMap::new()),
        t => t,
    };
    // How far each value goes in one such step, as `stride` counts them.
    let units: Vec<f64> =
        vars.iter().map(|(id, i)| if tree.joints.get(id).is_some_and(|j| j.kind.is_angle(*i)) { 5f64.to_radians() } else { 0.05 * scale }).collect();
    let (mut t, mut dt) = (if moves.is_empty() { 1.0 } else { 0.0 }, first);
    let mut at = effective(&x, t);
    while t < 1.0 {
        if dt < first * 1e-4 {
            // The loops can't close further on, or they lost their way in a dead point.
            let apart = |a: &[f64], ta: f64, b: &[f64], tb: f64| stride(&effective(a, ta), &effective(b, tb));
            let look = DeadPoint { at: &x, t, first, units: &units, free: &free, tol, loose, sloped: slopes > 0 };
            (x, t) = work.beside_the_budget(|| look.way_out(&mut gaps, &apart))?;
            (dt, at) = (first, effective(&x, t));
            continue;
        }
        let t1 = (t + dt).min(1.0);
        let mut trial = x.clone();
        // Each step as closed as the start, or within the conflict check where the loop's gap
        // grows as it moves (axes a hair out of parallel, #6211).
        if close_within_by(&mut |x, jac| gaps(x, t1, jac), &mut trial, &free, tol, loose, slopes > 0).is_some() {
            // A step that moved some loop value too far (through a link and a limit, or close to
            // a dead point) is taken again in halves.
            let next = effective(&trial, t1);
            if stride(&at, &next) > 2.0 {
                dt *= 0.5;
                continue;
            }
            (x, t, dt, at) = (trial, t1, (dt * 2.0).min(first), next);
        } else if !work.left() {
            return None;
        } else {
            dt *= 0.5;
        }
    }
    if largest(&gaps(&x, 1.0, None)?) > tol.max(loose) {
        return None;
    }
    // The values that changed from what is stored.
    let moved = vars
        .iter()
        .zip(&values(&x))
        .filter(|((id, i), v)| tree.joints.get(id).is_some_and(|j| tree.stored(j).get(*i).is_none_or(|s| (s - *v).abs() > 1e-12)))
        .map(|(var, v)| (*var, *v))
        .collect();
    *vals = placing;
    Some(moved)
}

/// Where following a held value got stuck: the loops' values `at`, `t` of the way along, in steps
/// of `first` that move no value by more than its `units`.
struct DeadPoint<'a> {
    at: &'a [f64],
    t: f64,
    first: f64,
    units: &'a [f64],
    free: &'a [(f64, f64)],
    tol: f64,
    loose: f64,
    sloped: bool,
}

/// The loops' gaps for the unknowns, with the held values some of the way along, and their
/// Jacobian when asked for (`Sloped`).
type GapsAlong<'a> = dyn FnMut(&[f64], f64, Option<&mut [f64]>) -> Option<Vec<f64>> + 'a;

impl DeadPoint<'_> {
    /// The most of the loops' stiffness the slack motion may have for this to be a dead point.
    const SLACK: f64 = 1e-4;
    /// How far off the way out the stuck pose may be, in follow steps: the loops close to within
    /// the conflict check over that much of the slack motion.
    const OFF: f64 = 0.2;

    /// In a dead point (three wheels on one coupling rod, with the rod and the axles in one line)
    /// some values can move a little without opening the loops, whatever the held value does. A
    /// solve started there from standing still can end between the ways the loops can go, and
    /// close nowhere (#40913). So the next step is solved again with those values moved on along
    /// their slack, either way. It counts only where the loops close all the way back to here,
    /// so a stretch where they can't close is never jumped. The step looked at is a whole one, also
    /// where the held value stops short of it: beside a dead point the ways lie too close together
    /// to tell apart. Returns the values and how far along, at most the held value's own end.
    /// `apart` is how many follow steps lie between two sets of values.
    fn way_out(&self, gaps: &mut GapsAlong, apart: &dyn Fn(&[f64], f64, &[f64], f64) -> f64) -> Option<(Vec<f64>, f64)> {
        let slack = self.slack(gaps)?;
        let whole = self.first / apart(self.at, self.t, self.at, self.t + self.first);
        if !whole.is_finite() {
            return None;
        }
        for part in [1.0, 0.25] {
            let to = self.t + whole * part;
            for share in [1.0, -1.0, 0.5, -0.5, 2.0, -2.0] {
                let mut x = self.boxed(self.at.iter().zip(&slack).map(|(v, s)| v + share * part * s));
                if !least_squares_by(&mut |y, jac| gaps(y, to, jac), &mut x, self.free, self.tol, self.sloped) || apart(self.at, self.t, &x, to) > 2.0
                {
                    continue;
                }
                if let Some(found) = self.leads_back(gaps, apart, (x, to)) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// The motion of the unknowns that opens the loops least, its largest value one follow step:
    /// `None` where it opens them, so that this is no dead point. By inverse iteration.
    fn slack(&self, gaps: &mut GapsAlong) -> Option<Vec<f64>> {
        let n = self.at.len();
        let m = gaps(self.at, self.t, None)?.len();
        let jac = sloped_jacobian(&mut |y, jac| gaps(y, self.t, jac), self.at, m, self.sloped)?;
        let mut stiff = linalg::Mat::zeros(n, n);
        for i in 0..m {
            let row: Vec<f64> = jac.get(i * n..(i + 1) * n)?.iter().zip(self.units).map(|(a, u)| a * u).collect();
            for (p, a) in row.iter().enumerate().filter(|(_, a)| **a != 0.0) {
                for (q, b) in row.iter().enumerate() {
                    stiff.add(p, q, a * b);
                }
            }
        }
        let most = (0..n).map(|p| stiff.get(p, p)).fold(0.0, f64::max);
        if most <= 0.0 {
            return None;
        }
        let mut damped = stiff.clone();
        for p in 0..n {
            damped.add(p, p, 1e-9 * most);
        }
        // No two values start alike, so that no slack motion is missed by its symmetry.
        let mut y: Vec<f64> = (0..n).map(|k| 1.0 + 0.1 * k as f64).collect();
        for _ in 0..4 {
            y = linalg::solve(damped.clone(), y)?;
            let size = largest(&y);
            if !(size > 0.0 && size.is_finite()) {
                return None;
            }
            for v in &mut y {
                *v /= size;
            }
        }
        let opens: f64 = (0..n)
            .flat_map(|p| (0..n).map(move |q| (p, q)))
            .map(|(p, q)| stiff.get(p, q) * y.get(p).unwrap_or(&0.0) * y.get(q).unwrap_or(&0.0))
            .sum();
        (opens <= Self::SLACK * most).then(|| y.iter().zip(self.units).map(|(v, u)| v * u).collect())
    }

    /// Follow the loops from the pose `found` back to the stuck one, each time half of what is left:
    /// `None` where they don't close all the way, or end somewhere else. Returns `found`, or the
    /// pose at the held value's end where `found` lies past it.
    fn leads_back(&self, gaps: &mut GapsAlong, apart: &dyn Fn(&[f64], f64, &[f64], f64) -> f64, found: (Vec<f64>, f64)) -> Option<(Vec<f64>, f64)> {
        // The values at `t` in line with those at two other positions, closed.
        let mut in_line = |(p, tp): (&[f64], f64), (q, tq): (&[f64], f64), t: f64| {
            let mut y = self.boxed(p.iter().zip(q).map(|(p, q)| p + (q - p) * ((t - tp) / (tq - tp))));
            close_within_by(&mut |q, jac| gaps(q, t, jac), &mut y, self.free, self.tol, self.loose, self.sloped).map(|_| y)
        };
        let stuck = (self.at, self.t);
        let (mut far, mut near) = (None::<(Vec<f64>, f64)>, found.clone());
        let mut end = (found.1 <= 1.0).then_some(found);
        for _ in 0..10 {
            let t = 0.5 * (self.t + near.1);
            let before = far.as_ref().map_or(stuck, |(x, t)| (x.as_slice(), *t));
            let y = in_line(before, (&near.0, near.1), t)?;
            if end.is_none() && t <= 1.0 {
                end = Some((in_line((&y, t), (&near.0, near.1), 1.0)?, 1.0));
            }
            far = Some(std::mem::replace(&mut near, (y, t)));
        }
        if apart(&near.0, near.1, self.at, self.t) > Self::OFF {
            return None;
        }
        // The held value ends all but at the stuck pose.
        end.or_else(|| Some((in_line(stuck, (&near.0, near.1), 1.0)?, 1.0)))
    }

    /// Values kept within their limits.
    fn boxed(&self, values: impl Iterator<Item = f64>) -> Vec<f64> {
        values.zip(self.free).map(|(v, (lo, hi))| v.max(*lo).min(*hi)).collect()
    }
}

fn largest(r: &[f64]) -> f64 {
    r.iter().fold(0.0f64, |m, v| m.max(v.abs()))
}

/// The Jacobian of `f` (`m` values) at `x` by central differences, row-major.
fn jacobian(f: &mut dyn FnMut(&[f64]) -> Option<Vec<f64>>, x: &[f64], m: usize) -> Option<Vec<f64>> {
    let mut jac = vec![0.0; m * x.len()];
    for k in 0..x.len() {
        difference_column(f, x, m, k, &mut jac)?;
    }
    Some(jac)
}

/// Column `k` of the Jacobian of `f` (`m` values) at `x` by central differences, into `jac`
/// (row-major, `x.len()` columns).
fn difference_column(f: &mut dyn FnMut(&[f64]) -> Option<Vec<f64>>, x: &[f64], m: usize, k: usize, jac: &mut [f64]) -> Option<()> {
    const H: f64 = 1e-6;
    let n = x.len();
    let (mut xp, mut xm) = (x.to_vec(), x.to_vec());
    if let (Some(p), Some(q)) = (xp.get_mut(k), xm.get_mut(k)) {
        *p += H;
        *q -= H;
    }
    let (rp, rm) = (f(&xp)?, f(&xm)?);
    for (i, (a, b)) in rp.iter().zip(&rm).enumerate().take(m) {
        if let Some(slot) = jac.get_mut(i * n + k) {
            *slot = (a - b) / (2.0 * H);
        }
    }
    Some(())
}

/// A residual of the loop solves that can give its Jacobian: `f(x, None)` is its values at `x`;
/// `f(x, Some(jac))` its values too, with the Jacobian's columns it works out from the joints'
/// motion written into `jac` (row-major, every entry NaN until written).
type Sloped<'a> = dyn FnMut(&[f64], Option<&mut [f64]>) -> Option<Vec<f64>> + 'a;

/// The Jacobian of `f` (`m` values) at `x`: the columns `f` works out itself when `sloped`, the
/// rest (every column otherwise) by central differences, as `jacobian` takes them.
fn sloped_jacobian(f: &mut Sloped, x: &[f64], m: usize, sloped: bool) -> Option<Vec<f64>> {
    let n = x.len();
    if !sloped {
        return jacobian(&mut |y| f(y, None), x, m);
    }
    let mut jac = vec![f64::NAN; m * n];
    f(x, Some(&mut jac))?;
    for k in 0..n {
        if (0..m).all(|i| jac.get(i * n + k).is_some_and(|v| v.is_finite())) {
            continue;
        }
        for i in 0..m {
            if let Some(slot) = jac.get_mut(i * n + k) {
                *slot = 0.0;
            }
        }
        difference_column(&mut |y| f(y, None), x, m, k, &mut jac)?;
    }
    Some(jac)
}

/// Levenberg–Marquardt: move `x` (kept within `bounds`) until every value of `f` is within
/// `tol` of zero. False when it can't get there.
fn least_squares(f: &mut dyn FnMut(&[f64]) -> Option<Vec<f64>>, x: &mut Vec<f64>, bounds: &[(f64, f64)], tol: f64) -> bool {
    least_squares_by(&mut |y, _| f(y), x, bounds, tol, false)
}

/// `least_squares` on a residual that gives the columns of its Jacobian it can (`sloped`).
fn least_squares_by(f: &mut Sloped, x: &mut Vec<f64>, bounds: &[(f64, f64)], tol: f64, sloped: bool) -> bool {
    let n = x.len();
    let norm = |r: &[f64]| r.iter().map(|v| v * v).sum::<f64>();
    let Some(mut r) = f(x, None) else { return false };
    if n == 0 {
        return largest(&r) <= tol;
    }
    let (mut lambda, mut stalled) = (1e-3, 0usize);
    for _ in 0..50 {
        if largest(&r) <= tol {
            return true;
        }
        // The Jacobian (from the joints' motion where `f` gives it, by central differences
        // otherwise), then the normal equations JᵀJ δ = −Jᵀr.
        let m = r.len();
        let Some(jac) = sloped_jacobian(f, x, m, sloped) else { return false };
        let mut jtj = linalg::Mat::zeros(n, n);
        let mut g = vec![0.0; n];
        for (i, ri) in r.iter().enumerate() {
            let row = jac.get(i * n..(i + 1) * n).unwrap_or(&[]);
            for (p, a) in row.iter().enumerate().filter(|(_, a)| **a != 0.0) {
                if let Some(gp) = g.get_mut(p) {
                    *gp -= a * ri;
                }
                for (q, b) in row.iter().enumerate().skip(p) {
                    jtj.add(p, q, a * b);
                }
            }
        }
        for p in 0..n {
            for q in 0..p {
                jtj.set(p, q, jtj.get(q, p));
            }
        }
        let mut stepped = false;
        while lambda < 1e12 {
            let mut damped = jtj.clone();
            for p in 0..n {
                damped.add(p, p, lambda * (1.0 + jtj.get(p, p)));
            }
            if let Some(d) = bounded_step(&damped, &g, x, bounds) {
                let next: Vec<f64> = x.iter().zip(&d).zip(bounds).map(|((v, dv), (lo, hi))| (v + dv).max(*lo).min(*hi)).collect();
                if let Some(rn) = f(&next, None)
                    && norm(&rn) < norm(&r)
                {
                    stalled = if norm(&rn) > STALLED * norm(&r) { stalled + 1 } else { 0 };
                    *x = next;
                    r = rn;
                    lambda = (lambda / 3.0).max(1e-9);
                    stepped = true;
                    break;
                }
            }
            lambda *= 4.0;
        }
        // Steps that hardly get closer have reached what the loops can come to (faces modelled a
        // few nanometres apart): the caller decides whether that is close enough
        // (`close_within`), without fifty more Jacobians that end in the same place.
        if !stepped || (stalled >= MAX_STALLED && largest(&r) > tol) {
            return largest(&r) <= tol;
        }
    }
    largest(&r) <= tol
}

/// A least squares step that leaves more than this share of the squared gaps has hardly got
/// closer; `MAX_STALLED` such steps in a row end the solve.
const STALLED: f64 = 0.99;
const MAX_STALLED: usize = 3;

/// One damped Gauss–Newton step `d` from `x` (the damped normal equations `damped`, `g` = −Jᵀr)
/// that stays within `bounds`: the least squares step with its values boxed in. A value
/// the step would take past one of its bounds is held at that bound and the step is solved again
/// for the others; a held value is let go again where the step does better with it moving back
/// inside. So a loop whose values sit at their limits (the pins of a folding toy, #18880) moves
/// by the values that are free to move. Cut back to the bounds after an unbounded solve instead,
/// the step spreads the motion over every value, the ones at a limit can't take their share, and
/// the loops stay open: the solve crept along and stopped.
fn bounded_step(damped: &linalg::Mat, g: &[f64], x: &[f64], bounds: &[(f64, f64)]) -> Option<Vec<f64>> {
    let n = x.len();
    // The values held at a bound: the move that takes each there, and whether it is the lower one.
    let mut held: Vec<Option<(f64, bool)>> = vec![None; n];
    let mut last = None;
    // Each pass holds or lets go of values; a box this small settles in a few.
    for _ in 0..3 * n + 3 {
        let mut a = damped.clone();
        let mut rhs = g.to_vec();
        for (p, h) in held.iter().enumerate() {
            let Some((d, _)) = *h else { continue };
            for q in (0..n).filter(|q| *q != p) {
                if let Some(r) = rhs.get_mut(q) {
                    *r -= a.get(q, p) * d;
                }
                a.set(q, p, 0.0);
                a.set(p, q, 0.0);
            }
            a.set(p, p, 1.0);
            if let Some(r) = rhs.get_mut(p) {
                *r = d;
            }
        }
        let d = linalg::solve(a, rhs)?;
        // Free values the step takes past a bound are held there.
        let mut changed = false;
        for (p, ((v, dv), (lo, hi))) in x.iter().zip(&d).zip(bounds).enumerate() {
            let Some(slot) = held.get_mut(p).filter(|h| h.is_none()) else { continue };
            if v + dv < *lo {
                *slot = Some((lo - v, true));
                changed = true;
            } else if v + dv > *hi {
                *slot = Some((hi - v, false));
                changed = true;
            }
        }
        if !changed {
            // Held values the model would rather move back inside are let go: the slope of
            // ½ dᵀAd − gᵀd along each, which is negative where moving up does better.
            for (p, slot) in held.iter_mut().enumerate() {
                let Some((_, lower)) = *slot else { continue };
                let slope = (0..n).map(|q| damped.get(p, q) * d.get(q).copied().unwrap_or(0.0)).sum::<f64>() - g.get(p).copied().unwrap_or(0.0);
                if (lower && slope < 0.0) || (!lower && slope > 0.0) {
                    *slot = None;
                    changed = true;
                }
            }
        }
        if !changed {
            return Some(d);
        }
        last = Some(d);
    }
    last
}

/// The occurrences and joints around the loop the closing joint `id` closes, from the tree's
/// parent links: each side's way up to the occurrence where they meet, the closing joint last.
fn loop_members(tree: &Tree, id: u64) -> (Vec<u64>, Vec<u64>) {
    let Some(j) = tree.joints.get(&id) else { return (Vec::new(), vec![id]) };
    let climb = |start: u64| {
        let (mut occs, mut joints, mut at) = (vec![start], Vec::new(), start);
        while let Some(&(from, joint, _)) = tree.parent.get(&at) {
            if occs.len() > tree.order.len() {
                break;
            }
            joints.push(joint);
            occs.push(from);
            at = from;
        }
        (occs, joints)
    };
    let (occ_a, joints_a) = climb(j.a.occurrence);
    let (occ_b, joints_b) = climb(j.b.occurrence);
    let meet = occ_a.iter().enumerate().find_map(|(i, o)| occ_b.iter().position(|x| x == o).map(|k| (i, k)));
    let (na, nb) = meet.unwrap_or((occ_a.len().saturating_sub(1), occ_b.len()));
    let mut occurrences: Vec<u64> = occ_a.iter().take(na + 1).copied().collect();
    occurrences.extend(occ_b.iter().take(nb).rev());
    let mut joints: Vec<u64> = joints_a.iter().take(na).copied().collect();
    joints.extend(joints_b.iter().take(nb).rev());
    joints.push(id);
    (occurrences, joints)
}

/// The persistent names a snap holds (faces, edges), each with the feature that made it.
fn snap_names(doc: &Document, snap: &Snap, out: &mut Vec<String>) {
    use crate::persistent_name::{EdgeName, FaceName};
    let face = |name: &str| -> String {
        let bare = crate::naming::legacy_name(name).unwrap_or(name);
        match FaceName::parse(bare).ok().and_then(|f| f.made_by()).and_then(|id| doc.feature(id.0)) {
            Some(f) => format!("{} ({name})", f.name),
            None => name.to_string(),
        }
    };
    let edge = |name: &str| -> String {
        let bare = crate::naming::legacy_name(name).unwrap_or(name);
        match EdgeName::parse(bare) {
            Ok(e) if !e.faces.is_empty() => e.faces.iter().map(|f| face(&f.to_string())).collect::<Vec<_>>().join(" | "),
            _ => name.to_string(),
        }
    };
    match snap {
        Snap::Point { slot_faces: Some(names), .. } => out.extend(names.iter().map(|n| face(n))),
        Snap::FaceCenter { face: f, .. } => out.extend(f.as_deref().map(face)),
        Snap::CircleCenter { face: f, end, .. } => {
            out.extend(f.as_deref().map(face));
            out.extend(end.as_deref().map(face));
        }
        Snap::Edge { edge: e, face: f, corner, .. } => {
            out.extend(e.as_deref().map(edge));
            out.extend(f.as_deref().map(face));
            out.extend(corner.as_deref().map(edge));
        }
        Snap::Axis { axis, .. } => {
            if let AxisRef::Target(AxisTarget::Geo { geo }) = axis.as_ref() {
                match geo {
                    crate::construct::GeoRef::Face { name, .. } => out.extend(name.as_deref().map(face)),
                    crate::construct::GeoRef::Edge { name, .. } => out.extend(name.as_deref().map(edge)),
                    _ => {}
                }
            }
        }
        Snap::BetweenFaces { a, b, snap } => {
            out.push(face(&a.face));
            out.push(face(&b.face));
            if let Some(inner) = snap {
                snap_names(doc, inner, out);
            }
        }
        _ => {}
    }
}

/// What the conflicts of one solve ask of the design, looked up once for all of them: searching
/// it for each conflict made a solve of many take seconds. Where an id comes more than once, the
/// name is the first's and any of them grounds it, as a search finds.
struct ConflictLookups<'a> {
    names: HashMap<u64, &'a str>,
    grounded: HashSet<u64>,
    joints: HashSet<u64>,
}

impl<'a> ConflictLookups<'a> {
    fn of(doc: &'a Document) -> Self {
        let mut names = HashMap::new();
        for o in &doc.occurrences {
            names.entry(o.id).or_insert(o.name.as_str());
        }
        let grounded = doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).collect();
        ConflictLookups { names, grounded, joints: doc.assembly.joints.iter().map(|j| j.id).collect() }
    }

    fn name(&self, occurrence: u64) -> Option<String> {
        self.names.get(&occurrence).map(|n| (*n).to_string())
    }

    /// [`both_held`] of `j`.
    fn both_held(&self, j: &Joint) -> Option<String> {
        held_why(j, |o| self.grounded.contains(&o), |o| self.name(o))
    }
}

/// The loop behind the conflict of closing joint `j`: its joints, occurrences and origins, named.
fn conflict_detail(doc: &Document, found: &ConflictLookups, tree: &Tree, j: &Joint, kind: ConflictKind, why: &str) -> ConflictDetail {
    let occ_name = |o: u64| -> String { if o == 0 { "root".to_string() } else { found.name(o).unwrap_or_else(|| o.to_string()) } };
    let (occ_ids, mut joint_ids) = loop_members(tree, j.id);
    // The rigid groups' own joints have no id of the design's to be addressed by: left out.
    joint_ids.retain(|id| found.joints.contains(id));
    let joints: Vec<(u64, String)> =
        joint_ids.iter().map(|id| (*id, tree.joints.get(id).map_or_else(|| id.to_string(), |x| x.name.clone()))).collect();
    let occurrences: Vec<(u64, String)> = occ_ids.iter().map(|o| (*o, occ_name(*o))).collect();
    let mut origins = Vec::new();
    for id in &joint_ids {
        let Some(joint) = tree.joints.get(id) else { continue };
        for (side, o) in [("a", &joint.a), ("b", &joint.b)] {
            let mut references = Vec::new();
            snap_names(doc, &o.snap, &mut references);
            if !references.is_empty() {
                origins.push(ConflictOrigin { joint: *id, side, occurrence: o.occurrence, occurrence_name: occ_name(o.occurrence), references });
            }
        }
    }
    let list = |v: &[(u64, String)]| v.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ");
    let message = match (kind, occurrences.first(), occurrences.last()) {
        (ConflictKind::BothPartsHeld, Some((_, first)), Some((_, last))) => {
            let between = occurrences.get(1..occurrences.len().saturating_sub(1)).unwrap_or_default();
            if between.is_empty() {
                format!("joint {} joins held parts {first} and {last}: {why}", j.name)
            } else {
                format!("joint {} joins held parts {first} and {last} through {} (joints {}): {why}", j.name, list(between), list(&joints))
            }
        }
        _ => format!("joint {} closes a loop of {} joint(s) ({}) through {}: {why}", j.name, joints.len(), list(&joints), list(&occurrences)),
    };
    ConflictDetail { joint: j.id, kind, joints, occurrences, origins, message }
}

/// Why joint `j` can move neither of its parts when both are held in place, the root or grounded
/// occurrences (`None` otherwise): "both its parts are grounded (Bin:1, Cover:1), so it can move
/// neither".
pub fn both_held(doc: &Document, j: &Joint) -> Option<String> {
    let grounded = |o: u64| doc.occurrences.iter().any(|x| x.id == o && x.grounded);
    held_why(j, grounded, |o| doc.occurrences.iter().find(|x| x.id == o).map(|x| x.name.clone()))
}

/// [`both_held`], with the design's occurrences asked for as the caller has them.
fn held_why(j: &Joint, grounded: impl Fn(u64) -> bool, named: impl Fn(u64) -> Option<String>) -> Option<String> {
    let (a, b) = (j.a.occurrence, j.b.occurrence);
    if a == b || !(a == 0 || grounded(a)) || !(b == 0 || grounded(b)) {
        return None;
    }
    let name = |o: u64| if o == 0 { "the root".to_string() } else { named(o).unwrap_or_else(|| o.to_string()) };
    let held = if a == 0 || b == 0 { "held in place" } else { "grounded" };
    Some(format!("both its parts are {held} ({}, {}), so it can move neither", name(a), name(b)))
}

/// Place occurrences from the joint graph.
pub fn solve(doc: &Document, st: &ModelState) -> Solution {
    solve_holding(doc, st, &BTreeMap::new())
}

/// Place occurrences from the joint graph. Joints that close loops are met by moving the values
/// of the other joints around the loop. The `held` values (the ones being driven) keep theirs,
/// moving there from the values given (where the loops last closed) so the others follow them.
pub fn solve_holding(doc: &Document, st: &ModelState, held: &Held) -> Solution {
    solve_holding_with_analysis(doc, st, held, Analysis::DegreesOfFreedom)
}

/// Place occurrences and check constraints with the requested diagnostic work. Placement-only
/// solves still close and check every loop, respect held values and limits, and report errors;
/// they leave `Solution::dof` empty rather than returning the spanning tree's approximate count.
pub fn solve_holding_with_analysis(doc: &Document, st: &ModelState, held: &Held, analysis: Analysis) -> Solution {
    solve_with_start(doc, st, held, analysis, None)
}

/// Place a new face match with its reference preferred as the hold of a floating group.
/// Explicitly grounded occurrences and pattern-driven placements still take precedence.
pub fn solve_preferring_anchor(doc: &Document, st: &ModelState, anchor: u64) -> Solution {
    solve_with_start(doc, st, &Held::new(), Analysis::DegreesOfFreedom, Some(anchor))
}

fn solve_with_start(doc: &Document, st: &ModelState, held: &Held, analysis: Analysis, preferred_anchor: Option<u64>) -> Solution {
    let active = doc.active_assembly();
    let doc = &*active;
    // Which part stays is told for a solve that chooses it alone, not for one given a part to keep.
    let _kept = KeptStillScope::new(preferred_anchor.map(|_| BTreeSet::new()));
    let _scope = KEEP_FAILURES.get().then(|| FailureScope(FAILURE_SCOPE.replace(Some(lookup_digest(doc)))));
    // A design with flexible occurrences of linked subassemblies is solved with their own copies
    // of their parts as occurrences ([`placed`]); any other design as it is.
    let mut sol = match placed::expand(doc, st) {
        Some(expanded) => {
            // It is solved with copies as occurrences: which of the design's own stay is not told for it.
            let _kept = KeptStillScope::new(Some(BTreeSet::new()));
            let start = Start { preferred_anchor, ..expanded.start() };
            expanded.fold(doc, solve_as_given(doc, &expanded.assembly, st, held, analysis, start))
        }
        None => {
            let carried = carried::assembly(doc, st);
            let asm = carried.as_ref().unwrap_or(&doc.assembly);
            let start = Start { preferred_anchor, ..Start::default() };
            placed::kept_dof(doc, solve_as_given(doc, asm, st, held, analysis, start), None)
        }
    };
    say_flip_that_fits(doc, st, held, analysis, &mut sol);
    sol
}

/// What [`flip_that_fits`] finds for `sol`, a solve of `doc`, added to the why of its conflict.
fn say_flip_that_fits(doc: &Document, st: &ModelState, held: &Held, analysis: Analysis, sol: &mut Solution) {
    // A placement alone is asked for in every drag, and shows no why.
    if analysis != Analysis::Placement
        && held.is_empty()
        && let Some(hint) = flip_that_fits(doc, st, sol)
    {
        for (_, _, why) in &mut sol.conflicts {
            why.push_str(&hint);
        }
        for detail in &mut sol.conflict_details {
            detail.message.push_str(&hint);
        }
    }
}

/// [`solve_holding_with_analysis`] for the joints and motion links of `asm`, as it has them:
/// the design's own, or the ones [`placed::expand`] made of them. An occurrence the design does
/// not have is a copy `expand` gave a place of its own.
fn solve_as_given(doc: &Document, asm: &Assembly, st: &ModelState, held: &Held, analysis: Analysis, start: Start) -> Solution {
    solve_as_given_on(doc, asm, st, held, analysis, start, None)
}

/// [`solve_holding_with_analysis`] for a design whose joint graph `layout` may have laid out
/// already for this step ([`SharedLayout`]): the same solve, laid out once for all of them.
pub fn solve_holding_on(doc: &Document, st: &ModelState, held: &Held, analysis: Analysis, layout: &mut SharedLayout) -> Solution {
    let active = doc.active_assembly();
    // Only the design's own assembly as it is: one made for another active assembly is not the
    // design a layout can be kept for.
    if !matches!(active, std::borrow::Cow::Borrowed(_)) {
        drop(active);
        return solve_holding_with_analysis(doc, st, held, analysis);
    }
    let _kept = KeptStillScope::new(None);
    let _scope = KEEP_FAILURES.get().then(|| FailureScope(FAILURE_SCOPE.replace(Some(lookup_digest(doc)))));
    let mut sol = match placed::expand(doc, st) {
        Some(expanded) => {
            // As in [`solve_holding_with_analysis`]: which of the design's own stay is not told for it.
            let _kept = KeptStillScope::new(Some(BTreeSet::new()));
            expanded.fold(doc, solve_as_given(doc, &expanded.assembly, st, held, analysis, expanded.start()))
        }
        None => {
            // A layout is the design's own joints': not those with a side put on the part that carries its body.
            let sol = match carried::assembly(doc, st) {
                Some(carried) => solve_as_given(doc, &carried, st, held, analysis, Start::default()),
                None => solve_as_given_on(doc, &doc.assembly, st, held, analysis, Start::default(), Some(layout)),
            };
            placed::kept_dof(doc, sol, None)
        }
    };
    say_flip_that_fits(doc, st, held, analysis, &mut sol);
    sol
}

/// [`solve_as_given`], laid out by `layout` where it is given and the design is one it serves.
fn solve_as_given_on(
    doc: &Document,
    asm: &Assembly,
    st: &ModelState,
    held: &Held,
    analysis: Analysis,
    start: Start,
    layout: Option<&mut SharedLayout>,
) -> Solution {
    let mut sol = Solution::default();
    // The rigid groups' joints, after the design's own.
    let held_contents = doc.held_joints(st);
    // Two occurrences that several joints lock together solve as one rigid joint ([`rigid_pairs`]).
    let collapsed = rigid_pairs::collapse(doc, asm, st, held, &held_contents);
    let asm = collapsed.as_ref().map_or(asm, |c| &c.assembly);
    let mut vals = joint_values(asm);
    let built = match layout {
        // (Given only for the design's own assembly: `asm` is `doc.assembly` when nothing collapsed.)
        Some(layout) if collapsed.is_none() => layout.built(doc, st, &held_contents, &vals, &mut sol),
        _ => build(doc, asm, st, &held_contents, &vals, &mut sol, start),
    };
    let Built { mut tree, placed, closing, dof, afloat, driven_placed, jointed_copies, groups, .. } = built;
    let laid = Laid {
        held_contents: &held_contents,
        closing: &closing,
        afloat: &afloat,
        driven_placed: &driven_placed,
        jointed_copies: &jointed_copies,
        groups: groups.as_deref().map(Vec::as_slice),
    };
    let mut sol = solve_built(doc, asm, &laid, held, analysis, &mut tree, placed, dof, &mut vals, sol);
    if let Some(collapsed) = &collapsed {
        collapsed.fold(&mut sol, analysis);
    }
    sol
}

/// Where turning over the Flip of the one joint in conflict makes all joints fit, what to add to
/// its why. Two faces that look the same way are mated by turning one part over, which the joints
/// made before may not allow, and the gap the solver left then names an angle and not Flip
/// (#15317). The joints are solved again with that Flip the other way, so it is said only where
/// it is so, and only for `sol`, a solve of `doc` with nothing held.
pub fn flip_that_fits(doc: &Document, st: &ModelState, sol: &Solution) -> Option<String> {
    let [(id, _, why)] = sol.conflicts.as_slice() else { return None };
    // The why may name Flip already: a revolute joint's hint ([`unclosable_hint`]), or this one.
    if !sol.errors.is_empty() || why.contains("Flip") {
        return None;
    }
    let mut turned = doc.active_assembly().into_owned();
    let joint = turned.assembly.joints.iter_mut().find(|j| j.id == *id)?;
    joint.flip = !joint.flip;
    let to = if joint.flip { "on" } else { "off" };
    let fits = solve_holding_with_analysis(&turned, st, &Held::new(), Analysis::Placement);
    (fits.conflicts.is_empty() && fits.errors.is_empty()).then(|| format!("; the joints fit with this joint's Flip turned {to}"))
}

/// What [`build`] laid out that the solve on it reads and does not change.
struct Laid<'l> {
    /// The rigid groups' joints, after the design's own.
    held_contents: &'l [Joint],
    /// The joints that close loops.
    closing: &'l [u64],
    afloat: &'l BTreeSet<u64>,
    driven_placed: &'l [(u64, u64)],
    /// The component-pattern copies an explicit joint places.
    jointed_copies: &'l BTreeSet<u64>,
    /// The loops' groups, where the layout worked them out ([`Built::groups`]).
    groups: Option<&'l [Group]>,
}

/// The solve once the joint graph is laid out ([`build`]): the loops closed from `vals`, the
/// occurrences placed where `tree` puts them (`placed`: where it does for `vals` as given), the
/// conflicts checked and the report `analysis` asks for. `sol` holds what laying out found.
#[allow(clippy::too_many_arguments)]
fn solve_built(
    doc: &Document,
    asm: &Assembly,
    laid: &Laid,
    held: &Held,
    analysis: Analysis,
    tree: &mut Tree,
    mut placed: BTreeMap<u64, Mat>,
    mut dof: BTreeMap<u64, usize>,
    vals: &mut Values,
    mut sol: Solution,
) -> Solution {
    let Laid { held_contents, closing, afloat, driven_placed, jointed_copies, groups } = *laid;
    let mut jointed_copies = jointed_copies.clone();
    let mut stuck = BTreeSet::new();
    if !closing.is_empty() {
        (sol.values, stuck, sol.loop_work_ran_out) = close_loops(tree, closing, asm, held, vals, groups);
        if !sol.values.is_empty() {
            placed = tree.place(vals);
            if !driven_placed.is_empty() {
                let index = OccurrenceIndex::new(doc);
                let mut ordered: Vec<u64> = driven_placed.iter().map(|&(copy, _)| copy).collect();
                ordered.sort_by_key(|&copy| (index.depth(copy), copy));
                // Refresh pattern copies parent-first and re-place downstream joints until no copy
                // moves, so copies contained inside joint-dependent descendants of earlier copies
                // also pick up the refreshed ancestor transforms.
                for _ in 0..=ordered.len() {
                    let prev: Vec<Option<Mat>> = ordered.iter().map(|copy| tree.fixed.get(copy).copied()).collect();
                    for &copy in &ordered {
                        placed.remove(&copy);
                    }
                    let mut changed = false;
                    for (&copy, old) in ordered.iter().zip(prev) {
                        let world = index.solved_world(&placed, copy);
                        if old.is_none_or(|m| {
                            let (dt, da) = mismatch(&m, &world);
                            dt > 1e-12 || da > 1e-12
                        }) {
                            changed = true;
                        }
                        placed.insert(copy, world);
                        Arc::make_mut(&mut tree.fixed).insert(copy, world);
                    }
                    placed = tree.place(vals);
                    if !changed {
                        break;
                    }
                }
            }
        }
    }
    let found = LazyCell::new(|| ConflictLookups::of(doc));
    for id in closing {
        let Some(j) = tree.joints.get(id) else { continue };
        let (Some(ta), Some(tb)) = (placed.get(&j.a.occurrence), placed.get(&j.b.occurrence)) else { continue };
        let (Some(want), Some(frames)) = (tree.step(*id, true, ta, vals), tree.frames.get(id)) else { continue };
        // Measured at the joint, where the loop solver closes it.
        let (want_frame, got_frame) = (mat_mul(&want, &frames.b), mat_mul(tb, &frames.b));
        let (dt, da) = mismatch(&want_frame, &got_frame);
        if dt > CONFLICT_MM || da > CONFLICT_RAD {
            // Two grounded parts (or a grounded part and the root) close a loop with nothing on
            // it to move: that, not the other joints, is why it doesn't hold (#12867).
            let held_by = found.both_held(j);
            // So do two parts of one import: its rigid group holds them, whatever the joint says (#40329).
            let locked = || doc.locked_together(j.a.occurrence, j.b.occurrence);
            let why = held_by.clone().or_else(locked).unwrap_or_else(|| {
                let off = format!("off by {dt:.4} mm and {:.3}° from the placement the other joints give", da.to_degrees());
                match unclosable_hint(j.kind, &want_frame, &got_frame) {
                    Some(hint) => format!("{off}; {hint}"),
                    None => off,
                }
            });
            if analysis != Analysis::Placement {
                let kind = if held_by.is_some() { ConflictKind::BothPartsHeld } else { ConflictKind::OverConstrainedLoop };
                sol.conflict_details.push(conflict_detail(doc, &found, tree, j, kind, &why));
            }
            sol.conflicts.push((j.id, j.name.clone(), why));
        } else if stuck.contains(id) {
            // It meets there, but the loop would have to come apart on the way (a rocker
            // driven a full turn ends where it started).
            let why = "the loop can't stay closed on the way to these values";
            if analysis != Analysis::Placement {
                sol.conflict_details.push(conflict_detail(doc, &found, tree, j, ConflictKind::LoopCannotStayClosed, why));
            }
            sol.conflicts.push((j.id, j.name.clone(), why.into()));
        }
    }
    if analysis == Analysis::PairFreedom {
        let moving = asm.joints.iter().filter(|j| j.kind != JointKind::Rigid && !j.suppressed);
        let pairs = moving.map(|j| (j.a.occurrence.min(j.b.occurrence), j.a.occurrence.max(j.b.occurrence))).filter(|(a, b)| a != b).collect();
        sol.pair_dof = pair_dof(tree, closing, asm, vals, &pairs, groups);
    }
    if !matches!(analysis, Analysis::Placement | Analysis::Conflicts) {
        if !closing.is_empty() {
            let recomputed = loop_dof(tree, closing, asm, vals, &mut dof, groups);
            if !driven_placed.is_empty() {
                // Reconcile pattern copies and associative mirror images and propagate deltas to
                // unrecomputed descendants to a fixed point so chained copies/mirrors inherit their
                // source's final DOF without double-subtracting from counts that `loop_dof`
                // measured independently.
                for _ in 0..=driven_placed.len() {
                    let mut delta: BTreeMap<u64, isize> = BTreeMap::new();
                    for &(copy, seed) in driven_placed {
                        if let (Some(&old_dof), Some(&seed_dof)) = (dof.get(&copy), dof.get(&seed))
                            && old_dof != seed_dof
                        {
                            dof.insert(copy, seed_dof);
                            delta.insert(copy, seed_dof as isize - old_dof as isize);
                        }
                    }
                    if delta.is_empty() {
                        break;
                    }
                    for &occ in tree.order.iter() {
                        if recomputed.contains(&occ) {
                            continue;
                        }
                        if let Some(&(parent, _, _)) = tree.parent.get(&occ)
                            && let Some(&d) = delta.get(&parent)
                        {
                            if let Some(entry) = dof.get_mut(&occ) {
                                *entry = entry.saturating_add_signed(d).min(6);
                            }
                            delta.insert(occ, d);
                        }
                    }
                }
            }
        }
        for o in &doc.occurrences {
            dof.entry(o.id).or_insert(6);
        }
    } else {
        dof.clear();
    }
    placed.remove(&0);
    // A placement that is not a rigid motion within range (values that ran off to infinity, say)
    // is not applied: the joints placing that occurrence report it. A world placement is the
    // product of the placements down to it, and a joint takes one from the other side's, so it
    // carries the rounding of as many placements as the design's deepest nesting holds.
    // (The nesting is measured only when a placement needs it.)
    let mut measured = None;
    let mut deepest = || {
        *measured.get_or_insert_with(|| {
            let index = OccurrenceIndex::new(doc);
            doc.occurrences.iter().map(|o| index.depth(o.id) + 1).max().unwrap_or(1)
        })
    };
    let bad: Vec<u64> =
        placed.iter().filter(|(_, m)| !crate::is_placement(m) && !crate::is_composed_placement(m, deepest())).map(|(occ, _)| *occ).collect();
    for occ in bad {
        placed.remove(&occ);
        jointed_copies.remove(&occ);
        for j in asm.joints.iter().chain(held_contents).filter(|j| !j.suppressed && (j.a.occurrence == occ || j.b.occurrence == occ)) {
            sol.errors.push((j.id, j.name.clone(), format!("{}{occ} outside a rigid placement within 1e9 mm", placed::WOULD_PLACE)));
        }
    }
    sol.world = placed;
    sol.dof = dof;
    sol.ungrounded = afloat.clone();
    sol.jointed_copies = jointed_copies;
    sol
}

/// A placement solve laid out once and solved for many sets of stored values of some joints:
/// the positions a contact drive tries between where its joints are and where they are driven
/// to, which differ only in the values the design stores for the joints driven. A solve of its
/// own ([`solve_holding_with_analysis`] with [`Analysis::Placement`]) resolved every joint's
/// frames and laid the spanning tree out again at each one, for a layout that reads none of
/// those values.
///
/// [`Prepared::solve_stored`] answers as that solve of the design with those values stored does:
/// the same values, loops, placements, conflicts and errors, to the last bit.
pub struct Prepared<'a> {
    doc: &'a Document,
    held_contents: &'a [Joint],
    tree: Tree<'a>,
    closing: Vec<u64>,
    afloat: BTreeSet<u64>,
    /// The component-pattern copies an explicit joint places.
    jointed_copies: BTreeSet<u64>,
    /// What laying out found: the joints left out and why, and what is fixed.
    found: Solution,
    /// How many occurrences the layout placed.
    places: usize,
    /// The loops' groups, where the layout worked them out ([`Built::groups`]).
    groups: Option<Arc<Vec<Group>>>,
}

impl<'a> Prepared<'a> {
    /// Lays out the placement solve of `doc` with its model `st`. `held_contents`: its rigid
    /// groups' and its welds' joints ([`Document::held_joints`]), which the layout borrows. `None` for a
    /// design whose solve is more than its own joints laid out once: one with another assembly
    /// active, flexible occurrences of linked subassemblies, component-pattern copies or
    /// associative mirror images placed from their sources, two joints of one id, two occurrences
    /// that more than one joint joins (the solve may take them as one rigid joint,
    /// [`rigid_pairs`]), a joint to a body in a part that joints move ([`carried`]), or a stored
    /// value that is not finite. Such a design is solved as before.
    pub fn new(doc: &'a Document, st: &'a ModelState, held_contents: &'a [Joint]) -> Option<Self> {
        Self::new_on(doc, st, held_contents, None)
    }

    /// [`Prepared::new`], laid out by `layout` where it is given ([`SharedLayout`]): the layout
    /// kept for this step when it serves the design, else laid out and kept.
    pub fn new_on(doc: &'a Document, st: &'a ModelState, held_contents: &'a [Joint], layout: Option<&mut SharedLayout>) -> Option<Self> {
        if !matches!(doc.active_assembly(), std::borrow::Cow::Borrowed(_)) || placed::expand(doc, st).is_some() {
            return None;
        }
        if carried::assembly(doc, st).is_some() {
            return None;
        }
        let asm = &doc.assembly;
        if !laid_once(doc, held_contents) {
            return None;
        }
        // The layout steps along each joint for the values stored: one that is not finite leaves
        // a joint out of it that other values would lay out.
        let vals = joint_values(asm);
        if !finite(&vals) {
            return None;
        }
        let mut found = Solution::default();
        let _kept = KeptStillScope::new(None);
        let built = match layout {
            Some(layout) => layout.built(doc, st, held_contents, &vals, &mut found),
            None => build(doc, asm, st, held_contents, &vals, &mut found, Start::default()),
        };
        let Built { tree, placed, closing, afloat, driven_placed, jointed_copies, groups, .. } = built;
        driven_placed.is_empty().then_some(Prepared {
            doc,
            held_contents,
            places: placed.len(),
            tree,
            closing,
            afloat,
            jointed_copies,
            found,
            groups,
        })
    }

    /// The placement solve of the design with `stored` as the values those joints store (any
    /// joint not the design's own is passed over, as storing it would be), `held` kept as
    /// [`solve_holding`] keeps them. `None` where the layout does not serve these values (one
    /// that is not finite): the caller solves as before.
    pub fn solve_stored(&mut self, stored: &[(u64, Vec<f64>)], held: &Held) -> Option<Solution> {
        if !stored.iter().flat_map(|(_, q)| q).all(|v| v.is_finite()) {
            return None;
        }
        let doc = self.doc;
        let asm = &doc.assembly;
        self.tree.stored = stored.iter().filter(|(id, _)| asm.joints.iter().any(|j| j.id == *id)).cloned().collect();
        let mut vals = joint_values_storing(asm, &self.tree.stored);
        let placed = self.tree.place(&vals);
        if placed.len() != self.places {
            return None;
        }
        let sol = Solution { errors: self.found.errors.clone(), fixed: self.found.fixed.clone(), ..Solution::default() };
        let groups = self.groups.as_deref().map(Vec::as_slice);
        let laid = Laid {
            held_contents: self.held_contents,
            closing: &self.closing,
            afloat: &self.afloat,
            driven_placed: &[],
            jointed_copies: &self.jointed_copies,
            groups,
        };
        Some(solve_built(doc, asm, &laid, held, Analysis::Placement, &mut self.tree, placed, BTreeMap::new(), &mut vals, sol))
    }
}

/// Whether a design's joint graph is its own joints laid out once, as [`Prepared`] and
/// [`SharedLayout`] take it: no two joints of one id, and no two occurrences that more than one
/// joint joins (the solve may take them as one rigid joint, [`rigid_pairs`], depending on the
/// values held).
fn laid_once(doc: &Document, held_contents: &[Joint]) -> bool {
    let asm = &doc.assembly;
    let mut ids = BTreeSet::new();
    if !asm.joints.iter().chain(held_contents).all(|j| ids.insert(j.id)) {
        return false;
    }
    let mut pairs = BTreeSet::new();
    let joined = asm.joints.iter().filter(|j| !j.suppressed && j.a.occurrence != j.b.occurrence);
    joined.map(|j| (j.a.occurrence.min(j.b.occurrence), j.a.occurrence.max(j.b.occurrence))).all(|pair| pairs.insert(pair))
}

/// Every value finite.
fn finite(vals: &Values) -> bool {
    vals.values().flatten().all(|v| v.is_finite())
}

/// The joint graph of one design laid out once ([`build`]) and served again to the solves and
/// reaches that follow on it within one step of a drag, whose designs differ from it only in the
/// values of the joints and where the occurrences stand: `joint.reach`'s reach, its contact drive,
/// and the step past a contact (its solves, each joint's reach alone and its placement on a copy of
/// the design) laid the same graph out 5 to 7 times. Passed down from the step that makes it; the
/// step may then carry it on to the next ([`SharedLayout::carry`], [`SharedLayout::carried`]), with
/// the model state it was laid out on, where it is served by the same check at each use.
///
/// A layout is: each joint's frames on its two parts (its origins resolved from the model's
/// geometry), the spanning tree out from the fixed occurrences and where it places those, the
/// joints that close loops, the groups held afloat, each occurrence's degrees of freedom along the
/// tree, and the errors laying out found. Laying out reads, and a layout is served again only
/// where every one of these is as it was (checked at each use, [`KeptLayout::serves`]):
/// - the model state the origins are resolved against: the very one (`st`, by address; it is
///   borrowed for the layout's life, and a layout carried to another step holds it, so no other
///   state can take its address);
/// - the joints, the design's and then its rigid groups', in order, every field but their values:
///   kind, both origins (occurrence, `inside`, snap), offsets, angle, flip, limits, expressions,
///   suppressed, name;
/// - the motion links (the degrees of freedom count their sources) and the poses;
/// - the occurrences, in order: ids, components, parents, grounding;
/// - the parameters (the joints' expressions and the planes origins name are worked out from them);
/// - the placements it read: the fixed occurrences' (the grounded, and the one each joined group
///   nothing fixed reaches is held by) as the design places them now; and every occurrence's,
///   where an origin reads one ([`reads_placements`]: a datum plane or axis mapped into its part, a
///   construction plane not evaluated, an origin inside a subassembly), an origin was found on
///   another component's body, where the design has that from its own part
///   ([`FOUND_ON_ANOTHER_PART`]), or a joint's origin could not be found (a rigid one then holds
///   its parts as they stand);
/// - the joint values only through whether each step along the tree could be taken: a layout is
///   kept only where every value was finite and every step tried was taken, and served only for
///   finite values whose steps place as many occurrences as it did.
///
/// The rest of the design it reads through the model (the features, components and bodies'
/// offsets the origins are found on, component patterns: none may place a copy) is not compared:
/// nothing a drag step does writes it (and a caller that carries a layout from one step to the next
/// drops it on anything else that changes the design in between). A step writes joint values, the placements of occurrences,
/// the mirrors that follow them and, working expressions and couplings out again, joint offsets,
/// angles, limits and link ratios, which the comparisons above take in. A design whose solve is
/// more than its own joints laid out once (another assembly active, flexible occurrences of linked
/// subassemblies, two joints of one id, two occurrences joined twice, a joint to a body in a part
/// that joints move ([`carried`]), component-pattern copies or associative mirror images) is laid
/// out at every use, as before.
pub struct SharedLayout<'s> {
    st: &'s ModelState,
    /// The state as it is shared, where the layout may be carried on with it ([`SharedLayout::carried`]).
    shared: Option<&'s std::sync::Arc<ModelState>>,
    kept: Option<Box<KeptLayout>>,
    /// Layouts laid out through it, and served from the one kept.
    laid: usize,
    served: usize,
}

impl<'s> SharedLayout<'s> {
    /// A layout for the design's solves on the model state `st`, laid out at the first.
    pub fn new(st: &'s ModelState) -> Self {
        SharedLayout { st, shared: None, kept: None, laid: 0, served: 0 }
    }

    /// A layout for the design's solves on the model state `st` that starts from the one an earlier
    /// step carried on ([`SharedLayout::carry`]) where that was laid out on this very state, else
    /// laid out at the first use, as [`SharedLayout::new`] does. Each use checks that the kept
    /// layout serves the design as it is then, as it does within a step.
    pub fn carried(st: &'s std::sync::Arc<ModelState>, carried: Option<CarriedLayout>) -> Self {
        let kept = carried.filter(|c| std::sync::Arc::ptr_eq(&c.st, st)).map(|c| c.kept);
        SharedLayout { st, shared: Some(st), kept, laid: 0, served: 0 }
    }

    /// The layout kept, to carry on to the next step with the model state it was laid out on
    /// ([`SharedLayout::carried`]); `None` where none is kept or the state was not given shared.
    pub fn carry(self) -> Option<CarriedLayout> {
        Some(CarriedLayout { st: self.shared?.clone(), kept: self.kept? })
    }

    /// How many times it laid the joint graph out, and how many times it served the one it kept.
    pub fn counts(&self) -> (usize, usize) {
        (self.laid, self.served)
    }

    /// The joint graph of `doc`'s own assembly (with `held_contents`, its rigid groups' joints)
    /// for the values `vals`, as [`build`] lays it out with a default [`Start`]: the one kept,
    /// where it serves this design, else laid out, and kept where it may be served again. What
    /// laying out found goes to `sol`, as `build` puts it there.
    fn built<'a>(&mut self, doc: &'a Document, st: &'a ModelState, held_contents: &'a [Joint], vals: &Values, sol: &mut Solution) -> Built<'a> {
        let asm = &doc.assembly;
        let shared = std::ptr::eq(st, self.st) && laid_once(doc, held_contents) && finite(vals);
        if shared && let Some(kept) = self.kept.as_deref().filter(|kept| kept.serves(doc, held_contents)) {
            let tree = Tree {
                joints: asm.joints.iter().chain(held_contents).map(|j| (j.id, j)).collect(),
                frames: Arc::clone(&kept.frames),
                fixed: Arc::clone(&kept.fixed),
                parent: Arc::clone(&kept.parent),
                order: Arc::clone(&kept.order),
                stored: Values::new(),
            };
            // Placed as laying out placed them: from the fixed ones, along the tree in its order.
            let placed = tree.place(vals);
            if placed.len() == kept.places {
                sol.errors.extend(kept.errors.iter().cloned());
                sol.fixed.clone_from(&kept.fixed_ids);
                self.served += 1;
                let (closing, dof, afloat) = (kept.closing.clone(), kept.dof.clone(), kept.afloat.clone());
                let groups = kept.groups.clone();
                return Built {
                    tree,
                    placed,
                    closing,
                    dof,
                    afloat,
                    driven_placed: Vec::new(),
                    jointed_copies: BTreeSet::new(),
                    stepped: true,
                    patterns: false,
                    groups,
                };
            }
        }
        let (before, found_before) = (sol.errors.len(), FOUND_ON_ANOTHER_PART.get());
        let mut built = build(doc, asm, st, held_contents, vals, sol, Start::default());
        let found_on_another_part = FOUND_ON_ANOTHER_PART.get() != found_before;
        self.laid += 1;
        if shared && built.stepped && !built.patterns {
            // The loops' groups, worked out once for the layout: they read only the tree, the
            // joints that close loops and, of the assembly, its joints and motion links but for
            // the joints' values (as `serves` compares them), as every solve on it would.
            if !built.closing.is_empty() && built.closing.len() <= MAX_CLOSING {
                built.groups = Some(Arc::new(loop_groups(&built.tree, &built.closing, asm, &set_values(asm))));
            }
            let errors = sol.errors.get(before..).unwrap_or_default();
            self.kept = Some(Box::new(KeptLayout::of(doc, st, held_contents, &built, errors, &sol.fixed, found_on_another_part)));
        }
        built
    }
}

/// A layout one step carries on to the next ([`SharedLayout::carry`]): the layout kept, and the model
/// state it was laid out on, held so that no other state takes its address while it is carried.
pub struct CarriedLayout {
    st: std::sync::Arc<ModelState>,
    kept: Box<KeptLayout>,
}

/// A layout [`SharedLayout`] keeps: what it was laid out from, and what laying out made.
struct KeptLayout {
    /// The joints, the design's and then its rigid groups', their values left out.
    joints: Vec<Joint>,
    links: Vec<MotionLink>,
    poses: Vec<PlacedPose>,
    params: Vec<crate::Param>,
    /// Each occurrence's id, component, parent and grounding.
    occurrences: Vec<(u64, u64, u64, bool)>,
    /// Every occurrence's placement, where laying out read more than the fixed ones'.
    placements: Option<Vec<Mat>>,
    /// The tree's, shared with every tree served from it.
    frames: Arc<BTreeMap<u64, JointFrames>>,
    fixed: Arc<BTreeMap<u64, Mat>>,
    parent: Arc<BTreeMap<u64, (u64, u64, bool)>>,
    order: Arc<Vec<u64>>,
    closing: Vec<u64>,
    dof: BTreeMap<u64, usize>,
    afloat: BTreeSet<u64>,
    errors: Vec<(u64, String, String)>,
    fixed_ids: Vec<u64>,
    places: usize,
    groups: Option<Arc<Vec<Group>>>,
}

impl KeptLayout {
    fn of(
        doc: &Document,
        st: &ModelState,
        held_contents: &[Joint],
        built: &Built,
        errors: &[(u64, String, String)],
        fixed_ids: &[u64],
        found_on_another_part: bool,
    ) -> KeptLayout {
        let asm = &doc.assembly;
        let joints: Vec<Joint> = asm.joints.iter().chain(held_contents).map(|j| Joint { values: Vec::new(), ..j.clone() }).collect();
        // A joint left out reads where its parts stand when it is rigid (and an error can come of
        // a placement read); an origin can read placements too ([`reads_placements`]), and so did
        // one found on another part's body (`found_on_another_part`).
        let reads = found_on_another_part
            || !errors.is_empty()
            || joints.iter().filter(|j| !j.suppressed).any(|j| reads_placements(st, &j.a) || reads_placements(st, &j.b));
        KeptLayout {
            joints,
            links: asm.links.clone(),
            poses: asm.poses.clone(),
            params: doc.params.clone(),
            occurrences: doc.occurrences.iter().map(|o| (o.id, o.component, o.parent, o.grounded)).collect(),
            placements: reads.then(|| doc.occurrences.iter().map(|o| o.transform).collect()),
            frames: Arc::clone(&built.tree.frames),
            fixed: Arc::clone(&built.tree.fixed),
            parent: Arc::clone(&built.tree.parent),
            order: Arc::clone(&built.tree.order),
            closing: built.closing.clone(),
            dof: built.dof.clone(),
            afloat: built.afloat.clone(),
            errors: errors.to_vec(),
            fixed_ids: fixed_ids.to_vec(),
            places: built.placed.len(),
            groups: built.groups.clone(),
        }
    }

    /// Whether `doc`, with its rigid groups' joints `held_contents`, is laid out as this was: the
    /// same in everything laying out read but its joints' values (see [`SharedLayout`]).
    fn serves(&self, doc: &Document, held_contents: &[Joint]) -> bool {
        let asm = &doc.assembly;
        let bits = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| x.to_bits() == y.to_bits());
        asm.joints.len() + held_contents.len() == self.joints.len()
            && asm.joints.iter().chain(held_contents).zip(&self.joints).all(|(now, was)| same_but_values(now, was))
            && asm.links == self.links
            && asm.poses == self.poses
            && doc.params == self.params
            && doc.occurrences.len() == self.occurrences.len()
            && doc.occurrences.iter().zip(&self.occurrences).all(|(o, was)| (o.id, o.component, o.parent, o.grounded) == *was)
            && match &self.placements {
                Some(placements) => doc.occurrences.iter().zip(placements).all(|(o, was)| bits(&o.transform, was)),
                None => {
                    let worlds = placed::Worlds::of(doc);
                    self.fixed.iter().filter(|(occ, _)| **occ != 0).all(|(occ, was)| bits(&worlds.world(*occ), was))
                }
            }
    }
}

/// Whether a joint is the same as `was` in all but its values. Every field is named, so a field
/// added to [`Joint`] must be compared (or said not to be) here.
fn same_but_values(now: &Joint, was: &Joint) -> bool {
    let Joint {
        id,
        name,
        kind,
        a,
        b,
        values: _,
        limits,
        flip,
        offset,
        offset_xy,
        angle,
        suppressed,
        exprs,
        captured,
        base_values,
        base_exprs,
        starts_at,
        constraint,
        center_faces,
        dynamics,
        reverse,
    } = was;
    let same = |x: f64, y: f64| x.to_bits() == y.to_bits();
    now.id == *id
        && now.kind == *kind
        && now.suppressed == *suppressed
        && now.flip == *flip
        && now.reverse == *reverse
        && same(now.offset, *offset)
        && same(now.angle, *angle)
        && same(now.offset_xy[0], offset_xy[0])
        && same(now.offset_xy[1], offset_xy[1])
        && now.a == *a
        && now.b == *b
        && now.limits == *limits
        && now.exprs == *exprs
        && now.name == *name
        && now.captured == *captured
        && now.base_values == *base_values
        && now.base_exprs == *base_exprs
        && now.starts_at == *starts_at
        && now.constraint == *constraint
        && now.center_faces == *center_faces
        && now.dynamics == *dynamics
}

/// Whether resolving `o` against the model `st` reads where occurrences stand: on a datum plane or
/// axis, however it is named (found in the world and mapped into its part through the part's
/// placement), on a construction plane `st` has not evaluated (worked out from its definition,
/// which can name such a datum) or inside a subassembly (carried up through the occurrences inside
/// it). Every other origin is found on its part's own geometry. Every kind of reference is named, so
/// one added must be decided on here.
fn reads_placements(st: &ModelState, o: &JointOrigin) -> bool {
    fn snap(st: &ModelState, s: &Snap) -> bool {
        match s {
            Snap::Plane { plane: on, pick: _, x } => plane(st, on) || turn(x),
            Snap::Axis { axis: along, pick: _, x } => axis(along) || turn(x),
            Snap::BetweenFaces { a: _, b: _, snap: inner } => inner.as_deref().is_some_and(|inner| snap(st, inner)),
            Snap::FaceCenter { pick: _, face: _, x, mesh_centre: _ }
            | Snap::CircleCenter { pick: _, face: _, end: _, past_chamfer: _, x }
            | Snap::SketchPoint { sketch: _, point: _, x } => turn(x),
            Snap::Frame { origin: _, z: _, x: _ }
            | Snap::Edge { pick: _, edge: _, face: _, corner: _, axis: _ }
            | Snap::Point { slot_faces: _, point: _, z: _, x: _ } => false,
        }
    }
    // Every plane but a construction plane is found in the world and mapped into its part.
    fn plane(st: &ModelState, p: &PlaneRef) -> bool {
        match p {
            PlaneRef::Construction { feature, placement: _ } => {
                st.construct.iter().find(|c| c.feature == feature.0).is_none_or(|c| !matches!(c.geom, ConstructGeom::Plane(_)))
            }
            PlaneRef::Origin { .. }
            | PlaneRef::Custom { .. }
            | PlaneRef::Datum { .. }
            | PlaneRef::Placed { .. }
            | PlaneRef::Offset { .. }
            | PlaneRef::ThroughPoint { .. }
            | PlaneRef::AtAngle { .. }
            | PlaneRef::Flipped { .. }
            | PlaneRef::Midplane { .. }
            | PlaneRef::TwoEdges { .. }
            | PlaneRef::AxisPoint { .. }
            | PlaneRef::ThreePoints { .. }
            | PlaneRef::BestFit { .. }
            | PlaneRef::Tangent { .. }
            | PlaneRef::AlongPath { .. }
            | PlaneRef::Perpendicular { .. }
            | PlaneRef::SquareToLine { .. }
            | PlaneRef::Face { .. }
            | PlaneRef::Sketch { .. }
            | PlaneRef::Attached { .. } => true,
        }
    }
    fn axis(a: &AxisRef) -> bool {
        match a {
            // A construction axis is read from the model alone, or not found.
            AxisRef::Name(_) | AxisRef::Target(AxisTarget::Origin { .. } | AxisTarget::Construction { .. }) => false,
            AxisRef::Target(AxisTarget::Datum { .. }) => true,
            AxisRef::Target(AxisTarget::Geo { geo }) => match geo {
                GeoRef::Datum { .. } => true,
                GeoRef::Edge { .. } | GeoRef::Face { .. } | GeoRef::SketchCurve { .. } | GeoRef::World { .. } | GeoRef::Axis { .. } => false,
                // Not taken as a line ([`crate::construct::line`]), which is an error: counted as read.
                GeoRef::Point { .. }
                | GeoRef::Origin
                | GeoRef::Vertex { .. }
                | GeoRef::PlacedEdge { .. }
                | GeoRef::Plane { .. }
                | GeoRef::ConstructPoint { .. }
                | GeoRef::CloudPoint { .. }
                | GeoRef::SketchPoint { .. }
                | GeoRef::SketchPlane { .. }
                | GeoRef::Snap { .. } => true,
            },
        }
    }
    // What turns an origin about its axis: a direction, or the part's own faces, construction or sketch.
    fn turn(x: &Option<XRef>) -> bool {
        match x {
            None | Some(XRef::Dir(_) | XRef::Planar { .. } | XRef::Face { .. }) => false,
            Some(XRef::Reference { reference, reverse: _ }) => match reference {
                AlignmentRef::Edge { .. }
                | AlignmentRef::Cylinder { .. }
                | AlignmentRef::CircleCenter(_)
                | AlignmentRef::Construction { .. }
                | AlignmentRef::ConstructionPlane { .. }
                | AlignmentRef::SketchLine { .. }
                | AlignmentRef::OriginAxis { .. }
                | AlignmentRef::OriginPlane { .. } => false,
            },
        }
    }
    let JointOrigin { occurrence: _, inside, snap: on } = o;
    !inside.is_empty() || snap(st, on)
}

/// The joint graph laid out for a solve: the tree, where it places each occurrence for the
/// values it was built with, the joints that close loops, each occurrence's degrees of
/// freedom along the tree, and component-pattern copies and associative mirror images placed from
/// their sources. `stepped`: every step along a joint it tried was taken (none failed for the
/// values it was laid out with); `patterns`: the design has component-pattern copies or
/// associative mirror images.
struct Built<'a> {
    tree: Tree<'a>,
    placed: BTreeMap<u64, Mat>,
    closing: Vec<u64>,
    dof: BTreeMap<u64, usize>,
    afloat: BTreeSet<u64>,
    driven_placed: Vec<(u64, u64)>,
    jointed_copies: BTreeSet<u64>,
    stepped: bool,
    patterns: bool,
    /// The loops' groups ([`loop_groups`]) of this tree and these closing joints on the design's
    /// own assembly, worked out once for a layout kept to serve again ([`SharedLayout`]); `None`
    /// where each solve works them out.
    groups: Option<Arc<Vec<Group>>>,
}

/// Reusable index of `Document::occurrences` by occurrence id and first occurrence per component,
/// avoiding repeated linear scans when placing component-pattern copies.
struct OccurrenceIndex<'a> {
    by_id: std::collections::HashMap<u64, &'a crate::Occurrence>,
    first_of: std::collections::HashMap<u64, u64>,
}

impl<'a> OccurrenceIndex<'a> {
    fn new(doc: &'a Document) -> Self {
        let mut by_id = std::collections::HashMap::with_capacity(doc.occurrences.len());
        let mut first_of = std::collections::HashMap::new();
        for o in &doc.occurrences {
            by_id.insert(o.id, o);
            first_of.entry(o.component).or_insert(o.id);
        }
        Self { by_id, first_of }
    }

    fn depth(&self, occ: u64) -> usize {
        let (mut cur, mut d) = (occ, 0usize);
        for _ in 0..crate::assembly::MAX_PLACEMENT_DEPTH {
            let Some(o) = self.by_id.get(&cur) else { break };
            if o.parent == 0 {
                break;
            }
            d += 1;
            let Some(&p) = self.first_of.get(&o.parent) else { break };
            cur = p;
        }
        d
    }

    /// World transform of `occ` computed from its stored local transform and its already-solved
    /// ancestor chain in `placed` (never reading `placed.get(&occ)` itself).
    fn solved_world(&self, placed: &BTreeMap<u64, Mat>, occ: u64) -> Mat {
        let Some(o) = self.by_id.get(&occ) else { return IDENTITY };
        let mut m = o.transform;
        let mut parent = o.parent;
        for _ in 0..crate::assembly::MAX_PLACEMENT_DEPTH {
            if parent == 0 {
                break;
            }
            let Some(&p_id) = self.first_of.get(&parent) else { break };
            if let Some(&w) = placed.get(&p_id) {
                return mat_mul(&w, &m);
            }
            let Some(po) = self.by_id.get(&p_id) else { break };
            m = mat_mul(&po.transform, &m);
            parent = po.parent;
        }
        m
    }
}

/// The occurrences placed from another one: component-pattern copies and associative mirror images, each
/// with its source.
fn driven_seeds(doc: &Document) -> BTreeMap<u64, u64> {
    let mut seeds = doc.pattern_occurrence_seeds();
    for (image, source) in doc.mirror_occurrence_sources() {
        seeds.entry(image).or_insert(source);
    }
    seeds
}

/// An occurrence that a solve keeps where the design has it, for a group of joined occurrences that nothing
/// fixed reaches ([`holds`]).
struct Hold {
    occurrence: u64,
    /// The first joint end of the group, two to a joint: the group's first joint is `nth / 2`.
    nth: usize,
    /// A flexible subassembly joined to nothing but its own parts stays where the design
    /// has it, so its joints move those parts as they do in the subassembly's own design:
    /// it is not afloat, whichever joint comes first (#36275). Its parts are the solver's
    /// copies: the subassembly's is the group's one occurrence the design has.
    on_its_own: bool,
}

/// What a solve of `joints` keeps still besides what is `fixed`, one occurrence for each group that has
/// nothing fixed: the first of `anchors` that the group has, else the first joint's A side, or the joined part that one
/// sits in: `outer` says which, given it and the group (`None`: nothing is told for this group). `driven`
/// occurrences are placed from a source; `has` says whether the design has an occurrence.
fn holds(
    joints: &[&Joint],
    fixed: &dyn Fn(u64) -> bool,
    driven: &dyn Fn(u64) -> bool,
    has: &dyn Fn(u64) -> bool,
    anchors: &[Option<u64>],
    outer: &dyn Fn(u64, &[u64]) -> Option<u64>,
) -> Vec<Hold> {
    let mut joined: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for j in joints {
        joined.entry(j.a.occurrence).or_default().push(j.b.occurrence);
        if j.a.occurrence != j.b.occurrence {
            joined.entry(j.b.occurrence).or_default().push(j.a.occurrence);
        }
    }
    let mut holds = Vec::new();
    let mut grouped: BTreeSet<u64> = BTreeSet::new();
    for (nth, from) in joints.iter().flat_map(|j| [j.a.occurrence, j.b.occurrence]).enumerate() {
        if grouped.contains(&from) {
            continue;
        }
        let mut group: Vec<u64> = Vec::new();
        let mut walk = std::collections::VecDeque::from([from]);
        while let Some(occ) = walk.pop_front() {
            if !grouped.insert(occ) {
                continue;
            }
            group.push(occ);
            walk.extend(joined.get(&occ).into_iter().flatten().copied());
        }
        if group.iter().any(|occ| fixed(*occ)) {
            continue;
        }
        // A group a component-pattern copy or associative mirror image belongs to is placed from
        // that occurrence, which follows its source; holding another of its own would cut it off
        // from that.
        if group.iter().any(|occ| driven(*occ)) {
            continue;
        }
        // Every joint end before `from` (end `nth`, two to a joint) is in a group walked before
        // this one, so the search starts at `from`: starting at the first joint made the groups of
        // a large design quadratic.
        let first = anchors.iter().flatten().copied().find(|anchor| group.contains(anchor)).or_else(|| {
            joints.iter().skip(nth / 2).flat_map(|j| [j.a.occurrence, j.b.occurrence]).skip(nth % 2).find(|occ| group.contains(occ) && has(*occ))
        });
        if let Some(occurrence) = first.and_then(|first| outer(first, &group)) {
            let on_its_own = group.len() > 1 && has(occurrence) && group.iter().filter(|occ| has(**occ)).count() == 1;
            holds.push(Hold { occurrence, nth, on_its_own });
        }
    }
    holds
}

/// The occurrences a solve of `doc` keeps still though they aren't grounded, as [`build`] decides it
/// ([`holds`]): worked out once in a solve. Left out where the solve may decide otherwise:
/// - where the group's first joint is not the only one between its two parts, which the solve may take as one
///   rigid joint, after all others ([`rigid_pairs`]);
/// - where the part it would keep sits in another of its group: which of them stays depends on the joints that
///   can be solved, and this is asked while their origins are looked up;
/// - in a design with flexible occurrences, which is solved with copies of their parts ([`placed::expand`]).
fn kept_still(doc: &Document, st: &ModelState) -> std::rc::Rc<BTreeSet<u64>> {
    if let Some(Some(known)) = KEPT_STILL.with_borrow(Clone::clone) {
        return known;
    }
    let found = std::rc::Rc::new(find_kept_still(doc, st));
    KEPT_STILL.with_borrow_mut(|scope| {
        if let Some(known) = scope {
            *known = Some(found.clone());
        }
    });
    found
}

fn find_kept_still(doc: &Document, st: &ModelState) -> BTreeSet<u64> {
    if doc.assembly.joints.is_empty() || placed::has_flexible(doc) {
        return BTreeSet::new();
    }
    let active = doc.active_assembly();
    let doc = &*active;
    let held_contents = doc.held_joints(st);
    let joints: Vec<&Joint> = doc.assembly.joints.iter().chain(&held_contents).filter(|j| !j.suppressed).take(MAX_JOINTS).collect();
    let fixed: HashSet<u64> = doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).chain([0]).collect();
    let has: HashSet<u64> = doc.occurrences.iter().map(|o| o.id).collect();
    let driven = driven_seeds(doc);
    let pair = |j: &Joint| (j.a.occurrence.min(j.b.occurrence), j.a.occurrence.max(j.b.occurrence));
    let worlds = LazyCell::new(|| placed::Worlds::of(doc));
    let outer = |first: u64, group: &[u64]| (worlds.outermost(first, group) == first).then_some(first);
    holds(&joints, &|occ| fixed.contains(&occ), &|occ| driven.contains_key(&occ), &|occ| has.contains(&occ), &[], &outer)
        .into_iter()
        .filter(|hold| {
            joints
                .get(hold.nth / 2)
                .is_some_and(|first| first.a.occurrence == hold.occurrence && joints.iter().filter(|j| pair(j) == pair(first)).count() == 1)
        })
        .map(|hold| hold.occurrence)
        .collect()
}

/// Lay out the joint graph: the spanning tree out from the fixed occurrences (the root, grounded
/// ones; with neither involved, the first joint's A side or the joined part it sits in) and the
/// joints left over, which close loops. Joints whose origins can't be resolved go to `sol.errors`;
/// `sol.fixed` is set.
///
/// Candidates are taken in FIFO order from a `VecDeque`: a parent popped earlier at depth `D-1`
/// enqueues its children first, so its edge reaches an occurrence before any parent popped later
/// at the same level. When two joints at equal BFS depth reach the same occurrence, the one from
/// the **earlier-queued parent** wins the tie (the original behaviour, predating `BinaryHeap`).
/// Two runs of the same design place identically; a design's tree can still differ from
/// `BinaryHeap`'s, which broke ties by joint creation index instead.
fn build<'a>(
    doc: &'a Document,
    asm: &'a Assembly,
    st: &'a ModelState,
    held_contents: &'a [Joint],
    vals: &Values,
    sol: &mut Solution,
    start: Start,
) -> Built<'a> {
    let joints: Vec<&Joint> = asm.joints.iter().chain(held_contents).filter(|j| !j.suppressed).take(MAX_JOINTS).collect();
    // Joint frames in component coordinates (errors leave the joint out). An origin several joints
    // share (a panel face every part sits on) is found once.
    let mut frames: BTreeMap<u64, JointFrames> = BTreeMap::new();
    let mut found: BTreeMap<(u64, String), std::result::Result<Mat, String>> = BTreeMap::new();
    // Only geometry snaps need body identities. Group bodies once per solve, in model order,
    // so checking one joint side does not search the timeline for every unrelated body.
    let by_component = LazyCell::new(|| bodies_by_component(doc, st));
    let bodies_for = |comp| by_component.get(&comp).into_iter().flatten().copied();
    let params = Params::new(doc);
    let mut resolve = |o: &JointOrigin| -> Result<Mat> {
        // A frame given as it is needs nothing found: it is not looked up, nor kept.
        if let (Snap::Frame { origin, z, x }, true) = (&o.snap, o.inside.is_empty()) {
            return frame(*origin, *z, *x).ok_or_else(|| DocError::Invalid("joint origin: degenerate frame".into()));
        }
        let Ok(comp) = component_of(doc, o.occurrence) else { return origin_frame(doc, st, o, false, &bodies_for, &params) };
        // A plane or axis side resolves in the world and is mapped into the side's exact
        // occurrence's frame (`in_occurrence`), so its frame depends on the occurrence, not just
        // on the component: two placements of one component whose sides name the same datum must
        // not share the cached entry, or the second reads the first's frame. Such sides key by
        // their occurrence; every other snap stays component-local and shares as before.
        // A side through occurrences inside its occurrence is where that occurrence shows
        // them, which two occurrences of one linked subassembly can differ in (a pose).
        let keyed = match &o.snap {
            Snap::Plane { .. } | Snap::Axis { .. } => o.occurrence,
            _ if !o.inside.is_empty() => o.occurrence,
            _ => comp,
        };
        found
            .entry((keyed, format!("{:?}", (&o.inside, &o.snap))))
            .or_insert_with(|| origin_frame(doc, st, o, false, &bodies_for, &params).map_err(|e| e.to_string()))
            .clone()
            .map_err(DocError::Invalid)
    };
    for j in &joints {
        if !j.offset_xy.iter().all(|v| v.is_finite() && v.abs() < MAX_EXPR_VALUE) {
            sol.errors.push((j.id, j.name.clone(), "joint lateral offsets must be finite and smaller than 1e9 mm".into()));
            continue;
        }
        // A joint whose expressions can't be worked out (a parameter gone) is left out rather
        // than placed by numbers that no longer say what it was defined by.
        if !j.exprs.is_empty()
            && let Err(e) = expressed(&params, j).and_then(|_| expressed_limits(&params, j))
        {
            sol.errors.push((j.id, j.name.clone(), e.to_string()));
            continue;
        }
        match (resolve(&j.a), resolve(&j.b)) {
            (Ok(fa), Ok(fb)) => {
                frames.insert(j.id, JointFrames::new(j.offset_frame_a(fa), fb));
            }
            (Err(e), _) | (_, Err(e)) => {
                sol.errors.push((j.id, j.name.clone(), e.to_string()));
                // A rigid joint whose origin is lost (its face is gone) still holds its two
                // parts as they are now: leaving it out would cut every part joined through it
                // from the grounded ones, and driving a joint on the far side would move nothing.
                if j.kind == JointKind::Rigid {
                    // Traversal applies the joint's constant link (its flip, angle and offset),
                    // so the frame carries that link's inverse and the part lands on its saved pose.
                    let link = link_of(j, &[]);
                    let held = mat_inverse(&occurrence_world(doc, j.a.occurrence))
                        .map(|inv| mat_mul(&inv, &occurrence_world(doc, j.b.occurrence)))
                        .and_then(|held| mat_inverse(&link).map(|inv| mat_mul(&held, &inv)));
                    if let Some(held) = held {
                        frames.insert(j.id, JointFrames::new(held, IDENTITY));
                    }
                }
            }
        }
    }
    // Fixed: the root, grounded occurrences; with neither involved, the first joint's A side or the
    // joined part it sits in.
    let mut placed: BTreeMap<u64, Mat> = BTreeMap::new();
    let mut dof: BTreeMap<u64, usize> = BTreeMap::new();
    placed.insert(0, IDENTITY);
    dof.insert(0, 0);
    // Looked up once: a search of the design for each grounded or held occurrence made a solve
    // of a large design take seconds.
    let worlds = LazyCell::new(|| placed::Worlds::of(doc));
    for o in doc.occurrences.iter().filter(|o| o.grounded) {
        placed.insert(o.id, worlds.world(o.id));
        dof.insert(o.id, 0);
    }
    // The joints group the occurrences they join. A group no fixed occurrence (the root, a
    // grounded or held part) reaches keeps one of its own where the design has it, as the whole
    // design was kept when nothing joined was fixed: the first joint's A side (the outermost
    // part of the group it sits in, if it sits in one: a part held inside its container would push
    // the container away and go along with it, further at every solve), or, in a design
    // of linked flexible subassemblies, the anchor, the design's own occurrence there (`start`)
    // — never a copy, which would hold that copy still and swing its subassembly about it, and
    // never a component-pattern copy, which its pattern places from its seed. The group the
    // design kept this way before is kept the same way still; every other hold is `afloat`: its
    // group's joints place its parts (they used to be left where they were, holding and saying
    // nothing, #26373), but nothing fixed reaches it, so what asks whether driving it moves
    // anything still answers as it did. A group left without a hold solves nothing: its joints
    // say so instead.
    let driven_seeds = driven_seeds(doc);
    // Whether every step along a joint tried below is taken ([`Built::stepped`]).
    let mut stepped = true;
    let keep_first = !joints.iter().flat_map(|j| [j.a.occurrence, j.b.occurrence]).any(|o| placed.contains_key(&o));
    // The container is looked for among what the joints that can be solved lead to: one that only a
    // joint left out joins to `first` would place nothing on `first`'s side.
    let mut joined: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for j in joints.iter().filter(|j| frames.contains_key(&j.id)) {
        joined.entry(j.a.occurrence).or_default().push(j.b.occurrence);
        joined.entry(j.b.occurrence).or_default().push(j.a.occurrence);
    }
    let outer = |first: u64, _: &[u64]| {
        let mut seen = BTreeSet::from([first]);
        let mut reached = vec![first];
        let mut at = 0;
        while let Some(occ) = reached.get(at).copied() {
            at += 1;
            reached.extend(joined.get(&occ).into_iter().flatten().copied().filter(|&other| seen.insert(other)));
        }
        Some(worlds.outermost(first, &reached))
    };
    let mut afloat: BTreeSet<u64> = BTreeSet::new();
    let anchors = [start.preferred_anchor, start.anchor];
    let holds = holds(&joints, &|occ| placed.contains_key(&occ), &|occ| driven_seeds.contains_key(&occ), &|occ| worlds.has(occ), &anchors, &outer);
    for Hold { occurrence, nth, on_its_own } in holds {
        placed.insert(occurrence, worlds.world(occurrence));
        dof.insert(occurrence, 0);
        if !(on_its_own || keep_first && nth == 0) {
            afloat.insert(occurrence);
        }
    }
    sol.fixed = placed.keys().copied().collect();
    let mut tree =
        // Every joint's values are known, suppressed ones too (their motion links still set values).
        Tree {
            joints: asm.joints.iter().chain(held_contents).map(|j| (j.id, j)).collect(),
            frames: Arc::new(frames),
            fixed: Arc::new(placed.clone()),
            parent: Arc::default(),
            order: Arc::default(),
            stored: Values::new(),
        };
    let mut used: BTreeSet<u64> = BTreeSet::new();

    // An occurrence's degrees of freedom are the distinct values that move it: those of the
    // joints on its path, a value a motion link sets standing for the values its link chain
    // starts from (a driven gear turns with its driving gear's one value). Kept per occurrence as
    // a count of the values no link reads or sets, which no other path value can repeat, and the
    // set of the ones that may be repeated (links' sources).
    let sources = link_sources(asm);
    let shared: BTreeSet<(u64, usize)> = sources.values().flatten().copied().collect();
    let mut moved_by: BTreeMap<u64, (usize, BTreeSet<(u64, usize)>)> = BTreeMap::new();

    // Adjacency list: each occurrence's joints, in joint definition order. The FIFO tie-break uses
    // this order for the seed (several fixed occurrences push their edges in that order), and the
    // order in which the neighbours of a freshly placed occurrence are enqueued.
    let mut at: BTreeMap<u64, Vec<(usize, &Joint)>> = BTreeMap::new();
    for (idx, j) in joints.iter().copied().enumerate() {
        at.entry(j.a.occurrence).or_default().push((idx, j));
        if j.b.occurrence != j.a.occurrence {
            at.entry(j.b.occurrence).or_default().push((idx, j));
        }
    }

    // Topological distance from the fixed occurrences (filled, kept for callers that inspect it).
    let mut depths: BTreeMap<u64, usize> = BTreeMap::new();
    for &occ in placed.keys() {
        depths.insert(occ, 0);
    }

    // Spanning tree by BFS: candidates are popped FIFO, so a joint enqueued by a parent popped
    // earlier at the previous depth is placed before one enqueued by a later parent at that depth.
    // This is exactly the pre-`BinaryHeap` ordering: the earliest-queued parent wins the tie.
    // `idx` (the joint's creation index) is carried alongside in case a future ordering needs it;
    // the FIFO tie-break does not use it.
    // Tuple: (depth, idx, j_id, occ, other, from_a)
    let mut queue: VecDeque<(usize, usize, u64, u64, u64, bool)> = VecDeque::new();
    // A datum joint (a plane or axis snap) anchors its part to the design's own frame rather
    // than to another part: where one competes with a chain out of a grounded occurrence, the
    // chain keeps the part — at any depth — and the datum joint closes a loop on it. So with a
    // datum snap among the joints, every fixed occurrence but the root is walked to exhaustion
    // before the root's joints. Without one, the seeds keep their pre-change order (the root
    // first, then the grounded occurrences in id order), so assemblies built of the existing
    // snaps alone solve exactly as before.
    let datum = start.datum.unwrap_or_else(|| {
        joints
            .iter()
            .any(|j| matches!(j.a.snap, Snap::Plane { .. } | Snap::Axis { .. }) || matches!(j.b.snap, Snap::Plane { .. } | Snap::Axis { .. }))
    });
    let waves: Vec<Vec<u64>> =
        if datum { vec![placed.keys().copied().filter(|&o| o != 0).collect(), vec![0]] } else { vec![placed.keys().copied().collect()] };
    for seeds in waves {
        for occ in seeds {
            for &(idx, j) in at.get(&occ).map(Vec::as_slice).unwrap_or_default() {
                if !tree.frames.contains_key(&j.id) {
                    continue;
                }
                let (other, from_a) = if j.a.occurrence == occ {
                    (j.b.occurrence, true)
                } else if j.b.occurrence == occ {
                    (j.a.occurrence, false)
                } else {
                    continue;
                };
                if !placed.contains_key(&other) {
                    queue.push_back((1, idx, j.id, occ, other, from_a));
                }
            }
        }

        while let Some((depth, _, j_id, occ, other, from_a)) = queue.pop_front() {
            if placed.contains_key(&other) || used.contains(&j_id) {
                continue;
            }
            let Some(t) = placed.get(&occ).copied() else { continue };
            let Some(m) = tree.step(j_id, from_a, &t, vals) else {
                stepped = false;
                continue;
            };
            used.insert(j_id);
            placed.insert(other, m);
            depths.insert(other, depth);
            Arc::make_mut(&mut tree.parent).insert(other, (occ, j_id, from_a));
            Arc::make_mut(&mut tree.order).push(other);
            // Afloat flows along the joint that places a part: what a hold afloat places is
            // afloat with it, and so is everything the joints place from that (#26373).
            if afloat.contains(&occ) {
                afloat.insert(other);
            }
            let (mut own, mut common) = moved_by.get(&occ).cloned().unwrap_or_default();
            if let Some(j) = tree.joints.get(&j_id) {
                for v in (0..j.kind.dofs().len()).map(|i| (j.id, i)) {
                    match sources.get(&v) {
                        Some(from) => common.extend(from.iter().copied()),
                        None if shared.contains(&v) => {
                            common.insert(v);
                        }
                        None => own += 1,
                    }
                }
            }
            dof.insert(other, (own + common.len()).min(6));
            moved_by.insert(other, (own, common));
            let next_depth = depth + 1;
            for &(idx, next_j) in at.get(&other).map(Vec::as_slice).unwrap_or_default() {
                if used.contains(&next_j.id) || !tree.frames.contains_key(&next_j.id) {
                    continue;
                }
                let (next_other, next_from_a) = if next_j.a.occurrence == other {
                    (next_j.b.occurrence, true)
                } else if next_j.b.occurrence == other {
                    (next_j.a.occurrence, false)
                } else {
                    continue;
                };
                if !placed.contains_key(&next_other) {
                    queue.push_back((next_depth, idx, next_j.id, other, next_other, next_from_a));
                }
            }
        }
    }

    // Active component-pattern copies and associative mirror images inherit placement and DOF from
    // their source occurrence when no explicit joint already places them. Any explicit joints
    // attached downstream of a placed occurrence then continue the spanning tree from it.
    let mut driven_placed: Vec<(u64, u64)> = Vec::new();
    if !driven_seeds.is_empty() {
        let occ_index = OccurrenceIndex::new(doc);
        loop {
            let newly_placed: Vec<(u64, u64)> = driven_seeds
                .iter()
                .filter(|(copy, seed)| !placed.contains_key(copy) && placed.contains_key(seed))
                .map(|(&copy, &seed)| (copy, seed))
                .collect();
            if newly_placed.is_empty() {
                break;
            }
            for (copy, seed) in newly_placed {
                let Some(seed_depth) = depths.get(&seed).copied() else { continue };
                let world = occ_index.solved_world(&placed, copy);
                placed.insert(copy, world);
                Arc::make_mut(&mut tree.fixed).insert(copy, world);
                depths.insert(copy, seed_depth);
                if let Some(&seed_dof) = dof.get(&seed) {
                    dof.insert(copy, seed_dof);
                }
                // The seed carries its mark already: the traversal that placed it set it.
                if afloat.contains(&seed) {
                    afloat.insert(copy);
                }
                if let Some(seed_moved) = moved_by.get(&seed).cloned() {
                    moved_by.insert(copy, seed_moved);
                }
                driven_placed.push((copy, seed));
                let next_depth = seed_depth + 1;
                for &(idx, next_j) in at.get(&copy).map(Vec::as_slice).unwrap_or_default() {
                    if used.contains(&next_j.id) || !tree.frames.contains_key(&next_j.id) {
                        continue;
                    }
                    let (next_other, next_from_a) = if next_j.a.occurrence == copy {
                        (next_j.b.occurrence, true)
                    } else if next_j.b.occurrence == copy {
                        (next_j.a.occurrence, false)
                    } else {
                        continue;
                    };
                    if !placed.contains_key(&next_other) {
                        queue.push_back((next_depth, idx, next_j.id, copy, next_other, next_from_a));
                    }
                }
            }
            while let Some((depth, _, j_id, occ, other, from_a)) = queue.pop_front() {
                if placed.contains_key(&other) || used.contains(&j_id) {
                    continue;
                }
                let Some(t) = placed.get(&occ).copied() else { continue };
                let Some(m) = tree.step(j_id, from_a, &t, vals) else {
                    stepped = false;
                    continue;
                };
                used.insert(j_id);
                placed.insert(other, m);
                depths.insert(other, depth);
                Arc::make_mut(&mut tree.parent).insert(other, (occ, j_id, from_a));
                Arc::make_mut(&mut tree.order).push(other);
                if afloat.contains(&occ) {
                    afloat.insert(other);
                }
                let (mut own, mut common) = moved_by.get(&occ).cloned().unwrap_or_default();
                if let Some(j) = tree.joints.get(&j_id) {
                    for v in (0..j.kind.dofs().len()).map(|i| (j.id, i)) {
                        match sources.get(&v) {
                            Some(from) => common.extend(from.iter().copied()),
                            None if shared.contains(&v) => {
                                common.insert(v);
                            }
                            None => own += 1,
                        }
                    }
                }
                dof.insert(other, own + common.len());
                moved_by.insert(other, (own, common));
                let next_depth = depth + 1;
                for &(idx, next_j) in at.get(&other).map(Vec::as_slice).unwrap_or_default() {
                    if used.contains(&next_j.id) || !tree.frames.contains_key(&next_j.id) {
                        continue;
                    }
                    let (next_other, next_from_a) = if next_j.a.occurrence == other {
                        (next_j.b.occurrence, true)
                    } else if next_j.b.occurrence == other {
                        (next_j.a.occurrence, false)
                    } else {
                        continue;
                    };
                    if !placed.contains_key(&next_other) {
                        queue.push_back((next_depth, idx, next_j.id, other, next_other, next_from_a));
                    }
                }
            }
        }
    }

    // Joints that close loops: the solve moves the loops' values to meet them, then checks they
    // agree.
    let closing: Vec<u64> = joints
        .iter()
        .filter(|j| !used.contains(&j.id) && tree.frames.contains_key(&j.id))
        .filter(|j| placed.contains_key(&j.a.occurrence) && placed.contains_key(&j.b.occurrence))
        .map(|j| j.id)
        .collect();
    // A joint with a frame that the tree places nothing of and no loop closes is not solved at
    // all, though both its parts exist: say so, instead of leaving it to hold and report
    // nothing (#26373).
    for j in &joints {
        if tree.frames.contains_key(&j.id)
            && !used.contains(&j.id)
            && !(placed.contains_key(&j.a.occurrence) && placed.contains_key(&j.b.occurrence))
            && doc.occurrences.iter().any(|o| o.id == j.a.occurrence)
            && doc.occurrences.iter().any(|o| o.id == j.b.occurrence)
        {
            sol.errors.push((j.id, j.name.clone(), "nothing fixed or held reaches its parts, so the joint places neither".into()));
        }
    }
    let jointed_copies: BTreeSet<u64> = doc.pattern_occurrence_seeds().keys().copied().filter(|copy| tree.parent.contains_key(copy)).collect();
    Built { tree, placed, closing, dof, afloat, driven_placed, jointed_copies, stepped, patterns: !driven_seeds.is_empty(), groups: None }
}

/// Where a solution is written: the design itself, or a copy of a design that is shared, made
/// at the first write (`Cow`), so that a solution that moves nothing copies nothing.
pub(crate) trait SolutionTarget {
    fn read(&self) -> &Document;
    fn write(&mut self) -> &mut Document;
}

impl SolutionTarget for Document {
    fn read(&self) -> &Document {
        self
    }

    fn write(&mut self) -> &mut Document {
        self
    }
}

impl SolutionTarget for std::borrow::Cow<'_, Document> {
    fn read(&self) -> &Document {
        self
    }

    fn write(&mut self) -> &mut Document {
        self.to_mut()
    }
}

impl Document {
    /// Apply a solution: occurrence transforms (in their parents) for the occurrences it places,
    /// and the values of the joints that moved to close loops. Returns true when something moved.
    pub fn apply_joint_solution(&mut self, sol: &Solution) -> bool {
        Self::write_joint_solution(self, sol)
    }

    /// A copy of the design with `sol` applied as [`Self::apply_joint_solution`] applies it, or
    /// None when that moves nothing. The copy is made at the first write: until then the solution
    /// reads the design as it is, so one that moves nothing copies nothing (#28896).
    pub fn with_joint_solution(&self, sol: &Solution) -> Option<Document> {
        let mut next = std::borrow::Cow::Borrowed(self);
        Self::write_joint_solution(&mut next, sol).then(|| next.into_owned())
    }

    fn write_joint_solution(doc: &mut impl SolutionTarget, sol: &Solution) -> bool {
        // Joints are indexed and occurrences put in order once (the first of each id, as a search
        // finds): searching them for each of a large design's thousands of values and occurrences
        // took 20 ms on every change to the design.
        let mut joint_at = std::collections::HashMap::new();
        for (i, j) in doc.read().assembly.joints.iter().enumerate() {
            joint_at.entry(j.id).or_insert(i);
        }
        let mut changed = false;
        for (id, q) in &sol.values {
            if let Some(j) = joint_at.get(id).and_then(|&i| doc.write().assembly.joints.get_mut(i)) {
                j.values.clone_from(q);
                changed = true;
            }
        }
        let design = doc.read();
        let ids = placed::ById::of(&design.occurrences);
        // Where two occurrences have one id, the last one's parent.
        let parent_of = |occ: u64| ids.last(&design.occurrences, occ).and_then(|i| design.occurrences.get(i)).map_or(0, |o| o.parent);
        // Each component's first occurrence that is placed now: asked only for what is inside a component.
        let mut components = Vec::new();
        if sol.world.keys().any(|&occ| parent_of(occ) != 0) {
            let inactive = design.inactive_pattern_occurrences();
            let active = design.occurrences.iter().enumerate().filter(|(_, o)| !inactive.contains(&o.id));
            components = placed::by_key(active.map(|(i, o)| (o.component, i)));
        }
        let first_of = |component: u64| placed::first_of(&components, component);
        // Outer occurrences first: each one is stored in its parent's frame as this loop has left
        // it, so a parent the solution also moves must be moved before the parts inside it. In id
        // order, a part with a lower id than its parent was stored in the frame the parent was
        // leaving, and then moved again with the parent (#17305).
        let depth = |occ: u64| {
            let (mut c, mut d) = (parent_of(occ), 0usize);
            while c != 0 && d < 1000 {
                d += 1;
                c = first_of(c).and_then(|i| design.occurrences.get(i)).map_or(0, |o| o.parent);
            }
            d
        };
        // How deep each one is, its id and its parent, where it is in the list, and its place.
        let mut order: Vec<(usize, u64, u64, Option<usize>, &Mat)> =
            sol.world.iter().map(|(&occ, world)| (depth(occ), occ, parent_of(occ), ids.first(&design.occurrences, occ), world)).collect();
        order.sort_by_key(|&(d, occ, ..)| (d, occ));
        for (_, _, parent, at, world) in order {
            // Through the active parent transforms as this loop has left them, as the solver read them.
            let occurrences = &doc.read().occurrences;
            let pw =
                if parent == 0 { IDENTITY } else { crate::assembly::transform_through(parent, |c| first_of(c).and_then(|i| occurrences.get(i))) };
            let Some(local) = mat_inverse(&pw).map(|inv| mat_mul(&inv, world)) else { continue };
            let moves = at.and_then(|i| occurrences.get(i)).is_some_and(|o| placement_moved(&o.transform, &local));
            if moves && let Some(o) = at.and_then(|i| doc.write().occurrences.get_mut(i)) {
                // A placement composed of rounded ones is stored as the exact rotation nearest
                // it, as one placement must be for the design to open again.
                o.transform = crate::exact_placement(&local).unwrap_or(local);
                changed = true;
            }
        }
        // After the occurrences: a copy's pose is in the frame of the occurrence it is inside.
        changed |= Self::apply_placed(doc, &sol.placed);
        changed
    }

    /// A frame for an as-built joint: the world frame `w` seen from an occurrence.
    pub fn frame_in_occurrence(&self, occ: u64, w: &Mat) -> Option<Snap> {
        let t = if occ == 0 { IDENTITY } else { occurrence_world(self, occ) };
        Some(frame_snap(&mat_mul(&mat_inverse(&t)?, w)))
    }

    /// A joint origin's frame in the world (for as-built joints and display).
    pub fn origin_world(&self, st: &ModelState, o: &JointOrigin) -> Result<Mat> {
        let f = resolve_origin(self, st, o)?;
        let t = if o.occurrence == 0 { IDENTITY } else { occurrence_world(self, o.occurrence) };
        Ok(mat_mul(&t, &f))
    }

    /// The radius of the round face a circle or cylindrical wall origin is on.
    pub fn origin_radius(&self, st: &ModelState, o: &JointOrigin) -> Result<f64> {
        if let Some((body, radius)) = cylindrical_wall(st, &o.snap) {
            if self.model_body_component(body) == component_of(self, o.part())? {
                return Ok(radius);
            }
            return Err(DocError::Invalid("joint origin: cylindrical wall is on another component".into()));
        }
        circle_at(self, st, o).map(|c| c.radius)
    }
}

/// A saved wall axis names its actual cylindrical surface. Its radius is read from that
/// same face, with the body qualifier when needed, and no rim or end-plane dependency.
fn cylindrical_wall<'a>(st: &'a ModelState, snap: &Snap) -> Option<(&'a crate::ModelBody, f64)> {
    let Snap::Axis { axis, .. } = snap else { return None };
    let AxisRef::Target(AxisTarget::Geo { geo: crate::construct::GeoRef::Face { at, name: Some(name), body } }) = axis.as_ref() else {
        return None;
    };
    let hit = crate::name_lookup::locate_axis_face(st, body.as_ref().map(|b| b.0.as_str()), name, *at)?;
    let body = st.bodies.get(hit.body)?;
    let cylinder = solidcraft_kernel::cylinder_face(&body.body, hit.face)?;
    Some((body, cylinder.radius))
}

#[path = "joints_cam.rs"]
pub mod cam;

#[path = "joints_placed.rs"]
pub(crate) mod placed;
pub use placed::{Inside, PlacedCopy, PlacedPose, SolvedSide, both_datums, frame_snap, occurrence_worlds};

#[path = "joints_edge.rs"]
pub(crate) mod edge;
pub use edge::{edge_axis, edge_snap, renumbered_corner};

#[path = "joints_reach.rs"]
mod reach;
pub use reach::ball_values_from_rotation_vector;

#[path = "joints_face.rs"]
mod face;
pub use face::{
    MAX_OUTLINE_EDGES, between_face_pick, between_prism_ends, between_round_axis, end_faces, face_is_off_surface_torus, face_is_round, face_name_at,
    face_names_holding, named_face_spot, pin_end, round_edge_axis_at, round_end_at, round_ends_at, round_face_axis, round_face_end_near,
    single_rim_end, slot_middles, torus_flat_rim_centre,
};
#[path = "joints_relations.rs"]
mod relations;

#[path = "joints_combine.rs"]
pub mod combine;
pub use reach::{FrameCarry, REACH_TOL, Reach, ReachScope, Reached, reach, reach_frame, reach_frame_on, reach_on};
pub use relations::relation_values;

#[path = "joints_component_ties.rs"]
mod component_ties;
#[path = "joints_rigid_groups.rs"]
mod rigid_groups;
pub use rigid_groups::RigidGroup;
#[path = "joints_carried.rs"]
mod carried;
#[path = "joints_rigid_pairs.rs"]
mod rigid_pairs;
#[path = "joints_welded.rs"]
mod welded;
pub use welded::{WeldTouches, solve_after_moves, weld_joint_name, worlds_by_id};

#[cfg(test)]
#[path = "joints_params_tests.rs"]
mod params_tests;

/// The rest angle that turns B least as joint `j` is made, as B sits now: `j`'s own angle within
/// a half turn, or that half turn more, about the joint's z. Origins whose x is chosen for them
/// (a face, a circle, a point without x) get opposite x when their z are opposite, so two faces
/// that already meet would, at angle 0, spin B a half turn about their shared normal. A new joint
/// with no angle given (0) gets none or a half turn; a joint given another side keeps the turn
/// it was given, a half turn round only where its new origin's x would spin B (#22215).
pub fn least_turn_angle(doc: &Document, st: &ModelState, j: &Joint) -> f64 {
    let pi = std::f64::consts::PI;
    // The given turn within a half turn; one a hair under it counts as none.
    let base = match j.angle.rem_euclid(pi) {
        b if b.is_finite() && pi - b > 1e-9 => b,
        _ => 0.0,
    };
    let (Ok(fa), Ok(fb)) = (resolve_origin(doc, st, &j.a), resolve_origin(doc, st, &j.b)) else { return base };
    let fa = j.offset_frame_a(fa);
    let (ta, tb) = (occurrence_world(doc, j.a.occurrence), occurrence_world(doc, j.b.occurrence));
    let mut q = j.values.clone();
    q.resize(j.kind.dofs().len(), 0.0);
    clamp(j, &mut q);
    let turn = |angle: f64| {
        let k = Joint { angle, ..j.clone() };
        through(&k, &(fa, fb), &q, true, &ta).map(|m| mismatch(&m, &tb).1)
    };
    match (turn(base), turn(base + pi)) {
        (Some(none), Some(half)) if half + 1e-9 < none => base + pi,
        _ => base,
    }
}

/// The values of joint `j` that come nearest to holding both its parts where the design places
/// them now, with its origins where the model `st` has them now (#26624). A Move/Copy that moves
/// the body an origin is on moves the origin inside its part; with the values the joint has, the
/// solve would put the part back by that move. With these it keeps the part where it was moved
/// in the directions the joint leaves free, and undoes only what the joint does not allow. Values
/// that follow an expression keep theirs, the others stay within their limits. None when a side
/// can't be placed, or for a joint that has no values.
pub fn values_holding_poses(doc: &Document, st: &ModelState, j: &Joint) -> Option<Vec<f64>> {
    values_holding_poses_at(doc, st, j, &|occ| occurrence_world(doc, occ))
}

/// [`values_holding_poses`] with `placed` giving where an occurrence is, as [`occurrence_world`]
/// does: for many joints, from lookups made once rather than a search of the design for each.
pub fn values_holding_poses_at(doc: &Document, st: &ModelState, j: &Joint, placed: &dyn Fn(u64) -> Mat) -> Option<Vec<f64>> {
    let n = j.kind.dofs().len();
    if n == 0 {
        return None;
    }
    let fa = j.offset_frame_a(resolve_origin(doc, st, &j.a).ok()?);
    let fb = resolve_origin(doc, st, &j.b).ok()?;
    let world = |occ: u64| if occ == 0 { IDENTITY } else { placed(occ) };
    let (ta, tb) = (world(j.a.occurrence), world(j.b.occurrence));
    let mut x = j.values.clone();
    x.resize(n, 0.0);
    clamp(j, &mut x);
    let bounds: Vec<(f64, f64)> = x
        .iter()
        .enumerate()
        .map(|(i, v)| match j.limits.get(i) {
            _ if j.exprs.value(i).is_some() => (*v, *v),
            Some(Some((lo, hi))) => (lo.min(*hi), hi.max(*lo)),
            _ => (f64::NEG_INFINITY, f64::INFINITY),
        })
        .collect();
    // Where B's frame is for the values against where it is: its origin, and its axes at 10 mm
    // so that a turn weighs about as much as a move across a small part.
    let mut gaps = |q: &[f64]| -> Option<Vec<f64>> {
        let m = through(j, &(fa, fb), q, true, &ta)?;
        let mut out = Vec::with_capacity(12);
        for (row, weight) in [(3, 1.0), (0, 10.0), (1, 10.0), (2, 10.0)] {
            for c in 0..3 {
                out.push((m[row][c] - tb[row][c]) * weight);
            }
        }
        out.iter().all(|v| v.is_finite()).then_some(out)
    };
    // The fit need not close: what is left over is what the joint does not allow.
    least_squares(&mut gaps, &mut x, &bounds, 1e-9);
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// The frame matrix for an explicit origin / z / x (public for commands).
pub fn frame_of(o: Vec3, z: Vec3, x: Option<Vec3>) -> Option<Mat> {
    frame(o, z, x)
}
/// How far two placements differ: (translation mm, rotation rad).
pub fn transform_mismatch(a: &Mat, b: &Mat) -> (f64, f64) {
    mismatch(a, b)
}

/// The largest gap a joint solve leaves in a loop it still keeps closed: `loose_gap` at its
/// widest. A placement that differs by less than this is the solve's own rounding, not a move.
pub const SOLVED_PLACEMENT_MM: f64 = CONFLICT_MM / 4.0;
pub const SOLVED_PLACEMENT_RAD: f64 = CONFLICT_RAD / 4.0;

/// Whether `b` places a part further from where `a` has it than a joint solve's own rounding.
/// Writing a smaller step back makes the next solve write the same residual, so the refresh
/// after a solve never settles (#29937). No feature or person reads a placement this close.
pub fn placement_moved(a: &Mat, b: &Mat) -> bool {
    let (dt, da) = mismatch(a, b);
    dt > SOLVED_PLACEMENT_MM || da > SOLVED_PLACEMENT_RAD
}

/// Placement parameters derived by [`keep_in_place_params`] so that an edited joint holds both
/// occurrences in their current world poses.
#[derive(Clone, Debug)]
pub struct KeepInPlace {
    pub flip: bool,
    pub offset_xy: [f64; 2],
    pub offset: f64,
    pub angle: f64,
    pub values: Vec<f64>,
}

fn mat3_transpose_mul(a: &Mat, b: &Mat) -> Mat {
    let mut r = IDENTITY;
    for (c, col) in r.iter_mut().enumerate().take(3) {
        for (row, cell) in col.iter_mut().enumerate().take(3) {
            *cell = (0..3).map(|k| a[row][k] * b[c][k]).sum();
        }
    }
    r
}

fn mat3_mul_transpose(a: &Mat, b: &Mat) -> Mat {
    let mut r = IDENTITY;
    for (c, col) in r.iter_mut().enumerate().take(3) {
        for (row, cell) in col.iter_mut().enumerate().take(3) {
            *cell = (0..3).map(|k| a[k][row] * b[k][c]).sum();
        }
    }
    r
}

/// Derive `flip`, `offset_xy`, `offset`, `angle` and `values` for candidate joint `j` (already
/// carrying its target `kind`, `a`, `b`, `limits`, `constraint`, `exprs`, `flip`, `angle`) so that
/// solving `j` preserves both occurrences' current world transforms in `doc` / `st`. Returns a
/// clear error without mutating anything when the new origins and joint kind cannot geometrically
/// hold the current poses.
pub fn keep_in_place_params(
    doc: &Document,
    st: &ModelState,
    j: &Joint,
    q_cur: &[f64],
    forbids_lateral: bool,
) -> std::result::Result<KeepInPlace, String> {
    const ANG_TOL: f64 = 1e-5;
    const POS_TOL: f64 = CONFLICT_MM;
    const MAX_JOINT_OFFSET: f64 = MAX_EXPR_VALUE;

    let fa0 = resolve_origin(doc, st, &j.a).map_err(|e| format!("{}: its side a cannot be placed ({e})", j.name))?;
    let fb = resolve_origin(doc, st, &j.b).map_err(|e| format!("{}: its side b cannot be placed ({e})", j.name))?;
    let ta = if j.a.occurrence == 0 { IDENTITY } else { occurrence_world(doc, j.a.occurrence) };
    let tb = if j.b.occurrence == 0 { IDENTITY } else { occurrence_world(doc, j.b.occurrence) };
    let wa0 = mat_mul(&ta, &fa0);
    let wb = mat_mul(&tb, &fb);
    let inv_wa0 = mat_inverse(&wa0).ok_or_else(|| format!("{}: its side a frame is singular", j.name))?;
    let rel = mat_mul(&inv_wa0, &wb);

    let p = Vec3::new(rel[3][0], rel[3][1], rel[3][2]);
    let bx = Vec3::new(rel[0][0], rel[0][1], rel[0][2]);
    let bz = Vec3::new(rel[2][0], rel[2][1], rel[2][2]);
    if !p.is_finite() || !bx.is_finite() || !bz.is_finite() {
        return Err(format!("{}: non-finite joint frame", j.name));
    }

    let datums = matches!(j.a.snap, Snap::Plane { .. } | Snap::Axis { .. }) && matches!(j.b.snap, Snap::Plane { .. } | Snap::Axis { .. });
    let snap_zero = |x: f64| if x.abs() < 1e-9 { 0.0 } else { x };
    let wrap_pi = |a: f64| {
        let r = (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        if r.abs() < 1e-12 { 0.0 } else { r }
    };
    let parallel_err = det::atan2(det::hypot(bz.x, bz.y), bz.z.abs());
    let require_parallel = |what: &str| -> std::result::Result<(), String> {
        if parallel_err > ANG_TOL {
            return Err(format!(
                "{}: the new origins' {what} are not parallel (off by {:.3}°), so keep_in_place cannot hold the parts in place",
                j.name,
                parallel_err.to_degrees()
            ));
        }
        Ok(())
    };
    let flip_mat = |flip: bool| -> Mat { if datums == flip { half_turn_x() } else { IDENTITY } };
    let zyz_from_rot = |r: &Mat| -> [f64; 3] {
        let pitch = r[2][2].clamp(-1.0, 1.0).det_acos();
        if pitch.det_sin().abs() > 1e-9 {
            let yaw = det::atan2(r[2][1], r[2][0]);
            let roll = det::atan2(r[1][2], -r[0][2]);
            [snap_zero(wrap_pi(yaw)), snap_zero(pitch), snap_zero(wrap_pi(roll))]
        } else if r[2][2] >= 0.0 {
            let yaw = det::atan2(r[0][1], r[0][0]);
            [snap_zero(wrap_pi(yaw)), 0.0, 0.0]
        } else {
            let yaw = det::atan2(-r[0][1], -r[0][0]);
            [snap_zero(wrap_pi(yaw)), std::f64::consts::PI, 0.0]
        }
    };
    let zyx_from_rot = |r: &Mat| -> [f64; 3] {
        let pitch = (-r[0][2]).clamp(-1.0, 1.0).det_asin();
        if pitch.det_cos().abs() > 1e-9 {
            let yaw = det::atan2(r[0][1], r[0][0]);
            let roll = det::atan2(r[1][2], r[2][2]);
            [snap_zero(wrap_pi(yaw)), snap_zero(pitch), snap_zero(wrap_pi(roll))]
        } else {
            let yaw = det::atan2(-r[1][0], r[1][1]);
            [snap_zero(wrap_pi(yaw)), snap_zero(pitch), 0.0]
        }
    };

    let aligned_flip = if bz.z >= 0.0 { !datums } else { datums };
    let theta = det::atan2(bx.y, bx.x);
    let q = |i: usize| q_cur.get(i).copied().unwrap_or(0.0);

    let (flip, mut offset_xy, offset, angle, values) = match j.kind {
        JointKind::Rigid => {
            require_parallel("axes")?;
            (aligned_flip, [snap_zero(p.x), snap_zero(p.y)], snap_zero(p.z), snap_zero(theta), Vec::new())
        }
        JointKind::Revolute => {
            require_parallel("axes")?;
            let q0 = q(0);
            let turned = if j.turns_back() { -q0 } else { q0 };
            (aligned_flip, [snap_zero(p.x), snap_zero(p.y)], snap_zero(p.z), snap_zero(wrap_pi(theta - turned)), vec![q0])
        }
        JointKind::Slider => {
            require_parallel("axes")?;
            let q0 = q(0);
            (aligned_flip, [snap_zero(p.x), snap_zero(p.y)], snap_zero(p.z - q0), snap_zero(theta), vec![q0])
        }
        JointKind::Cylindrical => {
            require_parallel("axes")?;
            let (q0, q1) = (q(0), q(1));
            (aligned_flip, [snap_zero(p.x), snap_zero(p.y)], snap_zero(p.z - q1), snap_zero(wrap_pi(theta - q0)), vec![q0, q1])
        }
        JointKind::PinSlot => {
            require_parallel("axes")?;
            let (q0, q1) = (q(0), q(1));
            (aligned_flip, [snap_zero(p.x - q1), snap_zero(p.y)], snap_zero(p.z), snap_zero(wrap_pi(theta - q0)), vec![q0, q1])
        }
        JointKind::Planar => {
            require_parallel("planes")?;
            if forbids_lateral {
                let keep_q2 = j.exprs.value(2).is_some();
                let (q2, angle) = if keep_q2 {
                    let q2 = q(2);
                    (q2, snap_zero(wrap_pi(theta - q2)))
                } else {
                    (snap_zero(wrap_pi(theta)), 0.0)
                };
                (aligned_flip, [0.0, 0.0], snap_zero(p.z), angle, vec![snap_zero(p.x), snap_zero(p.y), q2])
            } else {
                let (q0, q1, q2) = (q(0), q(1), q(2));
                (aligned_flip, [snap_zero(p.x - q0), snap_zero(p.y - q1)], snap_zero(p.z), snap_zero(wrap_pi(theta - q2)), vec![q0, q1, q2])
            }
        }
        JointKind::Ball => {
            let flip = j.flip;
            let angle = j.angle;
            let s = if datums == flip { -1.0 } else { 1.0 };
            let (ox, oy, offset) = if p.z.abs() <= 1e-9 {
                (snap_zero(p.x), snap_zero(p.y), 0.0)
            } else if bz.z.abs() > ANG_TOL {
                let s_offset = p.z / bz.z;
                (snap_zero(p.x - s_offset * bz.x), snap_zero(p.y - s_offset * bz.y), snap_zero(s * s_offset))
            } else {
                return Err(format!("{}: the ball joint centers cannot match at these origins", j.name));
            };
            let tail_rot = mat_mul(&rot_z(angle), &flip_mat(flip));
            let r_ball = mat3_mul_transpose(&rel, &tail_rot);
            let [yaw, pitch, roll] = zyz_from_rot(&r_ball);
            (flip, [ox, oy], offset, angle, vec![yaw, pitch, roll])
        }
        JointKind::Parallel => {
            require_parallel("axes")?;
            let keep_q3 = j.exprs.value(3).is_some();
            let (q3, angle) = if keep_q3 {
                let q3 = q(3);
                (q3, snap_zero(wrap_pi(theta - q3)))
            } else {
                (snap_zero(wrap_pi(theta)), 0.0)
            };
            (aligned_flip, [0.0, 0.0], 0.0, angle, vec![snap_zero(p.x), snap_zero(p.y), snap_zero(p.z), q3])
        }
        JointKind::Perpendicular => {
            let perp_err = det::atan2(bz.z.abs(), det::hypot(bz.x, bz.y));
            if perp_err > ANG_TOL {
                return Err(format!(
                    "{}: the new origins' axes are not perpendicular (off by {:.3}°), so keep_in_place cannot hold the parts in place",
                    j.name,
                    perp_err.to_degrees()
                ));
            }
            let flip = j.flip;
            let f_flip = flip_mat(flip);
            let s_z = if datums == flip { -1.0 } else { 1.0 };
            let turn = det::atan2(s_z * bz.x, -s_z * bz.y);
            let prefix = mat_mul(&mat_mul(&rot_z(turn), &f_flip), &rot_x(std::f64::consts::FRAC_PI_2));
            let r_rem = mat3_transpose_mul(&prefix, &rel);
            let spin = det::atan2(r_rem[0][1], r_rem[0][0]);
            (flip, [0.0, 0.0], 0.0, j.angle, vec![snap_zero(p.x), snap_zero(p.y), snap_zero(p.z), snap_zero(wrap_pi(turn)), snap_zero(wrap_pi(spin))])
        }
        JointKind::Angle => {
            let flip = j.flip;
            let f_flip = flip_mat(flip);
            let s_z = if datums == flip { -1.0 } else { 1.0 };
            let tilt = snap_zero((s_z * bz.z).clamp(-1.0, 1.0).det_acos());
            let turn = if tilt.det_sin().abs() > 1e-9 { det::atan2(s_z * bz.x, -s_z * bz.y) } else { 0.0 };
            let prefix = mat_mul(&mat_mul(&rot_z(turn), &f_flip), &rot_x(tilt));
            let r_rem = mat3_transpose_mul(&prefix, &rel);
            let spin = det::atan2(r_rem[0][1], r_rem[0][0]);
            (flip, [0.0, 0.0], 0.0, tilt, vec![snap_zero(p.x), snap_zero(p.y), snap_zero(p.z), snap_zero(wrap_pi(turn)), snap_zero(wrap_pi(spin))])
        }
        JointKind::PointOnPlane => {
            let flip = j.flip;
            let angle = j.angle;
            let base = mat_mul(&rot_z(angle), &flip_mat(flip));
            let r_tail = mat3_transpose_mul(&base, &rel);
            let [yaw, pitch, roll] = zyx_from_rot(&r_tail);
            (flip, [0.0, 0.0], snap_zero(p.z), angle, vec![snap_zero(p.x), snap_zero(p.y), yaw, pitch, roll])
        }
        JointKind::PointOnLine => {
            let flip = j.flip;
            let angle = j.angle;
            let offset_xy = if forbids_lateral {
                let lat_err = det::hypot(p.x, p.y);
                if lat_err > POS_TOL {
                    return Err(format!("{}: the point does not lie on the new axis (off by {:.4} mm)", j.name, lat_err));
                }
                [0.0, 0.0]
            } else {
                [snap_zero(p.x), snap_zero(p.y)]
            };
            let keep_slide = j.exprs.value(0).is_some();
            let (slide, offset) = if keep_slide {
                let s = q(0);
                (s, snap_zero(p.z - s))
            } else {
                (snap_zero(p.z), 0.0)
            };
            let base = mat_mul(&rot_z(angle), &flip_mat(flip));
            let r_tail = mat3_transpose_mul(&base, &rel);
            let [yaw, pitch, roll] = zyx_from_rot(&r_tail);
            (flip, offset_xy, offset, angle, vec![slide, yaw, pitch, roll])
        }
        JointKind::LineOnPlane => {
            let plane_err = det::atan2(bz.z.abs(), det::hypot(bz.x, bz.y));
            if plane_err > ANG_TOL {
                return Err(format!(
                    "{}: the new axis is not parallel to the plane (off by {:.3}°), so keep_in_place cannot hold the parts in place",
                    j.name,
                    plane_err.to_degrees()
                ));
            }
            let flip = j.flip;
            let f_flip = flip_mat(flip);
            let turn = det::atan2(bz.y, bz.x);
            let prefix = mat_mul(&mat_mul(&rot_z(turn), &f_flip), &rot_y(std::f64::consts::FRAC_PI_2));
            let r_rem = mat3_transpose_mul(&prefix, &rel);
            let spin = det::atan2(r_rem[0][1], r_rem[0][0]);
            (flip, [0.0, 0.0], snap_zero(p.z), 0.0, vec![snap_zero(p.x), snap_zero(p.y), snap_zero(wrap_pi(turn)), snap_zero(wrap_pi(spin))])
        }
    };
    if forbids_lateral && offset_xy != [0.0, 0.0] && offset_xy[0].det_hypot(offset_xy[1]) <= POS_TOL {
        offset_xy = [0.0, 0.0];
    }

    if !offset_xy[0].is_finite()
        || !offset_xy[1].is_finite()
        || !offset.is_finite()
        || !angle.is_finite()
        || offset_xy[0].abs() >= MAX_JOINT_OFFSET
        || offset_xy[1].abs() >= MAX_JOINT_OFFSET
        || offset.abs() >= MAX_JOINT_OFFSET
        || values.iter().any(|v| !v.is_finite() || v.abs() >= MAX_JOINT_OFFSET)
    {
        return Err(format!("{}: keep_in_place puts an offset or value beyond {MAX_JOINT_OFFSET}", j.name));
    }

    let mut check = Joint { flip, offset_xy, offset, angle, values, ..j.clone() };
    let mut clamped = check.values.clone();
    clamp(&check, &mut clamped);
    check.values = clamped;
    let fa = check.offset_frame_a(fa0);
    let got_tb = through(&check, &(fa, fb), &check.values, true, &ta).ok_or_else(|| format!("{}: its frames are singular", j.name))?;
    let (dt, da) = mismatch(&got_tb, &tb);
    if dt > CONFLICT_MM || da > CONFLICT_RAD {
        return Err(format!("{}: the new origins and limits cannot hold the parts in place ({})", j.name, keep_in_place_gap(dt, da)));
    }
    Ok(KeepInPlace { flip, offset_xy, offset, angle, values: check.values })
}

/// How far keep_in_place would leave a part (`dt` mm, `da` rad), each against its limit. The
/// limits are a ten-thousandth of a millimetre and a microradian, so fixed decimals would print
/// a refused gap as zero (a few microradians is a few thousandths of a degree).
fn keep_in_place_gap(dt: f64, da: f64) -> String {
    let small = |x: f64, limit: f64| {
        if x == 0.0 {
            return "0".to_string();
        }
        let p = (2..=17).find(|&p| x <= limit || format!("{x:.p$e}").parse::<f64>().is_ok_and(|shown| shown > limit)).unwrap_or(17);
        format!("{x:.p$e}")
    };
    let deg = |x: f64| if x == 0.0 { "0".to_string() } else { format!("{x:.2e}") };
    let against = |gap: f64, limit: f64, unit: &str| {
        let side = if gap > limit { "over" } else { "within" };
        format!("{side} the {limit:e} {unit} limit")
    };
    format!(
        "off by {} mm, {}, and by {} rad ({}°), {}",
        small(dt, CONFLICT_MM),
        against(dt, CONFLICT_MM, "mm"),
        small(da, CONFLICT_RAD),
        deg(da.to_degrees()),
        against(da, CONFLICT_RAD, "rad")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FeatureKind;
    use crate::construct::DatumItem;
    use std::cell::Cell;

    /// A search a stuck solve ends with leaves the solve's own work as it was (#40913), also for a
    /// later group of loops that raises what the solve may spend.
    #[test]
    fn a_search_beside_the_budget_costs_the_solve_nothing() {
        let left = |search: usize| {
            let work = LoopWork::new();
            work.allow_travel(TRAVEL_STEPS_PER_WORK);
            assert!((0..10_000).all(|_| work.spend()));
            let _ = work.beside_the_budget(|| (0..search).try_for_each(|_| work.spend().then_some(())));
            assert!(!work.ran_out.get() && work.left());
            work.allow_travel(2.0 * TRAVEL_STEPS_PER_WORK);
            (0..).take_while(|_| work.spend()).count()
        };
        // Three times `MAX_LOOP_WORK`, less what the solve spent itself.
        assert_eq!(left(0), 3 * MAX_LOOP_WORK - 10_000);
        assert_eq!(left(100_000), left(0));
        // The search runs out of its own work.
        assert_eq!(left(MAX_LOOP_WORK + 5), left(0));
    }

    /// A closing revolute joint that is off along its pin axis, or by a half turn, says so instead
    /// of only the gap the loop solver left (#31965).
    #[test]
    fn a_closing_revolute_hint_names_the_axial_gap_and_the_flip() {
        let want = IDENTITY;
        let mut apart = IDENTITY;
        apart[3][2] = 1.0;
        let hint = unclosable_hint(JointKind::Revolute, &want, &apart).unwrap_or_default();
        assert!(hint.contains("1.0000 mm apart along the pin axis"), "{hint}");
        assert!(!hint.contains("Flip"), "{hint}");
        let flipped = rot_x(std::f64::consts::PI);
        let hint = unclosable_hint(JointKind::Revolute, &want, &flipped).unwrap_or_default();
        assert!(hint.contains("Flip"), "{hint}");
        assert!(!hint.contains("pin axis"), "{hint}");
        // A half turn about the pin is an angle, not a Flip.
        assert!(unclosable_hint(JointKind::Revolute, &want, &rot_z(std::f64::consts::PI)).is_none());
        // Level and not flipped: only the open gap, nothing more to say; other kinds have no pin.
        assert!(unclosable_hint(JointKind::Revolute, &want, &want).is_none());
        assert!(unclosable_hint(JointKind::Slider, &want, &apart).is_none());
    }

    #[test]
    fn round_origin_ends_ignore_reference_tessellation() {
        let plate = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 8.0)).unwrap();
        let tool = solidcraft_kernel::cylinder(Vec3::new(20.0, 20.0, -1.0), Vec3::Z, 3.0, 10.0).unwrap();
        let shape = solidcraft_kernel::boolean(&plate, &tool, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let wall = (0..shape.face_count()).find(|&f| solidcraft_kernel::cylinder_between_rims(&shape, f).is_some()).unwrap();
        // The hole axis is (20, 20, z); the plate bounds its circles at z = 0 and
        // z = 8. A pick at z = 4 ties and takes the bottom; z = 7 takes the top.
        // These exact centres come from the planes, independently of chord tolerance.
        for chord in [0.5, 0.01, 0.001] {
            let b = crate::ModelBody::new("Plate".into(), shape.clone(), 1);
            let mesh = shape.mesh(&solidcraft_kernel::MeshTolerance { chord, angle: Some(0.4) }).unwrap();
            let b = b.with_reference_mesh_for_test(mesh);
            for (z, expected, axis) in [(4.0, Vec3::new(20.0, 20.0, 0.0), -Vec3::Z), (7.0, Vec3::new(20.0, 20.0, 8.0), Vec3::Z)] {
                let pick = Vec3::new(23.0, 20.0, z);
                let nf = face::NamedFace { body: &b, face: wall, point: pick, offset: IDENTITY, pieces: Vec::new(), whole_of_piece: false };
                let end = nf.round(pick).unwrap();
                assert_eq!(end.centre, expected, "chord {chord}, pick {z}");
                assert_eq!(end.z, axis);
                // Named-face lookup projects onto display triangles. Even if that
                // projection shifts axially, the saved pick must choose the end.
                for shift in [-0.01, 0.01] {
                    let projected = face::NamedFace {
                        body: nf.body,
                        face: nf.face,
                        point: pick + Vec3::Z * shift,
                        offset: nf.offset,
                        pieces: Vec::new(),
                        whole_of_piece: false,
                    };
                    let end = projected.round(pick).unwrap();
                    assert_eq!(end.centre, expected, "chord {chord}, pick {z}, shift {shift}");
                    assert_eq!(end.z, axis);
                }
            }
        }
    }

    #[test]
    fn round_origin_keeps_named_end_and_axis_after_oblique_cut() {
        let cylinder = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 3.0, 10.0).unwrap();
        // The plane z = 7 + x leaves the bottom circle z = 0 intact and makes
        // an elliptical top. The Z axis still passes through (0, 0, z).
        let plane = Plane::from_normal(Vec3::new(0.0, 0.0, 7.0), Vec3::new(-1.0, 0.0, 1.0)).unwrap();
        let shape =
            solidcraft_kernel::trim_keep(&cylinder, &solidcraft_kernel::SplitTool::Plane(plane), solidcraft_kernel::TrimKeep::Side(Vec3::ZERO))
                .unwrap();
        let wall = (0..shape.face_count())
            .find(|&f| matches!(solidcraft_kernel::face_surface(&shape, f), Some(solidcraft_kernel::FaceSurface::Cylinder { .. })))
            .unwrap();
        assert!(solidcraft_kernel::cylinder_between_rims(&shape, wall).is_none());
        let bottom = (0..shape.face_count())
            .find(|&f| matches!(solidcraft_kernel::face_surface(&shape, f), Some(solidcraft_kernel::FaceSurface::Plane { point, .. }) if point.z == 0.0))
            .unwrap();
        let mut st = ModelState::default();
        st.bodies.push(crate::ModelBody::new("Cylinder".into(), shape, 1));
        let names = crate::naming::face_names(&st.bodies[0]);
        let doc = Document::default();
        let pick = Vec3::new(3.0, 0.0, 8.0);
        let end = face::named_round(&doc, &st, 0, pick, &names[wall], Some(&names[bottom])).unwrap().unwrap();
        assert!(end.centre.dist(Vec3::ZERO) < 1e-8);
        assert!(end.z.dist(-Vec3::Z) < 1e-8);
        assert_eq!(face::named_end_meets(&doc, &st, 0, pick, &names[wall], &names[bottom], false), Some(true));
        // A removed name leaves selection to the existing distance fallback.
        assert!(face::named_round(&doc, &st, 0, pick, &names[wall], Some("missing end")).unwrap().is_none());
        let reference = XRef::Face { face: names[wall].clone(), pick: Some(pick) };
        let direction = face::x_axis(&doc, &st, 0, Some(&reference), Vec3::new(5.0, 4.0, 2.0)).unwrap().unwrap();
        // Projection from (5, 4, 2) onto the Z axis gives (0, 0, 2).
        assert!(direction.dist(Vec3::new(-5.0, -4.0, 0.0)) < 1e-8);
    }

    /// A hole that opens into a cross bore has a circle at its top only: its origin still names
    /// the face and that end, so it follows the plate (#34468).
    #[test]
    fn round_origin_names_the_circular_end_of_a_hole_into_a_cross_bore() {
        let cut = |a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body| {
            solidcraft_kernel::boolean(a, b, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
        };
        let plate = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 6.0)).unwrap();
        let cross = solidcraft_kernel::cylinder(Vec3::new(30.0, -1.0, 3.0), Vec3::Y, 1.55, 22.0).unwrap();
        let drill = solidcraft_kernel::cylinder(Vec3::new(30.0, 10.0, 3.0), Vec3::Z, 1.25, 4.0).unwrap();
        let shape = cut(&cut(&plate, &cross), &drill);
        let wall = (0..shape.face_count())
            .find(|&f| matches!(solidcraft_kernel::face_surface(&shape, f), Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if (radius - 1.25).abs() < 1e-9))
            .unwrap();
        assert!(solidcraft_kernel::cylinder_between_rims(&shape, wall).is_none());
        let mut st = ModelState::default();
        st.bodies.push(crate::ModelBody::new("Plate".into(), shape, 1));
        let names = crate::naming::face_names(&st.bodies[0]);
        let doc = Document::default();
        let pick = Vec3::new(31.25, 10.0, 5.8);
        let Some(Snap::CircleCenter { face: Some(face), end: Some(end), .. }) = face::single_rim_end(&doc, &st, 0, pick, &names[wall]) else {
            panic!("the circular end is named");
        };
        let round = face::named_round(&doc, &st, 0, pick, &face, Some(&end)).unwrap().unwrap();
        assert!(round.centre.dist(Vec3::new(30.0, 10.0, 6.0)) < 1e-8);
        assert!(round.z.dist(Vec3::Z) < 1e-8);
    }

    thread_local! {
        pub(super) static PLACEMENT_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        pub(super) static PLACEMENT_INSERTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        pub(super) static SLOPED_JACOBIANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A joint belongs to the deepest placement both its sides are inside (#10878): one between
    /// two parts of a subassembly is the subassembly's, one from the design into it the
    /// design's, and a linked subassembly's own joint (both sides on its placement, down to the
    /// copies inside it) its placement's.
    #[test]
    fn a_joint_belongs_to_the_deepest_placement_holding_both_its_parts() {
        let mut doc = Document::default();
        let place = |doc: &mut Document, name: &str, parent: u64| {
            let component = doc.add_component(Some(name), parent).unwrap();
            (component, doc.occurrence_of(component).unwrap().id)
        };
        let (_, a) = place(&mut doc, "A", 0);
        let (s_component, s) = place(&mut doc, "S", 0);
        let (_, p) = place(&mut doc, "P", s_component);
        let (_, q) = place(&mut doc, "Q", s_component);
        let side = |occurrence: u64, inside: Vec<u64>| JointOrigin {
            occurrence,
            inside,
            snap: Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None },
        };
        let template = chain(1, 0.0).joints[0].clone();
        let joint = |a: JointOrigin, b: JointOrigin| Joint { a, b, ..template.clone() };
        assert_eq!(joint(side(p, vec![]), side(q, vec![])).owner(&doc), s, "between P and Q: S's");
        assert_eq!(joint(side(a, vec![]), side(p, vec![])).owner(&doc), 0, "from A into S: the design's");
        assert_eq!(joint(side(a, vec![]), side(s, vec![])).owner(&doc), 0, "between A and S: the design's");
        assert_eq!(joint(side(s, vec![p]), side(s, vec![q])).owner(&doc), s, "a linked subassembly's own, on its copies: S's");
        assert_eq!(joint(side(s, vec![]), side(s, vec![p])).owner(&doc), s, "S's own bodies to a part inside: S's");
        assert_eq!(joint(side(s, vec![]), side(s, vec![])).owner(&doc), 0, "both on S's own bodies: the design that holds S");
        assert_eq!(joint(side(0, vec![]), side(p, vec![])).owner(&doc), 0, "the design's own bodies: the design's");
    }

    pub(super) fn placement_tree(asm: &Assembly) -> Tree<'_> {
        Tree {
            joints: asm.joints.iter().map(|j| (j.id, j)).collect(),
            frames: Arc::new(asm.joints.iter().map(|j| (j.id, JointFrames::new(mat_mul(&shift(3.0, 4.0, 5.0), &rot_y(0.3)), rot_x(-0.2)))).collect()),
            fixed: Arc::new(BTreeMap::from([(0, IDENTITY)])),
            parent: Arc::new(BTreeMap::from([(1, (0, 1, true)), (2, (1, 2, false)), (3, (2, 3, true)), (4, (1, 4, true)), (99, (0, 5, true))])),
            order: Arc::new(vec![1, 2, 3, 4, 99]),
            stored: Values::new(),
        }
    }

    /// Shared ancestors are evaluated once, without visiting an unrelated assembly branch.
    /// The same arithmetic must be used after values change and on a reversed tree edge.
    #[test]
    fn residual_placements_reuse_ancestors_only_for_the_current_values() {
        let asm = chain(6, 0.2);
        let tree = placement_tree(&asm);
        let mut values = joint_values(&asm);
        let expected: BTreeMap<u64, Mat> = [1, 2, 3, 4].into_iter().map(|id| (id, tree.world(id, &values).unwrap())).collect();
        let mut workspace = PlacementWorkspace::new(&tree);
        PLACEMENT_STEPS.with(|steps| steps.set(0));
        {
            let mut placed = workspace.at(&values);
            for id in [3, 4, 3, 2, 4] {
                assert_eq!(placed.world(id), expected.get(&id).copied());
            }
            assert_eq!(placed.world(0), Some(IDENTITY));
            assert_eq!(placed.world(1234), None);
        }
        assert_eq!(PLACEMENT_STEPS.with(|steps| steps.get()), 4, "one step per needed occurrence; no unrelated branch");
        values.get_mut(&1).unwrap()[0] += 0.1;
        apply_links(&asm, &mut values);
        let changed = tree.world(3, &values).unwrap();
        assert_ne!(Some(&changed), expected.get(&3));
        let mut placed = workspace.at(&values);
        assert_eq!(placed.world(3), Some(changed), "a new residual evaluation cannot reuse the previous values' placements");
    }

    /// Cached static inverses retain the original multiplication order for every joint kind,
    /// flip and traversal direction. A non-invertible frame remains a failed step.
    #[test]
    fn prepared_joint_frames_match_fresh_inverses() {
        fn reference(j: &Joint, fa: &Mat, fb: &Mat, q: &[f64], from_a: bool, t: &Mat) -> Option<Mat> {
            let link = mat_mul(&link_of(j, q), &mat_inverse(fb)?);
            if from_a { Some(mat_mul(&mat_mul(t, fa), &link)) } else { Some(mat_mul(&mat_mul(t, &mat_inverse(&link)?), &mat_inverse(fa)?)) }
        }
        let mut joint = chain(1, 0.0).joints.remove(0);
        let fa = mat_mul(&shift(3.0, -7.0, 11.0), &rot_y(0.3));
        let fb = mat_mul(&shift(-2.0, 5.0, 13.0), &rot_x(-0.2));
        let t = mat_mul(&shift(17.0, 19.0, -23.0), &rot_z(0.7));
        let singular = [[0.0; 4]; 4];
        for (a, b) in [(fa, fb), (singular, fb), (fa, singular)] {
            let frames = JointFrames::new(a, b);
            for kind in [
                JointKind::Rigid,
                JointKind::Revolute,
                JointKind::Slider,
                JointKind::Cylindrical,
                JointKind::PinSlot,
                JointKind::Planar,
                JointKind::Ball,
                JointKind::Parallel,
                JointKind::Perpendicular,
                JointKind::Angle,
                JointKind::PointOnPlane,
                JointKind::PointOnLine,
                JointKind::LineOnPlane,
            ] {
                joint.kind = kind;
                joint.offset = 2.7;
                joint.angle = -0.41;
                for flip in [false, true] {
                    joint.flip = flip;
                    for angle in [0.0, 1e-6, -0.37, std::f64::consts::PI] {
                        let q: Vec<f64> = (0..kind.dofs().len()).map(|i| angle * (i + 1) as f64).collect();
                        for forward in [false, true] {
                            assert_eq!(
                                frames.through(&joint, &q, forward, &t),
                                reference(&joint, &a, &b, &q, forward, &t),
                                "{kind:?}, {flip}, {angle}, {forward}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// A joint with `reverse` puts B, for each value, where it is for minus the value without it:
    /// flipped or not, with its offsets and its angle, from either side (#33564). Only a revolute
    /// joint takes it.
    #[test]
    fn a_reversed_revolute_joint_is_the_joint_at_minus_its_value() {
        let fa = mat_mul(&shift(3.0, -7.0, 11.0), &rot_y(0.3));
        let fb = mat_mul(&shift(-2.0, 5.0, 13.0), &rot_x(-0.2));
        let t = mat_mul(&shift(17.0, 19.0, -23.0), &rot_z(0.7));
        let mut joint = chain(1, 0.0).joints.remove(0);
        (joint.offset, joint.offset_xy, joint.angle) = (2.7, [4.0, -6.0], -0.41);
        let place = |j: &Joint, q: f64, from_a: bool| through(j, &(j.offset_frame_a(fa), fb), &[q], from_a, &t).unwrap();
        for flip in [false, true] {
            for from_a in [false, true] {
                let ahead = Joint { kind: JointKind::Revolute, flip, ..joint.clone() };
                let back = Joint { reverse: true, ..ahead.clone() };
                for q in [0.0, 0.4, -1.3, std::f64::consts::PI] {
                    let (dt, da) = mismatch(&place(&back, q, from_a), &place(&ahead, -q, from_a));
                    assert!(dt < 1e-12 && da < 1e-7, "flip {flip}, from a {from_a}, {q}: {dt} mm, {da} rad");
                }
                let slide = Joint { kind: JointKind::Slider, ..ahead };
                let marked = Joint { reverse: true, ..slide.clone() };
                assert_eq!(place(&marked, 1.5, from_a), place(&slide, 1.5, from_a), "a slider has no such mark");
            }
        }
    }

    /// A joint's values as another type has them: by name on one axis, else in place where the unit
    /// stays; 0 for what the old type had not, but nothing past the last for a relation.
    #[test]
    fn a_joints_values_go_to_the_ones_of_the_same_meaning() {
        use JointKind::*;
        let cases: [(JointKind, &[f64], JointKind, Option<Vec<f64>>); 9] = [
            (Slider, &[20.0], Cylindrical, Some(vec![0.0, 20.0])),
            (Revolute, &[0.5], Cylindrical, Some(vec![0.5, 0.0])),
            (Cylindrical, &[0.5, 20.0], Slider, Some(vec![20.0])),
            (Cylindrical, &[0.5, 20.0], Revolute, Some(vec![0.5])),
            (Slider, &[20.0], Revolute, None),
            (Cylindrical, &[0.5, 20.0], Planar, Some(vec![0.0, 20.0, 0.0])),
            (Planar, &[3.0, 4.0, 0.5], Parallel, Some(vec![3.0, 4.0])),
            (Cylindrical, &[0.5, 20.0], Rigid, None),
            (Rigid, &[], Slider, None),
        ];
        for (was, values, now, wanted) in cases {
            assert_eq!(was.values_in(now, values), wanted, "{was:?} to {now:?}");
        }
    }

    /// The loop solver's residual entry point reuses shared ancestors for each perturbation;
    /// row order, duplicate rows, append semantics and missing-origin failure stay unchanged.
    #[test]
    fn closure_residuals_reuse_shared_ancestors_for_each_perturbation() {
        let mut asm = chain(6, 0.2);
        asm.joints[5].a.occurrence = 3;
        asm.joints[5].b.occurrence = 4;
        let tree = placement_tree(&asm);
        let mut workspace = PlacementWorkspace::new(&tree);
        let mut cold = true;
        for start in [0.2, 0.2 + 1e-6, 0.2 - 1e-6, 1.3] {
            let mut values = joint_values(&asm);
            values.get_mut(&1).unwrap()[0] = start;
            apply_links(&asm, &mut values);
            let mut expected = vec![42.0];
            for id in [6, 6] {
                let joint = tree.joints.get(&id).unwrap();
                let frames = tree.frames.get(&id).unwrap();
                let a = tree.world(joint.a.occurrence, &values).unwrap();
                let b = tree.world(joint.b.occurrence, &values).unwrap();
                let want = through(joint, &(frames.a, frames.b), values.get(&id).unwrap(), true, &a).unwrap();
                for point in [Vec3::ZERO, Vec3::X * 37.0, Vec3::Y * 37.0] {
                    let at = apply_point(&frames.b, point);
                    let d = apply_point(&want, at) - apply_point(&b, at);
                    expected.extend([d.x, d.y, d.z]);
                }
            }
            PLACEMENT_STEPS.with(|steps| steps.set(0));
            PLACEMENT_INSERTS.with(|inserts| inserts.set(0));
            let mut actual = vec![42.0];
            assert_eq!(closure_gaps(&mut workspace, &[6, 6], &values, 37.0, &mut actual), Some(()));
            assert_eq!(actual, expected);
            assert_eq!(PLACEMENT_INSERTS.with(|inserts| inserts.get()), if cold { 4 } else { 0 }, "reuse cache storage between perturbations");
            cold = false;
            assert_eq!(PLACEMENT_STEPS.with(|steps| steps.get()), 6, "four tree placements and two closing-joint steps");
            assert_eq!(closure_gaps(&mut workspace, &[u64::MAX], &values, 37.0, &mut actual), None);
            assert_eq!(actual, expected, "an unresolved joint does not insert a zero residual");
        }
    }

    const EVERY_KIND: [JointKind; 13] = [
        JointKind::Rigid,
        JointKind::Revolute,
        JointKind::Slider,
        JointKind::Cylindrical,
        JointKind::PinSlot,
        JointKind::Planar,
        JointKind::Ball,
        JointKind::Parallel,
        JointKind::Perpendicular,
        JointKind::Angle,
        JointKind::PointOnPlane,
        JointKind::PointOnLine,
        JointKind::LineOnPlane,
    ];

    /// Values for a joint of `kind` away from any special pose (a ball's pitch off 0).
    fn some_values(kind: JointKind, id: u64) -> Vec<f64> {
        (0..kind.dofs().len())
            .map(|i| if kind.is_angle(i) { 0.4 + 0.3 * i as f64 - 0.07 * id as f64 } else { 2.5 - 1.5 * i as f64 + 0.6 * id as f64 })
            .collect()
    }

    /// The Jacobian worked out from the joints' motion equals the central-difference one (`n`
    /// columns): each entry within a millionth of its size, give or take the differences'
    /// rounding (a billionth of the largest value of `f` or of the Jacobian, or 1e-9).
    pub(super) fn assert_jacobians_agree(sloped: &[f64], differences: &[f64], f: &[f64], what: &str) {
        assert_eq!(sloped.len(), differences.len(), "{what}");
        let noise = 1e-9 * f.iter().chain(differences).fold(1.0f64, |m, v| m.max(v.abs()));
        for (k, (a, d)) in sloped.iter().zip(differences).enumerate() {
            assert!((a - d).abs() <= 1e-6 * a.abs().max(d.abs()) + noise, "{what}: entry {k}: {a} from the motion, {d} by differences");
        }
    }

    /// A link's slope by each of its values is the derivative of the link, for every kind,
    /// flipped or not, and its factors multiply up to the link itself.
    #[test]
    fn link_slopes_are_the_derivatives_of_the_link_for_every_kind() {
        let mut joint = chain(1, 0.0).joints.remove(0);
        joint.offset = 2.7;
        joint.angle = -0.41;
        let h = 1e-6;
        for kind in EVERY_KIND {
            joint.kind = kind;
            for flip in [false, true] {
                joint.flip = flip;
                for id in [1, 4] {
                    let q = some_values(kind, id);
                    let factors = link_factors(&joint).into_iter().fold(IDENTITY, |m, f| mat_mul(&m, &link_factor(f, &q, usize::MAX).0));
                    let (t, r) = mismatch(&factors, &link_of(&joint, &q));
                    assert!(t < 1e-12 && r < 1e-12, "{kind:?}: the factors are the link");
                    for i in 0..q.len() {
                        let at = |dv: f64| {
                            let mut q = q.clone();
                            q[i] += dv;
                            link_of(&joint, &q)
                        };
                        let (up, down) = (at(h), at(-h));
                        let differences: Vec<f64> = up.iter().flatten().zip(down.iter().flatten()).map(|(a, b)| (a - b) / (2.0 * h)).collect();
                        let slope: Vec<f64> = link_slope(&joint, &q, i).iter().flatten().copied().collect();
                        assert_jacobians_agree(&slope, &differences, &[], &format!("{kind:?}, flip {flip}, value {i}"));
                    }
                }
            }
        }
    }

    /// The Jacobian of a loop's gaps over `vars` at `x`, from the joints' motion (`sloped_jacobian`)
    /// and by central differences (`jacobian`), on the test tree with joint 6 closing a loop
    /// from occurrence 3 to occurrence 4.
    fn loop_jacobians(asm: &Assembly, vars: &[(u64, usize)], x: &[f64]) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
        let tree = placement_tree(asm);
        let base = joint_values(asm);
        let sloped = sloped_values(asm, vars);
        let mut workspace = PlacementWorkspace::new(&tree);
        let mut f = |x: &[f64], jac: Option<&mut [f64]>| -> Option<Vec<f64>> {
            let mut vals = base.clone();
            for ((id, i), v) in vars.iter().zip(x) {
                *vals.get_mut(id)?.get_mut(*i)? = *v;
            }
            apply_links(asm, &mut vals);
            let mut out = Vec::new();
            let mut placed = workspace.at(&vals);
            placed.closure_gaps(&[6], 37.0, &mut out)?;
            if let Some(jac) = jac {
                let rates = placed.rates(vars, &sloped)?;
                placed.closure_slopes(&[6], 37.0, vars, &sloped, &rates, 1.0, 0, jac)?;
            }
            Some(out)
        };
        let from_motion = sloped_jacobian(&mut f, x, 9, true).unwrap();
        let by_differences = jacobian(&mut |y| f(y, None), x, 9).unwrap();
        (from_motion, by_differences, f(x, None).unwrap())
    }

    /// A linkage with joints `kinds` (1 to 6), joint 6 closing a spatial loop from occurrence 3
    /// (placed through joints 1, 2 reversed, and 3) to occurrence 4 (through 1 and 4); joint 5
    /// places a part off the loop. No motion links.
    fn spatial_loop(kinds: [JointKind; 6]) -> (Assembly, Vec<(u64, usize)>, Vec<f64>) {
        let mut asm = chain(6, 0.0);
        asm.links.clear();
        for (j, kind) in asm.joints.iter_mut().zip(kinds) {
            j.kind = kind;
            j.values = some_values(kind, j.id);
            j.limits = vec![None; kind.dofs().len()];
            j.offset = 0.3 * j.id as f64;
            j.angle = 0.2 - 0.05 * j.id as f64;
            j.flip = j.id % 2 == 0;
        }
        asm.joints[5].a.occurrence = 3;
        asm.joints[5].b.occurrence = 4;
        let vars: Vec<(u64, usize)> = asm.joints.iter().flat_map(|j| (0..j.kind.dofs().len()).map(|i| (j.id, i))).collect();
        let x = vars.iter().map(|(id, i)| asm.joints[*id as usize - 1].values[*i]).collect();
        (asm, vars, x)
    }

    /// The loop's Jacobian from the joints' motion equals the central-difference one for every
    /// kind of joint around a spatial loop, with a joint placed from its B side, one on both
    /// sides' paths and one off the loop; and for a loop that mixes kinds, sliders among them.
    #[test]
    fn a_loops_jacobian_from_the_joints_motion_matches_central_differences() {
        for kind in EVERY_KIND.into_iter().filter(|k| *k != JointKind::Rigid) {
            let (asm, vars, x) = spatial_loop([kind; 6]);
            let (from_motion, by_differences, gaps) = loop_jacobians(&asm, &vars, &x);
            assert!(from_motion.iter().any(|v| v.abs() > 1e-3), "{kind:?}: the loop moves");
            assert_jacobians_agree(&from_motion, &by_differences, &gaps, &format!("{kind:?}"));
        }
        use JointKind::{Ball, Cylindrical, Planar, PointOnLine, Revolute, Rigid, Slider};
        for kinds in [
            [Revolute, Slider, Revolute, Slider, Revolute, Slider],
            [Slider, Revolute, Rigid, Cylindrical, Ball, Planar],
            [Ball, Rigid, Slider, Revolute, Revolute, PointOnLine],
        ] {
            let (asm, vars, x) = spatial_loop(kinds);
            let (from_motion, by_differences, gaps) = loop_jacobians(&asm, &vars, &x);
            assert_jacobians_agree(&from_motion, &by_differences, &gaps, &format!("{kinds:?}"));
        }
    }

    /// A value a motion link reads moves the values the link sets as well: its column is taken
    /// by central differences, exactly as `jacobian` takes it, and the other columns still
    /// match.
    #[test]
    fn a_value_a_motion_link_reads_takes_its_column_by_differences() {
        let (mut asm, _, _) = spatial_loop([JointKind::Revolute; 6]);
        asm.links.push(MotionLink {
            a: 1,
            ia: 0,
            b: 2,
            ib: 0,
            ratio: 2.0,
            offset: 0.1,
            coupling: None,
            lift: Vec::new(),
            carried_cam: false,
            offset_expr: None,
        });
        let vars = vec![(1, 0), (3, 0), (4, 0), (6, 0)];
        assert_eq!(sloped_values(&asm, &vars), vec![false, true, true, true]);
        let x: Vec<f64> = vars.iter().map(|(id, i)| asm.joints[*id as usize - 1].values[*i]).collect();
        let (from_motion, by_differences, gaps) = loop_jacobians(&asm, &vars, &x);
        assert_jacobians_agree(&from_motion, &by_differences, &gaps, "linked");
        for row in 0..9 {
            assert_eq!(from_motion[row * 4], by_differences[row * 4], "row {row}: the linked column is the differences' own");
        }
    }

    /// A loop solve takes its Jacobian from the joints' motion, and still closes the loop.
    #[test]
    fn a_loop_solve_takes_its_jacobian_from_the_joints_motion() {
        use JointKind::{Parallel, PointOnPlane, Revolute};
        let (asm, _, _) = spatial_loop([Revolute, Parallel, Parallel, Parallel, Revolute, PointOnPlane]);
        let tree = placement_tree(&asm);
        let mut vals = joint_values(&asm);
        let mut gaps = Vec::new();
        closure_gaps(&mut PlacementWorkspace::new(&tree), &[6], &vals, 37.0, &mut gaps).unwrap();
        assert!(largest(&gaps) > 1.0, "the loop starts open: {gaps:?}");
        SLOPED_JACOBIANS.with(|n| n.set(0));
        let (moved, stuck, _) = close_loops(&tree, &[6], &asm, &Held::new(), &mut vals, None);
        assert!(stuck.is_empty() && !moved.is_empty(), "the loop moves: {moved:?}");
        assert!(SLOPED_JACOBIANS.with(|n| n.get()) > 0, "its Jacobian came from the joints' motion");
        gaps.clear();
        closure_gaps(&mut PlacementWorkspace::new(&tree), &[6], &vals, 37.0, &mut gaps).unwrap();
        assert!(largest(&gaps) < 1e-6, "closed: {gaps:?}");
    }

    /// The parameter values kept between expressions give what evaluating each expression on
    /// its own gives, errors included.
    #[test]
    fn kept_parameters_evaluate_as_the_design_does() {
        let mut doc = Document::new("p");
        doc.set_param("W", "300 mm", None, None).unwrap();
        doc.set_param("H", "W / 2", None, None).unwrap();
        doc.set_param("A", "30 deg", None, None).unwrap();
        let params = Params::new(&doc);
        for (e, kind) in [
            ("W / 4", crate::expr::Kind::Length),
            ("H + 2 mm", crate::expr::Kind::Length),
            ("A * 2", crate::expr::Kind::Angle),
            ("12", crate::expr::Kind::Length),
        ] {
            assert_eq!(params.eval(e, kind).unwrap(), doc.eval(e, kind).unwrap(), "{e}");
        }
        for (e, kind) in [("Q + 1", crate::expr::Kind::Length), ("A", crate::expr::Kind::Length)] {
            assert_eq!(params.eval(e, kind).unwrap_err().to_string(), doc.eval(e, kind).unwrap_err().to_string(), "{e}");
        }
    }

    fn close(a: &Mat, b: &Mat) -> bool {
        let (t, r) = mismatch(a, b);
        t < 1e-9 && r < 1e-9
    }

    /// Revolute joints 1…n (joint 1 at `start`, the others at 0) linked 1 → 2 → … → n with
    /// ratio 2, the links stored from the end of the chain; joint 3 limited to ±50.
    pub(super) fn chain(n: u64, start: f64) -> Assembly {
        let origin = JointOrigin::new(0, Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None });
        let joints = (1..=n)
            .map(|id| Joint {
                id,
                name: format!("J{id}"),
                kind: JointKind::Revolute,
                a: origin.clone(),
                b: origin.clone(),
                values: vec![if id == 1 { start } else { 0.0 }],
                limits: vec![(id == 3).then_some((-50.0, 50.0))],
                flip: false,
                offset: 0.0,
                angle: 0.0,
                suppressed: false,
                exprs: Default::default(),
                offset_xy: [0.0; 2],
                captured: None,
                base_values: None,
                base_exprs: Vec::new(),
                starts_at: None,
                constraint: None,
                center_faces: false,
                dynamics: Vec::new(),
                reverse: false,
            })
            .collect();
        let links = (1..n)
            .rev()
            .map(|a| MotionLink {
                a,
                ia: 0,
                b: a + 1,
                ib: 0,
                ratio: 2.0,
                offset: 0.0,
                coupling: None,
                lift: Vec::new(),
                carried_cam: false,
                offset_expr: None,
            })
            .collect();
        Assembly { joints, links, ..Assembly::default() }
    }

    /// A linked value moves with the free value its chain starts from, however the chain is
    /// stored; a chain that comes back round on itself, or a link from a value its joint lacks
    /// (hand-edited designs), moves it with nothing.
    #[test]
    fn linked_values_move_with_their_chains_start() {
        let mut asm = chain(5, 0.0);
        let sources = link_sources(&asm);
        for b in 2..=5 {
            assert_eq!(sources.get(&(b, 0)), Some(&BTreeSet::from([(1, 0)])), "J{b}: {sources:?}");
        }
        assert!(!sources.contains_key(&(1, 0)));
        let link = |a: u64, ia: usize, b: u64| MotionLink {
            a,
            ia,
            b,
            ib: 0,
            ratio: 1.0,
            offset: 0.0,
            coupling: None,
            lift: Vec::new(),
            carried_cam: false,
            offset_expr: None,
        };
        asm.links.push(link(5, 0, 1));
        assert!(link_sources(&asm).values().all(BTreeSet::is_empty), "{:?}", link_sources(&asm));
        let mut asm = chain(2, 0.0);
        asm.links = vec![link(1, 7, 2)];
        assert_eq!(link_sources(&asm).get(&(2, 0)), Some(&BTreeSet::new()));
        assert!(link_sources(&Assembly::default()).is_empty());
    }

    /// Links carry a value down a chain stored from its end, each linked value within its limits
    /// as it is set, and applying them again changes nothing.
    #[test]
    fn links_settle_whatever_order_they_are_stored_in() {
        let asm = chain(8, 10.0);
        let vals = joint_values(&asm);
        let at = |id: u64| vals.get(&id).and_then(|q| q.first()).copied().unwrap_or(f64::NAN);
        // 10 → 20 → 40 (within joint 3's limit) → 80 → … → 1280.
        assert_eq!((at(1), at(2), at(3), at(4), at(8)), (10.0, 20.0, 40.0, 80.0, 1280.0));
        let asm = chain(8, 40.0);
        let vals = joint_values(&asm);
        let at = |id: u64| vals.get(&id).and_then(|q| q.first()).copied().unwrap_or(f64::NAN);
        // Joint 3 would be 160: held at 50, and what follows it follows the 50.
        assert_eq!((at(3), at(4), at(8)), (50.0, 100.0, 1600.0));
        let mut again = vals.clone();
        apply_links(&asm, &mut again);
        assert_eq!(again, vals);
    }

    /// A chain of any length carries its value to its end, stored from its end, from its start or
    /// shuffled, and every value in it is known to start from the first (a train of 100 gears whose
    /// links were made last to first left gears 65 to 99 where they were).
    #[test]
    fn a_long_chain_carries_its_value_to_its_end() {
        const N: u64 = 300;
        let turning = |links: Vec<MotionLink>| Assembly {
            links: links.into_iter().map(|l| MotionLink { ratio: -1.0, ..l }).collect(),
            joints: chain(N, 10.0).joints.into_iter().map(|j| Joint { limits: Vec::new(), ..j }).collect(),
            ..Assembly::default()
        };
        let from_the_end = chain(N, 10.0).links;
        assert_eq!(from_the_end.first().map(|l| l.b), Some(N), "the chain is stored from its end");
        let from_the_start: Vec<MotionLink> = from_the_end.iter().rev().cloned().collect();
        let mut shuffled = from_the_end.clone();
        // 7 and the 299 links have no common factor: each is taken once.
        for (n, l) in from_the_end.iter().enumerate() {
            shuffled[n * 7 % from_the_end.len()] = l.clone();
        }
        for (links, how) in [(from_the_end, "from the end"), (from_the_start, "from the start"), (shuffled, "shuffled")] {
            let asm = turning(links);
            let vals = joint_values(&asm);
            for id in 1..=N {
                let want = if id % 2 == 1 { 10.0 } else { -10.0 };
                assert_eq!(vals.get(&id).and_then(|q| q.first()), Some(&want), "joint {id}, stored {how}");
            }
            let sources = link_sources(&asm);
            assert_eq!(sources.len(), N as usize - 1);
            assert!(sources.values().all(|from| *from == BTreeSet::from([(1, 0)])), "stored {how}");
        }
    }

    /// The sources read down the chains are those found looking back from each value, which a cycle
    /// apart from them makes [`link_sources`] do, and a chain of 10,000 joints is read to its end.
    #[test]
    fn sources_read_down_a_chain_are_those_found_looking_back() {
        let link = |a: u64, ia: usize, b: u64| MotionLink { a, ia, b, ..chain(2, 0.0).links[0].clone() };
        // A chain that branches at 2, one from a value its joint lacks, and one that stands apart.
        let mut asm = chain(9, 0.0);
        asm.links = vec![link(3, 0, 4), link(2, 0, 5), link(2, 0, 3), link(1, 0, 2), link(6, 7, 7), link(8, 0, 9)];
        assert!(links_from_their_starts(&asm).is_some());
        let down = link_sources(&asm);
        asm.links.extend([link(20, 0, 21), link(21, 0, 20)]);
        assert!(links_from_their_starts(&asm).is_none());
        let mut back = link_sources(&asm);
        for v in [20, 21] {
            assert_eq!(back.remove(&(v, 0)), Some(BTreeSet::new()));
        }
        assert_eq!(down, back);
        assert_eq!((down.len(), down.get(&(4, 0)), down.get(&(7, 0))), (6, Some(&BTreeSet::from([(1, 0)])), Some(&BTreeSet::new())));
        let long = link_sources(&chain(10_000, 0.0));
        assert!(long.len() == 9_999 && long.values().all(|from| *from == BTreeSet::from([(1, 0)])));
    }

    /// Solving a loop whose joints follow a chain of 10,000 linked joints finds the one value that moves
    /// them, and counting its free values finds every joint the chain turns, each following a link once.
    #[test]
    fn a_long_chain_onto_a_loop_is_followed_once() {
        const N: u64 = 10_000;
        let followed = || LINKS_FOLLOWED.with(|n| n.replace(0));
        let (spatial, _, _) = spatial_loop([JointKind::Revolute; 6]);
        let mut asm = chain(N, 0.0);
        asm.joints.splice(..6, spatial.joints);
        // Each joint follows the next, so those of the loop (2, 3, 4 and 6) follow joint N.
        for l in &mut asm.links {
            (l.a, l.b) = (l.b, l.a);
        }
        let tree = placement_tree(&asm);
        let (linked, held) = (set_values(&asm), Held::new());
        let (around, touches) = one_loop(&tree, 6, &asm, &linked).expect("joint 6 closes a loop");
        assert!(around.len() > 2 && around.iter().all(|id| *id <= 6), "{around:?}");
        let first = *around.first().expect("the loop has joints");
        let links = (N - first) as usize;
        assert_eq!((touches.len(), followed()), (links + 1, links), "the values the loop depends on");
        assert_eq!(unknowns(&tree, &around, &asm, &linked, &held), [(N, 0)]);
        assert_eq!(followed(), links, "the values that move the loop");

        let mut driven = BTreeSet::from([N]);
        add_driven_joints(&asm, &mut driven);
        assert_eq!((driven.len(), followed()), (N as usize, N as usize - 1), "the joints the chain turns");

        // A chain that comes back round on itself ends, and a loop no link sets a value of reads none.
        let mut round = asm.clone();
        round.links.push(MotionLink { a: 1, b: N, ..asm.links[0].clone() });
        assert!(unknowns(&tree, &around, &round, &set_values(&round), &held).is_empty());
        assert_eq!(followed(), N as usize);
        let free = Assembly { links: Vec::new(), ..asm.clone() };
        assert_eq!(unknowns(&tree, &around, &free, &set_values(&free), &held).len(), around.len());
        assert_eq!(followed(), 0);
    }

    /// Links are taken each after the one it follows; those of a hand-edited design with a cycle, or with
    /// two links onto one value, as they are stored.
    #[test]
    fn links_are_taken_after_those_they_follow() {
        let link = |a: u64, b: u64| MotionLink { a, b, ..chain(2, 0.0).links[0].clone() };
        let ends = |links: &[(u64, u64)]| {
            let asm = Assembly { links: links.iter().map(|&(a, b)| link(a, b)).collect(), ..Assembly::default() };
            links_in_order(&asm).into_iter().map(|l| (l.a, l.b)).collect::<Vec<_>>()
        };
        // A chain that branches at 2, and one that stands apart.
        assert_eq!(ends(&[(3, 4), (2, 5), (2, 3), (1, 2), (6, 7)]), [(1, 2), (6, 7), (2, 5), (2, 3), (3, 4)]);
        for stored in [vec![(2, 3), (2, 1), (4, 5), (1, 2)], vec![(1, 1), (2, 3)], vec![(1, 2), (2, 3), (4, 2)]] {
            assert_eq!(ends(&stored), stored);
        }
    }

    /// A coupling saves as its definition: sizes as numbers, expressions or picked faces, flags
    /// only when set; a link without one (as every design before couplings has) reads as before.
    #[test]
    fn couplings_read_and_write_their_definition() {
        let old: MotionLink = serde_json::from_str(r#"{"a": 1, "b": 2, "ratio": 2}"#).unwrap();
        assert_eq!((old.coupling, old.offset, old.ia), (None, 0.0, 0));
        let text = r#"{"a": 1, "b": 2, "ratio": -0.5, "coupling": {"type": "gear", "ra": 10, "rb": "r2 * 2",
            "internal": true}}"#;
        let l: MotionLink = serde_json::from_str(text).unwrap();
        let Some(Coupling::Gear { ra, rb, internal, reverse }) = &l.coupling else { panic!("{l:?}") };
        assert_eq!((ra, rb, *internal, *reverse), (&Size::Length(10.0), &Size::Expr("r2 * 2".into()), true, false));
        let back = serde_json::to_value(&l).unwrap();
        assert_eq!(back["coupling"], serde_json::json!({"type": "gear", "ra": 10.0, "rb": "r2 * 2", "internal": true}));
        let picked: Size = serde_json::from_str(r#"{"occurrence": 3, "snap": {"type": "circle_center", "pick": [1, 0, 0]}}"#).unwrap();
        assert!(matches!(picked, Size::Circle(JointOrigin { occurrence: 3, snap: Snap::CircleCenter { .. }, .. })));
        let screw: Coupling = serde_json::from_str(r#"{"type": "screw", "pitch": 1.5, "reverse": true}"#).unwrap();
        assert_eq!(screw, Coupling::Screw { pitch: Size::Length(1.5), reverse: true });
    }

    /// Ratios from the sizes: gears turn by their radii (the other way unless internal), a rack
    /// and a screw travel per radian whichever of the two joints drives.
    #[test]
    fn coupling_ratios_follow_their_sizes() {
        let mut doc = Document { assembly: chain(3, 0.0), ..Document::default() };
        if let Some(j) = doc.assembly.joints.get_mut(2) {
            j.kind = JointKind::Slider;
        }
        let st = ModelState::default();
        let ratio = |a: u64, b: u64, c: Coupling| {
            let l = MotionLink {
                a,
                ia: 0,
                b,
                ib: 0,
                ratio: 0.0,
                offset: 0.0,
                coupling: Some(c),
                lift: Vec::new(),
                carried_cam: false,
                offset_expr: None,
            };
            coupling_values(&doc, &st, &l).map(|r| r.map(|(ratio, _)| ratio).map_err(|e| e.to_string()))
        };
        let len = Size::Length;
        assert_eq!(ratio(1, 2, Coupling::Gear { ra: len(10.0), rb: len(40.0), internal: false, reverse: false }), Some(Ok(-0.25)));
        assert_eq!(ratio(1, 2, Coupling::Gear { ra: len(10.0), rb: len(40.0), internal: true, reverse: false }), Some(Ok(0.25)));
        assert_eq!(ratio(1, 3, Coupling::RackPinion { radius: len(8.0), reverse: false }), Some(Ok(8.0)));
        assert_eq!(ratio(3, 1, Coupling::RackPinion { radius: len(8.0), reverse: true }), Some(Ok(-0.125)));
        let screw = ratio(1, 3, Coupling::Screw { pitch: len(std::f64::consts::TAU), reverse: false });
        assert_eq!(screw, Some(Ok(1.0)));
        assert!(matches!(ratio(1, 2, Coupling::RackPinion { radius: len(8.0), reverse: false }), Some(Err(_))));
        assert!(matches!(ratio(1, 3, Coupling::Gear { ra: len(1.0), rb: len(1.0), internal: false, reverse: false }), Some(Err(_))));
        for bad in [0.0, -2.0, f64::NAN, f64::INFINITY, 1e300] {
            assert!(matches!(ratio(1, 2, Coupling::Gear { ra: len(bad), rb: len(1.0), internal: false, reverse: false }), Some(Err(_))), "{bad}");
        }
        assert!(matches!(ratio(1, 2, Coupling::Gear { ra: Size::Expr("nope".into()), rb: len(1.0), internal: false, reverse: false }), Some(Err(_))));
    }

    #[test]
    fn motions_compose() {
        assert!(close(&motion(JointKind::Revolute, &[std::f64::consts::FRAC_PI_2]), &rot_z(std::f64::consts::FRAC_PI_2)));
        let m = motion(JointKind::Cylindrical, &[0.0, 5.0]);
        assert!((m[3][2] - 5.0).abs() < 1e-12);
        let m = motion(JointKind::PinSlot, &[0.0, 3.0]);
        assert!((m[3][0] - 3.0).abs() < 1e-12);
        assert_eq!(JointKind::Ball.dofs().len(), 3);
        assert!(JointKind::parse("Pin Slot").is_some() && JointKind::parse("nope").is_none());
        let f = frame(Vec3::new(1.0, 2.0, 3.0), Vec3::Z, None).unwrap();
        assert!(close(&mat_mul(&f, &mat_inverse(&f).unwrap()), &IDENTITY));
    }

    #[test]
    fn mismatch_resolves_tiny_turns() {
        let (_, a) = mismatch(&rot_z(1e-9), &IDENTITY);
        assert!((a - 1e-9).abs() < 1e-15, "{a}");
        let (_, a) = mismatch(&rot_z(3.0), &IDENTITY);
        assert!((a - 3.0).abs() < 1e-12, "{a}");
        // A solve's own rounding is not a move: the gap a loop solve leaves at its widest.
        assert!(!placement_moved(&IDENTITY, &shift(1e-6, 0.0, 0.0)));
        assert!(!placement_moved(&IDENTITY, &rot_z(1e-7)));
        assert!(placement_moved(&IDENTITY, &shift(1e-3, 0.0, 0.0)));
        assert!(placement_moved(&IDENTITY, &rot_z(1e-6)));
    }

    /// Applying a solution stores each occurrence in its parent's frame as the loop has left it:
    /// a component the same solution moves is read moved, through its first occurrence. Joint
    /// values land on their joints; a value for a missing joint is skipped.
    #[test]
    fn a_solution_places_occurrences_in_their_moved_parents() {
        let occurrence = |id, component, parent| crate::Occurrence {
            id,
            component,
            parent,
            name: format!("O{id}"),
            transform: IDENTITY,
            base_transform: None,
            grounded: false,
            bom_type: None,
            expressed_moves: Vec::new(),
        };
        // Component 1 sits at the root twice (its first occurrence is the frame its children sit
        // in), component 2 inside 1 and component 3 inside 2.
        let mut doc = Document {
            assembly: chain(2, 0.0),
            occurrences: vec![occurrence(10, 1, 0), occurrence(11, 1, 0), occurrence(20, 2, 1), occurrence(30, 3, 2)],
            ..Document::default()
        };
        let w10 = mat_mul(&shift(3.0, 4.0, 5.0), &rot_y(0.3));
        let w20 = mat_mul(&shift(-1.0, 2.0, 0.5), &rot_x(-0.2));
        let w30 = mat_mul(&shift(0.0, 7.0, 1.0), &rot_y(1.1));
        let world = BTreeMap::from([(10, w10), (20, w20), (30, w30)]);
        let sol = Solution { world: world.clone(), values: BTreeMap::from([(2, vec![0.75]), (99, vec![1.0])]), ..Solution::default() };
        assert!(doc.apply_joint_solution(&sol));
        for (component, w) in [(1, w10), (2, w20), (3, w30)] {
            assert!(close(&doc.component_transform(component), &w), "component {component}");
        }
        assert!(close(&doc.occurrences[1].transform, &IDENTITY), "only the occurrence the solution names moves");
        let values: Vec<_> = doc.assembly.joints.iter().map(|j| j.values.clone()).collect();
        assert_eq!(values, vec![vec![0.0], vec![0.75]]);
        assert!(!doc.apply_joint_solution(&Solution { world, ..Solution::default() }), "applied twice, nothing moves");
        // A solve that leaves a part a rounding step away moved nothing: writing it back would
        // make the next solve write the same residual.
        let rounding = BTreeMap::from([(10, mat_mul(&w10, &shift(1.2e-7, 0.0, 0.0)))]);
        assert!(!doc.apply_joint_solution(&Solution { world: rounding, ..Solution::default() }), "a solve's rounding is not a move");
    }

    /// A part nested in a component the same solution moves lands where the solution puts it,
    /// also when its occurrence has a lower id than its parent's (#17305): it is stored in the
    /// parent's moved frame, not in the frame the parent leaves, which moved it twice.
    #[test]
    fn a_solution_places_a_nested_occurrence_with_a_lower_id_than_its_parent() {
        let occurrence = |id, component, parent| crate::Occurrence {
            id,
            component,
            parent,
            name: format!("O{id}"),
            transform: IDENTITY,
            base_transform: None,
            grounded: false,
            expressed_moves: Vec::new(),
            bom_type: None,
        };
        // Component 3 sits in component 2, which sits in component 1: the deeper the occurrence,
        // the lower its id.
        let mut doc = Document { occurrences: vec![occurrence(5, 3, 2), occurrence(7, 2, 1), occurrence(10, 1, 0)], ..Document::default() };
        // The slider moves the outer part 10 mm along X; the inner parts ride on it and turn.
        let w10 = shift(10.0, 0.0, 0.0);
        let w7 = mat_mul(&w10, &rot_z(0.4));
        let w5 = mat_mul(&w7, &mat_mul(&shift(0.0, 3.0, 0.0), &rot_x(0.2)));
        let world = BTreeMap::from([(5, w5), (7, w7), (10, w10)]);
        assert!(doc.apply_joint_solution(&Solution { world: world.clone(), ..Solution::default() }));
        for (component, w) in [(1, w10), (2, w7), (3, w5)] {
            let at = doc.component_transform(component);
            assert!(close(&at, &w), "component {component}: at x {:.3}, wanted {:.3}", at[3][0], w[3][0]);
        }
        assert!(!doc.apply_joint_solution(&Solution { world, ..Solution::default() }), "applied twice, nothing moves");
    }

    #[test]
    fn a_solution_places_children_in_their_active_parents_frame() {
        let mut doc = Document::default();
        let parent = doc.add_component(Some("Parent"), 0).unwrap();
        let original = doc.occurrence_of(parent).unwrap().id;
        let inactive = doc.add_occurrence(parent, 0, shift(20.0, 0.0, 0.0)).unwrap();
        let replacement = doc.add_occurrence(parent, 0, shift(4.0, 0.0, 0.0)).unwrap();
        let child = doc.add_component(Some("Child"), parent).unwrap();
        let child = doc.occurrence_of(child).unwrap().id;
        let pattern = doc
            .add_feature(
                FeatureKind::Pattern {
                    faces: Vec::new(),
                    faces_body: None,
                    body_name_template: None,
                    body_name_start: None,
                    features: Vec::new(),
                    pattern: crate::PatternKind::Rectangular {
                        dir1: crate::Dir(Vec3::X),
                        count1: "2".into(),
                        spacing1: "20".into(),
                        dir2: None,
                        count2: None,
                        spacing2: None,
                        reference1: None,
                        reference2: None,
                        skip: Vec::new(),
                        skip_members: Vec::new(),
                        alignment: Default::default(),
                        alignment2: Default::default(),
                        reversed: false,
                        reversed2: false,
                        distance1: Default::default(),
                        distance2: Default::default(),
                        extent1: None,
                        extent2: None,
                        copy_at_end1: false,
                        copy_at_end2: false,
                        spacing_list1: Vec::new(),
                        spacing_list2: Vec::new(),
                    },
                    bodies: Vec::new(),
                    placements: Vec::new(),
                    components: vec![parent],
                    occurrences: vec![inactive],
                    seeds: Vec::new(),
                    join: false,
                    blend_copies_together: false,
                },
                Some("Copies"),
            )
            .unwrap();
        doc.feature_mut(pattern).unwrap().suppressed = true;
        doc.remove_occurrences(&BTreeSet::from([original]));
        let target = shift(12.0, 0.0, 0.0);
        assert!(doc.apply_joint_solution(&Solution { world: BTreeMap::from([(child, target)]), ..Solution::default() }));
        assert_eq!(doc.path_placement(&[replacement, child]).unwrap().1, target);
    }

    #[test]
    fn secondary_construction_axis_x_reference_roundtrips_without_capturing_a_direction() {
        let wire = serde_json::json!({"reference": {"type": "construction", "feature": 17}});
        let parsed = serde_json::from_value::<XRef>(wire.clone());
        assert!(parsed.is_ok(), "a persistent secondary construction-axis reference must be accepted: {parsed:?}");
        assert_eq!(serde_json::to_value(parsed.unwrap()).unwrap(), wire);
    }

    #[test]
    fn secondary_construction_axis_keeps_direction_and_primary_frame_after_edits() {
        let mut doc = Document::default();
        let id = doc
            .add_feature(
                crate::FeatureKind::ConstructionAxis {
                    def: crate::construct::AxisDef::TwoPoints {
                        a: crate::construct::GeoRef::Point { p: Vec3::ZERO },
                        b: crate::construct::GeoRef::Point { p: Vec3::X },
                    },
                    reverse: false,
                },
                Some("Clocking"),
            )
            .unwrap();
        let x = serde_json::from_value(serde_json::json!({"reference": {"type": "construction", "feature": id}})).unwrap();
        let o = JointOrigin::new(0, Snap::Plane { plane: Box::new(PlaneRef::Origin { name: "XY".into() }), pick: None, x: Some(x) });
        let mut st = ModelState::default();
        st.construct.push(crate::construct::Construct {
            feature: id,
            name: "Clocking".into(),
            geom: ConstructGeom::Axis { origin: Vec3::ZERO, dir: Vec3::X },
            bodies: Vec::new(),
        });
        for (direction, expected) in [(Vec3::X, Vec3::X), (Vec3::Y, Vec3::Y), (Vec3::new(1.0, 0.0, 1.0), Vec3::X), (-Vec3::X, -Vec3::X)] {
            st.construct[0].geom = ConstructGeom::Axis { origin: Vec3::new(9.0, 8.0, 7.0), dir: direction };
            let m = resolve_origin(&doc, &st, &o).unwrap();
            assert_eq!(apply_vector(&m, Vec3::X), expected);
            assert_eq!(apply_vector(&m, Vec3::Z), Vec3::Z);
            assert_eq!(apply_point(&m, Vec3::ZERO), Vec3::ZERO);
        }
        // A construction-only edit must not share the cache keyed only by body identities.
        let face = JointOrigin::new(
            0,
            Snap::FaceCenter {
                pick: Vec3::ZERO,
                face: None,
                x: match o.snap.clone() {
                    Snap::Plane { x, .. } => x,
                    _ => None,
                },
                mesh_centre: false,
            },
        );
        assert!(origin_key(&doc, &face, &|comp| component_bodies(&doc, &st, comp)).is_none());
        st.construct[0].geom = ConstructGeom::Axis { origin: Vec3::ZERO, dir: Vec3::Z };
        assert!(resolve_origin(&doc, &st, &o).is_err(), "collinear projected X is refused");
        st.construct[0].geom = ConstructGeom::Point(Vec3::ZERO);
        assert!(resolve_origin(&doc, &st, &o).is_err(), "wrong evaluated kind is refused");
        st.construct.clear();
        assert!(resolve_origin(&doc, &st, &o).is_err(), "missing evaluated axis is refused");
    }

    #[test]
    fn secondary_construction_axis_refuses_mixed_unknown_and_wrong_owner_references() {
        for wire in [
            serde_json::json!({"reference": {"type": "circle_center", "name": "F1"}}),
            serde_json::json!({"reference": {"type": "construction", "feature": 17}, "face": "F1"}),
            serde_json::json!({"reference": {"type": "construction", "feature": 17, "extra": true}}),
        ] {
            assert!(serde_json::from_value::<XRef>(wire).is_err());
        }
        // Old direction and face forms retain their meaning and permissive face metadata.
        for wire in [serde_json::json!([1, 0, 0]), serde_json::json!({"face": "F1", "extra": true})] {
            assert!(serde_json::from_value::<XRef>(wire).is_ok());
        }
        let mut doc = Document::default();
        let id = doc
            .add_feature(
                crate::FeatureKind::ConstructionAxis {
                    def: crate::construct::AxisDef::TwoPoints {
                        a: crate::construct::GeoRef::Point { p: Vec3::ZERO },
                        b: crate::construct::GeoRef::Point { p: Vec3::X },
                    },
                    reverse: false,
                },
                Some("Foreign"),
            )
            .unwrap();
        let mut st = ModelState::default();
        st.construct.push(crate::construct::Construct {
            feature: id,
            name: "Foreign".into(),
            geom: ConstructGeom::Axis { origin: Vec3::ZERO, dir: Vec3::X },
            bodies: Vec::new(),
        });
        let r = SecondaryAlignmentX { reference: SecondaryAxisRef::Construction { feature: id }, reverse: false };
        assert!(face::alignment_direction(&doc, &st, &r.reference, 999, Vec3::ZERO).is_err());
        st.construct.push(st.construct[0].clone());
        assert!(face::alignment_direction(&doc, &st, &r.reference, 0, Vec3::ZERO).is_err(), "ambiguous evaluated identity is refused");
    }

    #[test]
    fn resolve_plane_and_axis_origins() {
        let mut doc = Document::default();
        // The constructs are features: registered in the document (the owner the side resolvers
        // check against), with their evaluated geometry in the model state.
        let spine_feature = doc
            .add_feature(
                FeatureKind::ConstructionAxis {
                    def: crate::construct::AxisDef::TwoPoints {
                        a: crate::construct::GeoRef::Point { p: Vec3::ZERO },
                        b: crate::construct::GeoRef::Point { p: Vec3::new(0.0, 0.0, 50.0) },
                    },
                    reverse: false,
                },
                Some("Spine"),
            )
            .unwrap();
        let plane_feature =
            doc.add_feature(FeatureKind::ConstructionPlane { plane: PlaneRef::Origin { name: "XY".into() } }, Some("WorkPlane")).unwrap();
        let mut st = ModelState::default();
        st.construct.push(crate::construct::Construct {
            feature: spine_feature,
            name: "Spine".into(),
            geom: ConstructGeom::Axis { origin: Vec3::new(10.0, 5.0, 0.0), dir: Vec3::Z },
            bodies: Vec::new(),
        });
        st.construct.push(crate::construct::Construct {
            feature: plane_feature,
            name: "WorkPlane".into(),
            geom: ConstructGeom::Plane(Plane::new(Vec3::new(0.0, 0.0, 15.0), Vec3::X, Vec3::Y).unwrap()),
            bodies: Vec::new(),
        });

        // 1. Origin plane XY
        let o_xy = JointOrigin::new(0, Snap::Plane { plane: Box::new(PlaneRef::Origin { name: "XY".into() }), pick: None, x: None });
        let m = resolve_origin(&doc, &st, &o_xy).unwrap();
        assert_eq!(apply_point(&m, Vec3::ZERO), Vec3::ZERO);
        assert_eq!(apply_vector(&m, Vec3::Z), Vec3::Z);

        // 2. Origin plane XY with pick projected
        let o_xy_pick = JointOrigin::new(
            0,
            Snap::Plane { plane: Box::new(PlaneRef::Origin { name: "XY".into() }), pick: Some(Vec3::new(12.0, 34.0, 56.0)), x: None },
        );
        let m_pick = resolve_origin(&doc, &st, &o_xy_pick).unwrap();
        assert_eq!(apply_point(&m_pick, Vec3::ZERO), Vec3::new(12.0, 34.0, 0.0));

        // 3. Construction plane by feature (PlaneRef::Construction: the name-overload of
        //    PlaneRef::Origin is gone — a construction plane is a feature, bound to its
        //    component).
        let o_wp = JointOrigin::new(
            0,
            Snap::Plane { plane: Box::new(PlaneRef::Construction { feature: plane_feature.into(), placement: None }), pick: None, x: None },
        );
        let m_wp = resolve_origin(&doc, &st, &o_wp).unwrap();
        assert_eq!(apply_point(&m_wp, Vec3::ZERO), Vec3::new(0.0, 0.0, 15.0));
        assert_eq!(apply_vector(&m_wp, Vec3::Z), Vec3::Z);

        // 4. Origin axis Z
        let o_z = JointOrigin::new(0, Snap::Axis { axis: Box::new(AxisRef::origin("Z")), pick: None, x: None });
        let m_z = resolve_origin(&doc, &st, &o_z).unwrap();
        assert_eq!(apply_point(&m_z, Vec3::ZERO), Vec3::ZERO);
        assert_eq!(apply_vector(&m_z, Vec3::Z), Vec3::Z);

        // 5. Construction axis
        let o_spine = JointOrigin::new(0, Snap::Axis { axis: Box::new(AxisRef::construction(spine_feature)), pick: None, x: None });
        let m_spine = resolve_origin(&doc, &st, &o_spine).unwrap();
        assert_eq!(apply_point(&m_spine, Vec3::ZERO), Vec3::new(10.0, 5.0, 0.0));
        assert_eq!(apply_vector(&m_spine, Vec3::Z), Vec3::Z);

        // 6. A placement's datum, on a side of that placement: the XY datum of a moved
        //    occurrence, in its component's own frame (the exact placement, not a first one).
        let mut placed = Document::new("placed");
        let comp = placed.add_component(Some("Part"), 0).unwrap();
        let occ = placed.occurrences.iter().find(|o| o.component == comp).unwrap().id;
        let away: crate::Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
        placed.occurrences.iter_mut().find(|o| o.id == occ).unwrap().transform = away;
        let datum = DatumRef { path: vec![occ], item: DatumItem::XY };
        let o_datum =
            JointOrigin::new(occ, Snap::Plane { plane: Box::new(PlaneRef::Datum { datum }), pick: Some(Vec3::new(3.0, 0.0, 7.0)), x: None });
        let m_datum = resolve_origin(&placed, &st, &o_datum).unwrap();
        assert_eq!(apply_point(&m_datum, Vec3::ZERO), Vec3::new(3.0, 0.0, 0.0), "the pick, projected onto the component's own XY");
        assert_eq!(apply_vector(&m_datum, Vec3::Z), Vec3::Z);
        let o_datum_axis = JointOrigin::new(
            occ,
            Snap::Axis { axis: Box::new(AxisRef::datum(DatumRef { path: vec![occ], item: DatumItem::X })), pick: None, x: None },
        );
        let m_axis = resolve_origin(&placed, &st, &o_datum_axis).unwrap();
        assert_eq!(apply_point(&m_axis, Vec3::ZERO), Vec3::ZERO, "the component's own X datum in its own frame");
        assert_eq!(apply_vector(&m_axis, Vec3::Z), Vec3::X);

        // 7. Serde roundtrip (plane and geometry axis)
        let json = serde_json::to_string(&o_xy).unwrap();
        let decoded: JointOrigin = serde_json::from_str(&json).unwrap();
        assert_eq!(o_xy, decoded);

        let o_geo = JointOrigin::new(
            0,
            Snap::Axis { axis: Box::new(AxisRef::geo(crate::construct::GeoRef::World { axis: "Z".into() })), pick: None, x: None },
        );
        let json_geo = serde_json::to_string(&o_geo).unwrap();
        let decoded_geo: JointOrigin = serde_json::from_str(&json_geo).unwrap();
        assert_eq!(o_geo, decoded_geo);
    }

    #[test]
    fn joint_slot_middle_keeps_legacy_points_and_rewrites_all_three_names_on_copy() {
        let mut saved = serde_json::json!({"type":"point","point":[9.0,6.0,0.0],"z":[0.0,0.0,-1.0]});
        let legacy: Snap = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(serde_json::to_value(&legacy).unwrap(), saved);
        assert!(legacy.face_names().is_empty());
        saved["slot_faces"] = serde_json::json!(["F1:-z", "F3:side:a1", "F3:side:a2"]);
        let mut slot: Snap = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(serde_json::to_value(&slot).unwrap(), saved);
        for name in slot.face_names_mut() {
            *name = format!("copy:{name}");
        }
        assert_eq!(slot.face_names(), vec!["copy:F1:-z", "copy:F3:side:a1", "copy:F3:side:a2"]);
    }

    #[test]
    fn between_faces_snap_serde_backwards_compat_and_nesting_guard() {
        // v73 JSON without `snap` deserializes identically with `snap: None`, and re-serializes without `snap`.
        let legacy_json = r#"{"type":"between_faces","a":{"pick":[10.0,0.0,0.0],"face":"F1:-x"},"b":{"pick":[30.0,0.0,0.0],"face":"F1:+x"}}"#;
        let legacy: Snap = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(
            legacy,
            Snap::BetweenFaces {
                a: FacePick { pick: Vec3::new(10.0, 0.0, 0.0), face: "F1:-x".into() },
                b: FacePick { pick: Vec3::new(30.0, 0.0, 0.0), face: "F1:+x".into() },
                snap: None,
            }
        );
        let reserialized = serde_json::to_value(&legacy).unwrap();
        assert!(reserialized.get("snap").is_none(), "omits snap when None: {reserialized}");
        assert!(legacy.is_finite());

        // With an inner persistent snap, face_names/face_names_mut include both walls and the inner snap.
        let mut with_snap = Snap::BetweenFaces {
            a: FacePick { pick: Vec3::new(10.0, 0.0, 0.0), face: "F1:-x".into() },
            b: FacePick { pick: Vec3::new(30.0, 0.0, 0.0), face: "F1:+x".into() },
            snap: Some(Box::new(Snap::CircleCenter {
                past_chamfer: false,
                pick: Vec3::new(10.0, 15.0, 20.0),
                face: Some("F2:bore".into()),
                end: Some("F1:-x".into()),
                x: None,
            })),
        };
        assert!(with_snap.is_finite());
        assert_eq!(with_snap.face_names(), vec!["F1:-x", "F1:+x", "F2:bore", "F1:-x"]);
        for name in with_snap.face_names_mut() {
            *name = format!("R:{name}");
        }
        assert_eq!(with_snap.face_names(), vec!["R:F1:-x", "R:F1:+x", "R:F2:bore", "R:F1:-x"]);

        let roundtrip: Snap = serde_json::from_str(&serde_json::to_string(&with_snap).unwrap()).unwrap();
        assert_eq!(roundtrip, with_snap);

        // Nested BetweenFaces is rejected by is_finite.
        let nested = Snap::BetweenFaces {
            a: FacePick { pick: Vec3::ZERO, face: "F1:-x".into() },
            b: FacePick { pick: Vec3::X, face: "F1:+x".into() },
            snap: Some(Box::new(legacy)),
        };
        assert!(!nested.is_finite());
    }

    // `loop_groups` against the grouping it replaced (#27953): the same groups in the same order, the
    // same closing joints in each in the same order, and the same sets, on random loops and random
    // assemblies; and the work it saves, counted.

    thread_local! {
        /// Values `group_loops` looked up, and closing joints and set elements it gathered into groups.
        pub(super) static PROBES: Cell<usize> = const { Cell::new(0) };
        pub(super) static COPIES: Cell<usize> = const { Cell::new(0) };
        /// Groups the grouping before tested a loop against, and closing joints and set elements it
        /// copied from the groups a loop joined.
        static TESTS_BEFORE: Cell<usize> = const { Cell::new(0) };
        static COPIES_BEFORE: Cell<usize> = const { Cell::new(0) };
    }

    type Loop = (u64, BTreeSet<u64>, BTreeSet<(u64, usize)>);

    /// `loop_groups` before #27953, as it was but for its counters: each loop tested against every
    /// group so far, and the groups it joins copied into it.
    fn loop_groups_before(tree: &Tree, closing: &[u64], asm: &Assembly, linked: &BTreeSet<(u64, usize)>) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for id in closing {
            let Some((mut around, mut touches)) = one_loop(tree, *id, asm, linked) else { continue };
            let mut members = vec![*id];
            groups.retain(|(c, a, t)| {
                TESTS_BEFORE.with(|n| n.set(n.get() + 1));
                if t.is_disjoint(&touches) {
                    return true;
                }
                COPIES_BEFORE.with(|n| n.set(n.get() + c.len() + a.len() + t.len()));
                members.extend(c.iter().copied());
                around.extend(a.iter().copied());
                touches.extend(t.iter().copied());
                false
            });
            groups.push((members, around, touches));
        }
        groups
    }

    /// The same grouping over loops already made (`one_loop` reads nothing the grouping changes).
    fn group_loops_before(loops: Vec<Loop>) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for (id, mut around, mut touches) in loops {
            let mut members = vec![id];
            groups.retain(|(c, a, t)| {
                if t.is_disjoint(&touches) {
                    return true;
                }
                members.extend(c.iter().copied());
                around.extend(a.iter().copied());
                touches.extend(t.iter().copied());
                false
            });
            groups.push((members, around, touches));
        }
        groups
    }

    /// SplitMix64, seeded: the same numbers on every run.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        /// 0 to `n` - 1 (0 for 0).
        fn below(&mut self, n: u64) -> u64 {
            if n == 0 { 0 } else { self.next() % n }
        }
    }

    /// `n` loops over `universe` joints: closing joints that repeat, and up to 4 values each (none for
    /// some), the fewer joints the more they share.
    fn random_loops(rng: &mut Rng, n: usize, universe: u64) -> Vec<Loop> {
        let mut loops = Vec::new();
        for _ in 0..n {
            let id = rng.below(n as u64 / 2 + 1);
            let mut around = BTreeSet::new();
            for _ in 0..rng.below(4) {
                around.insert(rng.below(universe));
            }
            let mut touches = BTreeSet::new();
            for _ in 0..rng.below(5) {
                touches.insert((rng.below(universe), rng.below(3) as usize));
            }
            loops.push((id, around, touches));
        }
        loops
    }

    /// Loops of closing joint `id` touching joint values `touches` (joint `id` + 100 around each).
    fn loops_of(spec: &[(u64, &[(u64, usize)])]) -> Vec<Loop> {
        spec.iter().map(|(id, touches)| (*id, BTreeSet::from([*id + 100]), touches.iter().copied().collect())).collect()
    }

    type Rig = (Assembly, BTreeMap<u64, (u64, u64, bool)>, Vec<u64>, Vec<u64>);

    /// The tree the solver would place `built`'s occurrences along (no joint frames: grouping reads
    /// only the joints and the tree's paths).
    fn tree_of(built: &Rig) -> Tree<'_> {
        let (asm, parent, order, _) = built;
        Tree {
            joints: asm.joints.iter().map(|j| (j.id, j)).collect(),
            frames: Arc::default(),
            fixed: Arc::new(BTreeMap::from([(0, IDENTITY)])),
            parent: Arc::new(parent.clone()),
            order: Arc::new(order.clone()),
            stored: Values::new(),
        }
    }

    /// Revolute joints: joint `k` (from 1) places occurrence `k` from occurrence `from[k - 1]`, and
    /// closing joints after them join the occurrence pairs `between`. No motion links.
    fn revolutes(from: &[u64], between: &[(u64, u64)]) -> Rig {
        let placed = from.len() as u64;
        let mut asm = chain(placed + between.len() as u64, 0.0);
        asm.links.clear();
        let mut parent = BTreeMap::new();
        for (j, &f) in asm.joints.iter_mut().zip(from) {
            parent.insert(j.id, (f, j.id, true));
            (j.a.occurrence, j.b.occurrence) = (f, j.id);
        }
        for (j, &(a, b)) in asm.joints.iter_mut().skip(from.len()).zip(between) {
            (j.a.occurrence, j.b.occurrence) = (a, b);
        }
        (asm, parent, (1..=placed).collect(), (placed + 1..=placed + between.len() as u64).collect())
    }

    /// Two hinges 40 mm apart on Z. The second pin points down and its x
    /// references are opposite, so its angle is 180° minus the first's, modulo
    /// a turn. Both values were saved at zero, half a turn from closure.
    #[test]
    fn opposite_revolutes_follow_the_same_pin() {
        let mut doc = Document::default();
        let part = doc.add_component_unplaced(Some("Arm"), 0).unwrap();
        let arm = doc.add_occurrence(part, 0, IDENTITY).unwrap();
        doc.assembly = revolutes(&[0], &[(0, arm)]).0;
        let side = |occ, origin, z, x| JointOrigin::new(occ, Snap::Frame { origin, z, x: Some(x) });
        let pin = Vec3::Z * 40.0;
        let joints = &mut doc.assembly.joints;
        joints[0].a = side(0, Vec3::ZERO, Vec3::Z, Vec3::X);
        joints[0].b = side(arm, Vec3::ZERO, Vec3::Z, Vec3::X);
        joints[1].a = side(0, pin, -Vec3::Z, Vec3::X);
        joints[1].b = side(arm, pin, -Vec3::Z, -Vec3::X);
        joints[0].flip = true;
        joints[1].flip = true;

        let st = ModelState::default();
        let initial = solve(&doc, &st);
        assert!(initial.conflicts.is_empty(), "{:?}", initial.conflicts);
        assert_eq!(initial.dof[&arm], 1);
        assert!(close(&initial.world[&arm], &IDENTITY));

        // Drag a point 20 mm from the pin through 30°, then drive to the same
        // pose from the saved values. The second hinge must follow both.
        let ask = Reach {
            occurrence: arm,
            point: Vec3::X * 20.0,
            to: Vec3::new(10.0 * 3f64.sqrt(), 10.0, 0.0),
            axis: None,
            joints: None,
            path: vec![],
            scope: ReachScope::Chain,
        };
        let turn = 30f64.to_radians();
        let dragged = reach(&doc, &st, &ask).unwrap();
        assert!(close(&rot_z(dragged.values[&1][0]), &rot_z(turn)));
        doc.assembly.joints[0].values[0] = turn;
        let held = Held::from([((1, 0), 0.0)]);
        let driven = solve_holding(&doc, &st, &held);
        assert!(driven.conflicts.is_empty(), "{:?}", driven.conflicts);
        assert!(close(&driven.world[&arm], &rot_z(turn)));
        for values in [&dragged.values, &driven.values] {
            assert!(close(&rot_z(values[&2][0]), &rot_z(150f64.to_radians())));
        }
        // A second held angle cannot be changed to close the loop.
        let locked = solve_holding(&doc, &st, &Held::from([((1, 0), 0.0), ((2, 0), 0.0)]));
        assert!(!locked.conflicts.is_empty() && locked.values.is_empty());

        // A closed pair already a turn further on stays on that turn.
        let mut moved = doc.clone();
        moved.assembly.joints[0].values[0] = 45f64.to_radians();
        moved.assembly.joints[1].values[0] = 510f64.to_radians();
        let next = solve_holding(&moved, &st, &Held::from([((1, 0), turn)]));
        assert!(next.conflicts.is_empty() && (next.values[&2][0] - 495f64.to_radians()).abs() < 1e-9);

        // Only the negative half turn is allowed. The pin can follow a
        // negative drive to −150°, but the positive drive hits its stop.
        doc.assembly.joints[1].limits[0] = Some((-std::f64::consts::PI, 0.0));
        assert!(!solve_holding(&doc, &st, &held).conflicts.is_empty());
        doc.assembly.joints[0].values[0] = -turn;
        let back = solve_holding(&doc, &st, &held);
        assert!(back.conflicts.is_empty(), "{:?}", back.conflicts);
        assert!((back.values[&2][0] + 150f64.to_radians()).abs() < 1e-9);

        // No turn can take up a gap along the pin.
        doc.assembly.joints[1].limits[0] = None;
        doc.assembly.joints[1].offset = 1.0;
        assert!(!solve_holding(&doc, &st, &held).conflicts.is_empty());
        assert!(reach(&doc, &st, &ask).is_err());
    }

    /// A frame of `n` profiles: each placed from the base and held to it by a joint of its own, so
    /// every loop is a group of its own.
    fn profile_frame(n: u64) -> Rig {
        revolutes(&vec![0; n as usize], &(1..=n).map(|k| (k, 0)).collect::<Vec<_>>())
    }

    /// A chain of hinged parts, each part also joined to the one two along it: each loop shares a
    /// hinge with the next, so they all make one group, joined one loop at a time.
    fn ring(n: u64) -> Rig {
        revolutes(&(0..n + 2).collect::<Vec<_>>(), &(1..=n).map(|k| (k, k + 2)).collect::<Vec<_>>())
    }

    /// `placed` occurrences, each placed from an earlier one (or the fixed base, 0) by a joint of a
    /// random kind (rigid ones have no values), `closing` more joints between random occurrences
    /// (some between an occurrence and itself, some to one that isn't placed), `links` random motion
    /// links (some from or to values a joint doesn't have, or joints that don't exist), and the
    /// closing joints in a random order, some twice, with one that doesn't exist.
    fn random_assembly(rng: &mut Rng, placed: u64, closing: u64, links: usize) -> Rig {
        const KINDS: [JointKind; 7] = [
            JointKind::Rigid,
            JointKind::Revolute,
            JointKind::Slider,
            JointKind::Cylindrical,
            JointKind::Planar,
            JointKind::Ball,
            JointKind::Revolute,
        ];
        let mut asm = chain(placed + closing, 0.0);
        let template = asm.links.first().cloned();
        let mut parent = BTreeMap::new();
        for j in asm.joints.iter_mut() {
            j.kind = KINDS[rng.below(KINDS.len() as u64) as usize];
            if j.id <= placed {
                let from = rng.below(j.id);
                parent.insert(j.id, (from, j.id, rng.below(2) == 0));
                (j.a.occurrence, j.b.occurrence) = (from, j.id);
            } else {
                (j.a.occurrence, j.b.occurrence) = (rng.below(placed + 2), rng.below(placed + 2));
            }
        }
        asm.links.clear();
        if let Some(t) = template {
            let joints = placed + closing + 2;
            for _ in 0..links {
                let (a, ia, b, ib) = (rng.below(joints), rng.below(4) as usize, rng.below(joints), rng.below(4) as usize);
                asm.links.push(MotionLink { a, ia, b, ib, ..t.clone() });
            }
        }
        let mut ids: Vec<u64> = (placed + 1..=placed + closing).collect();
        for _ in 0..closing / 8 {
            ids.push(placed + 1 + rng.below(closing.max(1)));
        }
        ids.push(placed + closing + 50);
        for k in (1..ids.len()).rev() {
            ids.swap(k, rng.below(k as u64 + 1) as usize);
        }
        (asm, parent, (1..=placed).collect(), ids)
    }

    /// The grouping of `built`'s loops before and after, checked to be the same: the work before
    /// (groups tested, values copied) and after (values looked up, values gathered).
    fn work(built: &Rig) -> ((usize, usize), (usize, usize)) {
        let tree = tree_of(built);
        let (asm, _, _, closing) = built;
        let linked = set_values(asm);
        for counter in [&TESTS_BEFORE, &COPIES_BEFORE, &PROBES, &COPIES] {
            counter.with(|n| n.set(0));
        }
        let before = loop_groups_before(&tree, closing, asm, &linked);
        let after = loop_groups(&tree, closing, asm, &linked);
        assert_eq!(after, before);
        let count = |c: &'static std::thread::LocalKey<Cell<usize>>| c.with(Cell::get);
        ((count(&TESTS_BEFORE), count(&COPIES_BEFORE)), (count(&PROBES), count(&COPIES)))
    }

    /// Random loops, few to many and sharing few to many values, group as before: same groups in the
    /// same order, same closing joints in each in the same order, same sets.
    #[test]
    fn random_loops_group_as_before() {
        let mut rng = Rng(27953);
        for trial in 0..600 {
            let n = rng.below(if trial % 20 == 0 { 400 } else { 40 }) as usize;
            let universe = 1 + rng.below(3 * n as u64 + 1);
            let loops = random_loops(&mut rng, n, universe);
            assert_eq!(group_loops(loops.clone()), group_loops_before(loops), "trial {trial}");
        }
    }

    /// A loop that joins several groups lists its own closing joint, then theirs, oldest group first
    /// and each as it was; the groups come in the order of their newest loop. Loops with no values
    /// join nothing; a closing joint twice is two loops; one value shared by all makes one group,
    /// newest loop first. No loops, no groups.
    #[test]
    fn groups_keep_their_order_at_the_edges() {
        let (a, b, c, z) = ((1, 0), (2, 0), (3, 1), (9, 2));
        let spec: [(u64, &[(u64, usize)]); 7] = [(10, &[a]), (11, &[b]), (12, &[c]), (13, &[c, a]), (14, &[b, a]), (15, &[]), (10, &[z])];
        let loops = loops_of(&spec);
        let groups = group_loops(loops.clone());
        let members: Vec<Vec<u64>> = groups.iter().map(|g| g.0.clone()).collect();
        assert_eq!(members, [vec![14, 11, 13, 10, 12], vec![15], vec![10]]);
        assert_eq!(groups[0].1, BTreeSet::from([110, 111, 112, 113, 114]));
        assert_eq!(groups[0].2, BTreeSet::from([a, b, c]));
        assert_eq!(groups, group_loops_before(loops));

        let one = [a];
        let shared: Vec<(u64, &[(u64, usize)])> = (0..5).map(|id| (id, &one[..])).collect();
        let groups = group_loops(loops_of(&shared));
        assert_eq!(groups.iter().map(|g| g.0.clone()).collect::<Vec<_>>(), [vec![4, 3, 2, 1, 0]]);
        assert_eq!(groups, group_loops_before(loops_of(&shared)));

        let alone: Vec<(u64, &[(u64, usize)])> = (0..5).map(|id| (id, &[][..])).collect();
        assert_eq!(group_loops(loops_of(&alone)), group_loops_before(loops_of(&alone)));
        assert_eq!(group_loops(loops_of(&alone)).len(), 5);
        assert!(group_loops(Vec::new()).is_empty());

        // The callers drop groups of more than `MAX_LOOPS` loops: a group at the cap and one just over
        // it are the same size as before.
        for n in [MAX_LOOPS, MAX_LOOPS + 1] {
            let built = ring(n as u64);
            let tree = tree_of(&built);
            let linked = set_values(&built.0);
            let groups = loop_groups(&tree, &built.3, &built.0, &linked);
            assert_eq!(groups.iter().map(|g| g.0.len()).collect::<Vec<_>>(), [n]);
            assert_eq!(groups, loop_groups_before(&tree, &built.3, &built.0, &linked));
        }
    }

    /// Random assemblies group their loops as before: joints of every kind (rigid ones touch no
    /// value), loops through motion links (some broken), closing joints repeated, missing, between an
    /// occurrence and itself or to one that isn't placed.
    #[test]
    fn random_assemblies_group_as_before() {
        let mut rng = Rng(0x2795_3000);
        for trial in 0..120 {
            let placed = 1 + rng.below(if trial % 10 == 0 { 200 } else { 25 });
            let closing = 1 + rng.below(placed * 2);
            let links = rng.below(placed + 1) as usize;
            work(&random_assembly(&mut rng, placed, closing, links));
        }
        work(&profile_frame(1));
        work(&ring(1));
    }

    /// Grouping a frame of independent profiles no longer tests each loop against every group so far,
    /// and grouping a chain of loops no longer copies the growing group into each new loop.
    #[test]
    fn grouping_work_drops() {
        for (name, built) in [("frame", profile_frame(600)), ("ring", ring(300))] {
            let ((tests, copies), (probes, gathered)) = work(&built);
            let (before, after) = (tests + copies, probes + gathered);
            assert!(before >= 20 * after, "{name}: {before} before, {after} after");
        }
    }

    /// The grouping's work before and after on large inputs (counts, not times):
    /// `cargo test -p solidcraft-doc --lib loop_groups_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn loop_groups_bench() {
        let mut rng = Rng(27953);
        let scenarios = [
            ("frame of 2000 profiles", profile_frame(2000)),
            ("chain of 1000 loops", ring(1000)),
            ("random, 3000 loops", random_assembly(&mut rng, 3000, 3000, 750)),
        ];
        println!("Work: groups tested + values copied (before), values looked up + values gathered (after).");
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---:|---:|---:|");
        for (name, built) in &scenarios {
            let ((tests, copies), (probes, gathered)) = work(built);
            let (before, after) = (tests + copies, probes + gathered);
            println!("| {name} | {before} ({tests} + {copies}) | {after} ({probes} + {gathered}) | {:.1}x |", before as f64 / after.max(1) as f64);
        }
    }

    #[test]
    fn keep_in_place_gap_prints_enough_decimals_to_exceed_limit() {
        let ang = keep_in_place_gap(0.0, 1.001e-6);
        assert!(ang.contains("1.001e-6 rad") && ang.contains("over the 1e-6 rad limit"), "{ang}");
        let lin = keep_in_place_gap(1.001e-4, 0.0);
        assert!(lin.contains("1.001e-4 mm") && lin.contains("over the 1e-4 mm limit"), "{lin}");
        let five = keep_in_place_gap(0.0, 5e-6);
        assert!(five.contains("5.00e-6 rad") && five.contains("over the 1e-6 rad limit"), "{five}");
    }

    /// A planar linkage: a crank (1), a coupler (2) and a rocker (3) pinned to a base and to each
    /// other by four revolute joints, one of which closes the loop. The base is the design itself
    /// (`base` 0) or a grounded part (`base` 4), placed off the origin.
    fn linkage(base: u64) -> Document {
        let pin =
            |occurrence, x: f64| JointOrigin::new(occurrence, Snap::Point { point: Vec3::new(x, 0.0, 0.0), z: None, x: None, slot_faces: None });
        let mut asm = chain(4, 0.5);
        asm.links.clear();
        let ends = [(pin(base, 0.0), pin(1, 0.0)), (pin(1, 30.0), pin(2, 0.0)), (pin(2, 70.0), pin(3, 60.0)), (pin(base, 80.0), pin(3, 0.0))];
        for ((j, (a, b)), value) in asm.joints.iter_mut().zip(ends).zip([0.5, -1.0, 1.2, 0.0]) {
            (j.a, j.b, j.values, j.limits) = (a, b, vec![value], vec![None]);
        }
        let occurrence = |id: u64, grounded: bool, transform: Mat| crate::Occurrence {
            id,
            component: id,
            parent: 0,
            name: format!("O{id}"),
            transform,
            base_transform: None,
            grounded,
            bom_type: None,
            expressed_moves: Vec::new(),
        };
        let mut occurrences: Vec<crate::Occurrence> = (1..=3).map(|id| occurrence(id, false, IDENTITY)).collect();
        if base != 0 {
            occurrences.push(occurrence(base, true, mat_mul(&shift(5.0, -3.0, 2.0), &rot_x(0.2))));
        }
        let mut doc = Document { assembly: asm, occurrences, ..Document::default() };
        // Closed where it starts.
        let sol = solve(&doc, &ModelState::default());
        assert!(sol.conflicts.is_empty() && sol.errors.is_empty(), "{:?} {:?}", sol.conflicts, sol.errors);
        doc.apply_joint_solution(&sol);
        doc
    }

    /// Two solves the same, to the last bit.
    fn same_solve(a: &Solution, b: &Solution, what: &str) {
        let bits =
            |m: &BTreeMap<u64, Mat>| m.iter().map(|(k, m)| (*k, m.iter().flatten().map(|v| v.to_bits()).collect::<Vec<_>>())).collect::<Vec<_>>();
        let value_bits = |m: &Values| m.iter().map(|(k, q)| (*k, q.iter().map(|v| v.to_bits()).collect::<Vec<_>>())).collect::<Vec<_>>();
        assert_eq!(bits(&a.world), bits(&b.world), "{what}: placements");
        assert_eq!(value_bits(&a.values), value_bits(&b.values), "{what}: values");
        assert_eq!((&a.conflicts, &a.errors, &a.fixed, &a.ungrounded), (&b.conflicts, &b.errors, &b.fixed, &b.ungrounded), "{what}");
        assert_eq!((&a.dof, &a.pair_dof, a.loop_work_ran_out), (&b.dof, &b.pair_dof, b.loop_work_ran_out), "{what}");
        assert_eq!(format!("{:?}", (&a.placed, &a.conflict_details)), format!("{:?}", (&b.placed, &b.conflict_details)), "{what}");
    }

    /// Two reaches the same, to the last bit.
    fn same_reach(a: &std::result::Result<Reached, String>, b: &std::result::Result<Reached, String>, what: &str) {
        let bits = |r: &std::result::Result<Reached, String>| {
            r.as_ref()
                .map(|x| {
                    (
                        x.values.iter().map(|(id, q)| (*id, q.iter().map(|v| v.to_bits()).collect::<Vec<_>>())).collect::<Vec<_>>(),
                        x.limits.clone(),
                        x.stopped_by_loop,
                        x.work,
                    )
                })
                .map_err(Clone::clone)
        };
        assert_eq!(bits(a), bits(b), "{what}");
    }

    /// The solves and reaches of a step on a linkage, laid out once and shared, give what each
    /// gives laid out on its own, to the last bit: the crank driven on and the design moved to
    /// each solve (only values and placements change), with every analysis, a reach of the coupler
    /// at full and at a frame's effort, and a drive's positions on the layout. Laid out once.
    #[test]
    fn a_shared_layout_solves_a_linkage_as_laying_it_out_again_does() {
        for base in [0, 4] {
            let st = ModelState::default();
            let mut layout = SharedLayout::new(&st);
            let mut doc = linkage(base);
            let mut uses = 0;
            for (k, crank) in [0.6, 0.8, 1.1, 1.5].into_iter().enumerate() {
                let what = format!("base {base}, crank {crank}");
                let from = doc.assembly.joints[0].values[0];
                doc.assembly.joints[0].values = vec![crank];
                let held = Held::from([((1, 0), from)]);
                for analysis in [Analysis::Placement, Analysis::DegreesOfFreedom, Analysis::PairFreedom] {
                    let shared = solve_holding_on(&doc, &st, &held, analysis, &mut layout);
                    same_solve(&shared, &solve_holding_with_analysis(&doc, &st, &held, analysis), &format!("{what}, {analysis:?}"));
                    uses += 1;
                }
                let r = Reach {
                    occurrence: 2,
                    point: Vec3::new(35.0, 0.0, 0.0),
                    to: Vec3::new(20.0 + 5.0 * k as f64, 40.0, 0.0),
                    axis: None,
                    joints: None,
                    path: Vec::new(),
                    scope: ReachScope::Chain,
                };
                same_reach(&reach_on(&doc, &st, &r, &mut layout), &reach(&doc, &st, &r), &format!("{what}, reach"));
                let (mut carry, mut own) = (FrameCarry::default(), FrameCarry::default());
                same_reach(&reach_frame_on(&doc, &st, &r, &mut carry, &mut layout), &reach_frame(&doc, &st, &r, &mut own), &format!("{what}, frame"));
                assert_eq!(carry, own, "{what}: the damping carried on");
                uses += 2;
                let held_contents = doc.rigid_group_joints();
                let stored = [(1, vec![crank + 0.05])];
                let mut prepared = Prepared::new_on(&doc, &st, &held_contents, Some(&mut layout)).expect("a linkage is laid out once");
                let mut fresh = Prepared::new(&doc, &st, &held_contents).unwrap();
                same_solve(&prepared.solve_stored(&stored, &held).unwrap(), &fresh.solve_stored(&stored, &held).unwrap(), &format!("{what}, drive"));
                uses += 1;
                // The step moves the design to its solve: values and placements change, nothing else.
                let moved = solve_holding_on(&doc, &st, &held, Analysis::Placement, &mut layout);
                uses += 1;
                assert!(moved.conflicts.is_empty(), "{what}: {:?}", moved.conflicts);
                assert!(doc.apply_joint_solution(&moved), "{what}: the linkage moves");
            }
            assert_eq!(layout.counts(), (1, uses - 1), "base {base}: laid out once, served to every other use");
        }
    }

    /// A layout is laid out again, not served, once anything it was laid out from changes between
    /// two solves: a joint suppressed, an origin moved, the grounded base moved, a parameter
    /// changed, another model state; each solve is then the one a fresh layout gives, and differs
    /// from the one before the change. Values alone changing is served.
    #[test]
    fn a_shared_layout_is_laid_out_again_when_its_design_changes() {
        type Change = fn(&mut Document);
        let changes: [(&str, Change); 5] = [
            ("values", |doc| doc.assembly.joints[0].values = vec![0.7]),
            ("a joint suppressed", |doc| doc.assembly.joints[2].suppressed = true),
            ("an origin moved", |doc| {
                doc.assembly.joints[1].a.snap = Snap::Point { point: Vec3::new(33.0, 0.0, 0.0), z: None, x: None, slot_faces: None }
            }),
            ("the base moved", |doc| doc.occurrences[3].transform = mat_mul(&shift(9.0, 1.0, 2.0), &rot_x(0.2))),
            ("a parameter", |doc| {
                doc.params.push(crate::Param { name: "w".into(), expr: "2".into(), unit: String::new(), comment: String::new(), model: false })
            }),
        ];
        for (what, change) in changes {
            let st = ModelState::default();
            let mut layout = SharedLayout::new(&st);
            let mut doc = linkage(4);
            let (held, analysis) = (Held::new(), Analysis::DegreesOfFreedom);
            let before = solve_holding_on(&doc, &st, &held, analysis, &mut layout);
            change(&mut doc);
            let after = solve_holding_on(&doc, &st, &held, analysis, &mut layout);
            same_solve(&after, &solve_holding_with_analysis(&doc, &st, &held, analysis), what);
            let served = what == "values";
            assert_eq!(layout.counts(), if served { (1, 1) } else { (2, 0) }, "{what}");
            // (A parameter no joint reads changes nothing it solves.)
            if what != "a parameter" {
                let solved = |sol: &Solution| format!("{:?}", (&sol.world, &sol.errors, &sol.dof));
                assert_ne!(solved(&before), solved(&after), "{what}: the solve changes");
            }
        }
        // Another model state: laid out again for it.
        let (st, other) = (ModelState::default(), ModelState::default());
        let doc = linkage(0);
        let mut layout = SharedLayout::new(&st);
        solve_holding_on(&doc, &st, &Held::new(), Analysis::Placement, &mut layout);
        let sol = solve_holding_on(&doc, &other, &Held::new(), Analysis::Placement, &mut layout);
        same_solve(&sol, &solve_holding_with_analysis(&doc, &other, &Held::new(), Analysis::Placement), "another model state");
        assert_eq!(layout.counts(), (2, 0), "another model state");
    }

    /// A joint whose origin on the base reads where another part stands (that part's own axis or
    /// plane, named in any way an origin can name it) is laid out again once the joint of that part
    /// moves it, and each solve is the one a fresh layout gives, to the last bit. An origin that
    /// reads only the design's parameters or its model is served, wherever the parts stand.
    #[test]
    fn a_layout_is_laid_out_again_where_an_origin_reads_a_part_that_moved() {
        let datum = |item| DatumRef { path: vec![1], item };
        let geo = |geo| Snap::Axis { axis: Box::new(AxisRef::geo(geo)), pick: None, x: None };
        let on_plane = |plane| Snap::Plane { plane: Box::new(plane), pick: None, x: None };
        let datum_plane = || PlaneRef::Datum { datum: datum(DatumItem::XZ) };
        // The construction plane every design below has, on the base: the part's own XZ plane.
        let construction = 1;
        let built = PlaneRef::Construction { feature: crate::FeatureId(construction), placement: None };
        let mut evaluated = ModelState::default();
        let geom = ConstructGeom::Plane(Plane::XZ);
        evaluated.construct.push(crate::construct::Construct { feature: construction, name: "Plane".into(), geom, bodies: Vec::new() });
        let cases = [
            ("the part's axis", Snap::Axis { axis: Box::new(AxisRef::datum(datum(DatumItem::X))), pick: None, x: None }, false, true),
            ("the part's axis as geometry", geo(GeoRef::Datum { datum: datum(DatumItem::X) }), false, true),
            ("the part's plane", on_plane(datum_plane()), false, true),
            ("a plane off the part's", on_plane(PlaneRef::Offset { base: Box::new(datum_plane()), distance: "2".into() }), false, true),
            ("a construction plane not evaluated", on_plane(built.clone()), false, true),
            ("a construction plane evaluated", on_plane(built), true, false),
            ("a world axis", geo(GeoRef::World { axis: "X".into() }), false, false),
            ("the base's own axis", Snap::Axis { axis: Box::new(AxisRef::origin("X")), pick: None, x: None }, false, false),
        ];
        for (what, snap, with_plane, reads) in cases {
            let st = if with_plane { evaluated.clone() } else { ModelState::default() };
            let mut doc = linkage(4);
            // No loop: the crank and the coupler on it, and the rocker on the base alone.
            doc.assembly.joints.remove(2);
            let feature = doc.add_feature_in(FeatureKind::ConstructionPlane { plane: datum_plane() }, Some("Plane"), 4).unwrap();
            assert_eq!(feature, construction, "{what}");
            doc.assembly.joints[2].a.snap = snap;
            let mut layout = SharedLayout::new(&st);
            let mut placed = Vec::new();
            for crank in [0.6, 0.9, 1.3] {
                doc.assembly.joints[0].values = vec![crank];
                // Twice: the first solve moves the crank, the second finds it moved.
                for _ in 0..2 {
                    let shared = solve_holding_on(&doc, &st, &Held::new(), Analysis::Placement, &mut layout);
                    assert!(shared.errors.is_empty(), "{what}: {:?}", shared.errors);
                    let fresh = solve_holding_with_analysis(&doc, &st, &Held::new(), Analysis::Placement);
                    same_solve(&shared, &fresh, &format!("{what}, crank {crank}"));
                    doc.apply_joint_solution(&shared);
                }
                placed.push(format!("{:?}", doc.occurrences[2].transform));
            }
            assert_eq!(placed[0] != placed[2], reads, "{what}: the rocker follows the crank");
            assert_eq!(layout.counts(), if reads { (6, 0) } else { (1, 5) }, "{what}");
        }
    }

    /// A joint's face is on a body that a Combine used up, in a design with nothing grounded: the
    /// joint finds it on the result while the result's part stands where the part the solve keeps
    /// does. Once another joint moved the result's part, the design is laid out again, and each
    /// solve is the one a fresh layout gives: that joint no longer finds its face.
    #[test]
    fn a_layout_is_laid_out_again_where_the_part_a_used_up_face_went_to_moved() {
        let mut doc = Document::default();
        let [kept, other, result] = ["Kept", "Other", "Result"].map(|name| doc.add_component(Some(name), 0).unwrap());
        for o in &mut doc.occurrences {
            o.grounded = false;
        }
        for (name, x, component) in [("Tool", 0.0, kept), ("Target", 10.0, result)] {
            let corner = crate::point_expr(Vec3::new(x, 0.0, 0.0));
            let [length, width, height] = ["10"; 3].map(Into::into);
            let kind = FeatureKind::Box { corner, length, width, height, operation: crate::Operation::NewBody, centred: false, turn: None };
            let id = doc.add_feature_in(kind, None, component).unwrap();
            doc.feature_mut(id).unwrap().body_names = vec![name.into()];
        }
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let pick = Vec3::new(0.0, 5.0, 5.0);
        let face = face_name_at(&doc, &model.state(), kept, pick, false);
        assert!(face.is_some(), "the tool's face has a name");
        let join = FeatureKind::Combine {
            target: "Target".into(),
            tools: vec!["Tool".into()],
            tool_features: Vec::new(),
            operation: crate::Operation::Join,
            keep_tools: false,
            offset: None,
            offset_edges: crate::OffsetEdges::Sharp,
            offset_faces: Vec::new(),
            offset_radius: None,
            placement: Vec::new(),
        };
        doc.add_feature_in(join, None, result).unwrap();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let st = model.state();
        assert!(st.body("Tool").is_none(), "the tool is used up");

        let [kept, other, result] = [kept, other, result].map(|c| doc.occurrences.iter().find(|o| o.component == c).unwrap().id);
        let at = |occurrence, x: f64| JointOrigin::new(occurrence, Snap::Point { point: Vec3::new(x, 0.0, 0.0), z: None, x: None, slot_faces: None });
        let mut asm = chain(2, 0.5);
        asm.links.clear();
        let ends = [
            (JointOrigin::new(kept, Snap::FaceCenter { pick, face, x: None, mesh_centre: false }), at(other, 0.0)),
            (at(kept, 0.0), at(result, 0.0)),
        ];
        for (j, (a, b)) in asm.joints.iter_mut().zip(ends) {
            // Flipped: at 0 the result's part stands where it was made.
            (j.a, j.b, j.values, j.limits, j.flip) = (a, b, vec![0.0], vec![None], true);
        }
        doc.assembly = asm;
        let mut layout = SharedLayout::new(&st);
        let mut errors = Vec::new();
        for turn in [0.0, 0.4] {
            doc.assembly.joints[1].values = vec![turn];
            // Twice: the first solve moves the result's part, the second finds it moved.
            for k in 0..2 {
                let shared = solve_holding_on(&doc, &st, &Held::new(), Analysis::Placement, &mut layout);
                let fresh = solve_holding_with_analysis(&doc, &st, &Held::new(), Analysis::Placement);
                same_solve(&shared, &fresh, &format!("turned {turn}, solve {k}"));
                errors.push(shared.errors.len());
                doc.apply_joint_solution(&shared);
            }
        }
        assert_eq!(errors, [0, 0, 0, 1], "the face is found until the result's part has moved");
        // The first solve moves the other part onto the face, the third turns the result's part.
        assert_eq!(layout.counts(), (3, 1), "laid out again once a part moved, served where none did");
    }

    /// `Goal` has the post, whose face at x 0 the joint of `Cap` names on another part. Joint 1 turns `Arm`
    /// on the design. Joint 2 joins `Cap` to that face on `Arm` where `Goal` is grounded, 30 mm away; else
    /// joint 1 turns `Goal` in place of `Arm` and joint 2 has the face on the design itself. Gives the
    /// occurrence of `Cap`.
    fn on_a_post_in_another_part(goal_grounded: bool) -> (Document, Arc<ModelState>, u64) {
        let mut doc = Document::default();
        let [goal, arm, cap] = ["Goal", "Arm", "Cap"].map(|name| doc.add_component(Some(name), 0).unwrap());
        for o in &mut doc.occurrences {
            o.grounded = goal_grounded && o.component == goal;
            if o.component == goal {
                o.transform = shift(30.0, 0.0, 0.0);
            }
        }
        let [length, width, height] = ["10"; 3].map(Into::into);
        let corner = crate::point_expr(Vec3::ZERO);
        let kind = FeatureKind::Box { corner, length, width, height, operation: crate::Operation::NewBody, centred: false, turn: None };
        doc.add_feature_in(kind, None, goal).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let pick = Vec3::new(0.0, 5.0, 5.0);
        let face = face_name_at(&doc, &st, goal, pick, false);
        assert!(face.is_some(), "the post's face has a name");

        let [goal, arm, cap] = [goal, arm, cap].map(|c| doc.occurrences.iter().find(|o| o.component == c).unwrap().id);
        let at = |occurrence, x: f64| JointOrigin::new(occurrence, Snap::Point { point: Vec3::new(x, 0.0, 0.0), z: None, x: None, slot_faces: None });
        let (turned, side) = if goal_grounded { (arm, arm) } else { (goal, 0) };
        let ends =
            [(at(0, 0.0), at(turned, 0.0)), (JointOrigin::new(side, Snap::FaceCenter { pick, face, x: None, mesh_centre: false }), at(cap, 0.0))];
        let mut asm = chain(2, 0.5);
        asm.links.clear();
        for (j, (a, b)) in asm.joints.iter_mut().zip(ends) {
            // Flipped: at 0 the part turned stands where it was made.
            (j.a, j.b, j.values, j.limits, j.flip) = (a, b, vec![0.0], vec![None], true);
        }
        doc.assembly = asm;
        (doc, st, cap)
    }

    /// A joint's face is on a body in another component, which is grounded: the origin is where the design
    /// has that body from the joint's own part. Once another joint moved that part, the design is laid out
    /// again, and each solve is the one a fresh layout gives, whether the origin was looked for or kept from
    /// an earlier solve when the layout was made.
    #[test]
    fn a_layout_is_laid_out_again_where_a_face_on_another_part_is_seen_from_elsewhere() {
        for kept_before in [false, true] {
            let (mut doc, st, cap) = on_a_post_in_another_part(true);
            let mut layout = SharedLayout::new(&st);
            let mut caps = Vec::new();
            for turn in [0.0, 0.4] {
                doc.assembly.joints[0].values = vec![turn];
                // Twice: the first solve moves the arm, the second finds it moved.
                for k in 0..2 {
                    let fresh = || solve_holding_with_analysis(&doc, &st, &Held::new(), Analysis::Placement);
                    let before = kept_before.then(fresh);
                    let shared = solve_holding_on(&doc, &st, &Held::new(), Analysis::Placement, &mut layout);
                    assert!(shared.errors.is_empty(), "{:?}", shared.errors);
                    same_solve(&shared, &before.unwrap_or_else(fresh), &format!("kept before {kept_before}, turned {turn}, solve {k}"));
                    caps.push(format!("{:?}", shared.world.get(&cap)));
                    doc.apply_joint_solution(&shared);
                }
            }
            assert_ne!(caps[2], caps[3], "the face is seen from where the arm stands");
            // The first solve moves the cap onto the face, the third turns the arm.
            assert_eq!(layout.counts(), (3, 1), "kept before {kept_before}: laid out again once a part moved, served where none did");
        }
    }

    /// A joint's face is on a body in another component that a joint moves ([`carried`]): the solve takes that
    /// side on the part that carries the body, which is not the layout of the design's own joints. Solves and
    /// reaches given a layout are those without one, and none is laid out through it.
    #[test]
    fn a_joint_on_a_body_that_joints_carry_is_not_served_from_a_layout() {
        let (mut doc, st, cap) = on_a_post_in_another_part(false);
        let mut layout = SharedLayout::new(&st);
        for turn in [0.0, 0.4, 0.9] {
            doc.assembly.joints[0].values = vec![turn];
            for analysis in [Analysis::Placement, Analysis::DegreesOfFreedom, Analysis::PairFreedom] {
                let shared = solve_holding_on(&doc, &st, &Held::new(), analysis, &mut layout);
                same_solve(&shared, &solve_holding_with_analysis(&doc, &st, &Held::new(), analysis), &format!("turned {turn}, {analysis:?}"));
            }
            let (point, to) = (Vec3::new(5.0, 0.0, 0.0), Vec3::new(20.0, 25.0, 5.0));
            let r = Reach { occurrence: cap, point, to, axis: None, joints: None, path: Vec::new(), scope: ReachScope::Chain };
            let found = reach_on(&doc, &st, &r, &mut layout);
            assert!(found.as_ref().is_ok_and(|x| x.values.contains_key(&1)), "the cap goes with the post's part: {found:?}");
            same_reach(&found, &reach(&doc, &st, &r), &format!("turned {turn}, reach"));
            let (mut carry, mut own) = (FrameCarry::default(), FrameCarry::default());
            same_reach(
                &reach_frame_on(&doc, &st, &r, &mut carry, &mut layout),
                &reach_frame(&doc, &st, &r, &mut own),
                &format!("turned {turn}, frame"),
            );
            assert!(Prepared::new_on(&doc, &st, &[], Some(&mut layout)).is_none(), "turned {turn}");
            let moved = solve_holding_on(&doc, &st, &Held::new(), Analysis::Placement, &mut layout);
            doc.apply_joint_solution(&moved);
        }
        assert_eq!(layout.counts(), (0, 0), "nothing laid out through the layout");
    }

    /// A layout carried from each step to the next on one model state serves the next step's
    /// solves and reaches on a linkage as laying it out again does, to the last bit: the crank
    /// driven on and the design moved to its solve at each step. Laid out once for all the steps.
    #[test]
    fn a_carried_layout_solves_a_linkage_as_laying_it_out_again_does() {
        for base in [0, 4] {
            let st = std::sync::Arc::new(ModelState::default());
            let mut doc = linkage(base);
            let (mut carried, mut laid, mut served, mut uses) = (None, 0, 0, 0);
            for (k, crank) in [0.6, 0.8, 1.1, 1.5].into_iter().enumerate() {
                let what = format!("base {base}, crank {crank}");
                let mut layout = SharedLayout::carried(&st, carried.take());
                let from = doc.assembly.joints[0].values[0];
                doc.assembly.joints[0].values = vec![crank];
                let held = Held::from([((1, 0), from)]);
                for analysis in [Analysis::Placement, Analysis::DegreesOfFreedom, Analysis::PairFreedom] {
                    let shared = solve_holding_on(&doc, &st, &held, analysis, &mut layout);
                    same_solve(&shared, &solve_holding_with_analysis(&doc, &st, &held, analysis), &format!("{what}, {analysis:?}"));
                }
                let r = Reach {
                    occurrence: 2,
                    point: Vec3::new(35.0, 0.0, 0.0),
                    to: Vec3::new(20.0 + 5.0 * k as f64, 40.0, 0.0),
                    axis: None,
                    joints: None,
                    path: Vec::new(),
                    scope: ReachScope::Chain,
                };
                same_reach(&reach_on(&doc, &st, &r, &mut layout), &reach(&doc, &st, &r), &format!("{what}, reach"));
                let moved = solve_holding_on(&doc, &st, &held, Analysis::Placement, &mut layout);
                assert!(moved.conflicts.is_empty(), "{what}: {:?}", moved.conflicts);
                assert!(doc.apply_joint_solution(&moved), "{what}: the linkage moves");
                uses += 5;
                let (l, s) = layout.counts();
                (laid, served) = (laid + l, served + s);
                carried = layout.carry();
                assert!(carried.is_some(), "{what}: carried on");
            }
            assert_eq!((laid, served), (1, uses - 1), "base {base}: laid out once, served to every other use");
        }
    }

    /// A layout carried to the next step is laid out again there, not served, where anything it was
    /// laid out from changed in between: a joint suppressed, a joint's type, an origin moved, an
    /// offset, a mate's option, the grounded base moved, another occurrence grounded, a parameter, a
    /// motion link, an occurrence added, or another model state (even an equal one). Each solve is then
    /// the one a fresh layout gives. Values alone changing is served.
    #[test]
    fn a_carried_layout_is_laid_out_again_when_its_design_changes() {
        type Change = fn(&mut Document);
        let changes: [(&str, Change); 11] = [
            ("values", |doc| doc.assembly.joints[0].values = vec![0.7]),
            ("a joint suppressed", |doc| doc.assembly.joints[2].suppressed = true),
            ("a joint's type", |doc| doc.assembly.joints[1].kind = JointKind::Slider),
            ("an origin moved", |doc| {
                doc.assembly.joints[1].a.snap = Snap::Point { point: Vec3::new(33.0, 0.0, 0.0), z: None, x: None, slot_faces: None }
            }),
            ("an offset", |doc| doc.assembly.joints[1].offset = 3.0),
            ("a mate's option", |doc| doc.assembly.joints[1].center_faces = true),
            ("the base moved", |doc| doc.occurrences[3].transform = mat_mul(&shift(9.0, 1.0, 2.0), &rot_x(0.2))),
            ("another occurrence grounded", |doc| doc.occurrences[0].grounded = true),
            ("a parameter", |doc| {
                doc.params.push(crate::Param { name: "w".into(), expr: "2".into(), unit: String::new(), comment: String::new(), model: false })
            }),
            ("a motion link", |doc| {
                let (a, b) = (doc.assembly.joints[0].id, doc.assembly.joints[3].id);
                let link = chain(4, 0.5).links.into_iter().next().map(|l| MotionLink { a, b, ..l });
                doc.assembly.links.extend(link);
            }),
            ("an occurrence added", |doc| {
                let mut o = doc.occurrences[0].clone();
                (o.id, o.component) = (9, 9);
                doc.occurrences.push(o);
            }),
        ];
        for (what, change) in changes {
            let st = std::sync::Arc::new(ModelState::default());
            let mut doc = linkage(4);
            let (held, analysis) = (Held::new(), Analysis::DegreesOfFreedom);
            let mut layout = SharedLayout::carried(&st, None);
            solve_holding_on(&doc, &st, &held, analysis, &mut layout);
            assert_eq!(layout.counts(), (1, 0), "{what}: laid out at the first step");
            let carried = layout.carry();
            assert!(carried.is_some(), "{what}: carried on");
            change(&mut doc);
            let mut layout = SharedLayout::carried(&st, carried);
            let after = solve_holding_on(&doc, &st, &held, analysis, &mut layout);
            same_solve(&after, &solve_holding_with_analysis(&doc, &st, &held, analysis), what);
            assert_eq!(layout.counts(), if what == "values" { (0, 1) } else { (1, 0) }, "{what}");
        }
        // Another model state, even one equal to it: laid out again for it.
        let (st, other) = (std::sync::Arc::new(ModelState::default()), std::sync::Arc::new(ModelState::default()));
        let doc = linkage(0);
        let mut layout = SharedLayout::carried(&st, None);
        solve_holding_on(&doc, &st, &Held::new(), Analysis::Placement, &mut layout);
        let mut layout = SharedLayout::carried(&other, layout.carry());
        let sol = solve_holding_on(&doc, &other, &Held::new(), Analysis::Placement, &mut layout);
        same_solve(&sol, &solve_holding_with_analysis(&doc, &other, &Held::new(), Analysis::Placement), "another model state");
        assert_eq!(layout.counts(), (1, 0), "another model state");
        // A layout made without the state shared is not carried.
        assert!(SharedLayout::new(&st).carry().is_none(), "nothing kept, nothing carried");
    }

    /// The loops' groups a kept layout carries are those each solve on it would work out again, at
    /// the step that lays a linkage out and at each step served from it, with a motion link on
    /// the loop; a layout laid out for one solve only works them out at each solve.
    #[test]
    fn the_loop_groups_kept_with_a_layout_are_those_a_solve_works_out() {
        let st = std::sync::Arc::new(ModelState::default());
        let mut doc = linkage(4);
        let (a, b) = (doc.assembly.joints[0].id, doc.assembly.joints[1].id);
        doc.assembly.links.extend(chain(4, 0.5).links.into_iter().next().map(|l| MotionLink { a, b, ..l }));
        let mut carried = None;
        for (k, crank) in [0.6, 0.8, 1.1].into_iter().enumerate() {
            doc.assembly.joints[0].values = vec![crank];
            let mut layout = SharedLayout::carried(&st, carried.take());
            {
                let (held_contents, vals) = (doc.rigid_group_joints(), joint_values(&doc.assembly));
                let built = layout.built(&doc, &st, &held_contents, &vals, &mut Solution::default());
                let asm = &doc.assembly;
                let again = loop_groups(&built.tree, &built.closing, asm, &set_values(asm));
                assert!(!again.is_empty(), "the linkage closes a loop");
                assert_eq!(built.groups.as_deref(), Some(&again), "crank {crank}");
                assert_eq!(layout.counts(), (usize::from(k == 0), usize::from(k > 0)), "crank {crank}");
                let fresh = build(&doc, asm, &st, &held_contents, &vals, &mut Solution::default(), Start::default());
                assert!(fresh.groups.is_none(), "crank {crank}: worked out at each solve");
            }
            let moved = solve_holding_on(&doc, &st, &Held::new(), Analysis::Placement, &mut layout);
            same_solve(&moved, &solve_holding_with_analysis(&doc, &st, &Held::new(), Analysis::Placement), &format!("crank {crank}"));
            doc.apply_joint_solution(&moved);
            carried = layout.carry();
        }
    }
}
