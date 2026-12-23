//! A [`HeldKernel`] exported through the C ABI ([`solidcraft_kernel_abi`]): the guest side.
//!
//! A kernel library links this crate and defines its entry with [`export_kernel!`]:
//!
//! ```ignore
//! solidcraft_kernel_abi_export::export_kernel!("solidcore-dylib", || std::sync::Arc::new(MyKernel));
//! ```
//!
//! Every entry runs the kernel under `catch_unwind`: a panic comes back as
//! [`status::PANIC`] with its message, and never unwinds into the host. Bodies are held here as
//! `Box<Arc<dyn HeldBody>>` behind the opaque handle; the host only passes the pointer back.
#![allow(unsafe_code)]

use std::ffi::c_char;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};

use solidcraft_kernel_abi::{
    ABI_MAJOR, ABI_MINOR, SckBody, SckBytes, SckFaceHit, SckHeader, SckMass, SckMesh, SckObj, SckPredicate, SckPrimitive, SckStatus, caps, op,
    primitive, query, status,
};
use solidcraft_kernel_api::{BackendError, BoolOp, FilletTurn, HeldBody, HeldCurve, HeldKernel, HeldMesh, HeldQueries, Primitive, StoredBody, Vec3};

/// The kernel this library exports, made once on the first entry call.
static KERNEL: OnceLock<Arc<dyn HeldKernel>> = OnceLock::new();
/// The table handed to the host, built once.
static TABLE: OnceLock<SckKernelV1> = OnceLock::new();

/// Defines the library's entry symbol (`solidcraft_kernel_v1`) exporting the kernel `make`
/// builds, named `name`, at the calling crate's version.
#[macro_export]
macro_rules! export_kernel {
    ($name:literal, $make:expr) => {
        $crate::export_kernel!($name, $make, || None);
    };
    ($name:literal, $make:expr, $stop:expr) => {
        $crate::export_kernel!($name, $make, $stop, |_| {});
    };
    ($name:literal, $make:expr, $stop:expr, $rigor:expr) => {
        $crate::export_kernel!($name, $make, $stop, $rigor, |_, _, f| {
            f();
            $crate::ValidationRecorded::default()
        });
    };
    ($name:literal, $make:expr, $stop:expr, $rigor:expr, $validating:expr) => {
        /// The library's one entry ([`solidcraft_kernel_abi::ENTRY_SYMBOL`]).
        #[unsafe(no_mangle)]
        #[allow(unsafe_code)]
        pub unsafe extern "C" fn solidcraft_kernel_v1(host_major: u32, host_minor: u32, host: *const $crate::SckHost) -> *const $crate::SckKernelV1 {
            $crate::set_stop_maker($stop);
            $crate::set_rigor_tell($rigor);
            $crate::set_validating($validating);
            // SAFETY: the host passes its table, alive as long as the program, or null.
            unsafe {
                $crate::entry(
                    host_major,
                    host_minor,
                    host,
                    concat!($name, "\0"),
                    concat!(env!("CARGO_PKG_VERSION"), "\0"),
                    concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"), "\0"),
                    $make,
                )
            }
        }
    };
}

pub use solidcraft_kernel_abi::{SckHost, SckKernelV1};

/// The entry's body ([`export_kernel!`]): the table, or null for a host of another major version.
/// The strings end in NUL.
///
/// # Safety
/// `host` is null or the host's table, alive as long as the program (the ABI's promise).
pub unsafe fn entry(
    host_major: u32,
    _host_minor: u32,
    host: *const SckHost,
    name: &'static str,
    version: &'static str,
    build: &'static str,
    make: impl FnOnce() -> Arc<dyn HeldKernel>,
) -> *const SckKernelV1 {
    if host_major != ABI_MAJOR {
        return std::ptr::null();
    }
    // SAFETY: the host's table lives as long as the program (the ABI's promise).
    if let Some(host) = unsafe { host.as_ref() }
        && host.size as usize >= std::mem::size_of::<SckHost>()
    {
        let _ = HOST.set(HostRef(host));
        let _ = log::set_logger(&FORWARD);
        log::set_max_level(log::LevelFilter::Info);
    }
    let made = catch_unwind(AssertUnwindSafe(|| {
        KERNEL.get_or_init(make);
    }));
    if made.is_err() {
        return std::ptr::null();
    }
    TABLE.get_or_init(|| table(name, version, build)) as *const SckKernelV1
}

fn kernel() -> &'static dyn HeldKernel {
    // `entry` sets it before it hands out the table, and no function is reachable without it.
    match KERNEL.get() {
        Some(k) => k.as_ref(),
        None => &NoKernel,
    }
}

/// Stands in for a kernel never made (unreachable: the table is only handed out after it is).
#[derive(Debug)]
struct NoKernel;
impl HeldKernel for NoKernel {
    fn backend(&self) -> solidcraft_kernel_api::BackendId {
        solidcraft_kernel_api::BackendId("none")
    }
}

fn table(name: &'static str, version: &'static str, build: &'static str) -> SckKernelV1 {
    SckKernelV1 {
        header: SckHeader {
            abi_major: ABI_MAJOR,
            abi_minor: ABI_MINOR,
            size: u32::try_from(std::mem::size_of::<SckKernelV1>()).unwrap_or(u32::MAX),
            _reserved: 0,
            caps: caps::PRIMITIVE
                | caps::BOOLEAN
                | caps::FILLET
                | caps::TESSELLATE
                | caps::STORE
                | caps::EXPORT_RECORD
                | caps::MASS
                | caps::CHECK
                | caps::MOVE
                | caps::RAY
                | caps::QUERY
                | caps::CALL,
            name: name.as_ptr().cast::<c_char>(),
            version: version.as_ptr().cast::<c_char>(),
            build: build.as_ptr().cast::<c_char>(),
        },
        ping,
        bytes_free,
        mesh_free,
        body_release,
        kernel_primitive,
        kernel_boolean,
        kernel_fillet,
        kernel_fillet_removing,
        kernel_fillet_each,
        kernel_restore,
        body_bounds,
        body_counts,
        body_tolerance,
        body_is_sheet,
        body_mass,
        body_tessellate,
        body_store,
        body_export,
        body_check,
        body_moved,
        body_transformed,
        body_ray,
        body_query,
        obj_call,
        obj_release,
        curve_eval,
        kernel_call,
        abandon_handed,
        profile,
    }
}

// --- The host: its log, and the stop over each call ---------------------------------------------

/// The host's table, `'static` by the ABI's promise.
struct HostRef(&'static SckHost);
// SAFETY: the table is the host's static data and its functions may be called from any thread.
unsafe impl Send for HostRef {}
// SAFETY: as for Send.
unsafe impl Sync for HostRef {}

static HOST: OnceLock<HostRef> = OnceLock::new();

/// The library's `log` records, sent to the host's log.
struct Forward;
static FORWARD: Forward = Forward;

impl log::Log for Forward {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        HOST.get().is_some()
    }
    fn log(&self, record: &log::Record<'_>) {
        thread_local! {
            /// Set while a record is with the host: a host that logs through this same logger
            /// (the library linked into the host's own program, as the tests link it) would
            /// otherwise send it round for ever.
            static FORWARDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        if FORWARDING.with(|f| f.replace(true)) {
            return;
        }
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                FORWARDING.with(|f| f.set(false));
            }
        }
        let _done = Done;
        let Some(HostRef(host)) = HOST.get() else { return };
        let msg = record.args().to_string();
        let target = record.target();
        let level = record.level() as u32;
        // SAFETY: the host's function with readable strings.
        unsafe { (host.log)(level, target.as_ptr(), target.len(), msg.as_ptr(), msg.len()) };
    }
    fn flush(&self) {}
}

/// How the kernel runs one call so it can be stopped from outside: the stop the library made for
/// that call ([`set_stop_maker`]).
pub trait CallStop: Send + Sync {
    /// Stops the work running under it.
    fn stop(&self);
    /// Runs `f` with this stop over the kernel's work.
    fn run(&self, f: &mut dyn FnMut());
}

type StopMaker = fn() -> Option<Arc<dyn CallStop>>;
static STOP_MAKER: OnceLock<StopMaker> = OnceLock::new();

/// The kernel's way of making a stop for one call ([`export_kernel!`]'s third argument). A
/// kernel with none cannot be stopped mid-call: the host's stop then only takes effect between
/// calls.
pub fn set_stop_maker(make: StopMaker) {
    let _ = STOP_MAKER.set(make);
}

/// The calls the host may stop, watched by the bridge thread while any runs.
struct Watched {
    next: u64,
    calls: Vec<(u64, usize, Arc<dyn CallStop>)>,
}

static WATCHED: std::sync::Mutex<Watched> = std::sync::Mutex::new(Watched { next: 0, calls: Vec::new() });
static WAKE: std::sync::Condvar = std::sync::Condvar::new();
static BRIDGE: OnceLock<()> = OnceLock::new();

/// The bridge: every 2 ms while calls run, polls each one's host stop and stops it when the host
/// did. It holds the lock while it polls, so a call that left the list is never polled again.
fn bridge() {
    let Some(HostRef(host)) = HOST.get() else { return };
    let mut w = WATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    loop {
        while w.calls.is_empty() {
            w = WAKE.wait(w).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        w.calls.retain(|(_, ctx, stop)| {
            // SAFETY: `ctx` is a live host stop: its call is still in the list.
            let stopped = unsafe { (host.stop_poll)(*ctx as *mut std::ffi::c_void) } != 0;
            if stopped {
                stop.stop();
            }
            !stopped
        });
        drop(w);
        std::thread::sleep(std::time::Duration::from_millis(2));
        w = WATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

/// Runs `f` under the host's stop over this call, when there is one and the kernel can be stopped.
/// `None` only if the kernel's stop never ran `f` (a broken [`CallStop::run`]).
fn stoppable<R>(f: impl FnOnce() -> R) -> Option<R> {
    let (Some(HostRef(host)), Some(make)) = (HOST.get(), STOP_MAKER.get()) else { return Some(f()) };
    // SAFETY: the host's function, on the calling thread.
    let ctx = unsafe { (host.stop_begin)() };
    if ctx.is_null() {
        return Some(f());
    }
    let Some(stop) = make() else {
        // SAFETY: given back once.
        unsafe { (host.stop_end)(ctx) };
        return Some(f());
    };
    BRIDGE.get_or_init(|| {
        let _ = std::thread::Builder::new().name("kernel-lib-stop".to_owned()).spawn(bridge);
    });
    // Stopped already: stop at the kernel's first check.
    // SAFETY: a live host stop.
    if unsafe { (host.stop_poll)(ctx) } != 0 {
        stop.stop();
    }
    let id = {
        let mut w = WATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        w.next += 1;
        let id = w.next;
        w.calls.push((id, ctx as usize, stop.clone()));
        id
    };
    WAKE.notify_one();
    /// Takes the call out of the bridge's list and gives the host's stop back, also on a panic.
    struct Leave(u64, usize, &'static SckHost);
    impl Drop for Leave {
        fn drop(&mut self) {
            WATCHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).calls.retain(|(i, _, _)| *i != self.0);
            // SAFETY: given back once; the bridge no longer holds it.
            unsafe { (self.2.stop_end)(self.1 as *mut std::ffi::c_void) };
        }
    }
    let _leave = Leave(id, ctx as usize, host);
    let mut f = Some(f);
    let mut out = None;
    stop.run(&mut || {
        if let Some(f) = f.take() {
            out = Some(f());
        }
    });
    out
}

unsafe extern "C" fn ping() -> SckStatus {
    status::OK
}

// --- Memory -----------------------------------------------------------------------------------

/// `v` handed to the host; freed by [`bytes_free`].
fn bytes_out(v: Vec<u8>) -> SckBytes {
    let mut v = std::mem::ManuallyDrop::new(v);
    SckBytes { ptr: v.as_mut_ptr(), len: v.len(), cap: v.capacity() }
}

unsafe extern "C" fn bytes_free(bytes: SckBytes) {
    if !bytes.ptr.is_null() {
        // SAFETY: made by `bytes_out` from a Vec<u8> with these parts.
        drop(unsafe { Vec::from_raw_parts(bytes.ptr, bytes.len, bytes.cap) });
    }
}

/// A body handed to the host; freed by [`body_release`].
fn body_out(body: Arc<dyn HeldBody>) -> *mut SckBody {
    LIVE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Box::into_raw(Box::new(body)).cast::<SckBody>()
}

/// Handles handed to the host and not yet released: bodies and objects.
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many handles (bodies and objects) the host holds now. For tests: every handle comes back.
#[doc(hidden)]
#[must_use]
pub fn live_handles() -> usize {
    LIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// A handle a CBOR answer handed out ([`HANDED`]).
enum Handed {
    Body(*mut SckBody),
    Obj(*mut SckObj),
}

thread_local! {
    /// The handles the last call on this thread handed out inside its CBOR answer: what
    /// [`abandon_handed`] releases when the host cannot read that answer, so none leaks.
    static HANDED: std::cell::RefCell<Vec<Handed>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A new call starts: the last call's answer was read.
fn handed_reset() {
    HANDED.with(|h| h.borrow_mut().clear());
}

/// The host could not read the last answer of this thread's call: the handles in it are
/// released, as the host would have released them.
unsafe extern "C" fn abandon_handed() {
    let handed = HANDED.with(|h| std::mem::take(&mut *h.borrow_mut()));
    for h in handed {
        match h {
            // SAFETY: handles this thread's last call made and the host never took.
            Handed::Body(b) => unsafe { body_release(b) },
            // SAFETY: as for the bodies.
            Handed::Obj(o) => unsafe { obj_release(o) },
        }
    }
}

/// The body behind a handle the host passed back.
///
/// # Safety
/// `p` must be a live handle from [`body_out`].
unsafe fn body_ref<'a>(p: *const SckBody) -> Option<&'a Arc<dyn HeldBody>> {
    // SAFETY: the caller's.
    unsafe { p.cast::<Arc<dyn HeldBody>>().as_ref() }
}

unsafe extern "C" fn body_release(body: *mut SckBody) {
    if !body.is_null() {
        // SAFETY: made by `body_out`; the host releases each handle once.
        drop(unsafe { Box::from_raw(body.cast::<Arc<dyn HeldBody>>()) });
        LIVE.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The arrays of a mesh handed to the host, kept alive until [`mesh_free`]. A `Vec`'s buffer does
/// not move when the `Vec` does, so the pointers the host reads stay valid here.
struct MeshOwner {
    _points: (Vec<[f64; 3]>, Vec<[f64; 3]>),
    _corners: (Vec<[u32; 3]>, Vec<u64>),
    _edge_points: Vec<[f64; 3]>,
    _edge_offsets: Vec<usize>,
    _edge_faces: Vec<u64>,
    _edge_face_offsets: Vec<usize>,
    _edge_ids: Vec<u64>,
    _flags: [Vec<u8>; 3],
}

/// `mesh`'s arrays laid out for the host in `out`: they move, nothing is computed.
fn mesh_out(mesh: HeldMesh, out: &mut SckMesh) {
    let HeldMesh { positions, normals, triangles, tri_face, edges, edge_faces, edge_ids, seams, smooth, sharp } = mesh;
    let mut edge_points = Vec::new();
    let mut edge_offsets = vec![0usize];
    for e in &edges {
        edge_points.extend_from_slice(e);
        edge_offsets.push(edge_points.len());
    }
    let mut faces_flat = Vec::new();
    let mut edge_face_offsets = vec![0usize];
    for f in &edge_faces {
        faces_flat.extend_from_slice(f);
        edge_face_offsets.push(faces_flat.len());
    }
    let flags = |v: &[bool]| v.iter().map(|&b| u8::from(b)).collect::<Vec<u8>>();
    let (seams, smooth, sharp) = (flags(&seams), flags(&smooth), flags(&sharp));
    *out = SckMesh {
        owner: std::ptr::null_mut(),
        positions: positions.as_ptr(),
        normals: normals.as_ptr(),
        n_positions: positions.len().min(normals.len()),
        triangles: triangles.as_ptr(),
        tri_face: tri_face.as_ptr(),
        n_triangles: triangles.len().min(tri_face.len()),
        edge_points: edge_points.as_ptr(),
        n_edge_points: edge_points.len(),
        edge_offsets: edge_offsets.as_ptr(),
        edge_faces: faces_flat.as_ptr(),
        n_edge_faces: faces_flat.len(),
        edge_face_offsets: edge_face_offsets.as_ptr(),
        n_edges: edges.len().min(edge_faces.len()),
        edge_ids: edge_ids.as_ptr(),
        n_edge_ids: edge_ids.len(),
        seams: seams.as_ptr(),
        n_seams: seams.len(),
        smooth: smooth.as_ptr(),
        n_smooth: smooth.len(),
        sharp: sharp.as_ptr(),
        n_sharp: sharp.len(),
    };
    let owner = Box::new(MeshOwner {
        _points: (positions, normals),
        _corners: (triangles, tri_face),
        _edge_points: edge_points,
        _edge_offsets: edge_offsets,
        _edge_faces: faces_flat,
        _edge_face_offsets: edge_face_offsets,
        _edge_ids: edge_ids,
        _flags: [seams, smooth, sharp],
    });
    out.owner = Box::into_raw(owner).cast();
}

unsafe extern "C" fn mesh_free(mesh: *mut SckMesh) {
    // SAFETY: the host passes back the mesh `body_tessellate` filled, once.
    let Some(mesh) = (unsafe { mesh.as_mut() }) else { return };
    if !mesh.owner.is_null() {
        // SAFETY: made by `mesh_out`.
        drop(unsafe { Box::from_raw(mesh.owner.cast::<MeshOwner>()) });
    }
    *mesh = SckMesh::empty();
}

// --- Errors and the guard ---------------------------------------------------------------------

fn status_of(e: &BackendError) -> SckStatus {
    match e {
        BackendError::Invalid(_) => status::INVALID,
        BackendError::Unsupported(_) => status::UNSUPPORTED,
        BackendError::TooLarge { .. } => status::TOO_LARGE,
        BackendError::NoRoom { .. } => status::NO_ROOM,
        BackendError::Numerical(_) => status::NUMERICAL,
        BackendError::InvalidResult(_) => status::INVALID_RESULT,
        BackendError::Failed(_) => status::FAILED,
        BackendError::ContactUndecided(_) => status::CONTACT_UNDECIDED,
        BackendError::Cancelled(_) => status::CANCELLED,
        BackendError::Internal(_) => status::PANIC,
        BackendError::Exchange(_) => status::EXCHANGE,
    }
}

/// The message a kind carries (the variant's own text, without the kind's prefix).
fn message_of(e: &BackendError) -> String {
    match e {
        BackendError::Invalid(m)
        | BackendError::Unsupported(m)
        | BackendError::Numerical(m)
        | BackendError::InvalidResult(m)
        | BackendError::Failed(m)
        | BackendError::ContactUndecided(m)
        | BackendError::Cancelled(m)
        | BackendError::Internal(m)
        | BackendError::Exchange(m) => m.clone(),
        BackendError::TooLarge { why, .. } | BackendError::NoRoom { why, .. } => why.clone(),
    }
}

/// What a call ran into: the kernel's `None`, or its error.
enum Fail {
    NotTaken,
    Error(BackendError),
}

impl From<BackendError> for Fail {
    fn from(e: BackendError) -> Fail {
        Fail::Error(e)
    }
}

/// Runs `f`, catching a panic, and writes an error's message to `err`. A body question: never
/// stopped mid-call.
fn guard(call: &str, err: *mut SckBytes, f: impl FnOnce() -> Result<(), Fail>) -> SckStatus {
    handed_reset();
    finish(call, err, catch_unwind(AssertUnwindSafe(|| at_host_rigor(f))))
}

/// How the kernel is told the rigor its work on this thread runs at, as it is set and as it is
/// restored (solidcore's `set_thread_rigor`): [`export_kernel!`]'s fourth argument. Without one
/// the kernel reads kernel-api's thread rigor alone.
pub type RigorTell = fn(solidcraft_kernel_api::Rigor);
static RIGOR_TELL: OnceLock<RigorTell> = OnceLock::new();

/// The kernel's way of being told the rigor ([`export_kernel!`]).
pub fn set_rigor_tell(tell: RigorTell) {
    let _ = RIGOR_TELL.set(tell);
}

/// Runs `f` at the rigor of the host's work on the calling thread, as a compiled-in kernel reads it
/// from the thread it is called on. A host without the service leaves the thread's own rigor
/// (certified, the default).
fn at_host_rigor<R>(f: impl FnOnce() -> R) -> R {
    let Some(HostRef(host)) = HOST.get() else { return f() };
    // SAFETY: the host's function, on the calling thread.
    let rigor = match unsafe { (host.rigor)() } {
        1 => solidcraft_kernel_api::Rigor::Fast,
        _ => solidcraft_kernel_api::Rigor::Certified,
    };
    let tell = RIGOR_TELL.get().copied();
    solidcraft_kernel_api::rigor::with_rigor_told(
        rigor,
        |r| {
            if let Some(tell) = tell {
                tell(r);
            }
        },
        f,
    )
}

pub use solidcraft_kernel_api::validation::{Recorded as ValidationRecorded, Validation};

/// How the kernel runs an operation in a validation scope (`mode`, and whether it records under
/// `Off`), and what its steps did there: solidcore's `validating_recorded`
/// ([`export_kernel!`]'s fifth argument). Without one the kernel's steps run as outside any scope.
pub type Validating = fn(Validation, bool, &mut dyn FnMut()) -> ValidationRecorded;
static VALIDATING: OnceLock<Validating> = OnceLock::new();

/// The kernel's way of running work in a validation scope ([`export_kernel!`]).
pub fn set_validating(run: Validating) {
    let _ = VALIDATING.set(run);
}

/// Runs `f` in the host's validation scope over the calling thread, and tells the host what its
/// steps left for the end of the feature: as a compiled-in kernel's steps read and mark the scope
/// on the thread they run on. `None` only if the kernel's runner never ran `f`, as
/// [`stoppable`]'s `None`.
fn in_host_validation<R>(f: impl FnOnce() -> Option<R>) -> Option<R> {
    let (Some(HostRef(host)), Some(run)) = (HOST.get(), VALIDATING.get()) else { return f() };
    // SAFETY: the host's function, on the calling thread.
    let (mode, record) = match unsafe { (host.validation)() } {
        1 => (Validation::EachStep, false),
        2 => (Validation::EachFeature, false),
        3 => (Validation::Off, false),
        4 => (Validation::Off, true),
        _ => return f(),
    };
    let mut f = Some(f);
    let mut out = None;
    let recorded = run(mode, record, &mut || {
        if let Some(f) = f.take() {
            out = Some(f());
        }
    });
    // SAFETY: the host's function, on the calling thread.
    unsafe {
        if recorded.deferred {
            (host.validation_note)(1);
        }
        if recorded.diverged {
            (host.validation_note)(2);
        }
    }
    match (out, f) {
        (Some(out), _) => out,
        // A runner that never ran the work: run it outside the scope.
        (None, Some(f)) => f(),
        (None, None) => None,
    }
}

/// [`guard`] for an operation: run under the host's stop over the call ([`stoppable`]).
fn guard_op(call: &str, err: *mut SckBytes, f: impl FnOnce() -> Result<(), Fail>) -> SckStatus {
    handed_reset();
    let ran = catch_unwind(AssertUnwindSafe(|| {
        at_host_rigor(|| in_host_validation(|| stoppable(f)))
            .unwrap_or_else(|| Err(Fail::Error(BackendError::Failed(format!("{call}: the kernel's stop did not run the call")))))
    }));
    finish(call, err, ran)
}

fn finish(call: &str, err: *mut SckBytes, ran: std::thread::Result<Result<(), Fail>>) -> SckStatus {
    let (code, message) = match ran {
        Ok(Ok(())) => return status::OK,
        Ok(Err(Fail::NotTaken)) => return status::NOT_TAKEN,
        Ok(Err(Fail::Error(e))) => (status_of(&e), message_of(&e)),
        Err(payload) => {
            let what = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic with no message".to_owned());
            (status::PANIC, format!("the kernel panicked in {call}: {what}"))
        }
    };
    // SAFETY: the host passes a writable SckBytes or null.
    if let Some(err) = unsafe { err.as_mut() } {
        *err = bytes_out(message.into_bytes());
    }
    code
}

/// The kernel's `Option<Result<T>>` as the guard's result.
fn taken<T>(r: Option<Result<T, BackendError>>) -> Result<T, Fail> {
    match r {
        None => Err(Fail::NotTaken),
        Some(r) => r.map_err(Fail::Error),
    }
}

/// Writes `v` through `out` when it is not null.
fn put<T>(out: *mut T, v: T) {
    // SAFETY: the host passes a writable pointer or null.
    if let Some(o) = unsafe { out.as_mut() } {
        *o = v;
    }
}

fn invalid(what: &str) -> Fail {
    Fail::Error(BackendError::Invalid(format!("{what}: a null or unknown handle")))
}

// --- Operations -------------------------------------------------------------------------------

fn v3(v: &[f64]) -> Vec3 {
    Vec3 { x: v[0], y: v[1], z: v[2] }
}

fn primitive_of(p: &SckPrimitive) -> Result<Primitive, Fail> {
    let v = &p.v;
    Ok(match p.kind {
        primitive::BOX => Primitive::Box { a: v3(&v[0..3]), b: v3(&v[3..6]) },
        primitive::CYLINDER => Primitive::Cylinder { base: v3(&v[0..3]), axis: v3(&v[3..6]), radius: v[6], height: v[7] },
        primitive::SPHERE => Primitive::Sphere { center: v3(&v[0..3]), radius: v[3] },
        primitive::TORUS => Primitive::Torus { center: v3(&v[0..3]), major: v[3], minor: v[4] },
        primitive::WEDGE => Primitive::Wedge { corner: v3(&v[0..3]), size: v3(&v[3..6]), top_x: [v[6], v[7]], top_z: [v[8], v[9]] },
        _ => return Err(Fail::NotTaken),
    })
}

unsafe extern "C" fn kernel_primitive(p: *const SckPrimitive, out: *mut *mut SckBody, err: *mut SckBytes) -> SckStatus {
    guard_op("primitive", err, || {
        // SAFETY: the host passes a readable primitive or null.
        let p = unsafe { p.as_ref() }.ok_or_else(|| invalid("primitive"))?;
        let body = taken(kernel().primitive(&primitive_of(p)?))?;
        put(out, body_out(body));
        Ok(())
    })
}

unsafe extern "C" fn kernel_boolean(a: *const SckBody, b: *const SckBody, op: u32, out: *mut *mut SckBody, err: *mut SckBytes) -> SckStatus {
    guard_op("boolean", err, || {
        // SAFETY: handles from `body_out`.
        let (a, b) = unsafe { (body_ref(a), body_ref(b)) };
        let (a, b) = (a.ok_or_else(|| invalid("boolean"))?, b.ok_or_else(|| invalid("boolean"))?);
        let op = match op {
            0 => BoolOp::Union,
            1 => BoolOp::Cut,
            2 => BoolOp::Intersect,
            _ => return Err(Fail::Error(BackendError::Invalid(format!("boolean op {op}")))),
        };
        let left = taken(kernel().boolean(a.as_ref(), b.as_ref(), op))?;
        put(out, left.map_or(std::ptr::null_mut(), body_out));
        Ok(())
    })
}

unsafe extern "C" fn kernel_fillet(
    body: *const SckBody,
    edges: *const [f64; 3],
    n: usize,
    radius: f64,
    turn: u32,
    out: *mut *mut SckBody,
    err: *mut SckBytes,
) -> SckStatus {
    guard_op("fillet", err, || {
        // SAFETY: a handle from `body_out`.
        let body = unsafe { body_ref(body) }.ok_or_else(|| invalid("fillet"))?;
        let picks: &[[f64; 3]] = if n == 0 || edges.is_null() {
            &[]
        } else {
            // SAFETY: the host passes `n` readable points.
            unsafe { std::slice::from_raw_parts(edges, n) }
        };
        let picks: Vec<Vec3> = picks.iter().map(|p| v3(p)).collect();
        let made = taken(kernel().fillet(body.as_ref(), &picks, radius, turn_of(turn)?))?;
        put(out, body_out(made));
        Ok(())
    })
}

fn turn_of(turn: u32) -> Result<FilletTurn, Fail> {
    Ok(match turn {
        0 => FilletTurn::Mitre,
        1 => FilletTurn::Swept,
        2 => FilletTurn::Auto,
        3 => FilletTurn::MitreFirst,
        _ => return Err(Fail::Error(BackendError::Invalid(format!("fillet turn {turn}")))),
    })
}

/// # Safety
/// `p` points to `n` readable items, or is null.
unsafe fn items<'a, T>(p: *const T, n: usize) -> &'a [T] {
    if p.is_null() || n == 0 {
        &[]
    } else {
        // SAFETY: the caller's.
        unsafe { std::slice::from_raw_parts(p, n) }
    }
}

unsafe extern "C" fn kernel_fillet_removing(
    body: *const SckBody,
    edges: *const [f64; 3],
    n: usize,
    radius: f64,
    turn: u32,
    out: *mut *mut SckBody,
    gone: *mut SckBytes,
    err: *mut SckBytes,
) -> SckStatus {
    guard_op("fillet_removing", err, || {
        // SAFETY: a handle from `body_out`; `n` readable points.
        let (body, picks) = unsafe { (body_ref(body), items(edges, n)) };
        let body = body.ok_or_else(|| invalid("fillet_removing"))?;
        let picks: Vec<Vec3> = picks.iter().map(|p| v3(p)).collect();
        let (made, removed) = taken(kernel().fillet_removing(body.as_ref(), &picks, radius, turn_of(turn)?))?;
        let mut bytes = Vec::with_capacity(removed.len() * 24);
        for p in removed {
            for c in [p.x, p.y, p.z] {
                bytes.extend_from_slice(&c.to_ne_bytes());
            }
        }
        put(out, body_out(made));
        put(gone, bytes_out(bytes));
        Ok(())
    })
}

unsafe extern "C" fn kernel_fillet_each(
    body: *const SckBody,
    edges: *const [f64; 3],
    radii: *const f64,
    n: usize,
    turn: u32,
    out: *mut *mut SckBody,
    err: *mut SckBytes,
) -> SckStatus {
    guard_op("fillet_each", err, || {
        // SAFETY: a handle from `body_out`; `n` readable points and radii.
        let (body, picks, radii) = unsafe { (body_ref(body), items(edges, n), items(radii, n)) };
        let body = body.ok_or_else(|| invalid("fillet_each"))?;
        let picks: Vec<Vec3> = picks.iter().map(|p| v3(p)).collect();
        let made = taken(kernel().fillet_each(body.as_ref(), &picks, radii, turn_of(turn)?))?;
        put(out, body_out(made));
        Ok(())
    })
}

/// # Safety
/// `p` points to `len` readable bytes, or is null with `len` 0.
unsafe fn slice_in<'a>(p: *const u8, len: usize) -> &'a [u8] {
    if p.is_null() || len == 0 {
        &[]
    } else {
        // SAFETY: the caller's.
        unsafe { std::slice::from_raw_parts(p, len) }
    }
}

unsafe extern "C" fn kernel_restore(
    version: *const u8,
    version_len: usize,
    bytes: *const u8,
    len: usize,
    out: *mut *mut SckBody,
    err: *mut SckBytes,
) -> SckStatus {
    guard_op("restore", err, || {
        // SAFETY: the host passes readable slices.
        let (version, bytes) = unsafe { (slice_in(version, version_len), slice_in(bytes, len)) };
        let stored = StoredBody { version: String::from_utf8_lossy(version).into_owned(), bytes: bytes.to_vec() };
        let body = taken(kernel().restore(&stored))?;
        put(out, body_out(body));
        Ok(())
    })
}

// --- Questions --------------------------------------------------------------------------------

/// Runs `f` on the body behind `body`: NOT_TAKEN for `None`, an error for a bad handle.
fn on_body(call: &str, body: *const SckBody, err: *mut SckBytes, f: impl FnOnce(&dyn HeldBody) -> Result<(), Fail>) -> SckStatus {
    guard(call, err, || {
        // SAFETY: a handle from `body_out`.
        let body = unsafe { body_ref(body) }.ok_or_else(|| invalid(call))?;
        f(body.as_ref())
    })
}

fn some<T>(v: Option<T>) -> Result<T, Fail> {
    v.ok_or(Fail::NotTaken)
}

unsafe extern "C" fn body_bounds(body: *const SckBody, out: *mut [[f64; 3]; 2]) -> SckStatus {
    on_body("bounds", body, std::ptr::null_mut(), |b| {
        put(out, some(b.bounds())?);
        Ok(())
    })
}

unsafe extern "C" fn body_counts(body: *const SckBody, faces: *mut usize, edges: *mut usize) -> SckStatus {
    on_body("counts", body, std::ptr::null_mut(), |b| {
        let (f, e) = some(b.counts())?;
        put(faces, f);
        put(edges, e);
        Ok(())
    })
}

unsafe extern "C" fn body_tolerance(body: *const SckBody, out: *mut f64) -> SckStatus {
    on_body("tolerance", body, std::ptr::null_mut(), |b| {
        put(out, some(b.tolerance())?);
        Ok(())
    })
}

unsafe extern "C" fn body_is_sheet(body: *const SckBody, out: *mut u8) -> SckStatus {
    on_body("is_sheet", body, std::ptr::null_mut(), |b| {
        put(out, u8::from(some(b.is_sheet())?));
        Ok(())
    })
}

unsafe extern "C" fn body_mass(body: *const SckBody, out: *mut SckMass, err: *mut SckBytes) -> SckStatus {
    on_body("mass", body, err, |b| {
        let m = taken(b.mass())?;
        put(out, SckMass { volume: m.volume, area: m.area, centroid: m.centroid });
        Ok(())
    })
}

unsafe extern "C" fn body_tessellate(body: *const SckBody, chord: f64, angle: f64, out: *mut SckMesh, err: *mut SckBytes) -> SckStatus {
    on_body("tessellate", body, err, |b| {
        let mesh = taken(b.tessellate(chord, (!angle.is_nan()).then_some(angle)))?;
        // SAFETY: the host passes a writable mesh or null.
        let out = unsafe { out.as_mut() }.ok_or_else(|| invalid("tessellate"))?;
        mesh_out(mesh, out);
        Ok(())
    })
}

unsafe extern "C" fn body_store(body: *const SckBody, version: *mut SckBytes, bytes: *mut SckBytes, err: *mut SckBytes) -> SckStatus {
    on_body("store", body, err, |b| {
        let stored = taken(b.store())?;
        put(version, bytes_out(stored.version.into_bytes()));
        put(bytes, bytes_out(stored.bytes));
        Ok(())
    })
}

unsafe extern "C" fn body_export(body: *const SckBody, out: *mut SckBytes, err: *mut SckBytes) -> SckStatus {
    on_body("export", body, err, |b| {
        let exported = b.export()?;
        let saved = solidcraft_kernel_api::record::native::Saved {
            solid: exported.record,
            metadata: solidcraft_kernel_api::record::brep::envelope::Metadata {
                version: solidcraft_kernel_api::record::brep::envelope::VERSION,
                color: None,
                paint: None,
                boundaries: None,
                face_sources: None,
                history: None,
                preserve_boundaries: false,
            },
            runtime: solidcraft_kernel_api::record::native::Runtime { size: 0.0, coarse_missing: None },
        };
        let bytes = solidcraft_kernel_api::record::native::encode(&saved).map_err(|e| BackendError::Exchange(e.to_string()))?;
        put(out, bytes_out(bytes));
        Ok(())
    })
}

unsafe extern "C" fn body_check(body: *const SckBody, valid: *mut u8, why: *mut SckBytes, err: *mut SckBytes) -> SckStatus {
    on_body("check", body, err, |b| {
        match taken(b.check(None, solidcraft_kernel_api::Rigor::default()))? {
            solidcraft_kernel_api::Validity::Valid => put(valid, 1),
            solidcraft_kernel_api::Validity::Invalid(w) => {
                put(valid, 0);
                put(why, bytes_out(w.into_bytes()));
            }
        }
        Ok(())
    })
}

unsafe extern "C" fn body_moved(body: *const SckBody, matrix: *const [[f64; 4]; 4], out: *mut *mut SckBody, err: *mut SckBytes) -> SckStatus {
    on_body("moved", body, err, |b| {
        // SAFETY: the host passes a readable matrix or null.
        let m = unsafe { matrix.as_ref() }.ok_or_else(|| invalid("moved"))?;
        put(out, body_out(taken(b.moved(*m))?));
        Ok(())
    })
}

unsafe extern "C" fn body_transformed(body: *const SckBody, matrix: *const [[f64; 4]; 4], out: *mut *mut SckBody, err: *mut SckBytes) -> SckStatus {
    on_body("transformed", body, err, |b| {
        // SAFETY: the host passes a readable matrix or null.
        let m = unsafe { matrix.as_ref() }.ok_or_else(|| invalid("transformed"))?;
        put(out, body_out(taken(b.transformed(*m))?));
        Ok(())
    })
}

unsafe extern "C" fn body_ray(
    body: *const SckBody,
    origin: *const [f64; 3],
    direction: *const [f64; 3],
    out: *mut SckBytes,
    err: *mut SckBytes,
) -> SckStatus {
    on_body("ray", body, err, |b| {
        // SAFETY: the host passes readable points or null.
        let (o, d) = unsafe { (origin.as_ref(), direction.as_ref()) };
        let (o, d) = (o.ok_or_else(|| invalid("ray"))?, d.ok_or_else(|| invalid("ray"))?);
        let hits = taken(b.ray(*o, *d))?;
        let mut v = Vec::with_capacity(hits.len() * std::mem::size_of::<SckFaceHit>());
        for h in hits {
            let hit = SckFaceHit { face: h.face as u64, point: h.point, distance: h.distance };
            // SAFETY: SckFaceHit is plain repr(C) data with no padding (u64 + 4 f64).
            let raw = unsafe { std::slice::from_raw_parts((&raw const hit).cast::<u8>(), std::mem::size_of::<SckFaceHit>()) };
            v.extend_from_slice(raw);
        }
        put(out, bytes_out(v));
        Ok(())
    })
}

// --- Questions by number ([`query`]) ----------------------------------------------------------

/// The arguments the host sent, decoded.
fn args_in<T: serde::de::DeserializeOwned>(args: *const u8, len: usize) -> Result<T, Fail> {
    // SAFETY: the host passes `len` readable bytes or null.
    let bytes = unsafe { slice_in(args, len) };
    ciborium::from_reader(bytes).map_err(|e| Fail::Error(BackendError::Invalid(format!("query arguments: {e}"))))
}

/// `v` as the answer in `out`.
fn answer_out<T: serde::Serialize>(out: *mut SckBytes, v: &T) -> Result<(), Fail> {
    let mut bytes = Vec::new();
    ciborium::into_writer(v, &mut bytes).map_err(|e| Fail::Error(BackendError::Failed(format!("query answer: {e}"))))?;
    put(out, bytes_out(bytes));
    Ok(())
}

/// The kernel's `Option<Result<T>>` as the answer.
fn reply<T: serde::Serialize>(out: *mut SckBytes, r: Option<Result<T, BackendError>>) -> Result<(), Fail> {
    answer_out(out, &taken(r)?)
}

/// A value the method always gives (a `HeldQueries` or `HeldCurve` method) as the answer.
fn given<T: serde::Serialize>(out: *mut SckBytes, v: T) -> Result<(), Fail> {
    answer_out(out, &v)
}

/// A body handed out in an answer: its handle as a number.
fn body_number(body: Arc<dyn HeldBody>) -> u64 {
    let b = body_out(body);
    HANDED.with(|h| h.borrow_mut().push(Handed::Body(b)));
    b as usize as u64
}

/// What an object handle stands for. A body's queries borrow the body, so the object holds the
/// body too; the queries are dropped first (fields drop in order).
enum Obj {
    Queries { queries: Box<dyn HeldQueries + 'static>, _body: Arc<dyn HeldBody> },
    Curve(Box<dyn HeldCurve>),
}

fn obj_number(obj: Obj) -> u64 {
    LIVE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let o = Box::into_raw(Box::new(obj)).cast::<SckObj>();
    HANDED.with(|h| h.borrow_mut().push(Handed::Obj(o)));
    o as usize as u64
}

/// `body`'s queries, held with the body they borrow.
fn queries_of(body: &Arc<dyn HeldBody>) -> Result<Obj, Fail> {
    let body = body.clone();
    let queries = taken(body.queries())?;
    // SAFETY: the queries borrow the body behind the Arc, whose heap value never moves while the
    // Arc lives; the object keeps the Arc and drops the queries first.
    let queries: Box<dyn HeldQueries + 'static> =
        unsafe { std::mem::transmute::<Box<dyn HeldQueries + '_>, Box<dyn HeldQueries + 'static>>(queries) };
    Ok(Obj::Queries { queries, _body: body })
}

unsafe extern "C" fn body_query(
    body: *const SckBody,
    other: *const SckBody,
    q: u32,
    args: *const u8,
    args_len: usize,
    out: *mut SckBytes,
    err: *mut SckBytes,
) -> SckStatus {
    guard("query", err, || {
        // SAFETY: handles from `body_out` (`other` null unless the question names it).
        let (arc, other) = unsafe { (body_ref(body), body_ref(other)) };
        let arc = arc.ok_or_else(|| invalid("query"))?;
        let b = arc.as_ref();
        macro_rules! a {
            () => {
                args_in(args, args_len)?
            };
        }
        match q {
            query::TOPOLOGY => reply(out, b.topology()),
            query::HISTORY => reply(out, b.history()),
            query::FACE_SURFACE => {
                let (f,): (u64,) = a!();
                reply(out, b.face_surface(f))
            }
            query::FACE_SURFACE_POINTS => {
                let (f, points): (u64, Vec<[f64; 3]>) = a!();
                reply(out, b.face_surface_points(f, &points))
            }
            query::VERTEX_POINT => {
                let (v,): (u64,) = a!();
                reply(out, b.vertex_point(v))
            }
            query::FACE_PLANE => {
                let (f,): (u64,) = a!();
                reply(out, b.face_plane(f))
            }
            query::SKETCH_PLANE => {
                let (f,): (u64,) = a!();
                reply(out, b.sketch_plane(f))
            }
            query::EDGE_CURVE => {
                let (e,): (u64,) = a!();
                let curve = taken(b.edge_curve(e))?;
                given(out, (curve.interval(), curve.kind(), curve.exact()))
            }
            query::EDGE_CURVE_OBJECT => {
                let (e,): (u64,) = a!();
                given(out, obj_number(Obj::Curve(taken(b.edge_curve(e))?)))
            }
            query::FACE_EXACT => {
                let (f,): (u64,) = a!();
                reply(out, b.face_exact(f))
            }
            query::QUERIES => {
                let obj = queries_of(arc)?;
                given(out, obj_number(obj))
            }
            query::FACE_SENSE => {
                let (f,): (u64,) = a!();
                reply(out, b.face_sense(f))
            }
            query::EDGE_TOLERANCE => {
                let (e,): (u64,) = a!();
                reply(out, b.edge_tolerance(e))
            }
            query::VERTEX_TOLERANCE => {
                let (v,): (u64,) = a!();
                reply(out, b.vertex_tolerance(v))
            }
            query::PLANAR_EDGES_TOLERANCE => reply(out, b.planar_edges_tolerance()),
            query::GEOMETRY_BYTES => given(out, some(b.geometry_bytes())?),
            query::PROVE => {
                let (faces,): (Option<Vec<u64>>,) = a!();
                reply(out, b.prove(faces.as_deref()))
            }
            query::FACE_AREA => {
                let (f, accuracy): (u64, f64) = a!();
                reply(out, b.face_area(f, accuracy))
            }
            query::FACE_LINE_HIT => {
                let (f, through, direction): (u64, [f64; 3], [f64; 3]) = a!();
                reply(out, b.face_line_hit(f, through, direction))
            }
            query::FACE_SQUARE_LEVEL => {
                let (f, direction, origin): (u64, [f64; 3], [f64; 3]) = a!();
                reply(out, b.face_square_level(f, direction, origin))
            }
            query::EDGES_WITHIN => {
                let (edges, angle): (Vec<u64>, f64) = a!();
                reply(out, b.edges_within(&edges, angle))
            }
            query::EDGE_CHAIN => {
                let (seeds, passed, angles): (Vec<u64>, Vec<u64>, solidcraft_kernel_api::ChainAngles) = a!();
                reply(out, b.edge_chain(&seeds, &passed, angles))
            }
            query::MERGE_FACES => {
                let (edges,): (Vec<u64>,) = a!();
                let merged = taken(b.merge_faces(&edges))?;
                given(out, merged.map(body_number))
            }
            query::FACE_DISTANCES => {
                let (point, reach): ([f64; 3], f64) = a!();
                reply(out, b.face_distances(point, reach))
            }
            query::MEETS => {
                let (tol,): (f64,) = a!();
                let other = other.ok_or_else(|| invalid("meets"))?;
                reply(out, b.meets(other.as_ref(), tol))
            }
            query::INTERIORS_DISJOINT => {
                let other = other.ok_or_else(|| invalid("interiors_disjoint"))?;
                reply(out, b.interiors_disjoint(other.as_ref()))
            }
            query::CLOSEST_TO_POINT => {
                let (point, faces, edges): ([f64; 3], Vec<u64>, Vec<u64>) = a!();
                reply(out, b.closest_to_point(point, &faces, &edges))
            }
            query::CLASSIFY => {
                let (point,): ([f64; 3],) = a!();
                reply(out, b.classify(point))
            }
            query::POINT_ON_FACE => {
                let (f, point, tol): (u64, [f64; 3], f64) = a!();
                reply(out, b.point_on_face(f, point, tol))
            }
            query::POINT_WITHIN_FACE_OUTLINE => {
                let (f, point, tol): (u64, [f64; 3], f64) = a!();
                reply(out, b.point_within_face_outline(f, point, tol))
            }
            query::FACES_CLEAR_OF_RUN_ON => {
                let (column,): (solidcraft_kernel_api::RunOnColumn,) = a!();
                reply(out, b.faces_clear_of_run_on(&column))
            }
            query::POINT_CLASSES => {
                let (points,): (Vec<[f64; 3]>,) = a!();
                reply(out, b.point_classes(&points))
            }
            query::POINT_CLASS => {
                let (point,): ([f64; 3],) = a!();
                reply(out, b.point_class(point))
            }
            query::FACE_NORMAL_AT => {
                let (f, point): (u64, [f64; 3]) = a!();
                reply(out, b.face_normal_at(f, point))
            }
            query::MATERIAL_SIDES_AT => {
                let (point, normal): ([f64; 3], [f64; 3]) = a!();
                reply(out, b.material_sides_at(point, normal))
            }
            query::EDGE_DATUM => {
                let (e,): (u64,) = a!();
                reply(out, b.edge_datum(e))
            }
            query::REGION_CONTACTS => reply(out, b.region_contacts()),
            query::PARTS => {
                let (groups,): (Vec<Vec<usize>>,) = a!();
                let parts = taken(b.parts(&groups))?;
                given(out, parts.into_iter().map(body_number).collect::<Vec<u64>>())
            }
            query::FIRE_RAYS => {
                let (rays,): (Vec<([f64; 3], [f64; 3])>,) = a!();
                let picks = some(b.fire_rays(&rays))?;
                let picks: Vec<(SckStatus, String, Option<solidcraft_kernel_api::HeldRayPick>)> = picks
                    .into_iter()
                    .map(|r| match r {
                        Ok(p) => (status::OK, String::new(), p),
                        Err(e) => (status_of(&e), message_of(&e), None),
                    })
                    .collect();
                given(out, picks)
            }
            query::CHECK => {
                let (faces, rigor): (Option<Vec<u64>>, solidcraft_kernel_api::Rigor) = a!();
                let why = match taken(b.check(faces.as_deref(), rigor))? {
                    solidcraft_kernel_api::Validity::Valid => None,
                    solidcraft_kernel_api::Validity::Invalid(why) => Some(why),
                };
                given(out, why)
            }
            _ => Err(Fail::NotTaken),
        }
    })
}

#[allow(clippy::type_complexity)]
unsafe extern "C" fn obj_call(obj: *const SckObj, q: u32, args: *const u8, args_len: usize, out: *mut SckBytes, err: *mut SckBytes) -> SckStatus {
    guard("object", err, || {
        // SAFETY: a handle from `obj_number`, not yet released.
        let obj = unsafe { obj.cast::<Obj>().as_ref() }.ok_or_else(|| invalid("object"))?;
        macro_rules! a {
            () => {
                args_in(args, args_len)?
            };
        }
        match obj {
            Obj::Curve(c) => match q {
                query::CURVE_POINT => {
                    let (t,): (f64,) = a!();
                    given(out, c.point(t))
                }
                query::CURVE_TANGENT => {
                    let (t,): (f64,) = a!();
                    given(out, c.tangent(t))
                }
                _ => Err(Fail::NotTaken),
            },
            Obj::Queries { queries: qs, .. } => match q {
                query::EDGE_AT => {
                    let (e, t): (u64, f64) = a!();
                    given(out, qs.edge_at(e, t))
                }
                query::EDGE_INTERVAL => {
                    let (e,): (u64,) = a!();
                    given(out, qs.edge_interval(e))
                }
                query::EDGE_FACES => {
                    let (e,): (u64,) = a!();
                    given(out, qs.edge_faces(e))
                }
                query::EDGE_IS_LINE => {
                    let (e,): (u64,) = a!();
                    given(out, qs.edge_is_line(e))
                }
                query::EDGE_POINTS => {
                    let (e, sag): (u64, f64) = a!();
                    given(out, qs.edge_points(e, sag))
                }
                query::OUTLINE_STRETCHES => {
                    let (view, size): ([f64; 3], f64) = a!();
                    given(
                        out,
                        match qs.outline_stretches(view, size) {
                            Ok(s) => (Some(s), String::new()),
                            Err(e) => (None, e.0),
                        },
                    )
                }
                query::EDGE_DISTANCE => {
                    let (e, point, sag): (u64, [f64; 3], f64) = a!();
                    given(out, qs.edge_distance(e, point, sag))
                }
                query::FACE_UV => {
                    let (f, point, accept): (u64, [f64; 3], f64) = a!();
                    given(out, qs.face_uv(f, point, accept))
                }
                query::FACE_NORMAL => {
                    let (f, uv): (u64, [f64; 2]) = a!();
                    given(out, qs.face_normal(f, uv))
                }
                query::FACE_CONTAINS => {
                    let (f, point, accept): (u64, [f64; 3], f64) = a!();
                    given(out, qs.face_contains(f, point, accept))
                }
                query::FACES_AT => {
                    let (point, accept): ([f64; 3], f64) = a!();
                    given(out, qs.faces_at(point, accept))
                }
                query::FACES_AGAINST => {
                    let (normal, samples, accept): ([f64; 3], Vec<([f64; 3], [f64; 3])>, f64) = a!();
                    given(out, qs.faces_against(normal, &samples, accept))
                }
                query::RAY => {
                    let (origin, direction, accept, reach): ([f64; 3], [f64; 3], f64, f64) = a!();
                    given(
                        out,
                        match qs.ray(origin, direction, accept, reach) {
                            Ok(hits) => (Some(hits), None),
                            Err(f) => (None, Some(f)),
                        },
                    )
                }
                query::RAY_KNOWN => {
                    let (origin, direction, accept, reach): ([f64; 3], [f64; 3], f64, f64) = a!();
                    given(out, qs.ray_known(origin, direction, accept, reach))
                }
                query::CYLINDER_ANGLE_IN_V => {
                    let (f,): (u64,) = a!();
                    given(out, qs.cylinder_angle_in_v(f))
                }
                query::CYLINDER_AXIAL_EXTENT => {
                    let (f, tol): (u64, f64) = a!();
                    given(out, qs.cylinder_axial_extent(f, tol))
                }
                query::FACE_POINT => {
                    let (f, uv): (u64, [f64; 2]) = a!();
                    given(out, qs.face_point(f, uv))
                }
                query::CLOSEST_IN_BALL_KNOWN => {
                    let (centre, radius, accept): ([f64; 3], f64, f64) = a!();
                    given(out, qs.closest_in_ball_known(centre, radius, accept))
                }
                query::SHARP_CONVEX_EDGES => {
                    let (angle, accept): (f64, f64) = a!();
                    given(out, qs.sharp_convex_edges(angle, accept))
                }
                query::POINT_NEAR_EDGES => {
                    let (edges, point, margin): (Vec<(u64, [f64; 2])>, [f64; 3], f64) = a!();
                    given(out, qs.point_near_edges(&edges, point, margin))
                }
                _ => Err(Fail::NotTaken),
            },
        }
    })
}

unsafe extern "C" fn obj_release(obj: *mut SckObj) {
    if !obj.is_null() {
        // SAFETY: made by `obj_number`; the host releases each handle once.
        drop(unsafe { Box::from_raw(obj.cast::<Obj>()) });
        LIVE.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

// --- Every other operation, by number ([`op`]) ----------------------------------------------------

/// The owned forms of the arguments a `HeldKernel` method borrows, as they cross ([`op`]): the
/// host writes them, the library reads them.
pub mod wire {
    use solidcraft_kernel_api::{Plane, Seg2, SweptCurve, Vec3};

    /// A split tool; a face's body is an index into the call's bodies.
    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    pub enum SplitTool {
        Plane(Plane),
        Face { body: usize, face: u64 },
        Curves { plane: Plane, curves: Vec<Vec<Seg2>>, along: Option<Vec3> },
        Curves3d { wires: Vec<SweptCurve> },
    }

    /// What a trim keeps.
    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    pub enum TrimKeep {
        Side(Vec3),
        Regions(Vec<Vec3>),
    }

    /// A sweep path's span ([`solidcraft_kernel_api::PathSpan`]); a Bézier span as its
    /// homogeneous control points `[x·w, y·w, z·w, w]`.
    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    pub enum PathSpan {
        Line { a: Vec3, b: Vec3 },
        Arc { a: Vec3, center: Vec3, axis: Vec3, angle: f64 },
        Curve { plane: Plane, seg: Seg2 },
        Bezier(Vec<[f64; 4]>),
    }

    impl From<&solidcraft_kernel_api::PathSpan> for PathSpan {
        fn from(s: &solidcraft_kernel_api::PathSpan) -> PathSpan {
            use solidcraft_kernel_api::PathSpan as P;
            match *s {
                P::Line { a, b } => PathSpan::Line { a, b },
                P::Arc { a, center, axis, angle } => PathSpan::Arc { a, center, axis, angle },
                P::Curve { plane, seg } => PathSpan::Curve { plane, seg },
                P::Bezier(b) => PathSpan::Bezier(b.ctrl().iter().map(|h| [h.x, h.y, h.z, h.w]).collect()),
            }
        }
    }

    impl PathSpan {
        /// The span itself; `None` for control points no Bézier span takes.
        #[must_use]
        pub fn span(&self) -> Option<solidcraft_kernel_api::PathSpan> {
            use solidcraft_kernel_api::PathSpan as P;
            Some(match self {
                PathSpan::Line { a, b } => P::Line { a: *a, b: *b },
                PathSpan::Arc { a, center, axis, angle } => P::Arc { a: *a, center: *center, axis: *axis, angle: *angle },
                PathSpan::Curve { plane, seg } => P::Curve { plane: *plane, seg: *seg },
                PathSpan::Bezier(ctrl) => {
                    let ctrl: Vec<solidcraft_kernel_api::HPoint> =
                        ctrl.iter().map(|&[x, y, z, w]| solidcraft_kernel_api::HPoint { x, y, z, w }).collect();
                    P::Bezier(solidcraft_kernel_api::SpaceBezier::new(&ctrl)?)
                }
            })
        }
    }

    /// A piece of a path through points ([`solidcraft_kernel_api::PointPiece`]).
    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    pub enum PointPiece {
        Polyline(Vec<Vec3>),
        Spline { fit: Vec<Vec3>, reversed: bool },
        Spans(Vec<PathSpan>),
    }

    /// The owned forms of a path through points.
    #[must_use]
    pub fn point_path(path: &solidcraft_kernel_api::PointPath) -> Vec<PointPiece> {
        use solidcraft_kernel_api::PointPiece as P;
        path.pieces
            .iter()
            .map(|p| match p {
                P::Polyline(v) => PointPiece::Polyline(v.clone()),
                P::Spline { fit, reversed } => PointPiece::Spline { fit: fit.clone(), reversed: *reversed },
                P::Spans(s) => PointPiece::Spans(s.iter().map(PathSpan::from).collect()),
            })
            .collect()
    }

    /// A path through points from its owned form; `None` for a span that does not read.
    #[must_use]
    pub fn point_path_of(pieces: &[PointPiece]) -> Option<solidcraft_kernel_api::PointPath> {
        use solidcraft_kernel_api::PointPiece as P;
        let pieces = pieces
            .iter()
            .map(|p| {
                Some(match p {
                    PointPiece::Polyline(v) => P::Polyline(v.clone()),
                    PointPiece::Spline { fit, reversed } => P::Spline { fit: fit.clone(), reversed: *reversed },
                    PointPiece::Spans(s) => P::Spans(s.iter().map(PathSpan::span).collect::<Option<_>>()?),
                })
            })
            .collect::<Option<_>>()?;
        Some(solidcraft_kernel_api::PointPath { pieces })
    }

    /// A helix, its law owned ([`solidcraft_kernel_api::Helix`]).
    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    pub struct Helix {
        pub origin: Vec3,
        pub axis: Vec3,
        pub pitch: f64,
        pub turns: f64,
        pub law: Option<Vec<(f64, f64)>>,
        pub continuous_flanks: bool,
    }

    impl From<&solidcraft_kernel_api::Helix<'_>> for Helix {
        fn from(h: &solidcraft_kernel_api::Helix<'_>) -> Helix {
            Helix {
                origin: h.origin,
                axis: h.axis,
                pitch: h.pitch,
                turns: h.turns,
                law: h.law.map(<[_]>::to_vec),
                continuous_flanks: h.continuous_flanks,
            }
        }
    }

    impl Helix {
        /// The helix, borrowing its law from here.
        #[must_use]
        pub fn helix(&self) -> solidcraft_kernel_api::Helix<'_> {
            solidcraft_kernel_api::Helix {
                origin: self.origin,
                axis: self.axis,
                pitch: self.pitch,
                turns: self.turns,
                law: self.law.as_deref(),
                continuous_flanks: self.continuous_flanks,
            }
        }
    }

    /// The record of a body to import, as native record bytes (`SCBREP05`).
    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    pub struct Record(#[serde(with = "serde_bytes")] pub Vec<u8>);
}

fn tool_of<'a>(t: &'a wire::SplitTool, bodies: &[&'a dyn HeldBody]) -> Result<solidcraft_kernel_api::HeldSplitTool<'a>, Fail> {
    use solidcraft_kernel_api::HeldSplitTool;
    Ok(match t {
        wire::SplitTool::Plane(p) => HeldSplitTool::Plane(*p),
        wire::SplitTool::Face { body, face } => HeldSplitTool::Face { body: *bodies.get(*body).ok_or_else(|| invalid("split tool"))?, face: *face },
        wire::SplitTool::Curves { plane, curves, along } => HeldSplitTool::Curves { plane: *plane, curves, along: *along },
        wire::SplitTool::Curves3d { wires } => HeldSplitTool::Curves3d { wires },
    })
}

fn keep_of(k: &wire::TrimKeep) -> solidcraft_kernel_api::TrimKeep<'_> {
    match k {
        wire::TrimKeep::Side(p) => solidcraft_kernel_api::TrimKeep::Side(*p),
        wire::TrimKeep::Regions(at) => solidcraft_kernel_api::TrimKeep::Regions(at),
    }
}

/// A made body as the answer.
fn one(out: *mut SckBytes, r: Option<Result<Arc<dyn HeldBody>, BackendError>>) -> Result<(), Fail> {
    given(out, body_number(taken(r)?))
}

/// Made bodies as the answer.
fn many(out: *mut SckBytes, r: Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>>) -> Result<(), Fail> {
    given(out, taken(r)?.into_iter().map(body_number).collect::<Vec<u64>>())
}

#[allow(clippy::too_many_lines, clippy::type_complexity)]
unsafe extern "C" fn kernel_call(
    which: u32,
    bodies: *const *const SckBody,
    n_bodies: usize,
    args: *const u8,
    args_len: usize,
    pred: Option<SckPredicate>,
    pred_ctx: *mut std::ffi::c_void,
    out: *mut SckBytes,
    err: *mut SckBytes,
) -> SckStatus {
    use solidcraft_kernel_api::{Axis2, ChamferSide, EndChamfer, Loop2, Plane, ProfileCurve, RailFit, Region2, Seg2};
    guard_op("call", err, || {
        // SAFETY: the host passes `n_bodies` handles from `body_out`.
        let handles = unsafe { items(bodies, n_bodies) };
        let held: Vec<&Arc<dyn HeldBody>> =
            handles.iter().map(|&h| unsafe { body_ref(h) }.ok_or_else(|| invalid("call"))).collect::<Result<_, _>>()?;
        let bs: Vec<&dyn HeldBody> = held.iter().map(|b| b.as_ref()).collect();
        let b = |i: usize| bs.get(i).copied().ok_or_else(|| invalid("call"));
        // The host's "one curve?" question, when it asks one.
        let one_curve = |a: &Seg2, c: &Seg2| -> bool {
            let Some(pred) = pred else { return false };
            let mut bytes = Vec::new();
            if ciborium::into_writer(&(a, c), &mut bytes).is_err() {
                return false;
            }
            // SAFETY: the host's function and context, called during the call as the ABI says.
            unsafe { pred(pred_ctx, bytes.as_ptr(), bytes.len()) != 0 }
        };
        let k = kernel();
        macro_rules! a {
            () => {
                args_in(args, args_len)?
            };
        }
        match which {
            op::UNION_ALL => one(out, k.union_all(&bs)),
            op::CHAMFER_SIDES => {
                let (edges, d1, side, flip): (Vec<Vec3>, f64, ChamferSide, bool) = a!();
                one(out, k.chamfer_sides(b(0)?, &edges, d1, side, flip))
            }
            op::CHAMFER_END => {
                let (end,): (EndChamfer,) = a!();
                one(out, k.chamfer_end(b(0)?, &end))
            }
            op::FILLET_VARIABLE => {
                let (edge_at, start, law): (Vec3, Vec3, solidcraft_kernel_api::op_values::RadiusSpline) = a!();
                one(out, k.fillet_variable(b(0)?, edge_at, start, &law))
            }
            op::FILLET_VARIABLE_CHAIN => {
                let (edges, start, law): (Vec<Vec3>, Vec3, solidcraft_kernel_api::op_values::RadiusSpline) = a!();
                one(out, k.fillet_variable_chain(b(0)?, &edges, start, &law))
            }
            op::FILLET_TAPERED => {
                let (edges, radius): (Vec<Vec3>, f64) = a!();
                let (made, tapers) = taken(k.fillet_tapered(b(0)?, &edges, radius))?;
                given(out, (body_number(made), tapers))
            }
            op::FILLET_CHORD => {
                let (edges, chord): (Vec<Vec3>, f64) = a!();
                one(out, k.fillet_chord(b(0)?, &edges, chord))
            }
            op::FILLET_G2 => {
                let (edges, radius): (Vec<Vec3>, f64) = a!();
                one(out, k.fillet_g2(b(0)?, &edges, radius))
            }
            op::FILLET_G2_CORNERS => {
                let (edges, radius, setbacks, curvature): (Vec<Vec3>, f64, Vec<(Vec3, f64)>, bool) = a!();
                one(out, k.fillet_g2_corners(b(0)?, &edges, radius, &setbacks, curvature))
            }
            op::FILLET_TWO_DISTANCES => {
                let (edges, distances, flip): (Vec<Vec3>, [f64; 2], bool) = a!();
                one(out, k.fillet_two_distances(b(0)?, &edges, distances, flip))
            }
            op::FILLET_RADII => {
                let (edges,): (Vec<(Vec3, f64)>,) = a!();
                one(out, k.fillet_radii(b(0)?, &edges))
            }
            op::CHAMFER_VERTICES => {
                let (vertices, distances): (Vec<Vec3>, [f64; 3]) = a!();
                one(out, k.chamfer_vertices(b(0)?, &vertices, distances))
            }
            op::RAISE_BAND => {
                let (at, width, height, outside): (Vec3, f64, f64, bool) = a!();
                one(out, k.raise_band(b(0)?, at, width, height, outside))
            }
            op::EXTRUDE_SHEET => {
                let (plane, chains, start, end): (Plane, Vec<Vec<Seg2>>, f64, f64) = a!();
                one(out, k.extrude_sheet(&plane, &chains, start, end))
            }
            op::REVOLVE_SHEET => {
                let (plane, chains, axis, start, sweep, faced): (Plane, Vec<Vec<Seg2>>, Axis2, f64, f64, bool) = a!();
                one(out, k.revolve_sheet(&plane, &chains, axis, start, sweep, faced))
            }
            op::LOFT_SHEET => {
                let (sections, rails, fit): (Vec<(Plane, Vec<Seg2>)>, Vec<Vec<Vec3>>, RailFit) = a!();
                one(out, k.loft_sheet(&sections, &rails, fit))
            }
            op::COPY_FACES => {
                let (at,): (Vec<Vec3>,) = a!();
                one(out, k.copy_faces(b(0)?, &at))
            }
            op::EXTEND_EDGES => {
                let (at, distance): (Vec<Vec3>, f64) = a!();
                one(out, k.extend_edges(b(0)?, &at, distance))
            }
            op::PATCH_EDGES => {
                let (at,): (Vec<Vec3>,) = a!();
                one(out, k.patch_edges(b(0)?, &at))
            }
            op::REMOVE_FACES => {
                let (faces,): (Vec<u64>,) = a!();
                one(out, k.remove_faces(b(0)?, &faces))
            }
            op::REVERSE_FACES => {
                let (at,): (Vec<Vec3>,) = a!();
                one(out, k.reverse_faces(b(0)?, &at))
            }
            op::UNSTITCH => {
                let (at,): (Vec<Vec3>,) = a!();
                let (pieces, rest) = taken(k.unstitch(b(0)?, &at))?;
                given(out, (pieces.into_iter().map(body_number).collect::<Vec<u64>>(), rest.map(body_number)))
            }
            op::STITCH => {
                let (tol,): (f64,) = a!();
                one(out, k.stitch(&bs, tol))
            }
            op::JOIN_PIECES => one(out, k.join_pieces(&bs)),
            op::FILLET_SETBACK => {
                let (edges, radius, setbacks): (Vec<Vec3>, f64, Vec<(Vec3, f64)>) = a!();
                one(out, k.fillet_setback(b(0)?, &edges, radius, &setbacks))
            }
            op::CHAMFER_CARRYING_FACE => {
                let (edges, distance): (Vec<Vec3>, f64) = a!();
                one(out, k.chamfer_carrying_face(b(0)?, &edges, distance))
            }
            op::CHAMFER_SIDES_CARRYING_FACE => {
                let (edges, d1, side, flip): (Vec<Vec3>, f64, ChamferSide, bool) = a!();
                one(out, k.chamfer_sides_carrying_face(b(0)?, &edges, d1, side, flip))
            }
            op::CHAMFER => {
                let (edges, distance): (Vec<Vec3>, f64) = a!();
                one(out, k.chamfer(b(0)?, &edges, distance))
            }
            op::SHELL => {
                let (open, thickness): (Vec<Vec3>, f64) = a!();
                one(out, k.shell(b(0)?, &open, thickness))
            }
            op::THICKEN => {
                let (thickness, symmetric): (f64, bool) = a!();
                one(out, k.thicken(b(0)?, thickness, symmetric))
            }
            op::OFFSET_TOOL => {
                let (faces, distance, round): (Option<Vec<Vec3>>, f64, Option<f64>) = a!();
                one(out, k.offset_tool(b(0)?, faces.as_deref(), distance, round))
            }
            op::UNTRIM => {
                let (face, holes, outer, in_place): (u64, Option<Vec<Vec3>>, bool, bool) = a!();
                let holes = holes.as_deref().map_or(solidcraft_kernel_api::UntrimHoles::All, solidcraft_kernel_api::UntrimHoles::At);
                one(out, k.untrim(b(0)?, face, holes, outer, in_place))
            }
            op::OFFSET_SURFACE => {
                let (faces, distance, tolerance): (Vec<u64>, f64, f64) = a!();
                one(out, k.offset_surface(b(0)?, &faces, distance, tolerance))
            }
            op::OFFSET_FACES => {
                let (at, distance): (Vec<Vec3>, f64) = a!();
                one(out, k.offset_faces(b(0)?, &at, distance))
            }
            op::TRANSFORM_FACE => {
                let (at, translate, origin, axis, angle): (Vec3, Vec3, Vec3, Vec3, f64) = a!();
                one(out, k.transform_face(b(0)?, at, translate, origin, axis, angle))
            }
            op::DRAFT => {
                let (faces, neutral, pull, angle): (Vec<Vec3>, Plane, Vec3, f64) = a!();
                one(out, k.draft(b(0)?, &faces, &neutral, pull, angle))
            }
            op::MIRROR_SYMMETRIC => {
                let (origin, normal): (Vec3, Vec3) = a!();
                given(out, taken(k.mirror_symmetric(&bs, origin, normal))?)
            }
            op::LOFT_REGIONS => {
                let (sections,): (Vec<(Plane, Region2)>,) = a!();
                one(out, k.loft_regions(&sections))
            }
            op::LOFT_TO_POINT => {
                let (plane, section, apex, rails, fit): (Plane, Loop2, Vec3, Vec<Vec<Vec3>>, RailFit) = a!();
                one(out, k.loft_to_point(&plane, &section, apex, &rails, fit))
            }
            op::LOFT_TO_POINT_TANGENT => {
                let (plane, section, apex): (Plane, Loop2, Vec3) = a!();
                one(out, k.loft_to_point_tangent(&plane, &section, apex))
            }
            op::LOFT => {
                let (sections, rails, fit): (Vec<(Plane, Loop2)>, Vec<Vec<Vec3>>, RailFit) = a!();
                one(out, k.loft(&sections, &rails, fit))
            }
            op::EXTRUDE => {
                let (plane, regions, start, end, sides): (Plane, Vec<Region2>, f64, f64, u8) = a!();
                let sides = match sides {
                    0 => solidcraft_kernel_api::ExtrudeSides::AsDrawn,
                    _ => solidcraft_kernel_api::ExtrudeSides::Whole(&one_curve),
                };
                many(out, k.extrude(&plane, &regions, start, end, sides))
            }
            op::EXTRUDE_MATERIAL => {
                let (plane, regions, start, end): (Plane, Vec<Region2>, f64, f64) = a!();
                one(out, k.extrude_material(&plane, &regions, start, end))
            }
            op::EXTRUDE_TAPERED => {
                let (plane, region, taper): (Plane, Region2, solidcraft_kernel_api::Taper) = a!();
                one(out, k.extrude_tapered(&plane, &region, &taper))
            }
            op::REVOLVE => {
                let (plane, regions, axis, angle, whole, sides): (Plane, Vec<Region2>, Axis2, f64, bool, u8) = a!();
                let sides = match sides {
                    0 => solidcraft_kernel_api::RevolveSides::AsDrawn,
                    1 => solidcraft_kernel_api::RevolveSides::JoinArcs,
                    2 => solidcraft_kernel_api::RevolveSides::JoinFreeForm(&one_curve),
                    _ => solidcraft_kernel_api::RevolveSides::JoinArcsAndFreeForm(&one_curve),
                };
                many(out, k.revolve(&plane, &regions, axis, angle, whole, sides))
            }
            op::SPLIT_FACES => {
                let (faces, tool): (Vec<u64>, wire::SplitTool) = a!();
                one(out, k.split_faces(b(0)?, &faces, &tool_of(&tool, &bs)?))
            }
            op::SPLIT_FACES_WHERE_CROSSED => {
                let (faces, tool): (Vec<u64>, wire::SplitTool) = a!();
                let (made, crossed) = taken(k.split_faces_where_crossed(b(0)?, &faces, &tool_of(&tool, &bs)?))?;
                given(out, (body_number(made), crossed))
            }
            op::BLEND_BETWEEN => {
                #[allow(clippy::type_complexity)]
                let (picks_a, picks_b, orders, crown, align, seam, samples): (
                    Vec<Vec3>,
                    Vec<Vec3>,
                    [u8; 2],
                    [f64; 2],
                    Option<[Vec3; 2]>,
                    Option<[Vec3; 2]>,
                    usize,
                ) = a!();
                let (made, gap) = taken(k.blend_between(b(0)?, &picks_a, b(1)?, &picks_b, orders, crown, align, seam, samples))?;
                given(out, (body_number(made), gap))
            }
            op::PATCH_EDGES_ON_FACE => {
                let (at, face, tolerance): (Vec<Vec3>, u64, f64) = a!();
                one(out, k.patch_edges_on_face(b(0)?, &at, b(1)?, face, tolerance))
            }
            op::MORPH => {
                let (base_face, control_face, options): (u64, u64, solidcraft_kernel_api::HeldMorph) = a!();
                one(out, k.morph(b(0)?, b(1)?, base_face, b(2)?, control_face, &options))
            }
            op::SPLIT_BODY => {
                let (tool,): (wire::SplitTool,) = a!();
                many(out, k.split_body(b(0)?, &tool_of(&tool, &bs)?))
            }
            op::SPLIT_BODY_BY_FACES => {
                let (face, faces): (u64, Vec<u64>) = a!();
                many(out, k.split_body_by_faces(b(0)?, b(1)?, face, &faces))
            }
            op::SPLIT_SHEET_WHERE_IT_CUTS => {
                let made = taken(k.split_sheet_where_it_cuts(b(0)?, b(1)?))?;
                given(out, made.map(|v| v.into_iter().map(body_number).collect::<Vec<u64>>()))
            }
            op::SPLIT_BODY_BY_SHEET_WHERE_IT_CUTS => {
                let (face,): (u64,) = a!();
                let made = taken(k.split_body_by_sheet_where_it_cuts(b(0)?, b(1)?, face))?;
                given(out, made.map(|v| v.into_iter().map(body_number).collect::<Vec<u64>>()))
            }
            op::TRIM_KEEP => {
                let (tool, keep): (wire::SplitTool, wire::TrimKeep) = a!();
                one(out, k.trim_keep(b(0)?, &tool_of(&tool, &bs)?, keep_of(&keep)))
            }
            op::MUTUAL_TRIM => {
                let (keep_a, keep_b, extend): (wire::TrimKeep, wire::TrimKeep, bool) = a!();
                let (ma, mb) = taken(k.mutual_trim(b(0)?, b(1)?, keep_of(&keep_a), keep_of(&keep_b), extend))?;
                given(out, (body_number(ma), body_number(mb)))
            }
            op::REVOLVE_CURVES => {
                let (profile, origin, axis, angle, cap, place): (Vec<ProfileCurve>, [f64; 3], [f64; 3], f64, bool, Option<[[f64; 4]; 4]>) = a!();
                one(out, k.revolve_curves(&profile, origin, axis, angle, cap, place.as_ref()))
            }
            op::EXTRUDE_CURVES => {
                let (profile, direction, distance, cap): (Vec<ProfileCurve>, [f64; 3], f64, bool) = a!();
                one(out, k.extrude_curves(&profile, direction, distance, cap))
            }
            op::PLANAR_FACES => {
                let (loops,): (Vec<ProfileCurve>,) = a!();
                one(out, k.planar_faces(&loops))
            }
            op::BALL => {
                let (center, radius, place): ([f64; 3], f64, Option<[[f64; 4]; 4]>) = a!();
                one(out, k.ball(center, radius, place.as_ref()))
            }
            op::CONTINUITY_LEVELS => {
                let (by,): (solidcraft_kernel_api::Construction,) = a!();
                given(out, k.continuity_levels(by))
            }
            op::SWEEP | op::SWEEP_SHEET => {
                let bad = || Fail::Error(BackendError::Invalid("a sweep path span that does not read".to_owned()));
                if which == op::SWEEP {
                    let (plane, region, path, options): (Plane, Region2, Vec<wire::PathSpan>, solidcraft_kernel_api::SweepOptions) = a!();
                    let path: Vec<_> = path.iter().map(wire::PathSpan::span).collect::<Option<_>>().ok_or_else(bad)?;
                    one(out, k.sweep(&plane, &region, &path, &options))
                } else {
                    let (plane, chains, path, options): (Plane, Vec<Vec<Seg2>>, Vec<wire::PathSpan>, solidcraft_kernel_api::SweepOptions) = a!();
                    let path: Vec<_> = path.iter().map(wire::PathSpan::span).collect::<Option<_>>().ok_or_else(bad)?;
                    one(out, k.sweep_sheet(&plane, &chains, &path, &options))
                }
            }
            op::SWEEP_POINTS => {
                let (plane, region, path, options): (Plane, Region2, Vec<wire::PointPiece>, solidcraft_kernel_api::SweepOptions) = a!();
                let path = wire::point_path_of(&path)
                    .ok_or_else(|| Fail::Error(BackendError::Invalid("a sweep path span that does not read".to_owned())))?;
                one(out, k.sweep_points(&plane, &region, &path, &options))
            }
            op::SWEEP_HELIX => {
                let (plane, region, helix): (Plane, Region2, wire::Helix) = a!();
                one(out, k.sweep_helix(&plane, &region, &helix.helix()))
            }
            op::IMPORT => {
                let (record,): (wire::Record,) = a!();
                let saved = solidcraft_kernel_api::record::native::decode(&record.0).map_err(|e| BackendError::Exchange(e.to_string()))?;
                let exported = solidcraft_kernel_api::Exported { record: saved.solid, history: None };
                let imported = taken(k.import(&exported))?;
                given(out, (body_number(imported.body), imported.faces, imported.edges))
            }
            _ => Err(Fail::NotTaken),
        }
    })
}

unsafe extern "C" fn curve_eval(obj: *const SckObj, t: f64, tangent: u8, out: *mut [f64; 3]) -> SckStatus {
    guard("curve", std::ptr::null_mut(), || {
        // SAFETY: a handle from `obj_number`, not yet released.
        let Some(Obj::Curve(c)) = (unsafe { obj.cast::<Obj>().as_ref() }) else { return Err(invalid("curve")) };
        let at = if tangent == 0 { c.point(t) } else { c.tangent(t) };
        put(out, some(at)?);
        Ok(())
    })
}

/// The library's profiler ([`SckKernelV1::profile`]): its spans, which the host's profiler does not
/// see, as a table the host prints beside its own.
unsafe extern "C" fn profile(what: u32, out: *mut SckBytes) {
    let _ = catch_unwind(AssertUnwindSafe(|| match what {
        1 => {
            solidcraft_profile::reset();
            solidcraft_profile::set_enabled(true);
        }
        0 => solidcraft_profile::set_enabled(false),
        2 => put(out, bytes_out(solidcraft_profile::report().table(30).into_bytes())),
        _ => {}
    }));
}
