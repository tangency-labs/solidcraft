//! A kernel built as a dynamic library, loaded as a [`HeldKernel`] (spike, see
//! `solvecraft-share/specs/kernel-swap/dylib-spike.md`): the host side of the C ABI
//! ([`solidcraft_kernel_abi`]).
//!
//! [`load`] opens a library, checks its entry and its table's header (ABI major version, table
//! size, name), and gives a kernel the composition root offers like any compiled-in one: the
//! router asks it first, and what it does not take (`NOT_TAKEN`) runs on solidcore, counted.
//! Bodies stay in the library: a [`DylibBody`] is a handle, released when it drops. A library is
//! never unloaded while the program runs, since its bodies (and their code) may still be in use.
#![allow(unsafe_code)]

use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use solidcraft_kernel_abi::{
    ABI_MAJOR, ABI_MINOR, ENTRY_SYMBOL, EntryFn, SckBody, SckBytes, SckFaceHit, SckHost, SckKernelV1, SckMass, SckMesh, SckObj, SckPrimitive,
    SckStatus, op, primitive, query, status,
};
use solidcraft_kernel_api::{
    BackendError, BackendId, BoolOp, ChainAngles, ClassifiedPoint, EdgeDatum, EdgeExact, Exported, FaceExact, FaceHit, FilletTurn, HeldBody,
    HeldCurve, HeldCurveKind, HeldHistory, HeldKernel, HeldMesh, HeldPlane, HeldQueries, HeldRayPick, HeldSurface, HeldTopology, Primitive,
    RunOnColumn, StoredBody, Vec3,
};

/// Why a library was not loaded, in words for a log line or a dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError(pub String);

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

/// The names a library may not take: the kernels the router handles itself.
const RESERVED: &[&str] = &["solidcore", "loopback", "occt", "probe"];

/// A loaded library's table and what its header said; `'static` because it is never unloaded.
struct Lib {
    table: &'static SckKernelV1,
    /// The first 16 hex digits of the SHA-256 of the library file, worked out when first asked.
    digest: std::sync::OnceLock<String>,
    /// The kernel's continuity levels, by construction, once asked.
    levels: std::sync::Mutex<Vec<(solidcraft_kernel_api::Construction, solidcraft_kernel_api::ContinuityLevels)>>,
    name: &'static str,
    version: String,
    build: String,
    path: PathBuf,
}

impl std::fmt::Debug for Lib {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lib").field("name", &self.name).field("version", &self.version).field("path", &self.path).finish_non_exhaustive()
    }
}

/// The kernel of a library ([`load`]).
#[derive(Debug, Clone)]
pub struct DylibKernel {
    lib: Arc<Lib>,
}

/// A static string from the library's header.
///
/// # Safety
/// `p` is null or a NUL-terminated string that lives as long as the library.
unsafe fn header_str(p: *const std::ffi::c_char) -> Option<&'static str> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the caller's.
    unsafe { CStr::from_ptr(p) }.to_str().ok()
}

// --- What the host gives a library: its log and the stop over each call -----------------------

/// The host's stop over the call running on this thread, as the library polls it: `None` when no
/// stop is over it. The composition root sets it ([`set_stop_source`]) to the router's stop token.
pub type StopSource = fn() -> Option<Box<dyn Fn() -> bool + Send + Sync>>;

static STOP_SOURCE: std::sync::OnceLock<StopSource> = std::sync::OnceLock::new();

/// Where a library's calls find the host's stop: set once by the composition root, before the
/// first call. Without it a library's calls cannot be stopped mid-call.
pub fn set_stop_source(source: StopSource) {
    let _ = STOP_SOURCE.set(source);
}

type HostStop = Box<dyn Fn() -> bool + Send + Sync>;

unsafe extern "C" fn host_log(level: u32, target: *const u8, target_len: usize, msg: *const u8, msg_len: usize) {
    // SAFETY: the library passes readable UTF-8 (checked: lossy).
    let (target, msg) = unsafe { (copied(target, target_len), copied(msg, msg_len)) };
    let level = match level {
        1 => log::Level::Error,
        2 => log::Level::Warn,
        3 => log::Level::Info,
        4 => log::Level::Debug,
        _ => log::Level::Trace,
    };
    let target = format!("kernel-lib::{}", String::from_utf8_lossy(&target));
    log::log!(target: &target, level, "{}", String::from_utf8_lossy(&msg));
}

unsafe extern "C" fn host_stop_begin() -> *mut std::ffi::c_void {
    match STOP_SOURCE.get().and_then(|s| s()) {
        Some(stop) => Box::into_raw(Box::new(stop)).cast(),
        None => std::ptr::null_mut(),
    }
}

unsafe extern "C" fn host_stop_poll(stop: *mut std::ffi::c_void) -> u8 {
    // SAFETY: a stop `host_stop_begin` made and not yet ended (the ABI's promise).
    match unsafe { stop.cast::<HostStop>().as_ref() } {
        Some(stop) => u8::from(stop()),
        None => 0,
    }
}

unsafe extern "C" fn host_stop_end(stop: *mut std::ffi::c_void) {
    if !stop.is_null() {
        // SAFETY: made by `host_stop_begin`, ended once.
        drop(unsafe { Box::from_raw(stop.cast::<HostStop>()) });
    }
}

unsafe extern "C" fn host_rigor() -> u32 {
    match solidcraft_kernel_api::rigor::rigor() {
        solidcraft_kernel_api::Rigor::Certified => 0,
        solidcraft_kernel_api::Rigor::Fast => 1,
    }
}

/// Where a library's operations find the validation scope over the host's work, and how they
/// tell the host what their steps left for later ([`set_validation_source`]).
#[derive(Clone, Copy, Debug)]
pub struct ValidationSource {
    /// The scope over this thread's work: its mode, and whether it records under `Off`.
    pub now: fn() -> Option<(solidcraft_kernel_api::validation::Validation, bool)>,
    /// A step left its check to the end of the feature.
    pub left_for_later: fn(),
    /// The work diverged from each-feature's under a recording `Off`.
    pub diverged: fn(),
}

static VALIDATION_SOURCE: std::sync::OnceLock<ValidationSource> = std::sync::OnceLock::new();

/// Where a library's operations find the host's validation scope: set once by the composition
/// root, before the first call. Without it a library's steps run as outside any scope (no step
/// checks its result), and the host's feature-end check never runs on their bodies.
pub fn set_validation_source(source: ValidationSource) {
    let _ = VALIDATION_SOURCE.set(source);
}

unsafe extern "C" fn host_validation() -> u32 {
    use solidcraft_kernel_api::validation::Validation;
    match VALIDATION_SOURCE.get().and_then(|s| (s.now)()) {
        None => 0,
        Some((Validation::EachStep, _)) => 1,
        Some((Validation::EachFeature, _)) => 2,
        Some((Validation::Off, false)) => 3,
        Some((Validation::Off, true)) => 4,
    }
}

unsafe extern "C" fn host_validation_note(what: u32) {
    if let Some(s) = VALIDATION_SOURCE.get() {
        match what {
            1 => (s.left_for_later)(),
            2 => (s.diverged)(),
            _ => {}
        }
    }
}

/// The host's table every library gets.
static HOST: SckHost = SckHost {
    size: std::mem::size_of::<SckHost>() as u32,
    _reserved: 0,
    log: host_log,
    stop_begin: host_stop_begin,
    stop_poll: host_stop_poll,
    stop_end: host_stop_end,
    rigor: host_rigor,
    validation: host_validation,
    validation_note: host_validation_note,
};

/// Loads the kernel library at `path` and checks it: its entry, its ABI major version (equal to
/// this host's), its table's size (at least this host's) and its name (not one the router keeps).
///
/// # Errors
/// A [`LoadError`] naming the path and what was wrong.
pub fn load(path: &Path) -> Result<DylibKernel, LoadError> {
    let at = path.display();
    // SAFETY: loading a library runs its initialisers. That is the trust step: the user put this
    // library in the kernels folder or named it on the command line.
    let lib = unsafe { libloading::Library::new(path) }.map_err(|e| LoadError(format!("{at}: not loaded: {e}")))?;
    // Never unloaded: bodies and their code may be in use until the program ends.
    let lib: &'static libloading::Library = Box::leak(Box::new(lib));
    // SAFETY: the symbol's type is the ABI's entry type, which the library's exporter defines.
    let entry: libloading::Symbol<'static, EntryFn> =
        unsafe { lib.get(ENTRY_SYMBOL) }.map_err(|e| LoadError(format!("{at}: not a SolidCraft kernel library (no `solidcraft_kernel_v1`: {e})")))?;
    // SAFETY: the entry of a library never unloaded.
    unsafe { from_entry(*entry, path) }
}

/// The kernel behind an entry already in this program (a library [`load`] opened, or a table
/// linked in, as the tests link the exporter), checked as [`load`] checks a library's.
///
/// # Safety
/// `entry` is a `solidcraft_kernel_v1` whose code and tables live as long as the program.
///
/// # Errors
/// A [`LoadError`] naming `path` and what was wrong.
pub unsafe fn from_entry(entry: EntryFn, path: &Path) -> Result<DylibKernel, LoadError> {
    let at = path.display();
    // SAFETY: calling the library's entry, as its ABI says.
    let table = unsafe { entry(ABI_MAJOR, ABI_MINOR, &raw const HOST) };
    // SAFETY: null, or a table in the library's static data, alive while the library is loaded.
    let Some(table) = (unsafe { table.as_ref() }) else {
        return Err(LoadError(format!("{at}: the library refused this host (kernel ABI {ABI_MAJOR}.{ABI_MINOR})")));
    };
    let h = &table.header;
    if h.abi_major != ABI_MAJOR {
        return Err(LoadError(format!("{at}: kernel ABI {}.{}, this SolidCraft needs {ABI_MAJOR}.x", h.abi_major, h.abi_minor)));
    }
    let need = std::mem::size_of::<SckKernelV1>();
    if (h.size as usize) < need {
        return Err(LoadError(format!(
            "{at}: its kernel table is {} bytes, this SolidCraft needs {need} (ABI {}.{})",
            h.size, h.abi_major, h.abi_minor
        )));
    }
    // SAFETY: the header's strings are static in the library.
    let (name, version, build) = unsafe { (header_str(h.name), header_str(h.version), header_str(h.build)) };
    let name = name.filter(|n| !n.trim().is_empty()).ok_or_else(|| LoadError(format!("{at}: the library names no kernel")))?;
    if RESERVED.contains(&name) {
        return Err(LoadError(format!("{at}: the name `{name}` is SolidCraft's own")));
    }
    let lib = Lib {
        table,
        levels: std::sync::Mutex::new(Vec::new()),
        digest: std::sync::OnceLock::new(),
        name,
        version: version.unwrap_or("unknown").to_owned(),
        build: build.unwrap_or("").to_owned(),
        path: path.to_path_buf(),
    };
    log::info!("kernel library {at}: `{}` {} ({}), ABI {}.{}, caps {:#x}", lib.name, lib.version, lib.build, h.abi_major, h.abi_minor, h.caps);
    Ok(DylibKernel { lib: Arc::new(lib) })
}

/// The first 16 hex digits of the SHA-256 of the file at `path`; `unread` when it cannot be read
/// (an entry linked into the program, as the tests link one).
fn file_digest(path: &Path) -> String {
    use sha2::Digest as _;
    let Ok(mut file) = std::fs::File::open(path) else { return "unread".to_owned() };
    let mut hash = sha2::Sha256::new();
    if std::io::copy(&mut file, &mut hash).is_err() {
        return "unread".to_owned();
    }
    hash.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Every kernel library in `dir` (`*.so`, `*.dll`, `*.dylib`), loaded; a library that does not
/// load is logged and left out. No folder: none.
pub fn load_dir(dir: &Path) -> Vec<DylibKernel> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x, "so" | "dll" | "dylib")))
        .collect();
    paths.sort();
    paths
        .iter()
        .filter_map(|p| match load(p) {
            Ok(k) => Some(k),
            Err(e) => {
                log::warn!("{e}");
                None
            }
        })
        .collect()
}

impl DylibKernel {
    /// One empty call across the boundary (the table's `ping`): what the boundary itself costs.
    pub fn ping(&self) -> bool {
        // SAFETY: the table's function, no arguments.
        unsafe { (self.t().ping)() == status::OK }
    }

    /// Starts (afresh) or stops the library's own profiler.
    pub fn set_profiling(&self, on: bool) {
        // SAFETY: the table's function; a null out for these two.
        unsafe { (self.t().profile)(u32::from(on), std::ptr::null_mut()) };
    }

    /// The library's own profile since [`DylibKernel::set_profiling`] started it, as a table.
    #[must_use]
    pub fn profile_table(&self) -> String {
        let mut out = SckBytes::EMPTY;
        // SAFETY: the table's function with a writable out.
        unsafe { (self.t().profile)(2, &raw mut out) };
        String::from_utf8_lossy(&take_bytes(&self.lib, out)).into_owned()
    }

    /// The path the library was loaded from.
    pub fn path(&self) -> &Path {
        &self.lib.path
    }

    fn t(&self) -> &'static SckKernelV1 {
        self.lib.table
    }

    /// A body handle the library made, held here.
    fn body(&self, handle: *mut SckBody) -> Arc<dyn HeldBody> {
        Arc::new(DylibBody::new(self.lib.clone(), handle))
    }

    /// The library's handle of `b`, when this library holds it.
    fn handle_of(&self, b: &dyn HeldBody) -> Option<*const SckBody> {
        let d = b.as_any().downcast_ref::<DylibBody>()?;
        Arc::ptr_eq(&d.lib, &self.lib).then_some(d.handle.cast_const())
    }
}

/// The message in `err`, freed.
fn take_bytes(lib: &Lib, b: SckBytes) -> Vec<u8> {
    if b.ptr.is_null() {
        return Vec::new();
    }
    // SAFETY: the library made `b` with `len` readable bytes.
    let v = unsafe { std::slice::from_raw_parts(b.ptr, b.len) }.to_vec();
    // SAFETY: freed once, by the library that made it.
    unsafe { (lib.table.bytes_free)(b) };
    v
}

/// A call's status as the trait's answer: `None` for NOT_TAKEN, else the error the code names.
fn answer(lib: &Lib, code: SckStatus, err: SckBytes) -> Option<Result<(), BackendError>> {
    let msg = String::from_utf8_lossy(&take_bytes(lib, err)).into_owned();
    answer_code(lib, code, msg)
}

/// [`answer`] with the message read already.
fn answer_code(lib: &Lib, code: SckStatus, msg: String) -> Option<Result<(), BackendError>> {
    Some(Err(match code {
        status::OK => return Some(Ok(())),
        status::NOT_TAKEN => return None,
        status::INVALID => BackendError::Invalid(msg),
        status::UNSUPPORTED => BackendError::Unsupported(msg),
        status::NUMERICAL => BackendError::Numerical(msg),
        status::CANCELLED => BackendError::Cancelled(msg),
        status::EXCHANGE => BackendError::Exchange(msg),
        status::TOO_LARGE => BackendError::TooLarge { why: msg, largest: None },
        status::NO_ROOM => BackendError::NoRoom { why: msg, largest: None },
        status::INVALID_RESULT => BackendError::InvalidResult(msg),
        status::CONTACT_UNDECIDED => BackendError::ContactUndecided(msg),
        status::PANIC => BackendError::Internal(format!("kernel library {}: {msg}", lib.name)),
        status::FAILED => BackendError::Failed(msg),
        other => BackendError::Failed(format!("kernel library {}: status {other}: {msg}", lib.name)),
    }))
}

/// Runs a call that makes a body, as the trait's answer.
fn made(k: &DylibKernel, call: impl FnOnce(*mut *mut SckBody, *mut SckBytes) -> SckStatus) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let mut out: *mut SckBody = std::ptr::null_mut();
    let mut err = SckBytes::EMPTY;
    let code = call(&raw mut out, &raw mut err);
    match answer(&k.lib, code, err)? {
        Ok(()) if out.is_null() => Some(Err(BackendError::Failed(format!("kernel library {}: no body", k.lib.name)))),
        Ok(()) => Some(Ok(k.body(out))),
        Err(e) => Some(Err(e)),
    }
}

fn v3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn primitive_of(p: &Primitive) -> SckPrimitive {
    let mut v = [0.0; 16];
    let kind = match *p {
        Primitive::Box { a, b } => {
            v[0..3].copy_from_slice(&v3(a));
            v[3..6].copy_from_slice(&v3(b));
            primitive::BOX
        }
        Primitive::Cylinder { base, axis, radius, height } => {
            v[0..3].copy_from_slice(&v3(base));
            v[3..6].copy_from_slice(&v3(axis));
            v[6] = radius;
            v[7] = height;
            primitive::CYLINDER
        }
        Primitive::Sphere { center, radius } => {
            v[0..3].copy_from_slice(&v3(center));
            v[3] = radius;
            primitive::SPHERE
        }
        Primitive::Torus { center, major, minor } => {
            v[0..3].copy_from_slice(&v3(center));
            v[3] = major;
            v[4] = minor;
            primitive::TORUS
        }
        Primitive::Wedge { corner, size, top_x, top_z } => {
            v[0..3].copy_from_slice(&v3(corner));
            v[3..6].copy_from_slice(&v3(size));
            v[6..8].copy_from_slice(&top_x);
            v[8..10].copy_from_slice(&top_z);
            primitive::WEDGE
        }
    };
    SckPrimitive { kind, v }
}

fn turn_code(turn: FilletTurn) -> u32 {
    match turn {
        FilletTurn::Mitre => 0,
        FilletTurn::Swept => 1,
        FilletTurn::Auto => 2,
        FilletTurn::MitreFirst => 3,
    }
}

impl HeldKernel for DylibKernel {
    fn backend(&self) -> BackendId {
        BackendId(self.lib.name)
    }

    /// The library's version and build, and a digest of the library file itself: what a design
    /// built on it records (`docs/design/kernel-layer.md` §5), so a design built on another build
    /// of the same version replays, and no install path (a user's folders) is written into it.
    fn version(&self) -> Option<String> {
        let digest = self.lib.digest.get_or_init(|| file_digest(&self.lib.path));
        Some(format!("{} ({}; sha256 {digest})", self.lib.version, self.lib.build))
    }

    fn primitive(&self, p: &Primitive) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let p = primitive_of(p);
        // SAFETY: the table's function, with a readable primitive and writable outs.
        made(self, |out, err| unsafe { (self.t().kernel_primitive)(&raw const p, out, err) })
    }

    fn boolean(&self, a: &dyn HeldBody, b: &dyn HeldBody, op: BoolOp) -> Option<Result<Option<Arc<dyn HeldBody>>, BackendError>> {
        let (a, b) = (self.handle_of(a)?, self.handle_of(b)?);
        let op = match op {
            BoolOp::Union => 0,
            BoolOp::Cut => 1,
            BoolOp::Intersect => 2,
        };
        let mut out: *mut SckBody = std::ptr::null_mut();
        let mut err = SckBytes::EMPTY;
        // SAFETY: the table's function with this library's handles and writable outs.
        let code = unsafe { (self.t().kernel_boolean)(a, b, op, &raw mut out, &raw mut err) };
        Some(answer(&self.lib, code, err)?.map(|()| (!out.is_null()).then(|| self.body(out))))
    }

    fn fillet(&self, body: &dyn HeldBody, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let h = self.handle_of(body)?;
        let picks: Vec<[f64; 3]> = edges.iter().map(|&e| v3(e)).collect();
        let turn = turn_code(turn);
        // SAFETY: the table's function with this library's handle, `picks.len()` readable points.
        made(self, |out, err| unsafe { (self.t().kernel_fillet)(h, picks.as_ptr(), picks.len(), radius, turn, out, err) })
    }

    fn fillet_removing(
        &self,
        body: &dyn HeldBody,
        edges: &[Vec3],
        radius: f64,
        turn: FilletTurn,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<Vec3>), BackendError>> {
        let h = self.handle_of(body)?;
        let picks: Vec<[f64; 3]> = edges.iter().map(|&e| v3(e)).collect();
        let mut gone = SckBytes::EMPTY;
        let gone_at = &raw mut gone;
        // SAFETY: the table's function with this library's handle, readable points, writable outs.
        let body = made(self, |out, err| unsafe {
            (self.t().kernel_fillet_removing)(h, picks.as_ptr(), picks.len(), radius, turn_code(turn), out, gone_at, err)
        });
        let gone = take_bytes(&self.lib, gone);
        let gone: Vec<Vec3> = gone
            .as_chunks::<24>()
            .0
            .iter()
            .map(|c| {
                let f = |i: usize| c.get(i * 8..i * 8 + 8).and_then(|b| <[u8; 8]>::try_from(b).ok()).map_or(f64::NAN, f64::from_ne_bytes);
                Vec3 { x: f(0), y: f(1), z: f(2) }
            })
            .collect();
        Some(body?.map(|b| (b, gone)))
    }

    fn fillet_each(&self, body: &dyn HeldBody, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let h = self.handle_of(body)?;
        if radii.len() != edges.len() {
            return Some(Err(BackendError::Invalid(format!("{} edges, {} radii", edges.len(), radii.len()))));
        }
        let picks: Vec<[f64; 3]> = edges.iter().map(|&e| v3(e)).collect();
        // SAFETY: the table's function with this library's handle, `picks.len()` points and radii.
        made(self, |out, err| unsafe { (self.t().kernel_fillet_each)(h, picks.as_ptr(), radii.as_ptr(), picks.len(), turn_code(turn), out, err) })
    }

    fn restore(&self, stored: &StoredBody) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let (v, b) = (stored.version.as_bytes(), stored.bytes.as_slice());
        // SAFETY: the table's function with readable slices and writable outs.
        made(self, |out, err| unsafe { (self.t().kernel_restore)(v.as_ptr(), v.len(), b.as_ptr(), b.len(), out, err) })
    }

    fn continuity_levels(&self, by: solidcraft_kernel_api::Construction) -> solidcraft_kernel_api::ContinuityLevels {
        // Asked often and fixed per kernel: asked across once per construction.
        let mut known = self.lib.levels.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(&(_, levels)) = known.iter().find(|(c, _)| *c == by) {
            return levels;
        }
        let levels = match self.call::<solidcraft_kernel_api::ContinuityLevels>(op::CONTINUITY_LEVELS, &[], &(by,), None) {
            Some(Ok(levels)) => levels,
            _ => solidcraft_kernel_api::ContinuityLevels::default_for(by),
        };
        known.push((by, levels));
        levels
    }

    fn import(&self, exported: &Exported) -> Option<Result<solidcraft_kernel_api::Imported, BackendError>> {
        let saved = solidcraft_kernel_api::record::native::Saved {
            solid: exported.record.clone(),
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
        let bytes = match solidcraft_kernel_api::record::native::encode(&saved) {
            Ok(b) => b,
            Err(e) => return Some(Err(BackendError::Exchange(e.to_string()))),
        };
        let got: Result<(u64, Vec<u64>, Vec<u64>), BackendError> = self.call(op::IMPORT, &[], &(Record(bytes),), None)?;
        Some(got.map(|(body, faces, edges)| solidcraft_kernel_api::Imported { body: self.wrap(body), faces, edges }))
    }

    fn union_all(&self, bodies: &[&dyn HeldBody]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::UNION_ALL, bodies, &())
    }

    fn chamfer_sides(
        &self,
        body: &dyn HeldBody,
        edges: &[Vec3],
        d1: f64,
        side: solidcraft_kernel_api::ChamferSide,
        flip: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::CHAMFER_SIDES, &[body], &(edges, d1, side, flip))
    }

    fn chamfer_end(&self, body: &dyn HeldBody, end: &solidcraft_kernel_api::EndChamfer) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::CHAMFER_END, &[body], &(end,))
    }

    fn fillet_variable(
        &self,
        body: &dyn HeldBody,
        edge_at: Vec3,
        start: Vec3,
        law: &solidcraft_kernel_api::op_values::RadiusSpline,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::FILLET_VARIABLE, &[body], &(edge_at, start, law))
    }

    fn fillet_variable_chain(
        &self,
        body: &dyn HeldBody,
        edges: &[Vec3],
        start: Vec3,
        law: &solidcraft_kernel_api::op_values::RadiusSpline,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::FILLET_VARIABLE_CHAIN, &[body], &(edges, start, law))
    }

    fn fillet_tapered(
        &self,
        body: &dyn HeldBody,
        edges: &[Vec3],
        radius: f64,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<Option<solidcraft_kernel_api::op_values::Taper>>), BackendError>> {
        let got: Result<(u64, Vec<Option<solidcraft_kernel_api::op_values::Taper>>), BackendError> =
            self.call(op::FILLET_TAPERED, &[body], &(edges, radius), None)?;
        Some(got.map(|(b, t)| (self.wrap(b), t)))
    }

    fn fillet_chord(&self, body: &dyn HeldBody, edges: &[Vec3], chord: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::FILLET_CHORD, &[body], &(edges, chord))
    }

    fn fillet_g2(&self, body: &dyn HeldBody, edges: &[Vec3], radius: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::FILLET_G2, &[body], &(edges, radius))
    }

    fn fillet_g2_corners(
        &self,
        body: &dyn HeldBody,
        edges: &[Vec3],
        radius: f64,
        setbacks: &[(Vec3, f64)],
        curvature: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::FILLET_G2_CORNERS, &[body], &(edges, radius, setbacks, curvature))
    }

    fn fillet_two_distances(
        &self,
        body: &dyn HeldBody,
        edges: &[Vec3],
        distances: [f64; 2],
        flip: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::FILLET_TWO_DISTANCES, &[body], &(edges, distances, flip))
    }

    fn fillet_radii(&self, body: &dyn HeldBody, edges: &[(Vec3, f64)]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::FILLET_RADII, &[body], &(edges,))
    }

    fn chamfer_vertices(&self, body: &dyn HeldBody, vertices: &[Vec3], distances: [f64; 3]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::CHAMFER_VERTICES, &[body], &(vertices, distances))
    }

    fn raise_band(&self, body: &dyn HeldBody, at: Vec3, width: f64, height: f64, outside: bool) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::RAISE_BAND, &[body], &(at, width, height, outside))
    }

    fn extrude_sheet(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        chains: &[Vec<solidcraft_kernel_api::Seg2>],
        start: f64,
        end: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::EXTRUDE_SHEET, &[], &(plane, chains, start, end))
    }

    fn revolve_sheet(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        chains: &[Vec<solidcraft_kernel_api::Seg2>],
        axis: solidcraft_kernel_api::Axis2,
        start: f64,
        sweep: f64,
        faced: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::REVOLVE_SHEET, &[], &(plane, chains, axis, start, sweep, faced))
    }

    fn loft_sheet(
        &self,
        sections: &[(solidcraft_kernel_api::Plane, Vec<solidcraft_kernel_api::Seg2>)],
        rails: &[Vec<Vec3>],
        fit: solidcraft_kernel_api::RailFit,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::LOFT_SHEET, &[], &(sections, rails, fit))
    }

    fn copy_faces(&self, body: &dyn HeldBody, at: &[Vec3]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::COPY_FACES, &[body], &(at,))
    }

    fn extend_edges(&self, body: &dyn HeldBody, at: &[Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::EXTEND_EDGES, &[body], &(at, distance))
    }

    fn patch_edges(&self, body: &dyn HeldBody, at: &[Vec3]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::PATCH_EDGES, &[body], &(at,))
    }

    fn remove_faces(&self, body: &dyn HeldBody, faces: &[u64]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::REMOVE_FACES, &[body], &(faces,))
    }

    fn reverse_faces(&self, body: &dyn HeldBody, at: &[Vec3]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::REVERSE_FACES, &[body], &(at,))
    }

    fn unstitch(&self, body: &dyn HeldBody, at: &[Vec3]) -> Option<Result<(Vec<Arc<dyn HeldBody>>, Option<Arc<dyn HeldBody>>), BackendError>> {
        let got: Result<(Vec<u64>, Option<u64>), BackendError> = self.call(op::UNSTITCH, &[body], &(at,), None)?;
        Some(got.map(|(pieces, rest)| (pieces.into_iter().map(|h| self.wrap(h)).collect(), rest.map(|h| self.wrap(h)))))
    }

    fn stitch(&self, bodies: &[&dyn HeldBody], tol: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::STITCH, bodies, &(tol,))
    }

    fn join_pieces(&self, bodies: &[&dyn HeldBody]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::JOIN_PIECES, bodies, &())
    }

    fn fillet_setback(
        &self,
        body: &dyn HeldBody,
        edges: &[Vec3],
        radius: f64,
        setbacks: &[(Vec3, f64)],
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::FILLET_SETBACK, &[body], &(edges, radius, setbacks))
    }

    fn chamfer_carrying_face(&self, body: &dyn HeldBody, edges: &[Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::CHAMFER_CARRYING_FACE, &[body], &(edges, distance))
    }

    fn chamfer_sides_carrying_face(
        &self,
        body: &dyn HeldBody,
        edges: &[Vec3],
        d1: f64,
        side: solidcraft_kernel_api::ChamferSide,
        flip: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::CHAMFER_SIDES_CARRYING_FACE, &[body], &(edges, d1, side, flip))
    }

    fn chamfer(&self, body: &dyn HeldBody, edges: &[Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::CHAMFER, &[body], &(edges, distance))
    }

    fn shell(&self, body: &dyn HeldBody, open: &[Vec3], thickness: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::SHELL, &[body], &(open, thickness))
    }

    fn thicken(&self, body: &dyn HeldBody, thickness: f64, symmetric: bool) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::THICKEN, &[body], &(thickness, symmetric))
    }

    fn offset_tool(
        &self,
        body: &dyn HeldBody,
        faces: Option<&[Vec3]>,
        distance: f64,
        round: Option<f64>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::OFFSET_TOOL, &[body], &(faces, distance, round))
    }

    fn untrim(
        &self,
        body: &dyn HeldBody,
        face: u64,
        holes: solidcraft_kernel_api::UntrimHoles<'_>,
        outer: bool,
        in_place: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let holes = match holes {
            solidcraft_kernel_api::UntrimHoles::All => None,
            solidcraft_kernel_api::UntrimHoles::At(at) => Some(at),
        };
        self.one(op::UNTRIM, &[body], &(face, holes, outer, in_place))
    }

    fn offset_surface(&self, body: &dyn HeldBody, faces: &[u64], distance: f64, tolerance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::OFFSET_SURFACE, &[body], &(faces, distance, tolerance))
    }

    fn offset_faces(&self, body: &dyn HeldBody, at: &[Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::OFFSET_FACES, &[body], &(at, distance))
    }

    fn transform_face(
        &self,
        body: &dyn HeldBody,
        at: Vec3,
        translate: Vec3,
        origin: Vec3,
        axis: Vec3,
        angle: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::TRANSFORM_FACE, &[body], &(at, translate, origin, axis, angle))
    }

    fn draft(
        &self,
        body: &dyn HeldBody,
        faces: &[Vec3],
        neutral: &solidcraft_kernel_api::Plane,
        pull: Vec3,
        angle: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::DRAFT, &[body], &(faces, neutral, pull, angle))
    }

    fn mirror_symmetric(&self, parts: &[&dyn HeldBody], origin: Vec3, normal: Vec3) -> Option<Result<bool, BackendError>> {
        self.call(op::MIRROR_SYMMETRIC, parts, &(origin, normal), None)
    }

    fn loft_regions(
        &self,
        sections: &[(solidcraft_kernel_api::Plane, solidcraft_kernel_api::Region2)],
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::LOFT_REGIONS, &[], &(sections,))
    }

    fn loft_to_point(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        section: &solidcraft_kernel_api::Loop2,
        apex: Vec3,
        rails: &[Vec<Vec3>],
        fit: solidcraft_kernel_api::RailFit,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::LOFT_TO_POINT, &[], &(plane, section, apex, rails, fit))
    }

    fn loft_to_point_tangent(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        section: &solidcraft_kernel_api::Loop2,
        apex: Vec3,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::LOFT_TO_POINT_TANGENT, &[], &(plane, section, apex))
    }

    fn loft(
        &self,
        sections: &[(solidcraft_kernel_api::Plane, solidcraft_kernel_api::Loop2)],
        rails: &[Vec<Vec3>],
        fit: solidcraft_kernel_api::RailFit,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::LOFT, &[], &(sections, rails, fit))
    }

    fn extrude(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        regions: &[solidcraft_kernel_api::Region2],
        start: f64,
        end: f64,
        sides: solidcraft_kernel_api::ExtrudeSides<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        let (code, pred) = match sides {
            solidcraft_kernel_api::ExtrudeSides::AsDrawn => (0u8, None),
            solidcraft_kernel_api::ExtrudeSides::Whole(f) => (1, Some(f)),
        };
        self.many(op::EXTRUDE, &[], &(plane, regions, start, end, code), pred)
    }

    fn extrude_material(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        regions: &[solidcraft_kernel_api::Region2],
        start: f64,
        end: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::EXTRUDE_MATERIAL, &[], &(plane, regions, start, end))
    }

    fn extrude_tapered(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        region: &solidcraft_kernel_api::Region2,
        taper: &solidcraft_kernel_api::Taper,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::EXTRUDE_TAPERED, &[], &(plane, region, taper))
    }

    fn revolve(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        regions: &[solidcraft_kernel_api::Region2],
        axis: solidcraft_kernel_api::Axis2,
        angle: f64,
        whole: bool,
        sides: solidcraft_kernel_api::RevolveSides<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        use solidcraft_kernel_api::RevolveSides;
        let (code, pred) = match sides {
            RevolveSides::AsDrawn => (0u8, None),
            RevolveSides::JoinArcs => (1, None),
            RevolveSides::JoinFreeForm(f) => (2, Some(f)),
            RevolveSides::JoinArcsAndFreeForm(f) => (3, Some(f)),
        };
        self.many(op::REVOLVE, &[], &(plane, regions, axis, angle, whole, code), pred)
    }

    fn split_faces(
        &self,
        body: &dyn HeldBody,
        faces: &[u64],
        tool: &solidcraft_kernel_api::HeldSplitTool<'_>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let (tool, extra) = split_tool(tool, 1);
        let bodies: Vec<&dyn HeldBody> = std::iter::once(body).chain(extra).collect();
        self.one(op::SPLIT_FACES, &bodies, &(faces, tool))
    }

    fn split_faces_where_crossed(
        &self,
        body: &dyn HeldBody,
        faces: &[u64],
        tool: &solidcraft_kernel_api::HeldSplitTool<'_>,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<u64>), BackendError>> {
        let (tool, extra) = split_tool(tool, 1);
        let bodies: Vec<&dyn HeldBody> = std::iter::once(body).chain(extra).collect();
        let got: Result<(u64, Vec<u64>), BackendError> = self.call(op::SPLIT_FACES_WHERE_CROSSED, &bodies, &(faces, tool), None)?;
        Some(got.map(|(b, crossed)| (self.wrap(b), crossed)))
    }

    #[allow(clippy::too_many_arguments)]
    fn blend_between(
        &self,
        a: &dyn HeldBody,
        picks_a: &[Vec3],
        b: &dyn HeldBody,
        picks_b: &[Vec3],
        orders: [u8; 2],
        crown: [f64; 2],
        align: Option<[Vec3; 2]>,
        seam: Option<[Vec3; 2]>,
        samples: usize,
    ) -> Option<Result<(Arc<dyn HeldBody>, f64), BackendError>> {
        let got: Result<(u64, f64), BackendError> =
            self.call(op::BLEND_BETWEEN, &[a, b], &(picks_a, picks_b, orders, crown, align, seam, samples), None)?;
        Some(got.map(|(made, gap)| (self.wrap(made), gap)))
    }

    fn patch_edges_on_face(
        &self,
        body: &dyn HeldBody,
        at: &[Vec3],
        support: &dyn HeldBody,
        face: u64,
        tolerance: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::PATCH_EDGES_ON_FACE, &[body, support], &(at, face, tolerance))
    }

    fn morph(
        &self,
        target: &dyn HeldBody,
        base: &dyn HeldBody,
        base_face: u64,
        control: &dyn HeldBody,
        control_face: u64,
        options: &solidcraft_kernel_api::HeldMorph,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::MORPH, &[target, base, control], &(base_face, control_face, options))
    }

    fn split_body(
        &self,
        body: &dyn HeldBody,
        tool: &solidcraft_kernel_api::HeldSplitTool<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        let (tool, extra) = split_tool(tool, 1);
        let bodies: Vec<&dyn HeldBody> = std::iter::once(body).chain(extra).collect();
        self.many(op::SPLIT_BODY, &bodies, &(tool,), None)
    }

    fn split_body_by_faces(
        &self,
        body: &dyn HeldBody,
        sheet: &dyn HeldBody,
        face: u64,
        faces: &[u64],
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        self.many(op::SPLIT_BODY_BY_FACES, &[body, sheet], &(face, faces), None)
    }

    fn split_sheet_where_it_cuts(&self, body: &dyn HeldBody, sheet: &dyn HeldBody) -> Option<Result<Option<Vec<Arc<dyn HeldBody>>>, BackendError>> {
        let got: Result<Option<Vec<u64>>, BackendError> = self.call(op::SPLIT_SHEET_WHERE_IT_CUTS, &[body, sheet], &(), None)?;
        Some(got.map(|v| v.map(|hs| hs.into_iter().map(|h| self.wrap(h)).collect())))
    }

    fn split_body_by_sheet_where_it_cuts(
        &self,
        body: &dyn HeldBody,
        sheet: &dyn HeldBody,
        face: u64,
    ) -> Option<Result<Option<Vec<Arc<dyn HeldBody>>>, BackendError>> {
        let got: Result<Option<Vec<u64>>, BackendError> = self.call(op::SPLIT_BODY_BY_SHEET_WHERE_IT_CUTS, &[body, sheet], &(face,), None)?;
        Some(got.map(|v| v.map(|hs| hs.into_iter().map(|h| self.wrap(h)).collect())))
    }

    fn trim_keep(
        &self,
        body: &dyn HeldBody,
        tool: &solidcraft_kernel_api::HeldSplitTool<'_>,
        keep: solidcraft_kernel_api::TrimKeep<'_>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let (tool, extra) = split_tool(tool, 1);
        let bodies: Vec<&dyn HeldBody> = std::iter::once(body).chain(extra).collect();
        self.one(op::TRIM_KEEP, &bodies, &(tool, keep_wire(keep)))
    }

    fn mutual_trim(
        &self,
        a: &dyn HeldBody,
        b: &dyn HeldBody,
        keep_a: solidcraft_kernel_api::TrimKeep<'_>,
        keep_b: solidcraft_kernel_api::TrimKeep<'_>,
        extend: bool,
    ) -> Option<Result<(Arc<dyn HeldBody>, Arc<dyn HeldBody>), BackendError>> {
        let got: Result<(u64, u64), BackendError> = self.call(op::MUTUAL_TRIM, &[a, b], &(keep_wire(keep_a), keep_wire(keep_b), extend), None)?;
        Some(got.map(|(ma, mb)| (self.wrap(ma), self.wrap(mb))))
    }

    fn revolve_curves(
        &self,
        profile: &[solidcraft_kernel_api::profiles::ProfileCurve],
        origin: [f64; 3],
        axis: [f64; 3],
        angle: f64,
        cap: bool,
        place: Option<&solidcraft_kernel_api::affine::Matrix>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::REVOLVE_CURVES, &[], &(profile, origin, axis, angle, cap, place))
    }

    fn extrude_curves(
        &self,
        profile: &[solidcraft_kernel_api::profiles::ProfileCurve],
        direction: [f64; 3],
        distance: f64,
        cap: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::EXTRUDE_CURVES, &[], &(profile, direction, distance, cap))
    }

    fn planar_faces(&self, loops: &[solidcraft_kernel_api::profiles::ProfileCurve]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::PLANAR_FACES, &[], &(loops,))
    }

    fn sweep(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        region: &solidcraft_kernel_api::Region2,
        path: &[solidcraft_kernel_api::PathSpan],
        options: &solidcraft_kernel_api::SweepOptions,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let path: Vec<WirePath> = path.iter().map(WirePath::from).collect();
        self.one(op::SWEEP, &[], &(plane, region, path, options))
    }

    fn sweep_sheet(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        chains: &[Vec<solidcraft_kernel_api::Seg2>],
        path: &[solidcraft_kernel_api::PathSpan],
        options: &solidcraft_kernel_api::SweepOptions,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let path: Vec<WirePath> = path.iter().map(WirePath::from).collect();
        self.one(op::SWEEP_SHEET, &[], &(plane, chains, path, options))
    }

    fn sweep_points(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        region: &solidcraft_kernel_api::Region2,
        path: &solidcraft_kernel_api::PointPath,
        options: &solidcraft_kernel_api::SweepOptions,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::SWEEP_POINTS, &[], &(plane, region, solidcraft_kernel_abi_export::wire::point_path(path), options))
    }

    fn sweep_helix(
        &self,
        plane: &solidcraft_kernel_api::Plane,
        region: &solidcraft_kernel_api::Region2,
        helix: &solidcraft_kernel_api::Helix<'_>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::SWEEP_HELIX, &[], &(plane, region, solidcraft_kernel_abi_export::wire::Helix::from(helix)))
    }

    fn ball(
        &self,
        center: [f64; 3],
        radius: f64,
        place: Option<&solidcraft_kernel_api::affine::Matrix>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        self.one(op::BALL, &[], &(center, radius, place))
    }
}

/// A body a kernel library holds: its handle, released when this drops.
#[derive(Debug)]
pub struct DylibBody {
    lib: Arc<Lib>,
    handle: *mut SckBody,
    /// The library's hold on the body, shared with what outlives this value but needs the body
    /// (an edge's curve, asked for points later).
    held: Arc<Held>,
    /// The answers to the questions whose answer is fixed for the body ([`DylibBody::query_kept`]).
    kept: Kept,
}

/// A body's fixed answers, by question and arguments: each the decoded answer (`Option<T>`, `None`
/// for a question the kernel does not take). A body never changes, so neither do they.
#[derive(Default)]
struct Kept(std::sync::Mutex<std::collections::HashMap<(u32, Vec<u8>), KeptAnswer>>);

/// One kept answer, decoded: an `Option<T>` of the question's answer type.
type KeptAnswer = Arc<dyn std::any::Any + Send + Sync>;

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Kept")
    }
}

// SAFETY: the library's bodies are its kernel's `Arc<dyn HeldBody>`, which is Send + Sync; the
// handle is only passed back to it.
unsafe impl Send for DylibBody {}
// SAFETY: as for Send.
unsafe impl Sync for DylibBody {}

/// The library's hold on one body, released when its last holder drops.
#[derive(Debug)]
struct Held {
    lib: Arc<Lib>,
    handle: *mut SckBody,
}

// SAFETY: as for DylibBody: the handle is only passed back to the library that made it.
unsafe impl Send for Held {}
// SAFETY: as for Send.
unsafe impl Sync for Held {}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: released once, by the library that made it.
        unsafe { (self.lib.table.body_release)(self.handle) };
    }
}

impl DylibBody {
    /// The body behind a handle `lib` made, held here.
    fn new(lib: Arc<Lib>, handle: *mut SckBody) -> DylibBody {
        DylibBody { held: Arc::new(Held { lib: lib.clone(), handle }), lib, handle, kept: Kept::default() }
    }
}

impl DylibBody {
    fn t(&self) -> &'static SckKernelV1 {
        self.lib.table
    }

    fn h(&self) -> *const SckBody {
        self.handle.cast_const()
    }

    /// A body this one's library made, held here.
    fn sibling(&self, call: impl FnOnce(*mut *mut SckBody, *mut SckBytes) -> SckStatus) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        made(&DylibKernel { lib: self.lib.clone() }, call)
    }

    /// Runs a call with an `err` out, as the trait's answer.
    fn ask(&self, call: impl FnOnce(*mut SckBytes) -> SckStatus) -> Option<Result<(), BackendError>> {
        let mut err = SckBytes::EMPTY;
        let code = call(&raw mut err);
        answer(&self.lib, code, err)
    }
}

/// `n` items at `p` (null or zero: none), copied.
///
/// # Safety
/// `p` points to `n` readable items, or is null.
unsafe fn copied<T: Copy>(p: *const T, n: usize) -> Vec<T> {
    if p.is_null() || n == 0 {
        return Vec::new();
    }
    // SAFETY: the caller's.
    unsafe { std::slice::from_raw_parts(p, n) }.to_vec()
}

/// A mesh the library filled, copied into the trait's form. Offsets past the arrays leave the
/// edge empty rather than read past them.
///
/// # Safety
/// The mesh's pointers and lengths are as `SckMesh` documents.
unsafe fn mesh_of(m: &SckMesh) -> HeldMesh {
    // SAFETY: the caller's, array by array.
    unsafe {
        let edge_points = copied(m.edge_points, m.n_edge_points);
        let edge_offsets = copied(m.edge_offsets, m.n_edges + usize::from(m.n_edges > 0));
        let edge_faces = copied(m.edge_faces, m.n_edge_faces);
        let edge_face_offsets = copied(m.edge_face_offsets, m.n_edges + usize::from(m.n_edges > 0));
        let span = |v: &[[f64; 3]], o: &[usize], i: usize| {
            o.get(i).zip(o.get(i + 1)).and_then(|(&a, &b)| v.get(a..b)).map(<[_]>::to_vec).unwrap_or_default()
        };
        let fspan =
            |v: &[u64], o: &[usize], i: usize| o.get(i).zip(o.get(i + 1)).and_then(|(&a, &b)| v.get(a..b)).map(<[_]>::to_vec).unwrap_or_default();
        let flags = |p: *const u8, n: usize| copied(p, n).into_iter().map(|b| b != 0).collect::<Vec<bool>>();
        let SckMesh { positions, normals, n_positions, triangles, tri_face, n_triangles, .. } = *m;
        HeldMesh {
            positions: copied(positions, n_positions),
            normals: copied(normals, n_positions),
            triangles: copied(triangles, n_triangles),
            tri_face: copied(tri_face, n_triangles),
            edges: (0..m.n_edges).map(|i| span(&edge_points, &edge_offsets, i)).collect(),
            edge_faces: (0..m.n_edges).map(|i| fspan(&edge_faces, &edge_face_offsets, i)).collect(),
            edge_ids: copied(m.edge_ids, m.n_edge_ids),
            seams: flags(m.seams, m.n_seams),
            smooth: flags(m.smooth, m.n_smooth),
            sharp: flags(m.sharp, m.n_sharp),
        }
    }
}

impl HeldBody for DylibBody {
    fn backend(&self) -> BackendId {
        BackendId(self.lib.name)
    }

    fn export(&self) -> Result<Exported, BackendError> {
        let mut out = SckBytes::EMPTY;
        // SAFETY: the table's function with this library's handle and writable outs.
        let done = self.ask(|err| unsafe { (self.t().body_export)(self.h(), &raw mut out, err) });
        let bytes = take_bytes(&self.lib, out);
        match done {
            None => Err(BackendError::Exchange(format!("kernel library {} gives no record", self.lib.name))),
            Some(Err(e)) => Err(e),
            Some(Ok(())) => {
                let saved = solidcraft_kernel_api::record::native::decode(&bytes).map_err(|e| BackendError::Exchange(e.to_string()))?;
                Ok(Exported { record: saved.solid, history: None })
            }
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn bounds(&self) -> Option<[[f64; 3]; 2]> {
        let mut out = [[0.0; 3]; 2];
        // SAFETY: the table's function with this library's handle and a writable out.
        (unsafe { (self.t().body_bounds)(self.h(), &raw mut out) } == status::OK).then_some(out)
    }

    fn tolerance(&self) -> Option<f64> {
        let mut out = 0.0;
        // SAFETY: as for bounds.
        (unsafe { (self.t().body_tolerance)(self.h(), &raw mut out) } == status::OK).then_some(out)
    }

    fn counts(&self) -> Option<(usize, usize)> {
        let (mut f, mut e) = (0usize, 0usize);
        // SAFETY: as for bounds.
        (unsafe { (self.t().body_counts)(self.h(), &raw mut f, &raw mut e) } == status::OK).then_some((f, e))
    }

    fn is_sheet(&self) -> Option<bool> {
        let mut out = 0u8;
        // SAFETY: as for bounds.
        (unsafe { (self.t().body_is_sheet)(self.h(), &raw mut out) } == status::OK).then_some(out != 0)
    }

    fn tessellate(&self, chord: f64, angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
        let mut m = SckMesh::empty();
        // SAFETY: the table's function with this library's handle and a writable mesh.
        let done = self.ask(|err| unsafe { (self.t().body_tessellate)(self.h(), chord, angle.unwrap_or(f64::NAN), &raw mut m, err) });
        let mesh = match done {
            Some(Ok(())) => {
                // SAFETY: the library filled `m` as SckMesh documents.
                let mesh = unsafe { mesh_of(&m) };
                Some(Ok(mesh))
            }
            Some(Err(e)) => Some(Err(e)),
            None => None,
        };
        // SAFETY: freed once, by the library that filled it (a no-op for an empty mesh).
        unsafe { (self.t().mesh_free)(&raw mut m) };
        mesh
    }

    fn store(&self) -> Option<Result<StoredBody, BackendError>> {
        let (mut v, mut b) = (SckBytes::EMPTY, SckBytes::EMPTY);
        // SAFETY: the table's function with this library's handle and writable outs.
        let done = self.ask(|err| unsafe { (self.t().body_store)(self.h(), &raw mut v, &raw mut b, err) });
        let (version, bytes) = (take_bytes(&self.lib, v), take_bytes(&self.lib, b));
        Some(done?.map(|()| StoredBody { version: String::from_utf8_lossy(&version).into_owned(), bytes }))
    }

    fn mass(&self) -> Option<Result<solidcraft_kernel_api::HeldMass, BackendError>> {
        let mut m = SckMass::default();
        // SAFETY: the table's function with this library's handle and a writable out.
        let done = self.ask(|err| unsafe { (self.t().body_mass)(self.h(), &raw mut m, err) });
        Some(done?.map(|()| solidcraft_kernel_api::HeldMass { volume: m.volume, area: m.area, centroid: m.centroid }))
    }

    fn check(&self, faces: Option<&[u64]>, rigor: solidcraft_kernel_api::Rigor) -> Option<Result<solidcraft_kernel_api::Validity, BackendError>> {
        let why: Result<Option<String>, BackendError> = self.query(query::CHECK, &(faces, rigor))?;
        Some(why.map(|why| why.map_or(solidcraft_kernel_api::Validity::Valid, solidcraft_kernel_api::Validity::Invalid)))
    }

    fn moved(&self, matrix: [[f64; 4]; 4]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        // SAFETY: the table's function with this library's handle, a readable matrix, writable outs.
        self.sibling(|out, err| unsafe { (self.t().body_moved)(self.h(), &raw const matrix, out, err) })
    }

    fn transformed(&self, matrix: [[f64; 4]; 4]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        // SAFETY: as for moved.
        self.sibling(|out, err| unsafe { (self.t().body_transformed)(self.h(), &raw const matrix, out, err) })
    }

    fn ray(&self, origin: [f64; 3], direction: [f64; 3]) -> Option<Result<Vec<FaceHit>, BackendError>> {
        let mut out = SckBytes::EMPTY;
        // SAFETY: the table's function with this library's handle, readable points, writable outs.
        let done = self.ask(|err| unsafe { (self.t().body_ray)(self.h(), &raw const origin, &raw const direction, &raw mut out, err) });
        let bytes = take_bytes(&self.lib, out);
        Some(done?.map(|()| {
            bytes
                .as_chunks::<{ std::mem::size_of::<SckFaceHit>() }>()
                .0
                .iter()
                .map(|c| {
                    // SAFETY: the library wrote whole SckFaceHit values (plain repr(C) data); read unaligned.
                    let h: SckFaceHit = unsafe { std::ptr::read_unaligned(c.as_ptr().cast::<SckFaceHit>()) };
                    FaceHit { face: usize::try_from(h.face).unwrap_or(usize::MAX), point: h.point, distance: h.distance }
                })
                .collect()
        }))
    }

    fn geometry_bytes(&self) -> Option<usize> {
        self.query_kept(query::GEOMETRY_BYTES, &()).and_then(Result::ok)
    }

    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        self.query_kept(query::TOPOLOGY, &())
    }

    fn history(&self) -> Option<Result<HeldHistory, BackendError>> {
        self.query_kept(query::HISTORY, &())
    }

    fn face_surface(&self, face: u64) -> Option<Result<HeldSurface, BackendError>> {
        self.query_kept(query::FACE_SURFACE, &(face,))
    }

    fn face_surface_points(&self, face: u64, points: &[[f64; 3]]) -> Option<Result<Vec<Option<[f64; 3]>>, BackendError>> {
        self.query(query::FACE_SURFACE_POINTS, &(face, points))
    }

    fn vertex_point(&self, vertex: u64) -> Option<Result<[f64; 3], BackendError>> {
        self.query_kept(query::VERTEX_POINT, &(vertex,))
    }

    fn face_plane(&self, face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        self.query_kept(query::FACE_PLANE, &(face,))
    }

    fn sketch_plane(&self, face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        self.query_kept(query::SKETCH_PLANE, &(face,))
    }

    fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
        let got: Result<([f64; 2], HeldCurveKind, Option<EdgeExact>), BackendError> = self.query_kept(query::EDGE_CURVE, &(edge,))?;
        Some(got.map(|(interval, kind, exact)| {
            Box::new(DylibCurve { body: self.held.clone(), edge, interval, kind, exact, obj: std::sync::OnceLock::new() }) as Box<dyn HeldCurve>
        }))
    }

    fn face_exact(&self, face: u64) -> Option<Result<FaceExact, BackendError>> {
        self.query_kept(query::FACE_EXACT, &(face,))
    }

    fn queries(&self) -> Option<Result<Box<dyn HeldQueries + '_>, BackendError>> {
        let got: Result<u64, BackendError> = self.query(query::QUERIES, &())?;
        Some(got.map(|obj| Box::new(DylibQueries(DylibObj { lib: self.lib.clone(), obj: obj as usize as *mut SckObj })) as Box<dyn HeldQueries + '_>))
    }

    fn face_sense(&self, face: u64) -> Option<Result<bool, BackendError>> {
        self.query_kept(query::FACE_SENSE, &(face,))
    }

    fn edge_tolerance(&self, edge: u64) -> Option<Result<f64, BackendError>> {
        self.query_kept(query::EDGE_TOLERANCE, &(edge,))
    }

    fn vertex_tolerance(&self, vertex: u64) -> Option<Result<f64, BackendError>> {
        self.query_kept(query::VERTEX_TOLERANCE, &(vertex,))
    }

    fn planar_edges_tolerance(&self) -> Option<Result<f64, BackendError>> {
        self.query_kept(query::PLANAR_EDGES_TOLERANCE, &())
    }

    fn prove(&self, faces: Option<&[u64]>) -> Option<Result<Vec<(u64, solidcraft_kernel_api::Certainty)>, BackendError>> {
        self.query(query::PROVE, &(faces,))
    }

    fn face_area(&self, face: u64, accuracy: f64) -> Option<Result<Option<f64>, BackendError>> {
        self.query_kept(query::FACE_AREA, &(face, accuracy))
    }

    fn face_line_hit(&self, face: u64, through: [f64; 3], direction: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        self.query(query::FACE_LINE_HIT, &(face, through, direction))
    }

    fn face_square_level(
        &self,
        face: u64,
        direction: [f64; 3],
        origin: [f64; 3],
    ) -> Option<Result<Option<solidcraft_kernel_api::SquareFaceLevel>, BackendError>> {
        self.query(query::FACE_SQUARE_LEVEL, &(face, direction, origin))
    }

    fn edges_within(&self, edges: &[u64], angle: f64) -> Option<Result<Vec<Option<bool>>, BackendError>> {
        self.query(query::EDGES_WITHIN, &(edges, angle))
    }

    fn edge_chain(&self, seeds: &[u64], passed_over: &[u64], angles: ChainAngles) -> Option<Result<Vec<u64>, BackendError>> {
        self.query(query::EDGE_CHAIN, &(seeds, passed_over, angles))
    }

    fn merge_faces(&self, edges: &[u64]) -> Option<Result<Option<Arc<dyn HeldBody>>, BackendError>> {
        let got: Result<Option<u64>, BackendError> = self.query(query::MERGE_FACES, &(edges,))?;
        Some(got.map(|b| b.map(|h| self.held(h))))
    }

    fn face_distances(&self, point: [f64; 3], reach: f64) -> Option<Result<Vec<(u64, f64)>, BackendError>> {
        self.query(query::FACE_DISTANCES, &(point, reach))
    }

    fn meets(&self, other: &dyn HeldBody, tol: f64) -> Option<Result<bool, BackendError>> {
        let other = self.sibling_handle(other)?;
        self.query_with(other, query::MEETS, &(tol,))
    }

    fn interiors_disjoint(&self, other: &dyn HeldBody) -> Option<Result<Option<bool>, BackendError>> {
        let other = self.sibling_handle(other)?;
        self.query_with(other, query::INTERIORS_DISJOINT, &())
    }

    fn closest_to_point(&self, point: [f64; 3], faces: &[u64], edges: &[u64]) -> Option<Result<Option<([f64; 3], f64)>, BackendError>> {
        self.query(query::CLOSEST_TO_POINT, &(point, faces, edges))
    }

    fn classify(&self, point: [f64; 3]) -> Option<Result<ClassifiedPoint, BackendError>> {
        self.query(query::CLASSIFY, &(point,))
    }

    fn point_on_face(&self, face: u64, point: [f64; 3], tolerance: f64) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        self.query(query::POINT_ON_FACE, &(face, point, tolerance))
    }

    fn point_within_face_outline(&self, face: u64, point: [f64; 3], tolerance: f64) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        self.query(query::POINT_WITHIN_FACE_OUTLINE, &(face, point, tolerance))
    }

    fn faces_clear_of_run_on(&self, column: &RunOnColumn) -> Option<Result<bool, BackendError>> {
        self.query(query::FACES_CLEAR_OF_RUN_ON, &(column,))
    }

    fn point_classes(&self, points: &[[f64; 3]]) -> Option<Result<Vec<solidcraft_kernel_api::body_values::PointClass>, BackendError>> {
        self.query(query::POINT_CLASSES, &(points,))
    }

    fn point_class(&self, point: [f64; 3]) -> Option<Result<solidcraft_kernel_api::body_values::PointClass, BackendError>> {
        self.query(query::POINT_CLASS, &(point,))
    }

    fn face_normal_at(&self, face: u64, point: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        self.query(query::FACE_NORMAL_AT, &(face, point))
    }

    fn material_sides_at(
        &self,
        point: [f64; 3],
        normal: [f64; 3],
    ) -> Option<Result<solidcraft_kernel_api::body_values::MaterialSides, BackendError>> {
        self.query(query::MATERIAL_SIDES_AT, &(point, normal))
    }

    fn edge_datum(&self, edge: u64) -> Option<Result<EdgeDatum, BackendError>> {
        self.query_kept(query::EDGE_DATUM, &(edge,))
    }

    fn region_contacts(&self) -> Option<Result<Vec<solidcraft_kernel_api::record::brep::part::RegionContact>, BackendError>> {
        self.query_kept(query::REGION_CONTACTS, &())
    }

    fn parts(&self, groups: &[Vec<usize>]) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        let got: Result<Vec<u64>, BackendError> = self.query(query::PARTS, &(groups,))?;
        Some(got.map(|hs| hs.into_iter().map(|h| self.held(h)).collect()))
    }

    fn fire_rays(&self, rays: &[([f64; 3], [f64; 3])]) -> Option<Vec<Result<Option<HeldRayPick>, BackendError>>> {
        let got: Vec<(SckStatus, String, Option<HeldRayPick>)> = self.query(query::FIRE_RAYS, &(rays,))?.ok()?;
        Some(
            got.into_iter()
                .map(|(code, msg, pick)| match code {
                    status::OK => Ok(pick),
                    code => Err(error_of(&self.lib, code, msg)),
                })
                .collect(),
        )
    }
}

// --- Every other question, by number ([`query`]) -------------------------------------------------

/// Question `q` about the body `body` of `lib` (and `other`), its arguments encoded already.
fn ask_body<T: serde::de::DeserializeOwned>(
    lib: &Lib,
    body: *const SckBody,
    other: *const SckBody,
    q: u32,
    args: &[u8],
) -> Option<Result<T, BackendError>> {
    count(&QUERIES_ASKED, q);
    let mut out = SckBytes::EMPTY;
    let mut err = SckBytes::EMPTY;
    // SAFETY: the table's function with this library's handles, readable arguments, writable outs.
    let code = unsafe { (lib.table.body_query)(body, other, q, args.as_ptr(), args.len(), &raw mut out, &raw mut err) };
    let bytes = take_bytes(lib, out);
    Some(answer(lib, code, err)?.and_then(|()| uncbor(lib, &bytes)))
}

/// `v` as CBOR, the form the questions' arguments cross in.
fn cbor<T: serde::Serialize + ?Sized>(v: &T) -> Vec<u8> {
    let mut bytes = Vec::new();
    // Writing to a Vec fails only on a value serde cannot write, which no argument here is.
    let _ = ciborium::into_writer(v, &mut bytes);
    bytes
}

/// An answer's CBOR, read as `T`; one that does not read is the library's error.
///
/// The bodies and objects an unread answer handed out are released by the library
/// (`abandon_handed`), so none leaks. Call it right after the call, on the same thread.
fn uncbor<T: serde::de::DeserializeOwned>(lib: &Lib, bytes: &[u8]) -> Result<T, BackendError> {
    ciborium::from_reader(bytes).map_err(|e| {
        // SAFETY: the table's function, on the thread of the call whose answer this is.
        unsafe { (lib.table.abandon_handed)() };
        BackendError::Failed(format!("kernel library {}: an answer that does not read: {e}", lib.name))
    })
}

/// Operation `which` across the table with its answer read as `T` whatever the operation's own
/// answer: for tests of an answer that does not read.
#[doc(hidden)]
pub fn call_reading_as<T: serde::de::DeserializeOwned>(
    k: &DylibKernel,
    which: u32,
    bodies: &[&dyn HeldBody],
    args: &(impl serde::Serialize + ?Sized),
) -> Option<Result<T, BackendError>> {
    k.call(which, bodies, args, None)
}

impl DylibBody {
    /// Question `q` about this body, its arguments `args`: the method's `Option<Result<T>>`.
    fn query<T: serde::de::DeserializeOwned>(&self, q: u32, args: &(impl serde::Serialize + ?Sized)) -> Option<Result<T, BackendError>> {
        self.query_with(std::ptr::null(), q, args)
    }

    /// [`DylibBody::query`] naming another body of the library too.
    fn query_with<T: serde::de::DeserializeOwned>(
        &self,
        other: *const SckBody,
        q: u32,
        args: &(impl serde::Serialize + ?Sized),
    ) -> Option<Result<T, BackendError>> {
        self.ask_encoded(other, q, &cbor(args))
    }

    /// Question `q` with its arguments encoded already.
    fn ask_encoded<T: serde::de::DeserializeOwned>(&self, other: *const SckBody, q: u32, args: &[u8]) -> Option<Result<T, BackendError>> {
        ask_body(&self.lib, self.h(), other, q, args)
    }

    /// [`DylibBody::query`] for a question whose answer is fixed for the body (its topology, a
    /// face's surface): asked across once, then given from the body's own copy. An error is not
    /// kept, so a question that failed is asked again.
    fn query_kept<T: serde::de::DeserializeOwned + Clone + Send + Sync + 'static>(
        &self,
        q: u32,
        args: &(impl serde::Serialize + ?Sized),
    ) -> Option<Result<T, BackendError>> {
        let key = (q, cbor(args));
        let lock = || self.kept.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(known) = lock().get(&key).and_then(|v| v.downcast_ref::<Option<T>>()) {
            return known.clone().map(Ok);
        }
        // Asked without the lock held: two threads asking at once both ask, and keep the same.
        let got = self.ask_encoded::<T>(std::ptr::null(), q, &key.1);
        let mut kept = lock();
        match &got {
            None => {
                kept.insert(key, Arc::new(None::<T>));
            }
            Some(Ok(v)) => {
                kept.insert(key, Arc::new(Some(v.clone())));
            }
            Some(Err(_)) => {}
        }
        got
    }

    /// The handle of `other` when this body's library holds it too.
    fn sibling_handle(&self, other: &dyn HeldBody) -> Option<*const SckBody> {
        DylibKernel { lib: self.lib.clone() }.handle_of(other)
    }

    /// A body handle a question's answer handed out, held here.
    fn held(&self, handle: u64) -> Arc<dyn HeldBody> {
        Arc::new(DylibBody::new(self.lib.clone(), handle as usize as *mut SckBody))
    }
}

/// The error a status names, with its message.
fn error_of(lib: &Lib, code: SckStatus, msg: String) -> BackendError {
    match answer_code(lib, code, msg) {
        Some(Err(e)) => e,
        _ => BackendError::Failed(format!("kernel library {}: status {code} for a ray", lib.name)),
    }
}

/// An object the library holds for the host, released when this drops.
#[derive(Debug)]
struct DylibObj {
    lib: Arc<Lib>,
    obj: *mut SckObj,
}

// A `DylibObj` is neither Send nor Sync (its raw pointer): a body's queries object stands for the
// kernel's `HeldQueries`, which need be neither, so it stays on the thread that opened it. A
// curve's object stands for the kernel's `HeldCurve`, which is Send + Sync, so [`CurveObj`] is.

/// A curve object: the library's `Box<dyn HeldCurve>`, which is Send + Sync.
#[derive(Debug)]
struct CurveObj(DylibObj);

// SAFETY: the object is the kernel's `HeldCurve` (Send + Sync by the trait's bounds), reached only
// through the library's `curve_eval` and `obj_release` with its handle.
unsafe impl Send for CurveObj {}
// SAFETY: as for Send: `HeldCurve` is Sync, and `curve_eval` takes it by shared reference.
unsafe impl Sync for CurveObj {}

impl Drop for DylibObj {
    fn drop(&mut self) {
        // SAFETY: released once, by the library that made it.
        unsafe { (self.lib.table.obj_release)(self.obj) };
    }
}

impl DylibObj {
    /// Question `q` to the object; `None` when the library does not answer it.
    fn call<T: serde::de::DeserializeOwned>(&self, q: u32, args: &(impl serde::Serialize + ?Sized)) -> Option<T> {
        count(&QUERIES_ASKED, q);
        let args = cbor(args);
        let mut out = SckBytes::EMPTY;
        let mut err = SckBytes::EMPTY;
        // SAFETY: the table's function with this library's object, readable arguments, writable outs.
        let code = unsafe { (self.lib.table.obj_call)(self.obj, q, args.as_ptr(), args.len(), &raw mut out, &raw mut err) };
        let bytes = take_bytes(&self.lib, out);
        match answer(&self.lib, code, err)? {
            Ok(()) => uncbor(&self.lib, &bytes).map_err(|e| log::warn!("{e}")).ok(),
            Err(e) => {
                log::warn!("kernel library {}: question {q}: {e}", self.lib.name);
                None
            }
        }
    }
}

/// An edge's curve a library holds: its fixed answers, kept by the body, and its points asked of
/// the library's curve, made the first time one is asked.
#[derive(Debug)]
struct DylibCurve {
    body: Arc<Held>,
    edge: u64,
    interval: [f64; 2],
    kind: HeldCurveKind,
    exact: Option<EdgeExact>,
    obj: std::sync::OnceLock<Option<CurveObj>>,
}

impl DylibCurve {
    /// The curve's point (`tangent` 0) or tangent (1) at `t`, from the library's curve.
    fn eval(&self, t: f64, tangent: u8) -> Option<[f64; 3]> {
        let obj = self
            .obj
            .get_or_init(|| {
                let got: Result<u64, BackendError> =
                    ask_body(&self.body.lib, self.body.handle, std::ptr::null(), query::EDGE_CURVE_OBJECT, &cbor(&(self.edge,)))?;
                got.ok().map(|o| CurveObj(DylibObj { lib: self.body.lib.clone(), obj: o as usize as *mut SckObj }))
            })
            .as_ref()?;
        let mut out = [0.0; 3];
        // SAFETY: the table's function with this library's curve object and a writable out.
        (unsafe { (obj.0.lib.table.curve_eval)(obj.0.obj, t, tangent, &raw mut out) } == status::OK).then_some(out)
    }
}

impl HeldCurve for DylibCurve {
    fn interval(&self) -> [f64; 2] {
        self.interval
    }
    fn point(&self, t: f64) -> Option<[f64; 3]> {
        self.eval(t, 0)
    }
    fn tangent(&self, t: f64) -> Option<[f64; 3]> {
        self.eval(t, 1)
    }
    fn kind(&self) -> HeldCurveKind {
        self.kind
    }
    fn exact(&self) -> Option<EdgeExact> {
        self.exact.clone()
    }
}

/// A ray's hits as `HeldQueries::ray` gives them: parameter, face, point.
type RayHits = Vec<(f64, u64, [f64; 3])>;

/// A body's queries a library holds, opened once and asked many times.
struct DylibQueries(DylibObj);

impl HeldQueries for DylibQueries {
    fn edge_at(&self, edge: u64, t: f64) -> Option<([f64; 3], [f64; 3])> {
        self.0.call::<Option<_>>(query::EDGE_AT, &(edge, t)).flatten()
    }
    fn edge_interval(&self, edge: u64) -> Option<[f64; 2]> {
        self.0.call::<Option<_>>(query::EDGE_INTERVAL, &(edge,)).flatten()
    }
    fn edge_faces(&self, edge: u64) -> Vec<u64> {
        self.0.call(query::EDGE_FACES, &(edge,)).unwrap_or_default()
    }
    fn edge_is_line(&self, edge: u64) -> bool {
        self.0.call(query::EDGE_IS_LINE, &(edge,)).unwrap_or(false)
    }
    fn edge_points(&self, edge: u64, sag: f64) -> Option<Vec<(f64, [f64; 3])>> {
        self.0.call::<Option<_>>(query::EDGE_POINTS, &(edge, sag)).flatten()
    }
    fn outline_stretches(
        &self,
        view: [f64; 3],
        size: f64,
    ) -> Result<Vec<solidcraft_kernel_api::query::OutlineStretch>, solidcraft_kernel_api::query::QueryRefused> {
        let got: Option<(Option<Vec<solidcraft_kernel_api::query::OutlineStretch>>, String)> = self.0.call(query::OUTLINE_STRETCHES, &(view, size));
        match got {
            Some((Some(s), _)) => Ok(s),
            Some((None, why)) => Err(solidcraft_kernel_api::query::QueryRefused(why)),
            None => Err(solidcraft_kernel_api::query::QueryRefused(format!("kernel library {}: no outline", self.0.lib.name))),
        }
    }
    fn edge_distance(&self, edge: u64, point: [f64; 3], sag: f64) -> Option<f64> {
        self.0.call::<Option<_>>(query::EDGE_DISTANCE, &(edge, point, sag)).flatten()
    }
    fn face_uv(&self, face: u64, point: [f64; 3], accept: f64) -> Option<[f64; 2]> {
        self.0.call::<Option<_>>(query::FACE_UV, &(face, point, accept)).flatten()
    }
    fn face_normal(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]> {
        self.0.call::<Option<_>>(query::FACE_NORMAL, &(face, uv)).flatten()
    }
    fn face_point(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]> {
        self.0.call::<Option<_>>(query::FACE_POINT, &(face, uv)).flatten()
    }
    fn face_contains(&self, face: u64, point: [f64; 3], accept: f64) -> bool {
        self.0.call(query::FACE_CONTAINS, &(face, point, accept)).unwrap_or(false)
    }
    fn faces_at(&self, point: [f64; 3], accept: f64) -> Vec<(f64, u64)> {
        self.0.call(query::FACES_AT, &(point, accept)).unwrap_or_default()
    }
    fn faces_against(&self, normal: [f64; 3], samples: &[([f64; 3], [f64; 3])], accept: f64) -> Vec<u64> {
        self.0.call(query::FACES_AGAINST, &(normal, samples, accept)).unwrap_or_default()
    }
    fn ray(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> Result<Vec<(f64, u64, [f64; 3])>, u64> {
        let got: Option<(Option<RayHits>, Option<u64>)> = self.0.call(query::RAY, &(origin, direction, accept, reach));
        match got {
            Some((Some(hits), _)) => Ok(hits),
            Some((None, Some(face))) => Err(face),
            _ => Err(0),
        }
    }
    fn ray_known(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>) {
        self.0.call(query::RAY_KNOWN, &(origin, direction, accept, reach)).unwrap_or_default()
    }
    fn cylinder_angle_in_v(&self, face: u64) -> Option<bool> {
        self.0.call::<Option<_>>(query::CYLINDER_ANGLE_IN_V, &(face,)).flatten()
    }
    fn cylinder_axial_extent(&self, face: u64, tolerance: f64) -> Option<solidcraft_kernel_api::query::AxialExtent> {
        self.0.call::<Option<_>>(query::CYLINDER_AXIAL_EXTENT, &(face, tolerance)).flatten()
    }
    fn closest_in_ball_known(&self, center: [f64; 3], radius: f64, accept: f64) -> (Option<(f64, u64, [f64; 3])>, Vec<u64>) {
        self.0.call(query::CLOSEST_IN_BALL_KNOWN, &(center, radius, accept)).unwrap_or_default()
    }
    fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(u64, [f64; 2])> {
        self.0.call(query::SHARP_CONVEX_EDGES, &(min_angle_rad, accept)).unwrap_or_default()
    }
    fn point_near_edges(&self, edges: &[(u64, [f64; 2])], p: [f64; 3], margin: f64) -> bool {
        self.0.call(query::POINT_NEAR_EDGES, &(edges, p, margin)).unwrap_or(false)
    }
}

// --- Every other operation, by number ([`op`]) ----------------------------------------------------

use solidcraft_kernel_abi_export::wire::{PathSpan as WirePath, Record, SplitTool, TrimKeep as WireKeep};

/// A split tool's owned form, and the body it names (after the call's first `first` bodies).
fn split_tool<'a>(tool: &solidcraft_kernel_api::HeldSplitTool<'a>, first: usize) -> (SplitTool, Option<&'a dyn HeldBody>) {
    use solidcraft_kernel_api::HeldSplitTool;
    match *tool {
        HeldSplitTool::Plane(p) => (SplitTool::Plane(p), None),
        HeldSplitTool::Face { body, face } => (SplitTool::Face { body: first, face }, Some(body)),
        HeldSplitTool::Curves { plane, curves, along } => (SplitTool::Curves { plane, curves: curves.to_vec(), along }, None),
        HeldSplitTool::Curves3d { wires } => (SplitTool::Curves3d { wires: wires.to_vec() }, None),
    }
}

fn keep_wire(keep: solidcraft_kernel_api::TrimKeep<'_>) -> WireKeep {
    match keep {
        solidcraft_kernel_api::TrimKeep::Side(p) => WireKeep::Side(p),
        solidcraft_kernel_api::TrimKeep::Regions(at) => WireKeep::Regions(at.to_vec()),
    }
}

/// The host's "one curve?" question, as the library calls it during an operation: `ctx` is the
/// host's `&OneCurve`.
unsafe extern "C" fn one_curve(ctx: *mut std::ffi::c_void, args: *const u8, args_len: usize) -> u8 {
    // SAFETY: `ctx` is the `&OneCurve` the call passed, alive for the call.
    let Some(f) = (unsafe { ctx.cast::<solidcraft_kernel_api::OneCurve<'_>>().as_ref() }) else { return 0 };
    // SAFETY: the library passes `args_len` readable bytes.
    let bytes = unsafe { copied(args, args_len) };
    let Ok((a, b)) = ciborium::from_reader::<(solidcraft_kernel_api::Seg2, solidcraft_kernel_api::Seg2), _>(bytes.as_slice()) else { return 0 };
    // Never unwind into the library.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| u8::from(f(&a, &b)))).unwrap_or(0)
}

impl DylibKernel {
    /// Operation `which` on `bodies` (all this library's, else `None`: not taken), its other
    /// arguments `args`, the host's "one curve?" question `pred` when it asks one.
    fn call<T: serde::de::DeserializeOwned>(
        &self,
        which: u32,
        bodies: &[&dyn HeldBody],
        args: &(impl serde::Serialize + ?Sized),
        pred: Option<solidcraft_kernel_api::OneCurve<'_>>,
    ) -> Option<Result<T, BackendError>> {
        let handles: Vec<*const SckBody> = bodies.iter().map(|b| self.handle_of(*b)).collect::<Option<_>>()?;
        count(&OPS_RUN, which);
        let args = cbor(args);
        let (mut out, mut err) = (SckBytes::EMPTY, SckBytes::EMPTY);
        let ctx: *const solidcraft_kernel_api::OneCurve<'_> = match &pred {
            Some(f) => f,
            None => std::ptr::null(),
        };
        let pred_fn: Option<solidcraft_kernel_abi::SckPredicate> = pred.is_some().then_some(one_curve as solidcraft_kernel_abi::SckPredicate);
        // SAFETY: the table's function with this library's handles, readable arguments, the
        // predicate and its context alive for the call, writable outs.
        let code = unsafe {
            (self.t().kernel_call)(
                which,
                handles.as_ptr(),
                handles.len(),
                args.as_ptr(),
                args.len(),
                pred_fn,
                ctx.cast_mut().cast(),
                &raw mut out,
                &raw mut err,
            )
        };
        let bytes = take_bytes(&self.lib, out);
        Some(answer(&self.lib, code, err)?.and_then(|()| uncbor(&self.lib, &bytes)))
    }

    /// [`DylibKernel::call`] making one body.
    fn one(&self, which: u32, bodies: &[&dyn HeldBody], args: &(impl serde::Serialize + ?Sized)) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let got: Result<u64, BackendError> = self.call(which, bodies, args, None)?;
        Some(got.map(|h| self.wrap(h)))
    }

    /// [`DylibKernel::call`] making bodies.
    fn many(
        &self,
        which: u32,
        bodies: &[&dyn HeldBody],
        args: &(impl serde::Serialize + ?Sized),
        pred: Option<solidcraft_kernel_api::OneCurve<'_>>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        let got: Result<Vec<u64>, BackendError> = self.call(which, bodies, args, pred)?;
        Some(got.map(|hs| hs.into_iter().map(|h| self.wrap(h)).collect()))
    }

    /// A body handle an answer handed out, held here.
    fn wrap(&self, handle: u64) -> Arc<dyn HeldBody> {
        self.body(handle as usize as *mut SckBody)
    }
}

// --- What crossed ------------------------------------------------------------------------------

/// Calls across the table by number since the program started: questions ([`query`]) and
/// operations ([`op`]), so a run can say what it asked a library and how often.
static QUERIES_ASKED: [std::sync::atomic::AtomicU64; 256] = [const { std::sync::atomic::AtomicU64::new(0) }; 256];
static OPS_RUN: [std::sync::atomic::AtomicU64; 128] = [const { std::sync::atomic::AtomicU64::new(0) }; 128];

fn count(table: &[std::sync::atomic::AtomicU64], n: u32) {
    if let Some(c) = usize::try_from(n).ok().and_then(|i| table.get(i)) {
        c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Every question and operation asked of kernel libraries so far, by number, most first:
/// `("query", n, times)` or `("op", n, times)` ([`query`], [`op`]).
#[must_use]
pub fn crossings() -> Vec<(&'static str, u32, u64)> {
    let read = |what: &'static str, table: &[std::sync::atomic::AtomicU64]| {
        table
            .iter()
            .enumerate()
            .filter_map(move |(i, c)| {
                let n = c.load(std::sync::atomic::Ordering::Relaxed);
                (n > 0).then(|| (what, u32::try_from(i).unwrap_or(u32::MAX), n))
            })
            .collect::<Vec<_>>()
    };
    let mut all = read("query", &QUERIES_ASKED);
    all.extend(read("op", &OPS_RUN));
    all.sort_by_key(|c| std::cmp::Reverse(c.2));
    all
}
