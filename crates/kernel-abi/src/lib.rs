//! The C ABI between SolidCraft and a kernel built as a dynamic library (spike, see
//! `solvecraft-share/specs/kernel-swap/dylib-spike.md`).
//!
//! A library exports one symbol, [`ENTRY_SYMBOL`] (`solidcraft_kernel_v1`), of type [`EntryFn`]:
//! given the host's ABI version it returns its function table ([`SckKernelV1`]), or null when it
//! cannot serve that host. The table starts with a [`SckHeader`] the host checks before it calls
//! anything: the major version must equal the host's, and the table must be at least as long as
//! the one the host knows. Later minor versions only add functions at the end.
//!
//! Every value that crosses is plain C: numbers, fixed arrays, pointers with lengths. Bodies stay
//! in the library behind opaque [`SckBody`] handles. Memory the library hands out (bytes, meshes,
//! bodies) goes back to the library to be freed, never to the host's allocator.
//!
//! Every call returns an [`SckStatus`]: [`status::OK`], [`status::NOT_TAKEN`] (the kernel does not
//! make this: the router runs solidcore's, counted), an error kind with a UTF-8 message in the
//! `err` bytes, or [`status::PANIC`] when the library caught a panic.

use std::ffi::c_char;
use std::ffi::c_void;

/// This ABI's major version: a library with another is refused.
pub const ABI_MAJOR: u32 = 1;
/// This ABI's minor version: functions added at the end of the table.
pub const ABI_MINOR: u32 = 0;

/// The one symbol a kernel library exports, NUL-terminated for `dlsym`.
pub const ENTRY_SYMBOL: &[u8] = b"solidcraft_kernel_v1\0";

/// The entry point's type: the host's major and minor version and its services in, the library's
/// table out (null: the library cannot serve this host). `host` lives as long as the program.
pub type EntryFn = unsafe extern "C" fn(host_major: u32, host_minor: u32, host: *const SckHost) -> *const SckKernelV1;

/// What the host does for the library: its log, the stop over the call running now, and the rigor
/// the call runs at.
///
/// Stop: at the start of each operation the library asks `stop_begin` (on the calling thread) for
/// the host's stop over this call; null means none. While the operation runs, the library polls
/// it with `stop_poll` (from any thread: 1 once stopped) and stops its own work when it says so;
/// after the call it gives it back with `stop_end`, once, and never polls it again.
#[repr(C)]
pub struct SckHost {
    /// `size_of::<SckHost>()` as the host built it.
    pub size: u32,
    pub _reserved: u32,
    /// `level`: 1 error, 2 warn, 3 info, 4 debug, 5 trace. Strings UTF-8, not NUL-terminated.
    pub log: unsafe extern "C" fn(level: u32, target: *const u8, target_len: usize, msg: *const u8, msg_len: usize),
    pub stop_begin: unsafe extern "C" fn() -> *mut c_void,
    pub stop_poll: unsafe extern "C" fn(stop: *mut c_void) -> u8,
    pub stop_end: unsafe extern "C" fn(stop: *mut c_void),
    /// The rigor of the host's work on the calling thread ("Certify geometry"): 0 certified, 1
    /// fast. The library runs each call at it, as a compiled-in kernel reads it from its thread.
    pub rigor: unsafe extern "C" fn() -> u32,
    /// The validation scope over the host's work on the calling thread: 0 none, 1 each step, 2
    /// each feature, 3 off, 4 off and recording. The library runs each operation in it, as a
    /// compiled-in kernel's steps read it from their thread.
    pub validation: unsafe extern "C" fn() -> u32,
    /// What the library's steps did in that scope: 1 a check was left to the end of the
    /// feature (the host then checks the bodies the feature keeps), 2 the work diverged from
    /// each-feature's under a recording off.
    pub validation_note: unsafe extern "C" fn(what: u32),
}

/// What a call says: [`status::OK`], or why not.
pub type SckStatus = i32;

/// The values of [`SckStatus`]. The error kinds are those of `BackendError`.
pub mod status {
    use super::SckStatus;
    pub const OK: SckStatus = 0;
    /// The kernel does not make this (the trait's `None`).
    pub const NOT_TAKEN: SckStatus = 1;
    pub const INVALID: SckStatus = 2;
    pub const UNSUPPORTED: SckStatus = 3;
    pub const NUMERICAL: SckStatus = 4;
    pub const FAILED: SckStatus = 5;
    pub const CANCELLED: SckStatus = 6;
    pub const EXCHANGE: SckStatus = 7;
    pub const TOO_LARGE: SckStatus = 8;
    pub const NO_ROOM: SckStatus = 9;
    pub const INVALID_RESULT: SckStatus = 10;
    pub const CONTACT_UNDECIDED: SckStatus = 11;
    /// The library caught a panic: the message says where.
    pub const PANIC: SckStatus = 99;
}

/// The groups of functions a library fills ([`SckHeader::caps`]); a function of a group it does
/// not have is a stub that answers [`status::NOT_TAKEN`].
pub mod caps {
    pub const PRIMITIVE: u64 = 1 << 0;
    pub const BOOLEAN: u64 = 1 << 1;
    pub const FILLET: u64 = 1 << 2;
    pub const TESSELLATE: u64 = 1 << 3;
    pub const STORE: u64 = 1 << 4;
    pub const EXPORT_RECORD: u64 = 1 << 5;
    pub const MASS: u64 = 1 << 6;
    pub const CHECK: u64 = 1 << 7;
    pub const MOVE: u64 = 1 << 8;
    pub const RAY: u64 = 1 << 9;
    /// `body_query` and `obj_call` answer (each question NOT_TAKEN when the kernel has none).
    pub const QUERY: u64 = 1 << 10;
    /// `kernel_call` runs (each operation NOT_TAKEN when the kernel has none).
    pub const CALL: u64 = 1 << 11;
}

/// A body the library holds. Opaque: the host only passes the pointer back.
#[repr(C)]
pub struct SckBody {
    _opaque: [u8; 0],
}

/// Another thing the library holds for the host: a body's queries, opened once and asked many
/// times ([`query::QUERIES`]), or an edge's curve ([`query::EDGE_CURVE_OBJECT`]). Opaque: the host only
/// passes the pointer back to [`SckKernelV1::obj_call`] and frees it with
/// [`SckKernelV1::obj_release`].
#[repr(C)]
pub struct SckObj {
    _opaque: [u8; 0],
}

/// The questions [`SckKernelV1::body_query`] and [`SckKernelV1::obj_call`] answer: each the
/// `HeldBody`, `HeldQueries` or `HeldCurve` method of the same name in `solidcraft-kernel-api`.
///
/// Arguments and answers are CBOR documents (RFC 8949): the arguments the method takes after the
/// body, as one array (none: an empty array), and the answer as the method's value inside its
/// `Option<Result<..>>`, in the serde form of the API's types. `NOT_TAKEN` is the method's
/// `None`; an error kind is its `Err`. A body or an object in an answer is a handle (the pointer
/// as an unsigned integer) the host now holds and releases ([`SckKernelV1::body_release`],
/// [`SckKernelV1::obj_release`]).
pub mod query {
    // --- A body ([`super::SckKernelV1::body_query`]) ---
    /// `()` -> `HeldTopology`.
    pub const TOPOLOGY: u32 = 1;
    /// `()` -> `HeldHistory`.
    pub const HISTORY: u32 = 2;
    /// `(face)` -> `HeldSurface`.
    pub const FACE_SURFACE: u32 = 3;
    /// `(face, [point])` -> `[Option<point>]`.
    pub const FACE_SURFACE_POINTS: u32 = 4;
    /// `(vertex)` -> `point`.
    pub const VERTEX_POINT: u32 = 5;
    /// `(face)` -> `Option<HeldPlane>`.
    pub const FACE_PLANE: u32 = 6;
    /// `(face)` -> `Option<HeldPlane>`.
    pub const SKETCH_PLANE: u32 = 7;
    /// `(edge)` -> `(interval, HeldCurveKind, Option<EdgeExact>)`: the curve's fixed answers; its
    /// points and tangents are asked of its object ([`EDGE_CURVE_OBJECT`], [`super::SckKernelV1::curve_eval`]).
    pub const EDGE_CURVE: u32 = 8;
    /// `(face)` -> `FaceExact`.
    pub const FACE_EXACT: u32 = 9;
    /// `()` -> queries object: the `HeldQueries` calls below ([`EDGE_AT`] on).
    pub const QUERIES: u32 = 10;
    /// `(face)` -> `bool`.
    pub const FACE_SENSE: u32 = 11;
    /// `(edge)` -> `f64`.
    pub const EDGE_TOLERANCE: u32 = 12;
    /// `(vertex)` -> `f64`.
    pub const VERTEX_TOLERANCE: u32 = 13;
    /// `()` -> `f64`.
    pub const PLANAR_EDGES_TOLERANCE: u32 = 14;
    /// `()` -> `usize`.
    pub const GEOMETRY_BYTES: u32 = 15;
    /// `(Option<[face]>)` -> `[(face, Certainty)]`.
    pub const PROVE: u32 = 16;
    /// `(face, accuracy)` -> `Option<f64>`.
    pub const FACE_AREA: u32 = 17;
    /// `(face, through, direction)` -> `Option<point>`.
    pub const FACE_LINE_HIT: u32 = 18;
    /// `(face, direction, origin)` -> `Option<SquareFaceLevel>`.
    pub const FACE_SQUARE_LEVEL: u32 = 19;
    /// `([edge], angle)` -> `[Option<bool>]`.
    pub const EDGES_WITHIN: u32 = 20;
    /// `([seed], [passed over], ChainAngles)` -> `[edge]`.
    pub const EDGE_CHAIN: u32 = 21;
    /// `([edge])` -> `Option<body>`.
    pub const MERGE_FACES: u32 = 22;
    /// `(point, reach)` -> `[(face, distance)]`.
    pub const FACE_DISTANCES: u32 = 23;
    /// `(tolerance)`, the other body in `other` -> `bool`.
    pub const MEETS: u32 = 24;
    /// `()`, the other body in `other` -> `Option<bool>`.
    pub const INTERIORS_DISJOINT: u32 = 25;
    /// `(point, [face], [edge])` -> `Option<(point, distance)>`.
    pub const CLOSEST_TO_POINT: u32 = 26;
    /// `(point)` -> `ClassifiedPoint`.
    pub const CLASSIFY: u32 = 27;
    /// `(face, point, tolerance)` -> `Option<point>`.
    pub const POINT_ON_FACE: u32 = 28;
    /// `(face, point, tolerance)` -> `Option<point>`.
    pub const POINT_WITHIN_FACE_OUTLINE: u32 = 29;
    /// `(RunOnColumn)` -> `bool`.
    pub const FACES_CLEAR_OF_RUN_ON: u32 = 30;
    /// `([point])` -> `[PointClass]`.
    pub const POINT_CLASSES: u32 = 31;
    /// `(point)` -> `PointClass`.
    pub const POINT_CLASS: u32 = 32;
    /// `(face, point)` -> `Option<normal>`.
    pub const FACE_NORMAL_AT: u32 = 33;
    /// `(point, normal)` -> `MaterialSides`.
    pub const MATERIAL_SIDES_AT: u32 = 34;
    /// `(edge)` -> `EdgeDatum`.
    pub const EDGE_DATUM: u32 = 35;
    /// `()` -> `[RegionContact]`.
    pub const REGION_CONTACTS: u32 = 36;
    /// `([[region]])` -> `[body]`.
    pub const PARTS: u32 = 37;
    /// `([(origin, direction)])` -> `[(status, message, Option<HeldRayPick>)]`, status 0 for a
    /// ray answered.
    pub const FIRE_RAYS: u32 = 38;
    /// `(Option<[face]>, Rigor)` -> `Option<String>`: none when valid, else why not.
    pub const CHECK: u32 = 39;
    /// `(edge)` -> curve object: what [`super::SckKernelV1::curve_eval`] evaluates.
    pub const EDGE_CURVE_OBJECT: u32 = 40;

    // --- A body's queries object ([`QUERIES`], [`super::SckKernelV1::obj_call`]) ---
    /// `(edge, t)` -> `Option<(point, derivative)>`.
    pub const EDGE_AT: u32 = 101;
    /// `(edge)` -> `Option<interval>`.
    pub const EDGE_INTERVAL: u32 = 102;
    /// `(edge)` -> `[face]`.
    pub const EDGE_FACES: u32 = 103;
    /// `(edge)` -> `bool`.
    pub const EDGE_IS_LINE: u32 = 104;
    /// `(edge, sag)` -> `Option<[(t, point)]>`.
    pub const EDGE_POINTS: u32 = 105;
    /// `(view, size)` -> `(Option<[OutlineStretch]>, refusal)`: the stretches, or why not.
    pub const OUTLINE_STRETCHES: u32 = 106;
    /// `(edge, point, sag)` -> `Option<f64>`.
    pub const EDGE_DISTANCE: u32 = 107;
    /// `(face, point, accept)` -> `Option<uv>`.
    pub const FACE_UV: u32 = 108;
    /// `(face, uv)` -> `Option<normal>`.
    pub const FACE_NORMAL: u32 = 109;
    /// `(face, point, accept)` -> `bool`.
    pub const FACE_CONTAINS: u32 = 110;
    /// `(point, accept)` -> `[(distance, face)]`.
    pub const FACES_AT: u32 = 111;
    /// `(normal, [(point, direction)], accept)` -> `[face]`.
    pub const FACES_AGAINST: u32 = 112;
    /// `(origin, direction, accept, reach)` -> `(Option<[(t, face, point)]>, Option<face>)`: the
    /// hits, or the face that could not be tested.
    pub const RAY: u32 = 113;
    /// `(origin, direction, accept, reach)` -> `([(t, face, point)], Option<face>)`.
    pub const RAY_KNOWN: u32 = 114;
    /// `(face)` -> `Option<bool>`.
    pub const CYLINDER_ANGLE_IN_V: u32 = 115;
    /// `(face, tolerance)` -> `Option<AxialExtent>`.
    pub const CYLINDER_AXIAL_EXTENT: u32 = 116;
    /// `(face, uv)` -> `Option<point>`.
    pub const FACE_POINT: u32 = 117;
    /// `(centre, radius, accept)` -> `(Option<(distance, face, point)>, [face])`.
    pub const CLOSEST_IN_BALL_KNOWN: u32 = 118;
    /// `(min angle, accept)` -> `[(edge, span)]`.
    pub const SHARP_CONVEX_EDGES: u32 = 119;
    /// `([(edge, span)], point, margin)` -> `bool`.
    pub const POINT_NEAR_EDGES: u32 = 120;

    // --- An edge's curve object ([`EDGE_CURVE_OBJECT`], [`super::SckKernelV1::obj_call`]; the
    // table's `curve_eval` answers the same without CBOR) ---
    /// `(t)` -> `Option<point>`.
    pub const CURVE_POINT: u32 = 201;
    /// `(t)` -> `Option<tangent>`.
    pub const CURVE_TANGENT: u32 = 202;
}

/// The operations [`SckKernelV1::kernel_call`] runs: each the `HeldKernel` method of the same name
/// in `solidcraft-kernel-api`, beyond those with a function of their own in the table.
///
/// The bodies an operation takes cross in its `bodies` array, in the method's order (a split
/// tool's face body last); everything else is one CBOR array of the method's other arguments, as
/// [`query`] documents are, with the owned forms below where the method borrows. A body in the
/// answer is a handle (the pointer as an unsigned integer) the host now holds.
///
/// Owned forms: a split tool is `{"Plane": plane}`, `{"Face": {"body": index into bodies, "face"}}`,
/// `{"Curves": {plane, curves, along}}` or `{"Curves3d": {wires}}`; what a trim keeps is
/// `{"Side": point}` or `{"Regions": [point]}`; an untrim's holes are null (all) or `[point]`.
/// An extrusion's or revolution's sides are a number (extrude: 0 as drawn, 1 whole; revolve: 0
/// as drawn, 1 join arcs, 2 join free-form, 3 both) and the host's "one curve?" question, when the
/// sides ask it, is the call's `pred`: CBOR `[seg, seg]` in, 1 or 0 out.
pub mod op {
    pub const UNION_ALL: u32 = 1;
    pub const CHAMFER_SIDES: u32 = 2;
    pub const CHAMFER_END: u32 = 3;
    pub const FILLET_VARIABLE: u32 = 4;
    pub const FILLET_VARIABLE_CHAIN: u32 = 5;
    pub const FILLET_TAPERED: u32 = 6;
    pub const FILLET_CHORD: u32 = 7;
    pub const FILLET_G2: u32 = 8;
    pub const FILLET_G2_CORNERS: u32 = 9;
    pub const FILLET_TWO_DISTANCES: u32 = 10;
    pub const FILLET_RADII: u32 = 11;
    pub const CHAMFER_VERTICES: u32 = 12;
    pub const RAISE_BAND: u32 = 13;
    pub const EXTRUDE_SHEET: u32 = 14;
    pub const REVOLVE_SHEET: u32 = 15;
    pub const LOFT_SHEET: u32 = 16;
    pub const COPY_FACES: u32 = 17;
    pub const EXTEND_EDGES: u32 = 18;
    pub const PATCH_EDGES: u32 = 19;
    pub const REMOVE_FACES: u32 = 20;
    pub const REVERSE_FACES: u32 = 21;
    pub const UNSTITCH: u32 = 22;
    pub const STITCH: u32 = 23;
    pub const JOIN_PIECES: u32 = 24;
    pub const FILLET_SETBACK: u32 = 25;
    pub const CHAMFER_CARRYING_FACE: u32 = 26;
    pub const CHAMFER_SIDES_CARRYING_FACE: u32 = 27;
    pub const CHAMFER: u32 = 28;
    pub const SHELL: u32 = 29;
    pub const THICKEN: u32 = 30;
    pub const OFFSET_TOOL: u32 = 31;
    pub const UNTRIM: u32 = 32;
    pub const OFFSET_SURFACE: u32 = 33;
    pub const OFFSET_FACES: u32 = 34;
    pub const TRANSFORM_FACE: u32 = 35;
    pub const DRAFT: u32 = 36;
    pub const MIRROR_SYMMETRIC: u32 = 37;
    pub const LOFT_REGIONS: u32 = 38;
    pub const LOFT_TO_POINT: u32 = 39;
    pub const LOFT_TO_POINT_TANGENT: u32 = 40;
    pub const LOFT: u32 = 41;
    pub const EXTRUDE: u32 = 42;
    pub const EXTRUDE_MATERIAL: u32 = 43;
    pub const EXTRUDE_TAPERED: u32 = 44;
    pub const REVOLVE: u32 = 45;
    pub const SPLIT_FACES: u32 = 46;
    pub const SPLIT_FACES_WHERE_CROSSED: u32 = 47;
    pub const BLEND_BETWEEN: u32 = 48;
    pub const PATCH_EDGES_ON_FACE: u32 = 49;
    pub const MORPH: u32 = 50;
    pub const SPLIT_BODY: u32 = 51;
    pub const SPLIT_BODY_BY_FACES: u32 = 52;
    pub const SPLIT_SHEET_WHERE_IT_CUTS: u32 = 53;
    pub const SPLIT_BODY_BY_SHEET_WHERE_IT_CUTS: u32 = 54;
    pub const TRIM_KEEP: u32 = 55;
    pub const MUTUAL_TRIM: u32 = 56;
    pub const REVOLVE_CURVES: u32 = 57;
    pub const EXTRUDE_CURVES: u32 = 58;
    pub const PLANAR_FACES: u32 = 59;
    pub const BALL: u32 = 60;
    /// `(Construction)` -> `ContinuityLevels`.
    pub const CONTINUITY_LEVELS: u32 = 61;
    /// `(record bytes: SCBREP05, as a CBOR byte string)` -> `(body, [face id], [edge id])`.
    pub const IMPORT: u32 = 62;
    /// Sweeps: a path's spans in their owned form (a Bézier span as its homogeneous control
    /// points `[x·w, y·w, z·w, w]`), a helix with its law owned.
    pub const SWEEP: u32 = 63;
    pub const SWEEP_SHEET: u32 = 64;
    pub const SWEEP_POINTS: u32 = 65;
    pub const SWEEP_HELIX: u32 = 66;
}

/// The host's answer to a question a call asks it ([`op`]'s "one curve?"): `ctx` as the host
/// passed it, CBOR arguments in, 1 (yes) or 0 out. Called on the calling thread, during the call.
pub type SckPredicate = unsafe extern "C" fn(ctx: *mut c_void, args: *const u8, args_len: usize) -> u8;

/// Bytes the library made, freed with [`SckKernelV1::bytes_free`]. Empty: `ptr` null, `len` 0.
#[repr(C)]
#[derive(Debug)]
pub struct SckBytes {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl SckBytes {
    /// No bytes.
    pub const EMPTY: SckBytes = SckBytes { ptr: std::ptr::null_mut(), len: 0, cap: 0 };
}

/// A primitive solid ([`SckPrimitive::kind`]), its numbers in `v` in the order each kind lists.
pub mod primitive {
    /// `v[0..3]` one corner, `v[3..6]` the opposite one.
    pub const BOX: u32 = 0;
    /// `v[0..3]` base centre, `v[3..6]` axis, `v[6]` radius, `v[7]` height.
    pub const CYLINDER: u32 = 1;
    /// `v[0..3]` centre, `v[3]` radius.
    pub const SPHERE: u32 = 2;
    /// `v[0..3]` centre, `v[3]` major, `v[4]` minor radius.
    pub const TORUS: u32 = 3;
    /// `v[0..3]` corner, `v[3..6]` size, `v[6..8]` top x span, `v[8..10]` top z span.
    pub const WEDGE: u32 = 4;
}

/// A primitive solid, in millimetres.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SckPrimitive {
    pub kind: u32,
    pub v: [f64; 16],
}

/// A body's volume, area and centre.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SckMass {
    pub volume: f64,
    pub area: f64,
    pub centroid: [f64; 3],
}

/// A face a ray met.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SckFaceHit {
    pub face: u64,
    pub point: [f64; 3],
    pub distance: f64,
}

/// A body's triangles and edges, in arrays the library owns until [`SckKernelV1::mesh_free`].
/// Edge `i`'s points are `edge_points[edge_offsets[i]..edge_offsets[i + 1]]`, its faces
/// `edge_faces[edge_face_offsets[i]..edge_face_offsets[i + 1]]`. `edge_ids`, `seams`, `smooth` and
/// `sharp` are empty (length 0) or one per edge.
#[repr(C)]
#[derive(Debug)]
pub struct SckMesh {
    /// The library's own: the host never reads it.
    pub owner: *mut c_void,
    pub positions: *const [f64; 3],
    pub normals: *const [f64; 3],
    pub n_positions: usize,
    pub triangles: *const [u32; 3],
    pub tri_face: *const u64,
    pub n_triangles: usize,
    pub edge_points: *const [f64; 3],
    pub n_edge_points: usize,
    pub edge_offsets: *const usize,
    pub edge_faces: *const u64,
    pub n_edge_faces: usize,
    pub edge_face_offsets: *const usize,
    pub n_edges: usize,
    pub edge_ids: *const u64,
    pub n_edge_ids: usize,
    pub seams: *const u8,
    pub n_seams: usize,
    pub smooth: *const u8,
    pub n_smooth: usize,
    pub sharp: *const u8,
    pub n_sharp: usize,
}

impl SckMesh {
    /// A mesh with nothing in it, for the library to fill.
    pub const fn empty() -> SckMesh {
        SckMesh {
            owner: std::ptr::null_mut(),
            positions: std::ptr::null(),
            normals: std::ptr::null(),
            n_positions: 0,
            triangles: std::ptr::null(),
            tri_face: std::ptr::null(),
            n_triangles: 0,
            edge_points: std::ptr::null(),
            n_edge_points: 0,
            edge_offsets: std::ptr::null(),
            edge_faces: std::ptr::null(),
            n_edge_faces: 0,
            edge_face_offsets: std::ptr::null(),
            n_edges: 0,
            edge_ids: std::ptr::null(),
            n_edge_ids: 0,
            seams: std::ptr::null(),
            n_seams: 0,
            smooth: std::ptr::null(),
            n_smooth: 0,
            sharp: std::ptr::null(),
            n_sharp: 0,
        }
    }
}

/// The table's header: what the host checks before it calls anything.
#[repr(C)]
#[derive(Debug)]
pub struct SckHeader {
    pub abi_major: u32,
    pub abi_minor: u32,
    /// `size_of::<SckKernelV1>()` as the library built it.
    pub size: u32,
    pub _reserved: u32,
    /// The groups of functions it fills ([`caps`]).
    pub caps: u64,
    /// The kernel's name (NUL-terminated, static): how `--kernel` and Preferences call it.
    pub name: *const c_char,
    /// The kernel's version (NUL-terminated, static): stored bodies carry it.
    pub version: *const c_char,
    /// Free text naming the build (commit, compiler), for logs and refusals.
    pub build: *const c_char,
}

/// A body handle out, and the error message out.
type Out = *mut *mut SckBody;
type Err = *mut SckBytes;

/// The kernel's function table, version 1.
#[repr(C)]
pub struct SckKernelV1 {
    pub header: SckHeader,

    /// Does nothing: the cost of a call across the boundary, measured.
    pub ping: unsafe extern "C" fn() -> SckStatus,

    // Memory the library handed out.
    pub bytes_free: unsafe extern "C" fn(bytes: SckBytes),
    pub mesh_free: unsafe extern "C" fn(mesh: *mut SckMesh),
    /// Drops the host's hold on a body.
    pub body_release: unsafe extern "C" fn(body: *mut SckBody),

    // Operations: a new body in `out` (null with OK for a boolean that leaves nothing).
    pub kernel_primitive: unsafe extern "C" fn(p: *const SckPrimitive, out: Out, err: Err) -> SckStatus,
    /// `op`: 0 union, 1 cut, 2 intersect.
    pub kernel_boolean: unsafe extern "C" fn(a: *const SckBody, b: *const SckBody, op: u32, out: Out, err: Err) -> SckStatus,
    /// `edges`: pick points, the edge nearest each rounded. `turn`: 0 mitre, 1 swept, 2 auto, 3 mitre first.
    pub kernel_fillet:
        unsafe extern "C" fn(body: *const SckBody, edges: *const [f64; 3], n: usize, radius: f64, turn: u32, out: Out, err: Err) -> SckStatus,
    /// [`SckKernelV1::kernel_fillet`], with the picks whose edges an overflowing round removed whole
    /// (not rounded) given back in `gone` as an array of `[f64; 3]` (bytes).
    pub kernel_fillet_removing: unsafe extern "C" fn(
        body: *const SckBody,
        edges: *const [f64; 3],
        n: usize,
        radius: f64,
        turn: u32,
        out: Out,
        gone: *mut SckBytes,
        err: Err,
    ) -> SckStatus,
    /// Each edge nearest `edges[i]` rounded at `radii[i]`, in one blend.
    pub kernel_fillet_each:
        unsafe extern "C" fn(body: *const SckBody, edges: *const [f64; 3], radii: *const f64, n: usize, turn: u32, out: Out, err: Err) -> SckStatus,
    /// A body the kernel stored ([`SckKernelV1::body_store`]), held again.
    pub kernel_restore: unsafe extern "C" fn(version: *const u8, version_len: usize, bytes: *const u8, len: usize, out: Out, err: Err) -> SckStatus,

    // Questions about a body.
    pub body_bounds: unsafe extern "C" fn(body: *const SckBody, out: *mut [[f64; 3]; 2]) -> SckStatus,
    pub body_counts: unsafe extern "C" fn(body: *const SckBody, faces: *mut usize, edges: *mut usize) -> SckStatus,
    pub body_tolerance: unsafe extern "C" fn(body: *const SckBody, out: *mut f64) -> SckStatus,
    pub body_is_sheet: unsafe extern "C" fn(body: *const SckBody, out: *mut u8) -> SckStatus,
    pub body_mass: unsafe extern "C" fn(body: *const SckBody, out: *mut SckMass, err: Err) -> SckStatus,
    /// `angle`: NaN for none.
    pub body_tessellate: unsafe extern "C" fn(body: *const SckBody, chord: f64, angle: f64, out: *mut SckMesh, err: Err) -> SckStatus,
    /// The kernel's own bytes for the body, and the kernel version that wrote them.
    pub body_store: unsafe extern "C" fn(body: *const SckBody, version: *mut SckBytes, bytes: *mut SckBytes, err: Err) -> SckStatus,
    /// The body's record as native record bytes (`SCBREP05`).
    pub body_export: unsafe extern "C" fn(body: *const SckBody, out: *mut SckBytes, err: Err) -> SckStatus,
    /// `valid` 1 or 0; why not, in `why`.
    pub body_check: unsafe extern "C" fn(body: *const SckBody, valid: *mut u8, why: *mut SckBytes, err: Err) -> SckStatus,
    /// `matrix` row-major 4x4: a rigid motion ([`SckKernelV1::body_moved`]) or any affine map.
    pub body_moved: unsafe extern "C" fn(body: *const SckBody, matrix: *const [[f64; 4]; 4], out: Out, err: Err) -> SckStatus,
    pub body_transformed: unsafe extern "C" fn(body: *const SckBody, matrix: *const [[f64; 4]; 4], out: Out, err: Err) -> SckStatus,
    /// The faces a ray meets, nearest first, as an array of [`SckFaceHit`] in `out` (bytes).
    pub body_ray:
        unsafe extern "C" fn(body: *const SckBody, origin: *const [f64; 3], direction: *const [f64; 3], out: *mut SckBytes, err: Err) -> SckStatus,

    // Every other question, by number ([`query`]): CBOR arguments in, a CBOR answer in `out`.
    /// A question about `body` (and `other`, for the two that compare bodies; else null).
    pub body_query: unsafe extern "C" fn(
        body: *const SckBody,
        other: *const SckBody,
        q: u32,
        args: *const u8,
        args_len: usize,
        out: *mut SckBytes,
        err: Err,
    ) -> SckStatus,
    /// A question to an object a [`SckKernelV1::body_query`] answer handed out.
    pub obj_call: unsafe extern "C" fn(obj: *const SckObj, q: u32, args: *const u8, args_len: usize, out: *mut SckBytes, err: Err) -> SckStatus,
    /// Drops the host's hold on an object.
    pub obj_release: unsafe extern "C" fn(obj: *mut SckObj),
    /// A curve object's point (`tangent` 0) or tangent (1) at `t` in `out`; NOT_TAKEN where the
    /// curve gives none. What [`query::CURVE_POINT`] answers, with no CBOR: the router asks it
    /// thousands of times a feature.
    pub curve_eval: unsafe extern "C" fn(obj: *const SckObj, t: f64, tangent: u8, out: *mut [f64; 3]) -> SckStatus,
    /// Every other operation, by number ([`op`]): its bodies, CBOR arguments, the host's question
    /// for the call (or none), a CBOR answer in `out`.
    pub kernel_call: unsafe extern "C" fn(
        op: u32,
        bodies: *const *const SckBody,
        n_bodies: usize,
        args: *const u8,
        args_len: usize,
        pred: Option<SckPredicate>,
        pred_ctx: *mut c_void,
        out: *mut SckBytes,
        err: Err,
    ) -> SckStatus,
    /// The host could not read the last CBOR answer of a call on this thread: the bodies and
    /// objects that answer handed out are released, so none leaks.
    pub abandon_handed: unsafe extern "C" fn(),
    /// The library's own profiler, so a host's profile shows the time inside the library: `what`
    /// 1 starts it afresh, 0 stops it, 2 writes its table (UTF-8 text) to `out`.
    pub profile: unsafe extern "C" fn(what: u32, out: *mut SckBytes),
}

// The table is read-only static data: its pointers are to static strings and functions.
#[allow(unsafe_code)]
mod sync {
    // The table holds raw pointers to static strings, which makes it !Sync by default; it is
    // built once and never written, so sharing it between threads is sound.
    unsafe impl Sync for super::SckKernelV1 {}
    unsafe impl Send for super::SckKernelV1 {}
}
