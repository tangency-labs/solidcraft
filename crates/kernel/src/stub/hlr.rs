//! The stub build's hidden lines, as `solidcraft_kernel::hlr`: kernel-api's values under the
//! names the solidcore build's adapter gives them, a body prepared for drawing that never exists
//! ([`Prepared`]), and every drawing refused ([`HlrError::Unsupported`] with [`NO_KERNEL`]).
// The stub answers without reading the arguments.
#![allow(unused_variables)]

use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::record::brep::Brep;

pub use solidcraft_kernel_api::hlr::{
    CurveAccuracy, Drawing, EdgeKind, HlrError, Line, MAX_COORDINATE, MAX_ITEMS, MAX_THREADS, MAX_TRIM_SAMPLES, OUTLINE_TRIM_SAMPLES, Options, Piece,
    Placement, Serial, Silhouette, Source, Stats, Unsupported, View, Visibility, Workers,
};

use super::{NO_KERNEL, Never, unanswered};

/// A body prepared for drawing: only a kernel prepares one, so none exists in the stub build. Its
/// report is a field, as in the solidcore build, so its readers compile in both.
#[derive(Debug)]
pub struct Prepared {
    /// What preparing found.
    pub report: PrepareReport,
    never: Never,
}

/// What preparing a body for drawing found, with the solidcore build's fields.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct PrepareReport {
    /// Its faces.
    pub faces: usize,
    /// Its edges.
    pub edges: usize,
    /// Face counts by recognised surface: plane, cylinder, cone, sphere, torus, other.
    pub surfaces: std::collections::BTreeMap<String, usize>,
    /// Edge counts by record kind and recognition, e.g. `rational_spline/circle`.
    pub curves: std::collections::BTreeMap<String, usize>,
    /// Edges between faces that meet tangentially.
    pub tangent_edges: usize,
    /// Seam edges.
    pub seam_edges: usize,
    /// Faces whose trim could not be classified, with the reason.
    pub unsupported_trims: Vec<(usize, String)>,
    /// Largest distance between a boundary curve and the chords used for trimming (mm).
    pub max_trim_chord: f64,
    /// Faces outside the supported subset.
    pub freeform_faces: Vec<usize>,
}

impl Prepared {
    /// The heap it holds.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        match self.never {}
    }

    /// The body's box where it was modelled.
    #[must_use]
    pub fn bounds(&self) -> (Vec3, Vec3) {
        match self.never {}
    }

    /// Leave the named record edges out of the drawing.
    pub fn omit_edges(&mut self, edges: impl IntoIterator<Item = usize>) {
        let _ = edges.into_iter();
        match self.never {}
    }

    /// Draw only the given intervals of a straight edge; `false` where it can't.
    pub fn restrict_line_edge(&mut self, index: usize, ranges: &[[f64; 2]]) -> bool {
        match self.never {}
    }
}

/// The same accuracy for a curve scaled by `factor`: unanswered in the stub build, which draws no
/// curve, so a deviation no caller takes for one (NaN).
#[must_use]
pub fn scaled(accuracy: CurveAccuracy, factor: f64) -> CurveAccuracy {
    unanswered("hlr::scaled", CurveAccuracy::Sampled { max_sample_deviation_mm: f64::NAN })
}

/// A coplanar strip in which a straight silhouette is suppressed: none in the stub build, which
/// draws no silhouette.
#[derive(Clone, Debug)]
pub struct SilhouetteClip(Never);

impl SilhouetteClip {
    /// The strip from `start` to `end` across `heights` along `up`: none in the stub build.
    #[must_use]
    pub fn new(start: Vec3, end: Vec3, up: Vec3, heights: Vec<[f64; 2]>, tolerance: f64) -> Option<Self> {
        unanswered("hlr::SilhouetteClip::new", None)
    }

    /// The parts of a line's ranges outside the strip.
    #[must_use]
    pub fn remaining(&self, a: Vec3, b: Vec3, ranges: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
        match self.0 {}
    }
}

/// The stub build's worker threads: it starts none, as it draws nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Threads;

impl Workers for Threads {
    fn run(&self, _count: usize, _work: &(dyn Fn() + Sync)) -> bool {
        false
    }
}

/// The stub's refusal of a drawing.
const REFUSED: HlrError = HlrError::Unsupported(NO_KERNEL);

/// Whether the placement is a rotation and a translation: unanswered in the stub build, which
/// places no body.
#[must_use]
pub fn rigid(p: &Placement) -> bool {
    unanswered("hlr::rigid", false)
}

/// The view looking along `d` with `up` up the screen: refused.
///
/// # Errors
/// Always: no kernel.
pub fn view(d: Vec3, up: Vec3) -> Result<View, HlrError> {
    Err(REFUSED)
}

/// The body `b` prepared for drawing: refused.
///
/// # Errors
/// Always: no kernel.
pub fn prepare(b: &Brep, opts: &Options) -> Result<Prepared, HlrError> {
    Err(REFUSED)
}

/// [`prepare`], polling `cancel`: refused.
///
/// # Errors
/// Always: no kernel.
pub fn prepare_cancellable(b: &Brep, opts: &Options, cancel: &dyn Fn() -> bool) -> Result<Prepared, HlrError> {
    Err(REFUSED)
}

/// [`prepare_cancellable`], or `None` for a freeform body: refused.
///
/// # Errors
/// Always: no kernel.
pub fn prepare_unless_freeform(b: &Brep, opts: &Options, cancel: &dyn Fn() -> bool) -> Result<Option<Prepared>, HlrError> {
    Err(REFUSED)
}

/// [`prepare_unless_freeform`] of a body: refused.
///
/// # Errors
/// Always: no kernel.
pub fn prepare_body_unless_freeform(body: &crate::Body, opts: &Options, cancel: &dyn Fn() -> bool) -> Result<Option<Prepared>, HlrError> {
    Err(REFUSED)
}

/// Apply the clips: no prepared body exists to clip.
pub fn clip_silhouettes(prepared: &mut Prepared, clips: &[SilhouetteClip]) {
    match prepared.never {}
}

/// The hidden-line drawing of the scene: refused.
///
/// # Errors
/// Always: no kernel.
pub fn hidden_lines(
    defs: &[Prepared],
    scene: &[Placement],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Drawing, HlrError> {
    Err(REFUSED)
}

/// [`hidden_lines`] on `workers`: refused.
///
/// # Errors
/// Always: no kernel.
pub fn hidden_lines_on(
    defs: &[Prepared],
    scene: &[Placement],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
    workers: &dyn Workers,
) -> Result<Drawing, HlrError> {
    Err(REFUSED)
}

/// [`hidden_lines`] drawing the lines of only the placements `lines_of` marks: refused.
///
/// # Errors
/// Always: no kernel.
pub fn hidden_lines_of(
    defs: &[Prepared],
    scene: &[Placement],
    lines_of: &[bool],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Drawing, HlrError> {
    Err(REFUSED)
}

/// [`hidden_lines_of`] on `workers`: refused.
///
/// # Errors
/// Always: no kernel.
pub fn hidden_lines_of_on(
    defs: &[Prepared],
    scene: &[Placement],
    lines_of: &[bool],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
    workers: &dyn Workers,
) -> Result<Drawing, HlrError> {
    Err(REFUSED)
}

/// The silhouettes of `def`'s curved faces: no prepared body exists to draw.
///
/// # Errors
/// None: no prepared body exists.
pub fn silhouettes(def: &Prepared, p: &Placement, view: &View, opts: &Options) -> Result<Vec<Silhouette>, HlrError> {
    match def.never {}
}

/// [`silhouettes`] on `workers`: no prepared body exists to draw.
///
/// # Errors
/// None: no prepared body exists.
pub fn silhouettes_on(def: &Prepared, p: &Placement, view: &View, opts: &Options, workers: &dyn Workers) -> Result<Vec<Silhouette>, HlrError> {
    match def.never {}
}

/// Which parts of a view's edges the exact faces hide: refused, as no body is prepared.
pub mod occlusion {
    use super::{HlrError, Never, Placement, Prepared, REFUSED, Vec3};

    pub use solidcraft_kernel_api::hlr::occlusion::{EdgePieces, Eye};

    /// The faces of a view that can hide its edges: none in the stub build.
    pub struct Occluders<'a>(Never, std::marker::PhantomData<&'a Prepared>);

    impl<'a> Occluders<'a> {
        /// The faces that hide edges: refused.
        ///
        /// # Errors
        /// Always: no kernel.
        pub fn new(defs: &[&'a Prepared], scene: &[Placement], occludes: &[bool], cancel: &dyn Fn() -> bool) -> Result<Self, HlrError> {
            Err(REFUSED)
        }

        /// The parameter range of an edge's curve.
        #[must_use]
        pub fn edge_domain(&self, placement: usize, edge: usize) -> Option<[f64; 2]> {
            match self.0 {}
        }

        /// Points along an edge.
        #[must_use]
        pub fn edge_points(&self, placement: usize, edge: usize, r: [f64; 2], tol: &dyn Fn(Vec3) -> f64) -> Vec<(f64, Vec3)> {
            match self.0 {}
        }

        /// The normals of the faces an edge bounds.
        #[must_use]
        pub fn edge_normals(&self, placement: usize, edge: usize, t: f64) -> [Vec3; 2] {
            match self.0 {}
        }

        /// The visible and hidden stretches of an edge.
        ///
        /// # Errors
        /// None: no faces exist to ask.
        pub fn edge_pieces(
            &self,
            placement: usize,
            edge: usize,
            eye: Eye,
            spacing: &dyn Fn(Vec3) -> f64,
            cancel: &dyn Fn() -> bool,
        ) -> Result<EdgePieces, HlrError> {
            match self.0 {}
        }
    }
}
