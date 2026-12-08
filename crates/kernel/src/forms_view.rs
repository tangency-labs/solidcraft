//! The Forms editor's exact region queries on native faces and projected curves, as
//! `solidcraft_kernel::forms_view`: a screen region ([`RegionBoundary`]) the caller describes, the
//! native faces of a body prepared for it ([`PreparedFaces`], [`Face`]), the projected hull of an
//! exact curve restriction ([`project_hull`]) and the screen predicates the curve queries share
//! ([`contains`], [`segment_touches_box`], [`visibility_outside`]), and the bounded ray proofs of
//! which owned face a viewport ray meets first ([`Scene`], [`Front`], [`ClipDepth`]).
//!
//! The router asks the kernel that runs the call ([`crate::which`]). solidcore's region queries and
//! ray proofs are the one implementation: the solidcore build hands the caller's region to them
//! through a bridge of this module's [`RegionBoundary`] to the kernel's. The stub build has no
//! kernel to ask: it prepares no face or scene (so it has none to query), clips no ray, refuses a
//! hull and answers `false` for the predicates, which no caller takes for a proof.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use std::fmt;

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::record::Vec3;

use crate::form_maths::Projection;
#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Body, Which, which};
use std::sync::Arc;

use solidcraft_kernel_api::record::brep::Brep;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::services::forms_view_queries::native_face as native;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::services::ray;

/// The error text a caller's cancelled region query carries, compared by the caller that cancels.
#[cfg(feature = "solidcore")]
pub const CANCELLED: &str = native::CANCELLED;
/// The error text a caller's cancelled region query carries, compared by the caller that cancels.
#[cfg(not(feature = "solidcore"))]
pub const CANCELLED: &str = "Form selection cancelled";

/// A screen-space selection region: a rectangle and an optional polygon inside it.
pub trait RegionBoundary {
    /// Whether touching part of the rectangular region suffices.
    fn crossing(&self) -> bool;
    /// Left, top, right and bottom of the rectangle enclosing the selection.
    fn rect_bounds(&self) -> [f64; 4];
    /// Polygon vertices in traversal order, or none for a rectangle.
    fn vertices(&self) -> impl ExactSizeIterator<Item = [f64; 2]> + Clone;
}

/// The caller's region, as the kernel's region queries take it.
#[cfg(feature = "solidcore")]
struct Region<'a, R: ?Sized>(&'a R);

#[cfg(feature = "solidcore")]
impl<R: RegionBoundary + ?Sized> native::RegionBoundary for Region<'_, R> {
    fn crossing(&self) -> bool {
        self.0.crossing()
    }
    fn rect_bounds(&self) -> [f64; 4] {
        self.0.rect_bounds()
    }
    fn vertices(&self) -> impl ExactSizeIterator<Item = [f64; 2]> + Clone {
        self.0.vertices()
    }
}

/// Why a region query could not decide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryError {
    /// The caller stopped the selection ([`CANCELLED`]).
    Cancelled,
    /// The query exceeded its work budget.
    Budget,
    /// A caller's visibility callback could not certify its answer, in its own words.
    Callback(String),
    /// The kernel could not decide for this geometry, in the kernel's words.
    Refused(String),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            #[cfg(feature = "solidcore")]
            Self::Cancelled | Self::Budget => fmt::Display::fmt(&native::QueryError::from(self.clone()), f),
            #[cfg(not(feature = "solidcore"))]
            Self::Cancelled => f.write_str(CANCELLED),
            #[cfg(not(feature = "solidcore"))]
            Self::Budget => f.write_str("Form face selection exceeded its work budget"),
            Self::Callback(message) | Self::Refused(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for QueryError {}

#[cfg(feature = "solidcore")]
impl From<native::QueryError> for QueryError {
    fn from(error: native::QueryError) -> Self {
        match error {
            native::QueryError::Cancelled => Self::Cancelled,
            native::QueryError::Budget => Self::Budget,
            native::QueryError::Callback(message) => Self::Callback(message),
            other => Self::Refused(other.to_string()),
        }
    }
}

#[cfg(feature = "solidcore")]
impl From<QueryError> for native::QueryError {
    fn from(error: QueryError) -> Self {
        match error {
            QueryError::Cancelled => Self::Cancelled,
            QueryError::Budget => Self::Budget,
            QueryError::Callback(message) => Self::Callback(message),
            QueryError::Refused(message) => Self::Geometry(message),
        }
    }
}

#[cfg(feature = "solidcore")]
type Native = native::PreparedFace;
/// The stub build prepares no face.
#[cfg(not(feature = "solidcore"))]
type Native = std::convert::Infallible;

/// The native faces of one body prepared for region queries, in the order they were prepared.
#[derive(Default)]
pub struct PreparedFaces {
    faces: Vec<Native>,
}

/// One prepared native face ([`PreparedFaces`]).
#[derive(Clone, Copy)]
pub struct Face<'a>(&'a Native);

impl PreparedFaces {
    /// How many faces are prepared.
    pub fn len(&self) -> usize {
        self.faces.len()
    }

    /// Whether no face is prepared.
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// The prepared faces, in the order they were prepared.
    pub fn iter(&self) -> impl Iterator<Item = Face<'_>> {
        self.faces.iter().map(Face)
    }

    /// Prepare `body`'s face `native_face` on the shared work account `remaining` and add it; the
    /// stub build refuses.
    pub fn prepare(&mut self, body: &Body, native_face: usize, remaining: &mut usize) -> Result<Face<'_>, QueryError> {
        match which(OpKind::Query) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => {
                self.faces.push(native::prepare(body.record(), native_face, remaining)?);
                self.faces.last().map(Face).ok_or_else(|| QueryError::Refused("the prepared Form face was not kept".into()))
            }
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => Err(QueryError::Refused(NO_KERNEL.into())),
        }
    }

    /// Whether at least one exact material point of the faces inside `region` is one the
    /// `visible` callback accepts. `occluded` certifies that a projected hull is hidden. Hidden
    /// witnesses alone never prove the faces occluded.
    pub fn has_visible<V, O>(
        &self,
        projection: &Projection,
        region: &(impl RegionBoundary + ?Sized),
        remaining: &mut usize,
        visible: &mut V,
        occluded: &mut O,
    ) -> Result<bool, QueryError>
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool, QueryError>,
        O: FnMut(&[[[f64; 2]; 4]], &mut usize) -> Result<bool, QueryError>,
    {
        match which(OpKind::Query) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => Ok(native::PreparedFace::group_has_visible(
                &self.faces,
                &(*projection).into(),
                &Region(region),
                remaining,
                &mut |p, budget| visible(Vec3::new(p.x, p.y, p.z), budget).map_err(Into::into),
                &mut |hull, budget| occluded(hull, budget).map_err(Into::into),
            )?),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => Err(QueryError::Refused(NO_KERNEL.into())),
        }
    }
}

impl Face<'_> {
    /// The face's index in its body.
    pub fn native_face(self) -> usize {
        #[cfg(feature = "solidcore")]
        return self.0.native_face;
        #[cfg(not(feature = "solidcore"))]
        match *self.0 {}
    }

    /// Whether `region` takes the face: a crossing region any material point of it, a window or
    /// polygon its whole trimmed image. Occlusion is a separate query ([`PreparedFaces::has_visible`]).
    pub fn takes(self, projection: &Projection, region: &(impl RegionBoundary + ?Sized), remaining: &mut usize) -> Result<bool, QueryError> {
        #[cfg(feature = "solidcore")]
        return Ok(self.0.takes(&(*projection).into(), &Region(region), remaining)?);
        #[cfg(not(feature = "solidcore"))]
        match *self.0 {}
    }

    /// Whether a linear isoparametric curve of the face crosses the zero-width screen-line
    /// `region` where `visible_box` accepts the whole world enclosure of the crossing; `false`
    /// leaves the ordinary search to decide.
    pub fn visible_line_crossing(
        self,
        projection: &Projection,
        region: &(impl RegionBoundary + ?Sized),
        remaining: &mut usize,
        visible_box: &mut impl FnMut([[f64; 2]; 3], &mut usize) -> Result<bool, QueryError>,
    ) -> Result<bool, QueryError> {
        #[cfg(feature = "solidcore")]
        return Ok(self.0.visible_line_crossing(&(*projection).into(), &Region(region), remaining, &mut |world, budget| {
            visible_box(world, budget).map_err(Into::into)
        })?);
        #[cfg(not(feature = "solidcore"))]
        match *self.0 {}
    }

    /// A report of the face's visibility witnesses in `region`, on its own work account of
    /// `budget`; for failure diagnostics only.
    pub fn visibility_diagnostic<V, O>(
        self,
        projection: &Projection,
        region: &(impl RegionBoundary + ?Sized),
        budget: usize,
        visible: &mut V,
        occluded: &mut O,
    ) -> String
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool, QueryError>,
        O: FnMut(&[[[f64; 2]; 4]], &mut usize) -> Result<bool, QueryError>,
    {
        #[cfg(feature = "solidcore")]
        return self.0.visibility_diagnostic(
            &(*projection).into(),
            &Region(region),
            budget,
            &mut |p, budget| visible(Vec3::new(p.x, p.y, p.z), budget).map_err(Into::into),
            &mut |hull, budget| occluded(hull, budget).map_err(Into::into),
        );
        #[cfg(not(feature = "solidcore"))]
        match *self.0 {}
    }
}

/// The projected hull `(screen_x * w, screen_y * w, w)` of an exact world-space homogeneous Bezier
/// restriction; `None` for one wholly behind the near plane. Refuses one that crosses it (and the
/// stub build refuses every one).
pub fn project_hull(projection: &Projection, controls: impl ExactSizeIterator<Item = [f64; 4]>) -> Result<Option<Vec<[f64; 3]>>, &'static str> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => native::project_hull(&(*projection).into(), controls),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(NO_KERNEL),
    }
}

/// Whether the screen `point` is within `region`'s rectangle and its optional even-odd polygon.
pub fn contains(region: &(impl RegionBoundary + ?Sized), point: [f64; 2]) -> bool {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => native::contains(&Region(region), point),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("forms_view::contains", false),
    }
}

/// Whether the screen segment from `a` to `b` touches the box `rect` (left, top, right, bottom),
/// boundary contact included.
pub fn segment_touches_box(a: [f64; 2], b: [f64; 2], rect: [f64; 4]) -> bool {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => native::segment_touches_box(a, b, rect),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("forms_view::segment_touches_box", false),
    }
}

/// Whether an image enclosed by the screen box `bounds` is proved to miss `region` entirely.
pub fn visibility_outside(region: &(impl RegionBoundary + ?Sized), bounds: [f64; 4]) -> bool {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => native::visibility_outside(&Region(region), bounds),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("forms_view::visibility_outside", false),
    }
}

/// The most faces a [`Scene`] holds, the edited record's and its context's together: the
/// kernel's.
#[cfg(feature = "solidcore")]
pub const MAX_FACES: usize = ray::MAX_FACES;
/// The stub build makes no scene, so it holds no faces.
#[cfg(not(feature = "solidcore"))]
pub const MAX_FACES: usize = 0;

/// The most context records a [`Scene`] holds beside the edited one: the kernel's.
#[cfg(feature = "solidcore")]
pub const MAX_CONTEXT: usize = ray::MAX_CONTEXT;
/// The stub build makes no scene, so it holds no context.
#[cfg(not(feature = "solidcore"))]
pub const MAX_CONTEXT: usize = 0;

/// What a ray meets first in a [`Scene`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Front<Owner> {
    /// No face of the scene meets the ray in its interval.
    Miss,
    /// The depth encloses the nearest hit of the proven owner. This can cover several native
    /// patches and does not identify a single native hit point.
    Hit {
        /// The owner of the faces hit.
        owner: Owner,
        /// The enclosure of the hit's ray parameter.
        depth: [f64; 2],
    },
    /// The front native material has no qualified owner.
    Foreign {
        /// The enclosure of the hit's ray parameter.
        depth: [f64; 2],
    },
    /// The front material belongs to one of the context records.
    Occluded {
        /// The enclosure of the hit's ray parameter.
        depth: [f64; 2],
    },
    /// A face might be hit first but no proof settled which.
    Unresolved,
}

#[cfg(feature = "solidcore")]
impl<Owner> From<ray::Front<Owner>> for Front<Owner> {
    fn from(front: ray::Front<Owner>) -> Self {
        match front {
            ray::Front::Miss => Self::Miss,
            ray::Front::Hit { owner, depth } => Self::Hit { owner, depth },
            ray::Front::Foreign { depth } => Self::Foreign { depth },
            ray::Front::Occluded { depth } => Self::Occluded { depth },
            ray::Front::Unresolved => Self::Unresolved,
        }
    }
}

/// Why a face's ray proof stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofError {
    /// Invalid tile controls or degrees.
    InvalidTile,
    /// Invalid ray coordinates or depth range.
    InvalidRay,
    /// The shared work budget was exhausted.
    WorkExhausted,
    /// The required bounded allocation failed.
    Allocation,
}

#[cfg(feature = "solidcore")]
impl From<ray::ProofError> for ProofError {
    fn from(error: ray::ProofError) -> Self {
        match error {
            ray::ProofError::InvalidTile => Self::InvalidTile,
            ray::ProofError::InvalidRay => Self::InvalidRay,
            ray::ProofError::WorkExhausted => Self::WorkExhausted,
            ray::ProofError::Allocation => Self::Allocation,
        }
    }
}

/// Why a [`Scene`] could not be prepared or a ray could not be answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontError {
    /// The ray's origin, direction or interval is not finite, or the interval is empty or starts
    /// behind the origin.
    InvalidRay,
    /// The owners do not match the edited record's faces one to one.
    InvalidOwnerMap,
    /// The scene has more faces or context records than its caps allow.
    GeometryBudget,
    /// A face's proof stopped ([`ProofError`] says why).
    Proof(ProofError),
    /// This build has no kernel to prove a ray with.
    NoKernel,
}

impl From<ProofError> for FrontError {
    fn from(error: ProofError) -> Self {
        Self::Proof(error)
    }
}

#[cfg(feature = "solidcore")]
impl From<ray::FrontError> for FrontError {
    fn from(error: ray::FrontError) -> Self {
        match error {
            ray::FrontError::InvalidRay => Self::InvalidRay,
            ray::FrontError::InvalidOwnerMap => Self::InvalidOwnerMap,
            ray::FrontError::GeometryBudget => Self::GeometryBudget,
            ray::FrontError::Proof(error) => Self::Proof(error.into()),
        }
    }
}

/// An edited record and its context records, prepared for bounded ray proofs of which owned face
/// a ray meets first ([`Scene::front`]).
pub struct Scene<Owner> {
    #[cfg(feature = "solidcore")]
    scene: ray::Scene<Arc<Brep>, Owner>,
    #[cfg(not(feature = "solidcore"))]
    scene: (std::convert::Infallible, std::marker::PhantomData<Owner>),
}

impl<Owner: Copy + Eq> Scene<Owner> {
    /// Prepare the faces of `edited`, each owned by its entry of `owners` (`None` for a face no
    /// owner takes), and of the `context` records, on the work account `work`; the stub build
    /// refuses.
    pub fn prepare(edited: Arc<Brep>, owners: &[Option<Owner>], context: &[Arc<Brep>], work: &mut usize) -> Result<Self, FrontError> {
        match which(OpKind::Query) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => Ok(Self { scene: ray::Scene::prepare(edited, owners, context, work)? }),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => Err(FrontError::NoKernel),
        }
    }

    /// What the ray `origin + t * direction` meets first for `t` within `range`.
    pub fn front(&self, origin: [f64; 3], direction: [f64; 3], range: [f64; 2], work: &mut usize) -> Result<Front<Owner>, FrontError> {
        #[cfg(feature = "solidcore")]
        return Ok(self.scene.front(origin, direction, range, work)?.into());
        #[cfg(not(feature = "solidcore"))]
        match self.scene.0 {}
    }
}

/// Outward ray bounds for the viewport depth planes, and the strictly visible interval a returned
/// hit must lie in.
pub struct ClipDepth {
    #[cfg(feature = "solidcore")]
    clip: ray::ClipDepth,
    #[cfg(not(feature = "solidcore"))]
    clip: std::convert::Infallible,
}

impl ClipDepth {
    /// Enclose the viewport ray `origin + t * direction` clipped by the column-major projection
    /// `matrix`; `None` when it cannot be (always in the stub build).
    pub fn from_projection(matrix: [[f64; 4]; 4], origin: [f64; 3], direction: [f64; 3]) -> Option<Self> {
        match which(OpKind::Query) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => ray::ClipDepth::from_projection(matrix, origin, direction).map(|clip| Self { clip }),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => None,
        }
    }

    /// The ray parameter interval to search.
    pub fn range(&self) -> [f64; 2] {
        #[cfg(feature = "solidcore")]
        return self.clip.range();
        #[cfg(not(feature = "solidcore"))]
        match self.clip {}
    }

    /// Whether the hit depth enclosure `depth` lies within the visible interval.
    pub fn contains(&self, depth: [f64; 2]) -> bool {
        #[cfg(feature = "solidcore")]
        return self.clip.contains(depth);
        #[cfg(not(feature = "solidcore"))]
        match self.clip {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rect([f64; 4], bool);

    impl RegionBoundary for Rect {
        fn crossing(&self) -> bool {
            self.1
        }
        fn rect_bounds(&self) -> [f64; 4] {
            self.0
        }
        fn vertices(&self) -> impl ExactSizeIterator<Item = [f64; 2]> + Clone {
            std::iter::empty()
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn the_region_predicates_are_the_kernels() {
        let region = Rect([0.0, 0.0, 10.0, 10.0], true);
        assert!(contains(&region, [5.0, 5.0]));
        assert!(!contains(&region, [11.0, 5.0]));
        assert!(segment_touches_box([-1.0, 5.0], [1.0, 5.0], region.0));
        assert!(!segment_touches_box([-2.0, 5.0], [-1.0, 5.0], region.0));
        assert!(visibility_outside(&region, [20.0, 20.0, 30.0, 30.0]));
        assert!(!visibility_outside(&region, [5.0, 5.0, 30.0, 30.0]));
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn errors_keep_the_kernels_words_both_ways() {
        for error in [QueryError::Cancelled, QueryError::Budget, QueryError::Callback("probe".into())] {
            let native = native::QueryError::from(error.clone());
            assert_eq!(error.to_string(), native.to_string());
            assert_eq!(QueryError::from(native), error);
        }
        assert_eq!(QueryError::Cancelled.to_string(), CANCELLED);
        let refused = QueryError::from(native::QueryError::Geometry("no exact form".into()));
        assert_eq!(refused, QueryError::Refused("no exact form".into()));
    }

    #[cfg(feature = "solidcore")]
    mod pcurves {
        use solidcraft_kernel_api::record::brep::Curve2;
        use solidcraft_kernel_solidcore::services::forms_view_queries::{TrimPiece, pcurve_pieces};

        fn uv_endpoint(pieces: &[TrimPiece], first: bool) -> Option<[f64; 2]> {
            let [x, y, _, w] = if first { pieces.first()?.nominal_controls().first()? } else { pieces.last()?.nominal_controls().last()? };
            Some([x / w, y / w])
        }

        #[test]
        fn rational_pcurves_are_restricted_exactly() {
            let curve = Curve2::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: vec![[1.0, 0.0, 1.0], [1.0, 1.0, 0.5_f64.sqrt()], [0.0, 1.0, 1.0]],
            };
            let pieces = pcurve_pieces(&curve, [0.2, 0.8], &mut 1_000_000).unwrap();
            let a = crate::curves::pcurve_eval(&curve, 0.2).unwrap();
            let b = crate::curves::pcurve_eval(&curve, 0.8).unwrap();
            let start = uv_endpoint(&pieces, true).unwrap();
            let end = uv_endpoint(&pieces, false).unwrap();
            assert!((start[0] - a[0]).abs() < 1e-12 && (start[1] - a[1]).abs() < 1e-12);
            assert!((end[0] - b[0]).abs() < 1e-12 && (end[1] - b[1]).abs() < 1e-12);
        }

        #[test]
        fn raw_pcurve_reads_canonical_edge_endpoint_interval_rounding_without_moving_the_curve() {
            let drift = 1e-10;
            let curve = Curve2::Spline { knots: vec![drift, drift, 1.0 + drift, 1.0 + drift], points: vec![[0.0, 0.0], [1.0, 0.0]] };
            let pieces = pcurve_pieces(&curve, [0.0, 1.0], &mut 1_000_000).unwrap();
            let start = uv_endpoint(&pieces, true).unwrap();
            let end = uv_endpoint(&pieces, false).unwrap();
            assert_eq!(start, crate::curves::pcurve_eval(&curve, drift).unwrap());
            assert_eq!(end, crate::curves::pcurve_eval(&curve, 1.0).unwrap());
            assert!(end[0] < 1.0, "do not extend a canonical clamped read to a different saved endpoint");
        }
    }

    #[cfg(not(feature = "solidcore"))]
    #[test]
    fn the_stub_prepares_no_face_and_proves_nothing() {
        let region = Rect([0.0, 0.0, 10.0, 10.0], true);
        assert!(!contains(&region, [5.0, 5.0]));
        assert!(!visibility_outside(&region, [20.0, 20.0, 30.0, 30.0]));
        let view = Projection { matrix: [[1.0; 4]; 4], origin: [0.0; 2], size: [1.0; 2] };
        assert_eq!(project_hull(&view, [[0.0, 0.0, 0.0, 1.0]; 2].into_iter()), Err(NO_KERNEL));
        let faces = PreparedFaces::default();
        let visible = faces.has_visible(&view, &region, &mut 1_000, &mut |_, _| Ok(true), &mut |_, _| Ok(false));
        assert_eq!(visible, Err(QueryError::Refused(NO_KERNEL.into())));
        assert!(ClipDepth::from_projection([[1.0; 4]; 4], [0.0; 3], [0.0, 0.0, 1.0]).is_none());
    }
}
