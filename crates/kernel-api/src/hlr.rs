//! Exact orthographic hidden lines, as values: what a kernel's hidden-line drawing takes (a view
//! ([`View`]), the bodies placed in the scene ([`Placement`]), its [`Options`]) and what it gives
//! back (a [`Drawing`] of [`Line`]s in [`Piece`]s, a curved face's [`Silhouette`]), with its
//! refusal ([`HlrError`]) and the threads it may run on ([`Workers`]). Moved from solidcore's
//! hidden lines (`solidcore_ops::hlr`, its kernel's `hlr`) unchanged, so a build without a
//! kernel names them too; the body prepared for drawing and the drawing itself stay the
//! kernel's (`docs/drawing-hlr.md`).

use cad_values::{Seg2, Vec3};
use serde::Serialize;
use solidcore_record::brep::Curve;

/// How exactly a drawn curve stands for its source: the record's.
pub use solidcore_record::CurveAccuracy;

/// Why hidden lines could not be drawn.
#[derive(Debug, thiserror::Error)]
pub enum HlrError {
    /// A kind of geometry or record hidden lines do not handle.
    #[error("not supported yet: {0}")]
    Unsupported(&'static str),
    /// A work budget of [`Options`] was exceeded.
    #[error("hidden lines: {0} budget exceeded")]
    Budget(&'static str),
    /// The caller cancelled.
    #[error("hidden lines: cancelled")]
    Cancelled,
    /// Malformed input: a view, a placement, a body.
    #[error("hidden lines: invalid {0}")]
    Invalid(&'static str),
    /// A worker thread failed (it panicked); no partial drawing is returned.
    #[error("hidden lines: internal error in {0}")]
    Internal(&'static str),
}

/// What hidden lines draw and how much work they may do.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Draw edges between tangent faces (seams are never drawn).
    pub tangent_edges: bool,
    /// Also handle freeform faces: contoured silhouettes and seeded ray tests, slow and
    /// ill-conditioned where a face is seen nearly edge-on. Off by default.
    pub freeform: bool,
    /// Boundary samples per curve piece when trimming faces, 1 to [`MAX_TRIM_SAMPLES`].
    pub trim_samples: usize,
    /// Most curves (drawable edges and silhouette pieces) in the whole scene.
    pub max_tracks: usize,
    /// Most visibility rays in the whole call, counted over all worker threads.
    pub max_rays: usize,
    /// Worker threads the [`Workers`] given to the drawing may run: 0 uses one per core (small
    /// views stay on the calling thread), 1 runs on the calling thread, a larger number caps the
    /// workers (at most [`MAX_THREADS`]). The drawing is the same either way.
    pub threads: usize,
    /// Trim each face only when it is first asked about (its report then lists no trim it could
    /// not classify): what an interactive view's visibility needs ([`occlusion`]), which reaches
    /// few of a large body's faces.
    pub lazy: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { tangent_edges: true, freeform: false, trim_samples: 256, max_tracks: MAX_ITEMS, max_rays: 20_000_000, threads: 0, lazy: false }
    }
}

/// Most placements in one scene, and the default [`Options::max_tracks`]: the aggregate item
/// limit of a planar section's items.
pub const MAX_ITEMS: usize = 100_000;
/// Largest [`Options::trim_samples`].
pub const MAX_TRIM_SAMPLES: usize = 4096;
/// Largest coordinate of a placed body in the scene, in millimetres.
pub const MAX_COORDINATE: f64 = 1e12;
/// Most worker threads.
pub const MAX_THREADS: usize = 64;
/// Boundary samples per curve piece of the faces' trims when a body is prepared for its outline
/// (a whole-body projection's: solidcore's adapter's `Body::outline_prepared`).
pub const OUTLINE_TRIM_SAMPLES: usize = 1024;

/// Runs hidden-line work on more than one thread. A kernel starts no threads itself, so a
/// caller that may start them hands one to the drawing. The drawing is the same on any number
/// of threads.
pub trait Workers: Sync {
    /// Runs `work` on `count` threads at once (at least 2) and returns once every one has
    /// returned, catching a panic rather than passing it on: whether any ran. When none could be
    /// started the kernel does the work on the calling thread.
    fn run(&self, count: usize, work: &(dyn Fn() + Sync)) -> bool;
}

/// [`Workers`] that start no threads: the work runs on the calling thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Serial;

impl Workers for Serial {
    fn run(&self, _count: usize, _work: &(dyn Fn() + Sync)) -> bool {
        false
    }
}

/// What an edge is between its faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    /// Between two faces that meet at an angle.
    Sharp,
    /// Between two faces that meet tangentially (or lie on one surface).
    Tangent,
    /// Used twice by one face, or between two faces of one analytic surface (a patch boundary).
    Seam,
}

/// Whether a piece is seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// Seen.
    Visible,
    /// Behind a face.
    Hidden,
    /// Not decided: it may be hidden.
    Uncertain,
}

/// What a drawn line draws.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// An edge of the body.
    Edge {
        /// Into the body's edges.
        edge: usize,
        /// It joins two faces tangentially.
        tangent: bool,
    },
    /// The silhouette of the faces on one surface; `face` is the first of them.
    Silhouette {
        /// The first of the faces.
        face: usize,
    },
}

/// A face left out of the supported subset, and why.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Unsupported {
    /// Into the scene's placements.
    pub placement: usize,
    /// Into the body's faces.
    pub face: usize,
    /// Why it is left out.
    pub reason: &'static str,
}

/// What a drawing took.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    /// Curves drawn: edges and silhouette pieces.
    pub tracks: usize,
    /// Silhouette curves traced.
    pub silhouettes: usize,
    /// Crossings of projected curves found. Where curves that lie on each other from end to end
    /// close or stop is not among them.
    pub crossings: usize,
    /// Pairs of chords of projected curves tested for a crossing, to find them.
    pub crossing_tests: usize,
    /// Pieces drawn.
    pub pieces: usize,
    /// Pieces whose visibility is uncertain.
    pub uncertain_pieces: usize,
    /// Uncertain pieces not covered by a coincident visible piece.
    pub uncertain_uncovered: usize,
    /// Pieces drawn by another piece.
    pub covered_pieces: usize,
    /// Visibility changes found inside a piece by sampling, i.e. not at a computed crossing.
    pub unexpected_transitions: usize,
    /// Visibility rays cast.
    pub rays: usize,
    /// Ray tests against curved surfaces.
    pub surface_ray_tests: usize,
    /// Milliseconds per phase: curves and silhouettes, crossings, classification, coverage.
    /// Zero where the platform has no clock (`wasm32-unknown-unknown`).
    pub phase_ms: [f64; 4],
}

/// An orthographic view: `d` is the direction of sight; screen coordinates are `(p · x, p · y)`.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Screen x.
    pub x: Vec3,
    /// Screen y.
    pub y: Vec3,
    /// The direction of sight.
    pub d: Vec3,
}

/// One placed body: `world = rotation * local + translation`, rotation columns given.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    /// Into the prepared bodies.
    pub body: usize,
    /// The rotation's columns.
    pub rotation: [Vec3; 3],
    /// The translation.
    pub translation: Vec3,
}

/// A piece of a drawn line between the points where its visibility can change.
#[derive(Clone, Debug, Serialize)]
pub struct Piece {
    /// Parameter range on the source curve.
    pub t: [f64; 2],
    /// Whether it is seen.
    pub visibility: Visibility,
    /// Drawn by another piece: a hidden or uncertain piece lying on a visible one (hidden lines
    /// never show through visible ones), or a duplicate of a visible or hidden piece.
    pub covered: bool,
    /// The piece on screen (millimetres): lines and conic arcs where the projection is exact,
    /// chords otherwise.
    pub geometry: Vec<Seg2>,
    /// How exactly `geometry` stands for the projected curve.
    pub accuracy: CurveAccuracy,
}

/// One drawn curve: an edge or a silhouette of one placement, in pieces.
#[derive(Clone, Debug, Serialize)]
pub struct Line {
    /// Index into the scene's placements.
    pub placement: usize,
    /// What it draws.
    pub source: Source,
    /// Its pieces, in order along it.
    pub pieces: Vec<Piece>,
}

/// A scene's hidden-line drawing.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Drawing {
    /// The lines.
    pub lines: Vec<Line>,
    /// Faces outside the supported subset: their silhouettes are missing and what they could
    /// hide is uncertain.
    pub unsupported: Vec<Unsupported>,
    /// What the drawing took.
    pub stats: Stats,
}

/// One curved face's silhouette on screen.
#[derive(Clone, Debug)]
pub struct Silhouette {
    /// The first face of the faces on its surface, as [`Source::Silhouette`] names it.
    pub face: usize,
    /// Lines and conic arcs where the curve is exact, chords between `points` otherwise.
    pub geometry: Vec<Seg2>,
    /// How exactly `geometry` stands for the silhouette.
    pub accuracy: CurveAccuracy,
    /// Points along it, from its start to its end: on the curve itself where `accuracy` is
    /// analytic, on its sampled approximation (within `accuracy`) otherwise.
    pub points: Vec<[f64; 2]>,
    /// The silhouette as the exact curve it is, where it is a spline (a revolution's profile
    /// turned onto its outline, seen square to the axis): in space, placed, with the
    /// parameters of its ends and the ends themselves. `None` otherwise.
    pub exact: Option<(Curve, [f64; 2], [Vec3; 2])>,
}

/// Which parts of a placed body's edges a viewer sees, as values: where the view is seen from
/// ([`Eye`]) and what is found of an edge ([`EdgePieces`]). The faces that hide the edges, and
/// the finding, are the kernel's.
pub mod occlusion {
    use cad_values::Vec3;

    /// Where the view is seen from.
    #[derive(Clone, Copy, Debug)]
    pub enum Eye {
        /// An orthographic view looking along this direction.
        Along(Vec3),
        /// A perspective view from this point.
        At(Vec3),
    }

    /// An edge's visible and hidden parameter ranges, in order along it.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct EdgePieces {
        /// Stretches seen, in order along the edge.
        pub visible: Vec<[f64; 2]>,
        /// Stretches hidden, in order along the edge.
        pub hidden: Vec<[f64; 2]>,
        /// Rays cast for it.
        pub rays: usize,
        /// Stretches found hidden whole by one plane face without sampling them.
        pub covered: usize,
        /// Faces its rays were tested against.
        pub tests: usize,
        /// Of those, how many were spline surfaces.
        pub spline_tests: usize,
    }
}
