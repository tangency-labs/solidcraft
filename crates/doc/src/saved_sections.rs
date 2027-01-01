//! Saved Section Analyses: named sets of cutting planes a design keeps, so one can be shown in
//! place of another without filling in the planes again (#20649). The section on show is view
//! state; what is kept here is only what a name stands for.

use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::SketchPlane;

use crate::{Document, Mat, ModelState, construct, joints, map_plane, naming};

/// Longest name a saved section may have (characters).
pub const MAX_SAVED_SECTION_NAME_CHARS: usize = 128;
/// Most sections a design keeps.
pub const MAX_SAVED_SECTIONS: usize = 100;

fn yes() -> bool {
    true
}

/// One cutting plane of a saved section: what lies on the side its normal points to is hidden.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedSectionPlane {
    /// Absent for fixed cuts, including all sections written before Follow reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<Box<SectionAttachment>>,
    /// The plane's id in the section (1 to 6); it decides the hatch angle.
    pub id: u64,
    /// A point on the plane (design coordinates, mm).
    pub origin: Vec3,
    /// The plane's unit normal.
    pub normal: Vec3,
    /// The plane was hidden with its eye: kept, cutting nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// A slice: both sides hidden, keeping a slab this thick (mm) about the plane (none: the
    /// normal side alone is hidden).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slice: Option<f64>,
}

/// A named Section Analysis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedSection {
    /// Document identity. Legacy sections acquire one the next time they are saved.
    // Older readers match these records by name. A numeric "id" would override
    // that anchor even though their typed records have no id to match it.
    #[serde(default, rename = "section_id", alias = "id")]
    pub id: u64,
    pub name: String,
    /// The planes, shown and hidden, by id.
    #[serde(default)]
    pub planes: Vec<SavedSectionPlane>,
    /// Whether the cut faces are hatched.
    #[serde(default = "yes")]
    pub hatch: bool,
}

impl SavedSection {
    /// Whether `name` can name a saved section: 1 to [`MAX_SAVED_SECTION_NAME_CHARS`] characters.
    pub fn name_is_valid(name: &str) -> bool {
        !name.is_empty() && name.chars().count() <= MAX_SAVED_SECTION_NAME_CHARS
    }
}

/// Only definition identifiers and the full placement path participate in lookup.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectionSupport {
    pub component: u64,
    pub path: Vec<u64>,
    pub feature: u64,
    /// Definition-space body key, independent of the displayed occurrence name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    pub geometry: SectionGeometry,
    /// Last known display label, for repair after a deletion.
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionGeometry {
    Plane,
    Axis,
    /// A flat face, by its construction plane.
    Face(String),
    /// A face by its surface: the axis of a round one, or the plane of a flat one that has no
    /// construction plane.
    Bore(String),
    Edge(String),
}

/// The oriented base and pivot in the support's coordinates, before distance and side.
/// The saved plane itself remains a world-space snapshot for display if resolution fails.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectionAttachment {
    pub support: SectionSupport,
    pub local: Plane,
    pub pivot: Option<Vec3>,
    pub offset: String,
    pub flip: bool,
    pub last_support: crate::Mat,
    pub stale: bool,
}

impl SectionAttachment {
    /// Transfer the local settings to a replacement, or use last_support to edit the current cut.
    pub fn placed(&self, support: &crate::Mat) -> Option<(Plane, Option<Vec3>)> {
        let base = crate::map_plane(support, &self.local)?;
        let pivot = self.pivot.map(|p| crate::apply_point(support, p));
        (base.origin.is_finite() && pivot.is_none_or(|p| p.is_finite())).then_some((base, pivot))
    }
}

impl SavedSectionPlane {
    /// Profiles and published views must not take stale display geometry as a resolved cut.
    pub fn resolved_cut(&self) -> Option<(Vec3, Vec3)> {
        self.attachment.as_ref().is_none_or(|a| !a.stale).then_some((self.origin, self.normal))
    }
}

/// The one of `values`, when there is just one.
pub fn unique<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

/// The face called `name`, when only one can be meant. A whole face that was split since has no such
/// face: any of its pieces could be. A face that was a piece already when it was picked (one step of
/// a lip, one side of a slotted top) has a name of its own, from the faces around that piece, and is
/// found by it until it is split again; pieces only a number tells apart are not.
fn named_face(names: &[String], name: &str) -> Option<usize> {
    let stem = naming::strip_piece(name);
    let piece = stem != name && name.ends_with(']');
    let same = |n: &str| {
        if piece { n.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with('#')) } else { naming::strip_piece(n) == stem }
    };
    let i = unique(names.iter().enumerate().filter(|(_, n)| same(n)))?.0;
    (!name.is_empty() && names.get(i)? == name).then_some(i)
}

impl SectionGeometry {
    /// Which face or edge of `body` this is, by its index, when only one can be meant.
    pub fn index_on(&self, body: &crate::ModelBody) -> Option<usize> {
        match self {
            SectionGeometry::Face(name) | SectionGeometry::Bore(name) => {
                named_face(&naming::face_names(body), name).filter(|&i| naming::face_name_exact(body, i))
            }
            SectionGeometry::Edge(name) => {
                let names = naming::edge_names(body);
                let stem = naming::strip_edge_piece(name);
                let i = unique(names.iter().enumerate().filter(|(_, n)| naming::strip_edge_piece(n) == stem))?.0;
                (!name.is_empty() && names.get(i)? == name).then_some(i)
            }
            SectionGeometry::Plane | SectionGeometry::Axis => None,
        }
    }

    /// What this is on face or edge `index` of `body`, which another body had before.
    pub fn renamed_on(&self, body: &crate::ModelBody, index: usize) -> Option<Self> {
        let now = match self {
            SectionGeometry::Face(_) => SectionGeometry::Face(naming::face_names(body).get(index)?.clone()),
            SectionGeometry::Bore(_) => SectionGeometry::Bore(naming::face_names(body).get(index)?.clone()),
            SectionGeometry::Edge(_) => SectionGeometry::Edge(naming::edge_names(body).get(index)?.clone()),
            SectionGeometry::Plane | SectionGeometry::Axis => return None,
        };
        (now.index_on(body) == Some(index)).then_some(now)
    }
}

fn topology(body: &crate::ModelBody, geometry: &SectionGeometry, made: Option<&Mat>) -> Option<Plane> {
    let axis = |(origin, dir)| {
        let Some(made) = made else { return Plane::from_normal(origin, construct::canonical_dir(dir)) };
        let back = crate::mat_inverse(made)?;
        let dir = crate::apply_point(&back, origin + dir) - crate::apply_point(&back, origin);
        map_plane(made, &Plane::from_normal(crate::apply_point(&back, origin), construct::canonical_dir(dir))?)
    };
    let i = geometry.index_on(body)?;
    match geometry {
        SectionGeometry::Face(_) | SectionGeometry::Bore(_) => {
            if matches!(geometry, SectionGeometry::Face(_)) {
                return body.body.face_plane(i);
            }
            let surface = solidcraft_kernel::face_surface(&body.body, i).filter(|s| !s.is_lemon());
            if let Some(line) = surface.and_then(|s| solidcraft_kernel::datum::surface_axis(s).ok()) {
                return axis(line);
            }
            // A flat face with no construction plane, as a shell, lip, rest or snap fit leaves:
            // its surface as it is now, facing out of the body.
            match body.body.sketch_plane_of_face(i) {
                SketchPlane::Flat(plane) => Some(plane),
                _ => None,
            }
        }
        SectionGeometry::Edge(_) => {
            let faces = body.body.topology().edge_faces(i);
            if faces.is_empty() || faces.iter().any(|&face| !naming::face_name_exact(body, face)) {
                return None;
            }
            axis(construct::line_of_edge(body, i).ok()?)
        }
        _ => None,
    }
}

/// The frame of `support` in the model `st` of `doc`, whose component stands at `placement`.
/// `None`: it is not there, or more than one could be meant.
pub fn support_frame(doc: &Document, st: &ModelState, support: &SectionSupport, placement: &Mat) -> Option<Mat> {
    frame_as_made(doc, st, support, None, placement)
}

/// [`support_frame`], where an axis points the way it did before steps of the timeline moved its body
/// by `made`: of a line, which way that is depends on the coordinates it is in.
pub(crate) fn frame_as_made(doc: &Document, st: &ModelState, support: &SectionSupport, made: Option<&Mat>, placement: &Mat) -> Option<Mat> {
    let base = match &support.geometry {
        SectionGeometry::Plane | SectionGeometry::Axis => {
            let f = doc.feature(support.feature)?;
            if f.component != support.component || f.suppressed {
                return None;
            }
            let datum = st.construct.iter().find(|c| c.feature == support.feature)?;
            let local = match (&support.geometry, &datum.geom) {
                (SectionGeometry::Plane, construct::ConstructGeom::Plane(p)) => *p,
                (SectionGeometry::Axis, construct::ConstructGeom::Axis { origin, dir }) => Plane::from_normal(*origin, *dir)?,
                _ => return None,
            };
            map_plane(placement, &local)?
        }
        geometry => {
            let body = unique(st.bodies.iter().filter(|b| {
                b.feature == support.feature
                    && doc.model_body_component(b) == support.component
                    && support.output.as_ref().is_none_or(|key| key == &b.name)
            }))?;
            map_plane(&doc.placed_body_frame(body, placement), &topology(body, geometry, made)?)?
        }
    };
    joints::frame_of(base.origin, base.normal(), Some(base.x))
}
