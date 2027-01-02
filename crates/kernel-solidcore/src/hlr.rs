//! Exact orthographic hidden lines for placed portable B-rep bodies, and the silhouettes of their
//! curved faces: solidcore's (`solidcore_ops::hlr`), through the kernel adapter, in kernel-api's
//! values (`solidcraft_kernel_api::hlr`). See `docs/drawing-hlr.md` for the contract and its
//! measured limits. The kernel starts no threads; the application's [`hidden_lines`] runs its
//! work on [`Threads`].

use solidcore_ops::hlr as k;
use solidcore_record::Vec3;
use solidcore_record::brep::Brep;

pub use k::{PrepareReport, Prepared, SilhouetteClip, scaled};
pub use solidcraft_kernel_api::hlr::{
    CurveAccuracy, Drawing, EdgeKind, HlrError, Line, MAX_COORDINATE, MAX_ITEMS, MAX_THREADS, MAX_TRIM_SAMPLES, Options, Piece, Placement, Serial,
    Silhouette, Source, Stats, Unsupported, View, Visibility, Workers,
};

/// Worker threads for the kernel's hidden lines, named `solidcraft-hlr`. The browser build has
/// none: there the work runs on the calling thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Threads;

impl Workers for Threads {
    #[cfg(not(target_arch = "wasm32"))]
    fn run(&self, count: usize, work: &(dyn Fn() + Sync)) -> bool {
        // The kernels the caller asks, on its threads too.
        let kernels = solidcraft_kernel_api::asked::thread_kernels();
        let work = || kernels.within(work);
        std::thread::scope(|scope| {
            let started: Vec<_> =
                (0..count).filter_map(|_| std::thread::Builder::new().name("solidcraft-hlr".into()).spawn_scoped(scope, work).ok()).collect();
            let any = !started.is_empty();
            for worker in started {
                // A worker that panicked lost its items, which the kernel reports as an error.
                let _ = worker.join();
            }
            any
        })
    }

    #[cfg(target_arch = "wasm32")]
    fn run(&self, _count: usize, _work: &(dyn Fn() + Sync)) -> bool {
        false
    }
}

/// The application's [`Workers`] as the kernel's.
struct KernelWorkers<'a>(&'a dyn Workers);

impl k::Workers for KernelWorkers<'_> {
    fn run(&self, count: usize, work: &(dyn Fn() + Sync)) -> bool {
        self.0.run(count, work)
    }
}

fn kernel_options(o: &Options) -> k::Options {
    k::Options {
        tangent_edges: o.tangent_edges,
        freeform: o.freeform,
        trim_samples: o.trim_samples,
        max_tracks: o.max_tracks,
        max_rays: o.max_rays,
        threads: o.threads,
    }
}

fn error(e: k::HlrError) -> HlrError {
    match e {
        k::HlrError::Unsupported(what) => HlrError::Unsupported(what),
        k::HlrError::Budget(what) => HlrError::Budget(what),
        k::HlrError::Cancelled => HlrError::Cancelled,
        k::HlrError::Invalid(what) => HlrError::Invalid(what),
        k::HlrError::Internal(what) => HlrError::Internal(what),
    }
}

fn kernel_view(v: &View) -> k::View {
    k::View { x: v.x, y: v.y, d: v.d }
}

fn kernel_placement(p: &Placement) -> k::Placement {
    k::Placement { body: p.body, rotation: p.rotation, translation: p.translation }
}

fn visibility(v: k::Visibility) -> Visibility {
    match v {
        k::Visibility::Visible => Visibility::Visible,
        k::Visibility::Hidden => Visibility::Hidden,
        k::Visibility::Uncertain => Visibility::Uncertain,
    }
}

fn source(s: k::Source) -> Source {
    match s {
        k::Source::Edge { edge, tangent } => Source::Edge { edge, tangent },
        k::Source::Silhouette { face } => Source::Silhouette { face },
    }
}

fn stats(s: k::Stats) -> Stats {
    Stats {
        tracks: s.tracks,
        silhouettes: s.silhouettes,
        crossings: s.crossings,
        crossing_tests: s.crossing_tests,
        pieces: s.pieces,
        uncertain_pieces: s.uncertain_pieces,
        uncertain_uncovered: s.uncertain_uncovered,
        covered_pieces: s.covered_pieces,
        unexpected_transitions: s.unexpected_transitions,
        rays: s.rays,
        surface_ray_tests: s.surface_ray_tests,
        phase_ms: s.phase_ms,
    }
}

fn drawing(d: k::Drawing) -> Drawing {
    Drawing {
        lines: d
            .lines
            .into_iter()
            .map(|l| Line {
                placement: l.placement,
                source: source(l.source),
                pieces: l
                    .pieces
                    .into_iter()
                    .map(|p| Piece { t: p.t, visibility: visibility(p.visibility), covered: p.covered, geometry: p.geometry, accuracy: p.accuracy })
                    .collect(),
            })
            .collect(),
        unsupported: d.unsupported.into_iter().map(|u| Unsupported { placement: u.placement, face: u.face, reason: u.reason }).collect(),
        stats: stats(d.stats),
    }
}

/// The view looking along `d` with `up` up the screen ([`solidcore_ops::hlr::View::new`]).
///
/// # Errors
/// A direction or up of no direction, or parallel ones.
pub fn view(d: Vec3, up: Vec3) -> Result<View, HlrError> {
    let v = k::View::new(d, up).map_err(error)?;
    Ok(View { x: v.x, y: v.y, d: v.d })
}

/// The body `b` prepared for drawing ([`solidcore_ops::hlr::prepare`]).
///
/// # Errors
/// The kernel's refusal: a record it does not take, a kind of geometry it does not draw.
pub fn prepare(b: &Brep, opts: &Options) -> Result<Prepared, HlrError> {
    k::prepare(b, &kernel_options(opts)).map_err(error)
}

/// The body `b` prepared for the silhouettes of `face` alone, with what was prepared of it before
/// ([`solidcore_ops::hlr::prepare_face`]).
///
/// # Errors
/// As [`prepare`], or a `face` the body does not have.
pub fn prepare_face(b: &Brep, face: usize, prior: Option<&Prepared>, opts: &Options) -> Result<Prepared, HlrError> {
    k::prepare_face(b, face, prior, &kernel_options(opts)).map_err(error)
}

/// [`prepare`], polling `cancel` ([`solidcore_ops::hlr::prepare_cancellable`]).
///
/// # Errors
/// As [`prepare`], or cancelled.
pub fn prepare_cancellable(b: &Brep, opts: &Options, cancel: &dyn Fn() -> bool) -> Result<Prepared, HlrError> {
    k::prepare_cancellable(b, &kernel_options(opts), cancel).map_err(error)
}

/// [`prepare_cancellable`], or `None` for a body with a freeform face when `opts` leaves them
/// out ([`solidcore_ops::hlr::prepare_unless_freeform`]).
///
/// # Errors
/// As [`prepare_cancellable`].
pub fn prepare_unless_freeform(b: &Brep, opts: &Options, cancel: &dyn Fn() -> bool) -> Result<Option<Prepared>, HlrError> {
    k::prepare_unless_freeform(b, &kernel_options(opts), cancel).map_err(error)
}

/// [`prepare_unless_freeform`] of `body`'s record. A body another kernel holds has its record
/// made, and that read counted where this is asked from ([`crate::record_reads`]), until a kernel
/// answers hidden lines of the bodies it holds itself.
///
/// # Errors
/// As [`prepare_unless_freeform`].
#[track_caller]
pub fn prepare_body_unless_freeform(body: &crate::Body, opts: &Options, cancel: &dyn Fn() -> bool) -> Result<Option<Prepared>, HlrError> {
    let record = body.record();
    body.record_failed("hidden lines").map_err(|e| {
        log::warn!("{e}");
        HlrError::Invalid("body: the kernel that holds it gives no record")
    })?;
    prepare_unless_freeform(record, opts, cancel)
}

/// Apply the clips before tracing and resolving coincident hidden lines
/// ([`solidcore_ops::hlr::clip_silhouettes`]).
pub fn clip_silhouettes(prepared: &mut Prepared, clips: &[SilhouetteClip]) {
    k::clip_silhouettes(prepared, clips);
}

/// The hidden-line drawing of the scene ([`solidcore_ops::hlr::hidden_lines`]), its work on up
/// to [`Options::threads`] [`Threads`].
///
/// # Errors
/// The kernel's refusal: an invalid placement or view, a budget exceeded, cancelled.
pub fn hidden_lines(
    defs: &[Prepared],
    scene: &[Placement],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Drawing, HlrError> {
    hidden_lines_on(defs, scene, view, opts, cancel, &Threads)
}

/// [`hidden_lines`] on the threads `workers` runs ([`solidcore_ops::hlr::hidden_lines_on`]).
///
/// # Errors
/// As [`hidden_lines`].
pub fn hidden_lines_on(
    defs: &[Prepared],
    scene: &[Placement],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
    workers: &dyn Workers,
) -> Result<Drawing, HlrError> {
    hidden_lines_of_on(defs, scene, &[], view, opts, cancel, workers)
}

/// [`hidden_lines`] drawing the lines of only the placements `lines_of` marks (one flag per
/// placement; empty marks every one), the others only hiding what lies behind them: their lines
/// come back with no pieces or are left out, and the lines drawn are those of the whole drawing
/// ([`solidcore_ops::hlr::hidden_lines_of_on`]).
///
/// # Errors
/// As [`hidden_lines`], and a `lines_of` that is neither empty nor one flag per placement.
pub fn hidden_lines_of(
    defs: &[Prepared],
    scene: &[Placement],
    lines_of: &[bool],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Drawing, HlrError> {
    hidden_lines_of_on(defs, scene, lines_of, view, opts, cancel, &Threads)
}

/// [`hidden_lines_of`] on the threads `workers` runs ([`solidcore_ops::hlr::hidden_lines_of_on`]).
///
/// # Errors
/// As [`hidden_lines_of`].
pub fn hidden_lines_of_on(
    defs: &[Prepared],
    scene: &[Placement],
    lines_of: &[bool],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
    workers: &dyn Workers,
) -> Result<Drawing, HlrError> {
    let scene: Vec<k::Placement> = scene.iter().map(kernel_placement).collect();
    let k_view = kernel_view(view);
    let k_opts = kernel_options(opts);
    let k_workers = KernelWorkers(workers);
    k::hidden_lines_of_on(defs, &scene, lines_of, &k_view, &k_opts, cancel, &k_workers).map(drawing).map_err(error)
}

/// The silhouettes of `def`'s curved faces placed by `p` and seen in `view`
/// ([`solidcore_ops::hlr::silhouettes_on`]), its work on up to [`Options::threads`] [`Threads`].
///
/// # Errors
/// The kernel's refusal: an invalid placement or view, a budget exceeded.
pub fn silhouettes(def: &Prepared, p: &Placement, view: &View, opts: &Options) -> Result<Vec<Silhouette>, HlrError> {
    silhouettes_on(def, p, view, opts, &Threads)
}

/// [`silhouettes`] on the threads `workers` runs ([`solidcore_ops::hlr::silhouettes_on`]).
///
/// # Errors
/// As [`silhouettes`].
pub fn silhouettes_on(def: &Prepared, p: &Placement, view: &View, opts: &Options, workers: &dyn Workers) -> Result<Vec<Silhouette>, HlrError> {
    k::silhouettes_on(def, &kernel_placement(p), &kernel_view(view), &kernel_options(opts), &KernelWorkers(workers)).map(found).map_err(error)
}

/// [`silhouettes`] for face `face` alone, with the faces on its surface
/// ([`solidcore_ops::hlr::face_silhouettes_on`]): the others `def` has are not traced.
///
/// # Errors
/// As [`silhouettes`].
pub fn face_silhouettes(def: &Prepared, face: usize, p: &Placement, view: &View, opts: &Options) -> Result<Vec<Silhouette>, HlrError> {
    k::face_silhouettes_on(def, face, &kernel_placement(p), &kernel_view(view), &kernel_options(opts), &KernelWorkers(&Threads))
        .map(found)
        .map_err(error)
}

/// The kernel's silhouettes as the interface's.
fn found(silhouettes: Vec<k::Silhouette>) -> Vec<Silhouette> {
    silhouettes
        .into_iter()
        .map(|s| Silhouette { face: s.face, geometry: s.geometry, accuracy: s.accuracy, points: s.points, exact: s.exact })
        .collect()
}

/// A curve's accuracy on a view's paper: its deviation scaled as the view scales the curve
/// ([`scaled`] by the paper map's scale).
pub fn accuracy_on_paper(frame: &solidcraft_geom::drawing_view::ViewFrame, accuracy: CurveAccuracy) -> CurveAccuracy {
    scaled(accuracy, frame.paper_map().scale())
}

#[cfg(test)]
mod tests {
    /// kernel-api's limits and default options are solidcore's, number for number.
    #[test]
    fn the_interface_limits_and_defaults_are_the_kernels() {
        use solidcore_ops::hlr as k;
        assert_eq!((super::MAX_ITEMS, super::MAX_TRIM_SAMPLES, super::MAX_THREADS), (k::MAX_ITEMS, k::MAX_TRIM_SAMPLES, k::MAX_THREADS));
        assert_eq!(super::MAX_COORDINATE.to_bits(), k::MAX_COORDINATE.to_bits());
        let (api, kernel) = (super::Options::default(), k::Options::default());
        assert_eq!(
            (api.tangent_edges, api.freeform, api.trim_samples, api.max_tracks, api.max_rays, api.threads),
            (kernel.tangent_edges, kernel.freeform, kernel.trim_samples, kernel.max_tracks, kernel.max_rays, kernel.threads)
        );
    }

    /// A drawing's hidden lines (solidcore's) take as many items as a section: one aggregate limit.
    #[test]
    fn hidden_lines_share_the_section_item_limit() {
        use solidcraft_geom::section::MAX_ITEMS;
        assert_eq!(super::MAX_ITEMS, MAX_ITEMS);
        assert_eq!(super::Options::default().max_tracks, MAX_ITEMS);
    }

    /// On a 2:1 view a bound doubles, and an analytic curve stays analytic.
    #[test]
    fn an_accuracy_on_paper_scales_with_the_view() {
        use solidcore_record::Vec2;
        use solidcraft_geom::drawing_view::{NamedView, ViewFrame};
        use solidcraft_geom::section::CurveAccuracy;
        let frame = ViewFrame::new(NamedView::Front.basis(), "2:1".parse().unwrap(), Vec2::new(50.0, 10.0), Vec2::new(210.0, 148.5)).unwrap();
        let bounded = CurveAccuracy::Bounded { max_deviation_mm: 0.01 };
        assert_eq!(super::accuracy_on_paper(&frame, bounded), CurveAccuracy::Bounded { max_deviation_mm: 0.02 });
        assert_eq!(super::accuracy_on_paper(&frame, CurveAccuracy::Analytic), CurveAccuracy::Analytic);
    }

    /// A body another kernel holds is prepared from the record it exports, the same as
    /// solidcore's body of that record, and the read is counted where the preparing was asked.
    #[test]
    fn a_held_body_is_prepared_from_its_record_counted_where_asked() {
        use solidcraft_kernel_api::{BackendError, BackendId, Exported, HeldBody};
        #[derive(Debug)]
        struct Gives(solidcore_record::brep::Brep);
        impl HeldBody for Gives {
            fn backend(&self) -> BackendId {
                BackendId("gives")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.0.clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
        }
        let solid = crate::box_solid(solidcore_record::Vec3::new(0.0, 0.0, 0.0), solidcore_record::Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = crate::Body::held(std::sync::Arc::new(Gives(solid.record().clone())));
        let opts = super::Options::default();
        let want = super::prepare_unless_freeform(solid.record(), &opts, &|| false).unwrap().unwrap();
        let got = super::prepare_body_unless_freeform(&held, &opts, &|| false).unwrap().unwrap();
        let line = line!() - 1;
        assert_eq!(got.report.edges, want.report.edges);
        let here = crate::record_reads().sites.into_iter().find(|s| s.file == file!() && s.line == line);
        assert!(here.is_some_and(|s| s.reads == 1), "the read is counted where it was asked");
    }

    /// A face asked for twice is prepared once, for clones too, and the whole record is used once
    /// it is made. A mesh body has nothing to prepare.
    #[test]
    fn a_face_prepared_for_its_outline_is_kept_until_the_whole_is_made() {
        use std::sync::Arc;
        let solid = crate::box_solid(solidcore_record::Vec3::new(0.0, 0.0, 0.0), solidcore_record::Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let first = solid.outline_prepared_for(0).unwrap();
        assert!(first.prepared_face(0) && !first.prepared_face(1));
        assert!(Arc::ptr_eq(&first, &solid.clone().outline_prepared_for(0).unwrap()));
        let both = solid.outline_prepared_for(1).unwrap();
        assert!(both.prepared_face(0) && both.prepared_face(1) && !both.prepared_face(2));
        let whole: *const super::Prepared = solid.outline_prepared().unwrap();
        assert!(std::ptr::eq(whole, Arc::as_ptr(&solid.outline_prepared_for(2).unwrap())));
        let corners = [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)];
        let corners = corners.map(|(x, y, z)| solidcore_record::Vec3::new(x, y, z));
        let mesh = crate::meshbody::mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]).unwrap();
        assert!(mesh.is_mesh() && mesh.outline_prepared_for(0).is_none());
    }
}
