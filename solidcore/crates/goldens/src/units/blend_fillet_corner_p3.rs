//! Runner for unit `blend.fillet_corner_p3`: the fillet corner classification
//! (`SmFilletCorner::Create`) and the corner operations (`CalcCornerGeom`, the virtual
//! `CreateCornerPatch` and `AdjustTopology`). The cases of the old corner code deleted with
//! #2400 are retired ([`retired`]): corners of the 1x1 and 2x2 classes, `AdjustTangentCorner`
//! (every corner's is the base class's success now) and `TestAndConvertBigRadFillet`.
//!
//! Ported from upstream `source/SMLib/src/SmFilletCorner.cpp`; checked against its golden.
//! Rust: `solidcore::blend::fillet_corner::p3`. The corner generator redraws until the
//! reference wrapper's input contract holds ([`corner_contract`]) and the case builds
//! ([`corner_builds`]), as it redrew on the wrapper's refusals.
//!
//! Two kinds of case:
//!
//! - **`create`**: a real B-rep (unit `topology.edgeuse_p1`'s B-rep block: upstream
//!   `.smb` files, among them the fillet test files of `TestFiles/pt_TestFiles/Fillet`,
//!   wire edges, faces), a start edge use (selector), more filleted edge uses (selectors
//!   into the edge uses that start at the start edge use's vertex) and a fillet solver per
//!   filleted edge use (approximation and tangency tolerances, cross-section kind). The
//!   C++ side builds the B-rep, the Rust side imports the shim's export. Compared: whether
//!   a corner was made, its type, all edge uses around the vertex (export indices),
//!   tolerances, flags, setback and member counts, and the closed Nx1 corner's `m_bG1Case`.
//! - **`corner`**: `blend.fillet_geom_p1`'s pseudo-B-rep model (built the same way on both
//!   sides), a corner of a given derived class on it (fillet vertices, fillet edges, edge
//!   uses of the model's target wire edges, flags, tolerances, intersection points of
//!   vertex uses with their user surfaces) and one operation. Compared: the status, the
//!   corner's members, the model's whole export (the vertices an operation makes are
//!   appended in creation order; the corner itself, `this`, is corner id
//!   `THIS_CORNER`) and the corner's surfaces (`put_corner_surfaces`).
//!
//! Deferred on the Rust side (unported callees, `Output::deferred`; `Create` itself runs:
//! `sm_TestG1Continuity` and `CheckNx1Degeneracy` are `blend.fillet_corner_p1`'s,
//! `sm_FindConcaveEdgeuses` `blend.fillet_corner_p2`'s, the geometry they evaluate
//! pre-deferred like the convexity test's): the patch builders where they reach
//! `MakeFaceBrep` (unit `blend.fillet_corner_p1`; also behind `CreateEndPatch`) or the
//! sphere fit's fallback `MakeConstantRadiusFillet`. The shim does not call upstream on those paths (`-3`; a Rust side that is
//! not deferred there fails the case) and refuses (`-2`, a rejected case) the inputs that
//! make upstream dereference null or free the harness's objects. To tell a default patch
//! that reaches `MakeFaceBrep` from one that returns a status before it, the shim runs
//! `MakeAnalyticCornerSurface`'s fits and the Coons patch's `CreateCornerBlend` on
//! copies first. Its `SER` / `NER` exits (upstream reads them as `TRUE`; the port as
//! `FALSE`, so it builds the Coons patch, WR-254) add no surface, so upstream's
//! `MakeFaceBrep` after them copies the edges' curves only when the corner already had one
//! surface (a planar corner's exit leaves the edge it was recomputing without a curve).
//! Every refused case was checked by running the C++ natively with the pre-check bypassed,
//! one process per case: each crashed in upstream (`SIGSEGV` in `SmFilletCorner::Create`,
//! `MakeAnalyticCornerSurface`, `AdjustTopology`, `AdjustConcaveCornerTopology`,
//! `AdjustTangentCorner`) except the tangent split's call through a solver-less geometry
//! (`GetFilletSolver()->SplitFilletGeomAtSideEdge`: a member call on a null pointer,
//! undefined, though the non-virtual callee returns a status before it reads `this`). The model's fillet geometries have a solver (a base solver with the
//! generator of a cross-section kind, `geom_solvers`) only in generated patch and geometry
//! cases; elsewhere none, and the paths that ask a geometry for its solver (the `NxN`
//! candidate search past its first cross section, the closed Nx1 and Nx2 tangent splits,
//! the analytic corner's fits on a solver-less geometry) are refused. A `create` case whose sector convexity test runs on geometry
//! the import holds only approximately (analytic surfaces and curves) is deferred like
//! `topology.edgeuse_p2`'s (`inexact_geometry`).


use serde::{Deserialize, Serialize};
use serde_json::Value;

use solidcore::blend::fillet_corner::p3::{
    CornerEnv, CornerFilletBrep, ExecutiveErrorObject, FilletCorner, FilletCornerKind,
    FilletExecutiveData,
};
use solidcore::blend::fillet_executive::p3::ErrorInfo;
use solidcore::blend::fillet_geom::p1::{FilletCornerId, FilletSolverId};
use solidcore::blend::fillet_solver::p1::{FilletSolver, FilletSurfaceGenerator};
use solidcore::intersect::surface_intersector::p1::SrfIndex;
use solidcore::kernel::Kernel;
use solidcore::math::EFF_ZERO_RAD;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::edgeuse::p1 as eu1;
use solidcore::topology::{Brep, EdgeuseId, FaceId, VertexId};
use solidcore::SolidError;

use super::blend_fillet_geom_p1::{
    gen_model, push_model, status, Crv, EdgeIn, EuIn, GeomIn, Model, RustModel, Srf, VertexIn,
};
use super::topology_edgeuse_p1::{
    gen_brep, sel, BrepIn, ImportTypes, FILES,
};
use crate::case::CaseContext;
use crate::cases::blend;
use crate::runner::default_cases;
use crate::util::flag;
use crate::{Case, HarnessError, Output, Rng, UnitDiff};
use solidcore::math::det;

/// The corner operation run by [`corner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    /// `SmFilletCorner::CalcCornerGeom`.
    CalcGeom = 0,
    /// The virtual `CreateCornerPatch`.
    Patch = 1,
    /// The virtual `AdjustTopology`.
    AdjustTopology = 2,
    /// The virtual `AdjustTangentCorner`.
    AdjustTangent = 3,
    /// `SmFilletCorner::UpdateSplitFace(orig, split)` (unit `blend.fillet_corner_p2`).
    UpdateSplitFace = 4,
    /// `SmFilletExecutive::TestAndConvertBigRadFillet`.
    BigRad = 6,
}

/// The most solvers a corner case puts on the model's geometries.
const MAX_GEOM_SOLVERS: usize = 8;

/// Generated cases per run, whatever `--seeds` says (it can only raise this).
pub const MIN_GENERATED: usize = 400;

/// "Upstream would dereference null": the shim refused the input.
const REFUSED: f64 = -2.0;
/// The shim did not run upstream (the Rust side defers).
const NOT_RUN: f64 = -3.0;
/// The corner id the shim exports the corner under test (`this`) as.
const THIS_CORNER: u32 = 1_000_000;

/// The runner.
pub struct Runner;

fn harness(msg: impl Into<String>) -> HarnessError {
    HarnessError::new(msg)
}

// ---- inputs --------------------------------------------------------------------------

/// A filleted edge use's solver: tolerances and cross-section kind (`0` base, `1`
/// linear, `2` circular, `3` blend curve).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SolverIn {
    approx: f64,
    tang: f64,
    #[serde(default)]
    fsg: u8,
}

/// An edge use of the model's target wire edge `e`: `0` its primary edge use, `1` the
/// mate.
pub(super) type EuSel = [usize; 2];

/// An intersection point set on the vertex use of pseudo edge `e`'s primary edge use
/// (`which` 0) or mate (1): curve parameter, UV positions, user surfaces (target faces,
/// `-1` none).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TsectIn {
    pub(super) e: usize,
    pub(super) which: usize,
    pub(super) t: f64,
    pub(super) uv0: [f64; 2],
    pub(super) uv1: [f64; 2],
    pub(super) s0: i64,
    pub(super) s1: i64,
}

/// The corner of a `corner` case.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)] // the corner's independent SmBoolean members
pub(super) struct CornerIn {
    /// The derived class (order of [`FilletCornerKind`]).
    pub(super) kind: usize,
    /// The filleted vertex: start (`v_sub` 0) or end vertex of target edge `v_edge`
    /// (`-1` none).
    pub(super) v_edge: i64,
    #[serde(default)]
    pub(super) v_sub: usize,
    pub(super) solver: Option<Vec<EuSel>>,
    pub(super) all: Option<Vec<EuSel>>,
    #[serde(default)]
    pub(super) verts: Vec<usize>,
    #[serde(default)]
    pub(super) edges: Vec<usize>,
    #[serde(default)]
    pub(super) bevel: bool,
    #[serde(default)]
    pub(super) blending: bool,
    #[serde(default)]
    pub(super) chamfer: bool,
    #[serde(default)]
    pub(super) degenerate: bool,
    #[serde(default = "yes")]
    pub(super) ext: bool,
    #[serde(default)]
    pub(super) adjusted: bool,
    #[serde(default)]
    pub(super) setback: f64,
    pub(super) tol: f64,
    pub(super) tan: f64,
    #[serde(default)]
    pub(super) tsects: Vec<TsectIn>,
    /// `SetOriginalFace` of pseudo edges: `[edge, target face]`.
    #[serde(default)]
    pub(super) orig_faces: Vec<[usize; 2]>,
    /// Pseudo edges whose curve becomes a real `SmLine` through its end points.
    #[serde(default)]
    pub(super) line_edges: Vec<usize>,
    /// Pseudo edges whose curve becomes a real `SmCircle` in a plane parallel to XY:
    /// `[edge, cx, cy, cz, radius, d0, d1]` (domain in degrees).
    #[serde(default)]
    pub(super) arc_edges: Vec<[f64; 7]>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CornerOp {
    CalcGeom,
    Patch,
    AdjustTopology,
    AdjustTangent,
}

impl CornerOp {
    const fn ffi(self) -> Op {
        match self {
            Self::CalcGeom => Op::CalcGeom,
            Self::Patch => Op::Patch,
            Self::AdjustTopology => Op::AdjustTopology,
            Self::AdjustTangent => Op::AdjustTangent,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "case", rename_all = "snake_case")]
enum Inputs {
    Create {
        brep: BrepIn,
        #[serde(default)]
        validate_only: bool,
        #[serde(default)]
        init_gaps: bool,
        /// The start edge use (selector over the export's edge uses).
        eu: i64,
        /// More filleted edge uses: selectors into the edge uses starting at the start
        /// edge use's vertex (duplicates dropped).
        #[serde(default)]
        more: Vec<i64>,
        /// Per filleted edge use (cycled).
        solvers: Vec<SolverIn>,
    },
    Corner {
        op: CornerOp,
        model: Box<Model>,
        corner: CornerIn,
        /// A solver (and its cross-section kind) per model geometry, `None` for a
        /// geometry without one; empty: no geometry has a solver.
        #[serde(default)]
        geom_solvers: Vec<Option<SolverIn>>,
    },
}

/// The derived classes by the shim's index. `SmFillet1x1Corner` and `SmFillet2x2Corner`
/// (indices 0 and 1) have no Rust class: the blend corner's Join replaced them and they
/// were deleted (#2400); nor has `SmFilletNx1ClosedCorner` (index 2), which the blend
/// corner's Join and closed Turn replaced (#2349). Their cases are retired ([`retired`]).
const KINDS: [Option<FilletCornerKind>; 11] = [
    None,
    None,
    None,
    Some(FilletCornerKind::NByOne),
    Some(FilletCornerKind::Degenerate),
    Some(FilletCornerKind::Open),
    Some(FilletCornerKind::ThreeByTwoMixed),
    Some(FilletCornerKind::NByTwo),
    Some(FilletCornerKind::FourByThree),
    Some(FilletCornerKind::ConvexNByN),
    Some(FilletCornerKind::ConcaveNByN),
];

/// Whether the shim's class index `i` is a deleted class (1x1, 2x2 with #2400; closed Nx1
/// with #2349).
pub(super) fn deleted_kind(i: usize) -> bool {
    KINDS.get(i).is_some_and(Option::is_none)
}

/// The Rust class of the shim's class index `i`.
fn kind_of(i: usize) -> Result<FilletCornerKind, HarnessError> {
    KINDS
        .get(i)
        .copied()
        .flatten()
        .ok_or_else(|| {
            harness("corner class index without a Rust class (1x1, 2x2 deleted, #2400; closed Nx1, #2349)")
        })
}

/// A case of the old corner code deleted with #2400: a corner of the deleted
/// `SmFillet1x1Corner` or `SmFillet2x2Corner` (or `SmFilletNx1ClosedCorner`, deleted with
/// #2349), or `AdjustTangentCorner` (the Nx2
/// override went with the fork's smlib#113 34288e5, the closed Nx1 one with caa67d0;
/// every corner's is the base class's success now). Not run: no Rust code is left to
/// construct; their golden rows are retired with the class.
fn retired(case: &Case) -> bool {
    matches!(
        case.parse::<Inputs>(),
        Ok(Inputs::Corner { op, corner, .. })
            if op == CornerOp::AdjustTangent || KINDS.get(corner.kind).is_some_and(Option::is_none)
    )
}

// ---- create ----------------------------------------------------------------------------

/// The B-rep of a `create` case on both sides: the shim's export, its Rust import, the
/// vertex and the filleted edge uses.
struct CreateSetup {
    brep: Brep,
    types: ImportTypes,
    vertex: VertexId,
    eus: Vec<EdgeuseId>,
}

fn eu_vertex(b: &Brep, eu: EdgeuseId) -> Option<VertexId> {
    let vu = b.edgeuse(eu).ok()?.vertexuse?;
    b.vertexuse(vu).ok()?.vertex
}

/// The case's B-rep and its resolved selectors: the B-rep read by the Rust reader or
/// built by the Rust kernel in the shim's traversal order
/// ([`crate::own_reader::brep_in_order`]).
fn create_setup(
    brep: &BrepIn,
    validate_only: bool,
    init_gaps: bool,
    eu: i64,
    more: &[i64],
) -> Result<Result<CreateSetup, Output>, HarnessError> {
    use crate::own_builder::{counts, failed_output, Built, Conventions};
    let conv = &Conventions::EDGEUSE_GRAPH;
    let k = &mut Kernel::default();
    let (c, b) = match crate::own_reader::brep_in_order(k, brep, validate_only, init_gaps, conv)? {
        Built::Brep(b) => (counts(&b), *b),
        Built::Failed(e) => return Ok(Err(failed_output(&e))),
    };
    let n_eu = c.get(6).copied().unwrap_or(0);
    let s = sel(eu, n_eu);
    if s < 0 {
        return Ok(Err(Output::err("no_edge_use")));
    }
    let types = ImportTypes::default();
    let start = EdgeuseId::from_index(u32::try_from(s).map_err(|_| harness("index"))?);
    let Some(vertex) = eu_vertex(&b, start) else {
        return Ok(Err(Output::err("start_edge_use_without_vertex")));
    };
    // the other edge uses starting at the vertex, in export order
    let ring: Vec<EdgeuseId> = b
        .edgeuses()
        .iter()
        .map(|(id, _)| id)
        .filter(|&id| id != start && eu_vertex(&b, id) == Some(vertex))
        .collect();
    let mut eus = vec![start];
    for &m in more {
        let r = sel(m, ring.len());
        if let Some(&id) = usize::try_from(r).ok().and_then(|i| ring.get(i)) {
            if !eus.contains(&id) {
                eus.push(id);
            }
        }
    }
    Ok(Ok(CreateSetup {
        brep: b,
        types,
        vertex,
        eus,
    }))
}

fn solver_of(solvers: &[SolverIn], i: usize) -> Result<&SolverIn, HarnessError> {
    if solvers.is_empty() {
        return Err(harness("no solver"));
    }
    solvers
        .get(i % solvers.len())
        .ok_or_else(|| harness("solver"))
}

/// The record of a corner made by `Create` (layout of the shim).
fn create_output(rec: &[f64]) -> Result<Output, HarnessError> {
    let first = rec
        .first()
        .copied()
        .ok_or_else(|| harness("empty record"))?;
    if first == REFUSED {
        return Ok(Output::rejected("upstream would dereference null"));
    }
    if first == NOT_RUN {
        return Ok(Output::err("not_run_by_cpp"));
    }
    let mut out = Output::new().int("corner", first as i64);
    if first == 0.0 {
        if rec.len() != 1 {
            return Err(harness("trailing values"));
        }
        return Ok(out);
    }
    let get = |i: usize| {
        rec.get(i)
            .copied()
            .ok_or_else(|| harness("record too short"))
    };
    out = out.int("type", get(1)? as i64);
    let n = get(2)?;
    let n = usize::try_from(n as i64).map_err(|_| harness("bad count"))?;
    let all: Vec<i64> = (0..n)
        .map(|i| get(3 + i).map(|x| x as i64))
        .collect::<Result<_, _>>()?;
    out = out.ints("all_eus", all);
    let base = 3 + n;
    out = out.values("tols", vec![get(base)?, get(base + 1)?]);
    let flags: Vec<i64> = (0..7)
        .map(|i| get(base + 2 + i).map(|x| x as i64))
        .collect::<Result<_, _>>()?;
    out = out.ints("flags", flags);
    out = out.values("setback", vec![get(base + 9)?]);
    let counts: Vec<i64> = (0..3)
        .map(|i| get(base + 10 + i).map(|x| x as i64))
        .collect::<Result<_, _>>()?;
    out = out.ints("counts", counts);
    out = out.int("g1", get(base + 13)? as i64);
    if rec.len() != base + 14 {
        return Err(harness("trailing values"));
    }
    Ok(out)
}

fn fsg_of(kind: u8) -> FilletSurfaceGenerator {
    match kind {
        1 => FilletSurfaceGenerator::Linear,
        2 => FilletSurfaceGenerator::circular_default(),
        // a blend curve is the G^n section (the old generator is retired, WR-685)
        3 => FilletSurfaceGenerator::GnSection(solidcore::blend::fillet_section::section::GnSectionFsg::new(
            2,
            solidcore::blend::fillet_section::section::GN_DEFAULT_THUMBWEIGHT,
        )),
        _ => FilletSurfaceGenerator::Base,
    }
}

/// `SmBSplineSurface_TYPE`, `SmPlane_TYPE`; `SmBSplineCurve_TYPE`, `SmLine_TYPE` and
/// `SmCrvOnSurf_TYPE` (as `topology.edgeuse_p2`'s runner).
const EXACT_SURFACES: [i64; 2] = [15002, 15011];
const EXACT_CURVES: [i64; 3] = [14033, 14010, 14048];

/// The deferral of a sector convexity test over geometry the import holds only as its
/// B-spline part (see `topology.edgeuse_p2`'s runner).
fn inexact(b: &Brep, types: &ImportTypes, eus: &[EdgeuseId]) -> Option<Output> {
    let mut all = Vec::new();
    for &eu in eus {
        all.push(eu);
        if let Ok(Some(r)) = eu1::radial(b, eu) {
            all.push(r);
        }
    }
    for eu in all {
        let st = eu1::face(b, eu)
            .ok()
            .flatten()
            .and_then(|f| types.inexact_surface(f.index() as usize))
            .unwrap_or(-1);
        if st >= 0 && !EXACT_SURFACES.contains(&st) {
            let (unit, symbol) = match st {
                // the gap is the missing `SurfaceKind` variant (the `SmSurface` dispatch,
                // unit `surface.surface_p2`; #76), not the kinds' own units (all ported)
                15012 | 15013 => ("surface.surface_p2", "SurfaceKind::Cone (SmCone)"),
                15014 => ("surface.surface_p2", "SurfaceKind::Sphere (SmSphere)"),
                15015 => ("surface.surface_p2", "SurfaceKind::Torus (SmTorus)"),
                15030 => (
                "harness:analytic-geometry-export",
                "SmSurfOfExtrusion face surface not exported exactly",
            ),
                _ => ("topology.brep_p10", "SmBrep::MakeTopologyFromData"),
            };
            return Some(Output::deferred(unit, symbol));
        }
        let ct = eu1::edge(b, eu)
            .ok()
            .flatten()
            .and_then(|e| types.inexact_curve(e.index() as usize))
            .unwrap_or(-1);
        if ct >= 0 && !EXACT_CURVES.contains(&ct) {
            return Some(Output::deferred(
                "topology.brep_p10",
                "SmBrep::MakeTopologyFromData",
            ));
        }
    }
    None
}

fn create_rust(
    brep: &BrepIn,
    validate_only: bool,
    init_gaps: bool,
    eu: i64,
    more: &[i64],
    solvers: &[SolverIn],
) -> Result<Output, HarnessError> {
    let mut s = match create_setup(brep, validate_only, init_gaps, eu, more)? {
        Ok(s) => s,
        Err(o) => return Ok(o),
    };
    let k = Kernel::default();
    // the geometry `sm_TestG1Continuity` / `SmFilletNx1Corner::CheckNx1Degeneracy` (unit
    // `blend.fillet_corner_p1`, wired) evaluate before the corner is classified: the
    // filleted edges' curves (G1 test) or the side edge uses next to the single filleted
    // edge use (the Nx1 degeneracy test)
    if let Some(&eu0) = s.eus.first() {
        let b = &s.brep;
        let edges_at_vertex = {
            let mut edges = Vec::new();
            for (id, _) in b.edgeuses().iter() {
                if eu_vertex(b, id) == Some(s.vertex) {
                    if let Ok(Some(e)) = eu1::edge(b, id) {
                        if !edges.contains(&e) {
                            edges.push(e);
                        }
                    }
                }
            }
            edges.len()
        };
        let closed = eu1::edge(b, eu0)
            .ok()
            .flatten()
            .and_then(|e| solidcore::topology::edge::is_closed(b, e).ok())
            .unwrap_or(false);
        let evaluated: Vec<EdgeuseId> = match (s.eus.len(), closed) {
            (1, true) if edges_at_vertex == 1 => vec![eu0],
            (1, false) => {
                let mut v = vec![eu0];
                if let Ok(Some(s1)) = eu1::cw_edgeuse(b, eu0) {
                    v.push(s1);
                    let s2 = eu1::radial(b, eu0)
                        .ok()
                        .flatten()
                        .and_then(|r| eu1::ccw_edgeuse(b, r).ok().flatten());
                    match s2 {
                        Some(s2) if s2 == s1 => v.extend(eu1::mate(b, s1).ok().flatten()),
                        Some(s2) => v.push(s2),
                        None => {}
                    }
                }
                v
            }
            (2, _) if edges_at_vertex == 2 => s.eus.clone(),
            _ => Vec::new(),
        };
        if !evaluated.is_empty() {
            if let Some(o) = inexact(&s.brep, &s.types, &evaluated) {
                return Ok(o);
            }
        }
    }
    let mut exec = FilletExecutiveData::default();
    let mut table = Vec::new();
    for (i, &id) in s.eus.iter().enumerate() {
        let sv = solver_of(solvers, i)?;
        let mut fs = FilletSolver::new(sv.approx, EFF_ZERO_RAD, sv.tang);
        fs.fsg = Some(fsg_of(sv.fsg));
        exec.edgeuse_solver_map.insert(
            id,
            FilletSolverId(u32::try_from(i).map_err(|_| harness("index"))?),
        );
        table.push(fs);
    }
    let r = FilletCorner::create(&k, &mut s.brep, s.vertex, &s.eus, &exec, &table);
    let c = match r {
        Ok(c) => c,
        Err(e) => {
            return Ok(Output::unported(&e)
                .unwrap_or_else(|| Output::err(format!("rust_error_{}", status(&e)))))
        }
    };
    let Some(c) = c else {
        return Ok(Output::new().int("corner", 0));
    };
    let all = c.all_eus.clone().unwrap_or_default();
    // the convexity test ran (two filleted edge uses, three edges around the vertex)
    if s.eus.len() == 2 && all.len() == 3 {
        if let Some(o) = inexact(&s.brep, &s.types, &s.eus) {
            return Ok(o);
        }
    }
    let mut rec = vec![1.0, c.corner_type() as i64 as f64, all.len() as f64];
    rec.extend(all.iter().map(|e| f64::from(e.index())));
    rec.extend([c.approx_tol_3d, c.tangency_tol_radians]);
    rec.extend([
        flag(c.bevel),
        flag(c.blending),
        flag(c.chamfer),
        flag(c.degenerate),
        flag(c.calc_as_const_rad),
        flag(c.topology_adjusted),
        flag(c.extended_surface_patch),
    ]);
    rec.push(c.set_back_dist);
    rec.extend([
        c.vertices.len() as f64,
        c.edges.len() as f64,
        c.surfaces.len() as f64,
    ]);
    // `m_bG1Case` of the closed Nx1 corner only: no corner is one (#2349), and its
    // cases are retired
    rec.push(-1.0);
    create_output(&rec)
}

// ---- corner ----------------------------------------------------------------------------

fn push_eus(o: &mut Vec<f64>, l: Option<&Vec<EuSel>>) {
    o.push(flag(l.is_some()));
    let l = l.map_or(&[][..], Vec::as_slice);
    o.push(l.len() as f64);
    for [e, w] in l {
        o.extend([*e as f64, *w as f64]);
    }
}

/// The solver block of a corner input: the distinct solvers (`approx tang fsg`), then, when
/// there are any, per model geometry its solver index (`-1` none).
fn push_geom_solvers(o: &mut Vec<f64>, model: &Model, gs: &[Option<SolverIn>]) {
    let used: Vec<&SolverIn> = gs.iter().take(model.geoms.len()).flatten().collect();
    o.push(used.len() as f64);
    if used.is_empty() {
        return;
    }
    for sv in &used {
        o.extend([sv.approx, sv.tang, f64::from(sv.fsg)]);
    }
    let mut next = 0.0;
    for g in 0..model.geoms.len() {
        if matches!(gs.get(g), Some(Some(_))) {
            o.push(next);
            next += 1.0;
        } else {
            o.push(-1.0);
        }
    }
}

fn corner_input_with(
    model: &Model,
    c: &CornerIn,
    gs: &[Option<SolverIn>],
) -> Result<Vec<f64>, HarnessError> {
    let mut o = Vec::new();
    push_model(&mut o, model)?;
    o.extend([c.kind as f64, c.v_edge as f64, c.v_sub as f64]);
    push_eus(&mut o, c.solver.as_ref());
    push_eus(&mut o, c.all.as_ref());
    o.push(c.verts.len() as f64);
    o.extend(c.verts.iter().map(|&v| v as f64));
    o.push(c.edges.len() as f64);
    o.extend(c.edges.iter().map(|&e| e as f64));
    o.extend([
        flag(c.bevel),
        flag(c.blending),
        flag(c.chamfer),
        flag(c.degenerate),
        flag(c.ext),
        flag(c.adjusted),
    ]);
    o.extend([c.setback, c.tol, c.tan]);
    o.push(c.tsects.len() as f64);
    for t in &c.tsects {
        o.extend([t.e as f64, t.which as f64, t.t]);
        o.extend(t.uv0);
        o.extend(t.uv1);
        o.extend([t.s0 as f64, t.s1 as f64]);
    }
    o.push(c.orig_faces.len() as f64);
    for [e, f] in &c.orig_faces {
        o.extend([*e as f64, *f as f64]);
    }
    o.push(c.line_edges.len() as f64);
    o.extend(c.line_edges.iter().map(|&e| e as f64));
    o.push(c.arc_edges.len() as f64);
    for a in &c.arc_edges {
        o.extend(a);
    }
    push_geom_solvers(&mut o, model, gs);
    Ok(o)
}

/// Splits a corner record: `status`, the corner members, the model export.
fn corner_output(rec: &[f64]) -> Result<Output, HarnessError> {
    let first = rec
        .first()
        .copied()
        .ok_or_else(|| harness("empty record"))?;
    if first == REFUSED {
        return Ok(Output::rejected("upstream would dereference null"));
    }
    if first == NOT_RUN {
        return Ok(Output::err("not_run_by_cpp"));
    }
    let get = |i: usize| {
        rec.get(i)
            .copied()
            .ok_or_else(|| harness("record too short"))
    };
    let mut at = 1;
    let nv = usize::try_from(get(at)? as i64).map_err(|_| harness("count"))?;
    let verts: Vec<f64> = (0..nv).map(|i| get(at + 1 + i)).collect::<Result<_, _>>()?;
    at += 1 + nv;
    let ne = usize::try_from(get(at)? as i64).map_err(|_| harness("count"))?;
    let edges: Vec<f64> = (0..ne).map(|i| get(at + 1 + i)).collect::<Result<_, _>>()?;
    at += 1 + ne;
    let flags: Vec<f64> = (0..7).map(|i| get(at + i)).collect::<Result<_, _>>()?;
    at += 7;
    let setback = get(at)?;
    let nsurf = get(at + 1)?;
    at += 2;
    let model = rec
        .get(at..)
        .ok_or_else(|| harness("record too short"))?
        .to_vec();
    Ok(Output::new()
        .int("status", first as i64)
        .values("corner_verts", verts)
        .values("corner_edges", edges)
        .values("corner_flags", flags)
        .values("setback", vec![setback])
        .int("surfaces", nsurf as i64)
        .values("model", model))
}

/// The reference wrapper's input contract for a corner operation `op` (any but `BigRad`) on
/// the corner input `input` ([`corner_input_with`] and the op's tail):
/// `blend.fillet_geom_p1`'s block within [`blend::MAX_MAGNITUDE`], then the corner's kind
/// and vertex, edge uses of target wire edges, fillet vertices and edges, flags,
/// intersection points (their surfaces a target face, `-1` or a plane `1000` / `1001`),
/// original faces, line edges, arc edges (radius above `1e-12`, a degree domain in `[-360,
/// 360]` of length in `(1e-12, 360 + 1e-12]`) and solvers, every index inside the block.
pub(super) fn corner_contract(op: Op, input: &[f64]) -> bool {
    let mut rd = blend::Reader::new(input, blend::MAX_MAGNITUDE);
    let args = |rd: &mut blend::Reader<'_>| -> Option<()> {
        let b = blend::block(rd)?;
        if op == Op::BigRad {
            return None;
        }
        let eu_list = |rd: &mut blend::Reader<'_>| -> Option<()> {
            rd.flag()?;
            let n = rd.index(blend::MAX_LIST)?;
            for _ in 0..n {
                rd.some_index(b.nt)?;
                rd.index(1)?;
            }
            Some(())
        };
        rd.index(10)?; // kind
        let v_edge = rd.opt_index(b.nt)?;
        let v_sub = rd.index(1)?;
        if v_edge.is_none() && v_sub != 0 {
            return None;
        }
        eu_list(rd)?;
        eu_list(rd)?;
        let nv = rd.index(blend::MAX_LIST)?;
        for _ in 0..nv {
            rd.some_index(b.nv())?;
        }
        let ne = rd.index(blend::MAX_LIST)?;
        for _ in 0..ne {
            rd.some_index(b.ne())?;
        }
        for _ in 0..6 {
            rd.flag()?;
        }
        rd.finites(3)?;
        let nt = rd.index(blend::MAX_LIST)?;
        for _ in 0..nt {
            rd.some_index(b.ne())?;
            rd.index(1)?;
            rd.finites(5)?;
            for _ in 0..2 {
                let v = rd.num()?;
                let face = v.fract() == 0.0 && v >= 0.0 && v < b.nf as f64;
                if !(v == -1.0 || v == 1000.0 || v == 1001.0 || face) {
                    return None;
                }
            }
        }
        let no = rd.index(blend::MAX_LIST)?;
        for _ in 0..no {
            rd.some_index(b.ne())?;
            rd.some_index(b.nf)?;
        }
        let nl = rd.index(blend::MAX_LIST)?;
        for _ in 0..nl {
            rd.some_index(b.ne())?;
        }
        let na = rd.index(blend::MAX_LIST)?;
        for _ in 0..na {
            rd.some_index(b.ne())?;
            rd.finites(3)?;
            if rd.finite()? <= 1.0e-12 {
                return None;
            }
            let d = rd.finites(2)?;
            if let [d0, d1] = d[..] {
                if !(-360.0..=360.0).contains(&d0)
                    || !(-360.0..=360.0).contains(&d1)
                    || d1 - d0 <= 1.0e-12
                    || d1 - d0 > 360.0 + 1.0e-12
                {
                    return None;
                }
            }
        }
        let ns = rd.index(MAX_GEOM_SOLVERS)?;
        for _ in 0..ns {
            rd.finites(2)?;
            rd.index(3)?;
        }
        if ns > 0 {
            for _ in 0..b.ng() {
                rd.opt_index(ns)?;
            }
        }
        if op == Op::UpdateSplitFace {
            for _ in 0..2 {
                rd.some_index(b.nf)?;
            }
        }
        Some(())
    };
    args(&mut rd).is_some() && rd.done()
}

/// The reference wrapper's refusal of a corner case it cannot build: the model's block
/// must build as the case builds it, and every line edge must have a B-spline curve to
/// replace by its line.
pub(super) fn corner_builds(model: &Model, c: &CornerIn) -> bool {
    RustModel::build(model).is_ok()
        && c
            .line_edges
            .iter()
            .all(|&e| model.edges.get(e).is_some_and(|e| e.curve.is_some()))
}

fn corner_rust(
    k: &Kernel,
    op: CornerOp,
    model: &Model,
    ci: &CornerIn,
    gs: &[Option<SolverIn>],
) -> Result<Output, HarnessError> {
    corner_rust_status_gs(k, model, ci, gs, None, |c, env, _| {
        match op {
            CornerOp::CalcGeom => c.calc_corner_geom(env),
            CornerOp::Patch => c.create_corner_patch(env),
            CornerOp::AdjustTopology => c.adjust_topology(env),
            CornerOp::AdjustTangent => {
                return Err(SolidError::invalid_input(
                    "difftest::blend_fillet_corner_p3",
                    "AdjustTangentCorner cases are retired (#2400)",
                ))
            }
        }
        .map(|()| 0.0)
    })
}

/// The Rust side of a corner case running `run` on the corner (with the model's target
/// faces, by index); `run` returns the record's status on success.
pub(super) fn corner_rust_status(
    k: &Kernel,
    model: &Model,
    ci: &CornerIn,
    run: impl FnOnce(&mut FilletCorner, &mut CornerEnv<'_>, &[FaceId]) -> solidcore::Result<f64>,
) -> Result<Output, HarnessError> {
    corner_rust_status_gs(k, model, ci, &[], None, run)
}

/// What a corner case leaves after its method runs (for `examples/case_smb.rs`): the
/// model's kernel, its target B-rep, the fillet B-rep (`m_pFilletBrep`) and the corner's
/// surfaces (`m_vSurfaces`).
pub(super) struct CornerBodies {
    pub(super) k: Kernel,
    pub(super) target: Brep,
    pub(super) fillet: Brep,
    pub(super) surfaces: Vec<Surface>,
}

/// [`corner_rust_status`] that also hands back the case's [`CornerBodies`]; `Err(output)`
/// when the case ends before the record (a deferred method), with its output.
pub(super) fn corner_bodies(
    k: &Kernel,
    model: &Model,
    ci: &CornerIn,
    run: impl FnOnce(&mut FilletCorner, &mut CornerEnv<'_>, &[FaceId]) -> solidcore::Result<f64>,
) -> Result<Result<CornerBodies, Output>, HarnessError> {
    let mut bodies = None;
    let out = corner_rust_status_gs(k, model, ci, &[], Some(&mut bodies), run)?;
    Ok(bodies.ok_or(out))
}

/// [`corner_rust_status`] with solvers on the model's geometries (as the shim's); with
/// `bodies`, what the run leaves is moved there once the record is made.
fn corner_rust_status_gs(
    k: &Kernel,
    model: &Model,
    ci: &CornerIn,
    gs: &[Option<SolverIn>],
    bodies: Option<&mut Option<CornerBodies>>,
    run: impl FnOnce(&mut FilletCorner, &mut CornerEnv<'_>, &[FaceId]) -> solidcore::Result<f64>,
) -> Result<Output, HarnessError> {
    let h = |e: SolidError| harness(e.to_string());
    let mut rm = RustModel::build(model)?;
    // a solver per geometry that has one (the shim's P4Solver with the cross-section
    // kind's generator), numbered in geometry order
    let mut solvers: Vec<FilletSolver> = Vec::new();
    for (g, sv) in gs.iter().enumerate().take(model.geoms.len()) {
        let Some(sv) = sv else { continue };
        let mut fs = FilletSolver::new(sv.approx, EFF_ZERO_RAD, sv.tang);
        fs.fsg = Some(fsg_of(sv.fsg));
        let gid = rm.geom(g)?;
        rm.fb.geom_mut(gid).map_err(h)?.solver =
            Some(FilletSolverId(u32::try_from(solvers.len()).map_err(|_| harness("index"))?));
        solvers.push(fs);
    }
    let kind = kind_of(ci.kind)?;
    let target_eu = |rm: &RustModel, [e, w]: EuSel| -> Result<EdgeuseId, HarnessError> {
        let edge = *rm
            .target_edges
            .get(e)
            .ok_or_else(|| harness("target edge"))?;
        let prim = eu1::primary_edgeuse(&rm.target, edge)
            .map_err(h)?
            .ok_or_else(|| harness("primary edge use"))?;
        if w == 1 {
            eu1::mate(&rm.target, prim)
                .map_err(h)?
                .ok_or_else(|| harness("mate"))
        } else {
            Ok(prim)
        }
    };
    let list =
        |rm: &RustModel, l: Option<&Vec<EuSel>>| -> Result<Option<Vec<EdgeuseId>>, HarnessError> {
            l.map(|l| l.iter().map(|&s| target_eu(rm, s)).collect())
                .transpose()
        };
    let vertex = match usize::try_from(ci.v_edge) {
        Ok(e) => {
            let edge = *rm
                .target_edges
                .get(e)
                .ok_or_else(|| harness("target edge"))?;
            let [vs, ve] = rm.target.edge(edge).map_err(h)?.vertices;
            Some(if ci.v_sub == 0 { vs } else { ve })
        }
        Err(_) => None,
    };
    let solver_eus = list(&rm, ci.solver.as_ref())?;
    let all_eus = list(&rm, ci.all.as_ref())?;
    let mut c = FilletCorner::new(kind, vertex, solver_eus, all_eus, ci.tol, ci.tan);
    for &v in &ci.verts {
        c.vertices.push(rm.vertex(v)?);
    }
    for &e in &ci.edges {
        c.edges.push(rm.edge(e)?);
    }
    c.bevel = ci.bevel;
    c.blending = ci.blending;
    c.chamfer = ci.chamfer;
    c.degenerate = ci.degenerate;
    c.extended_surface_patch = ci.ext;
    c.topology_adjusted = ci.adjusted;
    c.set_back_dist = ci.setback;

    for t in &ci.tsects {
        let eu = rm.edgeuse(t.e, t.which)?;
        let vu = rm
            .fb
            .brep()
            .edgeuse(eu)
            .map_err(h)?
            .vertexuse
            .ok_or_else(|| harness("edge use without vertex use"))?;
        {
            let tp = rm.fb.fillet_vertexuse_mut(vu).map_err(h)?.tsect_pnt_mut();
            tp.curve_parameter = t.t;
            *tp.uv_pos_mut(SrfIndex::First) =
                solidcore::geom::vector2d::Point2::new(t.uv0[0], t.uv0[1]);
            *tp.uv_pos_mut(SrfIndex::Second) =
                solidcore::geom::vector2d::Point2::new(t.uv1[0], t.uv1[1]);
        }
        let srf = |rm: &RustModel, s: i64| -> Result<Option<Surface>, HarnessError> {
            match usize::try_from(s) {
                Ok(i) if s < 1000 => {
                    let f = *rm.target_faces.get(i).ok_or_else(|| harness("face"))?;
                    Ok(rm.target.face(f).map_err(h)?.surface.clone())
                }
                // a real SmPlane (shim: p3_user_srf)
                _ if s == 1000 || s == 1001 => {
                    let (x, y, sc) = if s == 1000 {
                        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0])
                    } else {
                        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [2.0, 0.5])
                    };
                    let v = |a: [f64; 3]| solidcore::math::Vec3::new(a[0], a[1], a[2]);
                    let dom = solidcore::geom::extent2d::Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
                    Ok(Some(Surface::from(solidcore::surface::plane::Plane::new(
                        v([0.0, 0.0, 0.0]),
                        v(x),
                        v(y),
                        solidcore::geom::vector2d::Vec2::new(sc[0], sc[1]),
                        &dom,
                    ))))
                }
                _ => Ok(None),
            }
        };
        let user = |s: Option<Surface>| {
            s.map(|s| {
                solidcore::intersect::surface_intersector::p1::UserSurface(std::sync::Arc::new(s))
            })
        };
        let user_pointer = [user(srf(&rm, t.s0)?), user(srf(&rm, t.s1)?)];
        rm.fb
            .fillet_vertexuse_mut(vu)
            .map_err(h)?
            .tsect_pnt_mut()
            .user_pointer = user_pointer;
    }

    for &[e, f] in &ci.orig_faces {
        let eid = rm.edge(e)?;
        let face = *rm.target_faces.get(f).ok_or_else(|| harness("face"))?;
        rm.fb
            .fillet_edge_mut(eid)
            .map_err(h)?
            .set_original_face(Some(face));
    }
    for &e in &ci.line_edges {
        let eid = rm.edge(e)?;
        let ends = rm
            .fb
            .brep()
            .edge(eid)
            .map_err(h)?
            .curve
            .as_ref()
            .ok_or_else(|| harness("line edge without curve"))?
            .ends(k)
            .map_err(h)?;
        let mut l = solidcore::curve::line::Line::from_points(ends.start, ends.end, 3);
        let _ = l.make_nurb();
        rm.fb.brep_mut().edge_mut(eid).map_err(h)?.curve =
            Some(solidcore::curve::curve::Curve::from(l));
    }
    for &[e, cx, cy, cz, r, d0, d1] in &ci.arc_edges {
        let eid = rm.edge(e as usize)?;
        let v = solidcore::math::Vec3::new;
        let circle = solidcore::curve::ellipse::Ellipse::new_circle(
            &rm.k,
            v(cx, cy, cz),
            v(1.0, 0.0, 0.0),
            v(0.0, 1.0, 0.0),
            solidcore::geom::extent1d::Extent1d::from_raw(d0, d1),
            r,
            &solidcore::curve::ellipse::EllipseOptions::default(),
        )
        .map_err(h)?;
        rm.fb.brep_mut().edge_mut(eid).map_err(h)?.curve =
            Some(solidcore::curve::curve::Curve::from(circle));
    }
    let faces = rm.target_faces.clone();
    // m_pFilletBrep: `new (ctx) SmBrep()` (its constructor makes the infinite region)
    let mut fillet_brep = Brep::new_with_infinite_region().map_err(h)?;
    let mut exec = FilletExecutiveData::default();
    let r = {
        let mut records = solidcore::topology::topology::NotifyRecords::new();
        let mut attributes = solidcore::geom::attribute::AttributeStore::default();
        let mut env = CornerEnv {
            k: &mut rm.k,
            target: &mut rm.target,
            pseudo: &mut rm.fb,
            exec: &mut exec,
            // the shim exports `this` as this id
            corner: Some(FilletCornerId(THIS_CORNER)),
            // the model's geometries have a solver only where the case gives one
            solvers: &mut solvers,
            fillet: Some(fillet_env(&mut fillet_brep, &mut records, &mut attributes)),
        };
        run(&mut c, &mut env, &faces)
    };
    let st = match r {
        Ok(v) => v,
        Err(e) if e.is_unported() => {
            return Ok(Output::unported(&e).unwrap_or_else(|| Output::err(e.to_string())))
        }
        Err(e) => status(&e),
    };
    let mut rec = vec![st, c.vertices.len() as f64];
    for &v in &c.vertices {
        rec.push(rm.vertex_index(Some(v)));
    }
    rec.push(c.edges.len() as f64);
    for &e in &c.edges {
        rec.push(rm.edge_index(Some(e)));
    }
    rec.extend([
        flag(c.bevel),
        flag(c.blending),
        flag(c.chamfer),
        flag(c.degenerate),
        flag(c.calc_as_const_rad),
        flag(c.topology_adjusted),
        flag(c.extended_surface_patch),
    ]);
    rec.push(c.set_back_dist);
    rec.push(c.surfaces.len() as f64);
    rm.put(&mut rec)?;
    put_corner_surfaces(&mut rec, &c.surfaces)?;
    put_fillet_brep(&mut rec, &fillet_brep)?;
    put_error_info(&mut rec, &exec.error, c.filleted_vertex());
    let out = corner_output(&rec);
    if let Some(slot) = bodies {
        *slot = Some(CornerBodies {
            k: rm.k,
            target: rm.target,
            fillet: fillet_brep,
            surfaces: std::mem::take(&mut c.surfaces),
        });
    }
    out
}

/// Distinct identities for the face makers' notifications in the fillet B-rep.
fn fillet_key_of(e: solidcore::EntityRef) -> solidcore::geom::object::ObjectRef {
    use solidcore::EntityRef as E;
    let (type_code, key) = match e {
        E::Face(f) => (solidcore::topology::face::p2::TYPE, 1 + u64::from(f.index())),
        E::Edge(x) => (solidcore::topology::edge::TYPE, 1 << 40 | u64::from(x.index())),
        E::Edgeuse(x) => (16005, 2 << 40 | u64::from(x.index())),
        _ => (0, 3 << 40),
    };
    solidcore::geom::object::ObjectRef {
        type_code,
        key: solidcore::geom::attribute::ObjectKey(key),
    }
}

/// The corner's [`CornerFilletBrep`] over `brep` (the executive's `m_pFilletBrep`).
pub(super) fn fillet_env<'a>(
    brep: &'a mut Brep,
    records: &'a mut solidcore::topology::topology::NotifyRecords,
    attributes: &'a mut solidcore::geom::attribute::AttributeStore,
) -> CornerFilletBrep<'a> {
    CornerFilletBrep {
        brep,
        notify: solidcore::topology::edge::NotifyEnv {
            records,
            attributes,
            context: None,
            key_of: &fillet_key_of,
        },
    }
}

/// The executive's fillet B-rep as the shim's `p3_put_fillet_brep` writes it: per face
/// (`GetFaces` order) its surface, its face use's orientation and per loop and edge use
/// (CCW) the edge use's orientation, vertex point, edge interval, edge curve and UV trim
/// curve.
pub(super) fn put_fillet_brep(o: &mut Vec<f64>, b: &Brep) -> Result<(), HarnessError> {
    use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
    let h = |e: SolidError| harness(e.to_string());
    let code = |o: OrientType| match o {
        OrientType::Unknown => 0.0,
        OrientType::Same => 1.0,
        OrientType::Opposite => 2.0,
    };
    let faces = solidcore::topology::brep::p1::faces(b, None).map_err(h)?;
    o.push(faces.len() as f64);
    for f in faces {
        let face = b.face(f).map_err(h)?;
        put_corner_surface(o, face.surface.as_ref())?;
        o.push(match face.faceuse {
            Some(fu) => code(b.faceuse(fu).map_err(h)?.orientation),
            None => -1.0,
        });
        let loops = solidcore::topology::face::p2::loops(b, f, false, None).map_err(h)?;
        o.push(loops.len() as f64);
        for l in loops {
            let eus = solidcore::topology::loopuse::loop_edgeuses(b, l).map_err(h)?;
            o.push(eus.len() as f64);
            for eu in eus {
                let rec = b.edgeuse(eu).map_err(h)?;
                o.push(code(rec.orientation));
                let p = match rec.vertexuse {
                    Some(vu) => match b.vertexuse(vu).map_err(h)?.vertex {
                        Some(v) => b.vertex(v).map_err(h)?.point,
                        None => solidcore::math::Point3::new(0.0, 0.0, 0.0),
                    },
                    None => solidcore::math::Point3::new(0.0, 0.0, 0.0),
                };
                o.extend([p.x, p.y, p.z]);
                let edge = match rec.edge {
                    Some(e) => Some(b.edge(e).map_err(h)?),
                    None => None,
                };
                o.extend(edge.map_or([0.0, 0.0], |e| [e.interval.min(), e.interval.max()]));
                super::blend_fillet_geom_p1::dump_curve(o, edge.and_then(|e| e.curve.as_ref()));
                super::blend_fillet_geom_p1::dump_curve(o, rec.uv_trim_curve.as_ref());
            }
        }
    }
    Ok(())
}

/// Executive error info as `p3_put_error_info` writes it.
pub(super) fn put_error_info(
    o: &mut Vec<f64>,
    info: &ErrorInfo<ExecutiveErrorObject>,
    corner_vert: Option<VertexId>,
) {
    o.push(f64::from(info.code));
    o.push(info.corner_type as i64 as f64);
    let vtag = match info.vertex {
        None => -1.0,
        Some(ExecutiveErrorObject::TargetVertex(v)) if Some(v) == corner_vert => 1.0,
        Some(_) => 0.0,
    };
    o.push(vtag);
    let nb = info.entity_name.as_bytes();
    o.push(nb.len() as f64);
    for &b in nb {
        o.push(f64::from(b));
    }
    let cb = info.comment.as_bytes();
    o.push(cb.len() as f64);
    for &b in cb {
        o.push(f64::from(b));
    }
}

/// The corner's surfaces as the shim's `p3_put_surfaces` writes them: per surface its kind
/// (`1` plane, `2` surface of revolution, cone, sphere or torus, `0` any other) and the
/// B-spline record of the `SmBSplineSurface` it derives from upstream.
fn put_corner_surfaces(o: &mut Vec<f64>, surfaces: &[Surface]) -> Result<(), HarnessError> {
    o.push(surfaces.len() as f64);
    for s in surfaces {
        put_corner_surface(o, Some(s))?;
    }
    Ok(())
}

/// One surface of [`put_corner_surfaces`] (the shim's `p3_put_surface`; `None` for a
/// null surface).
pub(super) fn put_corner_surface(o: &mut Vec<f64>, s: Option<&Surface>) -> Result<(), HarnessError> {
    use solidcore::nurbs::b_spline_surface::BSplineSurface;
    let (kind, bs): (f64, Option<BSplineSurface>) = match s.map(Surface::kind) {
        Some(SurfaceKind::Plane(p)) => (1.0, Some(p.base().clone())),
        Some(SurfaceKind::SurfOfRevolution(r)) => (2.0, Some(r.base().clone())),
        Some(SurfaceKind::Cone(c)) => (2.0, Some(c.clone().base_mut().clone())),
        Some(SurfaceKind::Sphere(sp)) => (2.0, Some(sp.base().base().clone())),
        Some(SurfaceKind::Torus(t)) => (2.0, Some(t.base().base().clone())),
        Some(SurfaceKind::SurfOfExtrusion(e)) => (0.0, Some(e.base().clone())),
        Some(SurfaceKind::BSpline(b)) => (0.0, Some(b.clone())),
        _ => (0.0, None),
    };
    o.push(kind);
    super::blend_fillet_geom_p1::dump_bspline_surface(o, bs.as_ref())
}

// ---- generators --------------------------------------------------------------------------

/// Upstream's fillet test files (`TestFiles/pt_TestFiles/Fillet`) whose corners are
/// classified, plus `topology.edgeuse_p1`'s files.
const FILLET_FILES: [&str; 12] = [
    "Fillet/box1x1x2.smb",
    "Fillet/brick.smb",
    "Fillet/corner_box.smb",
    "Fillet/l_shaped_box.smb",
    "Fillet/6_sided_corner.smb",
    "Fillet/box_w_slot.smb",
    "Fillet/nurb_box.smb",
    "Fillet/filleted_box.smb",
    "Fillet/cyl_on_box.smb",
    "Fillet/box_on_box.smb",
    "Fillet/open_shell.smb",
    "Fillet/rollover_corner.smb",
];

fn gen_solver(rng: &mut Rng, linear: bool) -> SolverIn {
    let approx = match rng.below(6) {
        0 => 1e-3,
        1 => 1e-5,
        2 => 1e-6,
        3 => 0.0,
        _ => det::powf(10f64, rng.uniform(-9.0, -1.0)),
    };
    let tang = match rng.below(5) {
        0 => 0.01,
        1 => 0.0,
        _ => rng.uniform(1e-4, 0.5),
    };
    SolverIn {
        approx,
        tang,
        fsg: if linear { 1 } else { rng.below(4) as u8 },
    }
}

fn gen_create(rng: &mut Rng) -> Inputs {
    let brep = if rng.chance(0.7) {
        BrepIn::File {
            file: (*rng.choose(&FILLET_FILES).unwrap_or(&"Fillet/brick.smb")).to_string(),
            rebuild: rng.chance(0.2),
        }
    } else if rng.chance(0.5) {
        BrepIn::File {
            file: (*rng.choose(&FILES).unwrap_or(&"Mouse.smb")).to_string(),
            rebuild: rng.chance(0.2),
        }
    } else {
        gen_brep(rng)
    };
    let n_more = match rng.below(10) {
        0..=1 => 0,
        2..=5 => 1,
        6..=7 => 2,
        _ => rng.below(5) as usize,
    };
    let more = (0..n_more).map(|_| rng.below(1 << 16) as i64).collect();
    let linear = rng.chance(0.35);
    let n_solvers = 1 + rng.below(4) as usize;
    let solvers = (0..n_solvers).map(|_| gen_solver(rng, linear)).collect();
    Inputs::Create {
        brep,
        validate_only: rng.chance(0.05),
        init_gaps: rng.chance(0.1),
        eu: rng.below(1 << 16) as i64,
        more,
        solvers,
    }
}

pub(super) fn vin(point: [f64; 3], vtype: i64) -> VertexIn {
    VertexIn {
        point,
        vtype,
        status: 0,
        corner: -1,
        pc_class: 100,
        pc_kind: 0,
        pc_index: -1,
        pc_sub: 0,
        pc_face: -1,
        t_param: 0.0,
        uv: [0.0, 0.0],
        mates: [-1, -1],
    }
}

fn eu_in(geom: i64) -> EuIn {
    EuIn {
        uv_curve: None,
        geom,
        vu_uv: [0.0, 0.0],
    }
}

pub(super) fn line(a: [f64; 3], b: [f64; 3]) -> Crv {
    Crv {
        dim: 3,
        cpts: vec![[a[0], a[1], a[2], 1.0], [b[0], b[1], b[2], 1.0]],
        p: 1,
        u: vec![0.0, 0.0, 1.0, 1.0],
    }
}

pub(super) fn plane_srf(o: [f64; 3], du: [f64; 3], dv: [f64; 3]) -> Srf {
    let p = |a: f64, b: f64| {
        [
            o[0] + a * du[0] + b * dv[0],
            o[1] + a * du[1] + b * dv[1],
            o[2] + a * du[2] + b * dv[2],
            1.0,
        ]
    };
    Srf {
        net: vec![
            vec![p(0.0, 0.0), p(0.0, 1.0)],
            vec![p(1.0, 0.0), p(1.0, 1.0)],
        ],
        p: 1,
        q: 1,
        u: vec![0.0, 0.0, 1.0, 1.0],
        v: vec![0.0, 0.0, 1.0, 1.0],
    }
}

pub(super) fn edge_in(vs: usize, ve: usize, etype: i64, curve: Option<Crv>, g: [i64; 2]) -> EdgeIn {
    EdgeIn {
        vs,
        ve,
        etype,
        status: 0,
        corner: -1,
        curve,
        interval: None,
        fbe: [-1, -1],
        eus: [eu_in(g[0]), eu_in(g[1])],
    }
}

/// A model shaped like an Nx2 corner: target wire edges (the side edge first, then the
/// two filleted edges, tangent or not, and a fourth), two target faces, a
/// `SM_FV_RAIL_X_EDGEUSE` vertex classified to the side edge's edge use with two rails
/// (one per fillet geometry) leaving it, rails' other ends, other corner vertices and
/// edges between them.
pub(super) fn gen_nx2_model(rng: &mut Rng, scale: f64) -> (Model, Vec<TsectIn>) {
    let s = scale;
    let tangent = rng.chance(0.6);
    let d2 = if tangent {
        [
            -1.0,
            rng.uniform(-1e-3, 1e-3) * f64::from(u8::from(rng.chance(0.5))),
            0.0,
        ]
    } else {
        [rng.uniform(-1.0, 0.5), 1.0, rng.uniform(-0.5, 0.5)]
    };
    let targets = vec![
        line([0.0, 0.0, 0.0], [0.0, 0.0, s]), // side edge
        line([0.0, 0.0, 0.0], [s, 0.0, 0.0]), // filleted edge 1
        line([0.0, 0.0, 0.0], [d2[0] * s, d2[1] * s, d2[2] * s]), // filleted edge 2
        line([0.0, 0.0, 0.0], [0.0, -s, 0.0]), // fourth edge
    ];
    let faces = vec![
        plane_srf([0.0, 0.0, 0.0], [s, 0.0, 0.0], [0.0, 0.0, s]),
        plane_srf([0.0, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s]),
    ];
    let r = s * rng.uniform(0.05, 0.3);
    let mut v0 = vin([0.0, 0.0, r], 9);
    v0.pc_class = 109; // SM_PC_EDGEUSE
    v0.pc_kind = 2;
    v0.pc_index = 0;
    let vertices = vec![
        v0,
        vin([s, 0.0, r], 7),
        vin([-s, 0.0, r], 7),
        vin([0.0, r, 0.0], *rng.choose(&[1i64, 8, 9, 4]).unwrap_or(&1)),
        vin([0.0, -r, 0.0], *rng.choose(&[1i64, 9, 13]).unwrap_or(&1)),
    ];
    let rail1 = line([0.0, 0.0, r], [s, 0.0, r]);
    let rail2 = line([0.0, 0.0, r], [-s, 0.0, r]);
    let other1 = line([0.0, r, 0.0], [s, r, 0.0]);
    let other2 = line([0.0, -r, 0.0], [-s, -r, 0.0]);
    let curve_or_none = |rng: &mut Rng, c: Crv| if rng.chance(0.9) { Some(c) } else { None };
    let edges = vec![
        edge_in(0, 1, 9, curve_or_none(rng, rail1), [0, 0]),
        edge_in(0, 2, 9, curve_or_none(rng, rail2), [1, 1]),
        edge_in(3, 1, 9, Some(other1), [0, 0]),
        edge_in(4, 2, 9, Some(other2), [1, 1]),
        edge_in(
            0,
            3,
            *rng.choose(&[4i64, 1, 5]).unwrap_or(&4),
            None,
            [-1, -1],
        ),
        edge_in(3, 4, 4, None, [-1, -1]),
    ];
    let geoms = vec![
        GeomIn {
            gtype: 0,
            status: 0,
            center: None,
            surface: None,
            rails: [0, 2],
            other1: Vec::new(),
            other2: Vec::new(),
            sides: Vec::new(),
        },
        GeomIn {
            gtype: 0,
            status: 0,
            center: None,
            surface: None,
            rails: [1, 3],
            other1: Vec::new(),
            other2: Vec::new(),
            sides: Vec::new(),
        },
    ];
    let model = Model {
        targets,
        faces,
        fillet_brep: Vec::new(),
        vertices,
        geoms,
        edges,
    };
    // intersection points of the rails' vertex uses at vertex 0: the side edge parameters
    // and the user surfaces' UVs (equal, close or apart)
    // side edge parameters: inside its domain, at its ends or past them (upstream
    // ignores the evaluation status)
    let t1 = match rng.below(6) {
        0 => 0.0,
        1 => 1.0,
        2 => rng.uniform(-0.5, 1.5),
        _ => rng.uniform(0.0, 1.0),
    };
    let t2 = match rng.below(3) {
        0 => t1,
        1 => t1 + rng.uniform(-1e-9, 1e-9),
        _ => rng.uniform(0.0, 1.0),
    };
    let uv = [rng.uniform(0.0, 1.0), rng.uniform(0.0, 1.0)];
    let uv_b = [rng.uniform(0.0, 1.0), rng.uniform(0.0, 1.0)];
    let near = |rng: &mut Rng, p: [f64; 2]| match rng.below(3) {
        0 => p,
        1 => [p[0] + rng.uniform(-1e-10, 1e-10), p[1]],
        _ => [rng.uniform(-0.2, 1.2), rng.uniform(-0.2, 1.2)],
    };
    let face = |rng: &mut Rng| {
        if rng.chance(0.95) {
            rng.below(2) as i64
        } else {
            -1
        }
    };
    let (fa, fb) = (face(rng), face(rng));
    let tsects = vec![
        TsectIn {
            e: 0,
            which: 0,
            t: t1,
            uv0: uv,
            uv1: uv_b,
            s0: fa,
            s1: fb,
        },
        TsectIn {
            e: 1,
            which: 0,
            t: t2,
            uv0: near(rng, uv),
            uv1: near(rng, uv_b),
            s0: if rng.chance(0.9) { fa } else { face(rng) },
            s1: if rng.chance(0.9) { fb } else { face(rng) },
        },
    ];
    (model, tsects)
}

/// A model shaped like a 3x2 mixed-convexity corner: four corner edges, one
/// `SM_FE_ON_EDGE` from an `SM_FV_ON_VERTEX` corner vertex and one `SM_FE_ON_EXTEND_EDGE`
/// (B-spline curves meeting or not), an original face on the latter.
fn gen_3x2_model(rng: &mut Rng, scale: f64) -> Model {
    let s = scale;
    let mut verts = vec![
        vin([0.0, 0.0, 0.0], *rng.choose(&[4i64, 4, 4, 9]).unwrap_or(&4)),
        vin([s, 0.0, 0.0], 9),
        vin([s, s, 0.0], 1),
        vin([0.0, s, 0.0], 9),
    ];
    if rng.chance(0.2) {
        verts.push(vin([0.5 * s, 0.5 * s, 0.0], 1));
    }
    let gap = if rng.chance(0.7) {
        0.0
    } else {
        s * rng.uniform(1e-6, 0.5)
    };
    let c_on = gen_join_curve(rng, [0.0, 0.0, 0.0], [s, 0.0, 0.0]);
    let c_ext = gen_join_curve(rng, [-s, 0.0, 0.0], [gap, 0.0, 0.0]);
    let on_type = 6;
    let ext_type = 7;
    let mut edges = vec![
        edge_in(0, 1, on_type, Some(c_on), [-1, -1]),
        edge_in(1, 2, 9, Some(line([s, 0.0, 0.0], [s, s, 0.0])), [-1, -1]),
        edge_in(2, 3, 4, Some(line([s, s, 0.0], [0.0, s, 0.0])), [-1, -1]),
        edge_in(3, 0, ext_type, Some(c_ext), [-1, -1]),
    ];
    if rng.chance(0.15) {
        // the corner vertex starts the extended edge too
        edges.swap(0, 0);
        if let Some(e) = edges.get_mut(3) {
            e.vs = 0;
            e.ve = 3;
        }
    }
    if rng.chance(0.1) {
        if let Some(e) = edges.get_mut(3) {
            e.curve = None;
        }
    }
    Model {
        targets: vec![line([0.0, 0.0, 0.0], [s, 0.0, 0.0])],
        faces: vec![plane_srf(
            [-s, -s, 0.0],
            [3.0 * s, 0.0, 0.0],
            [0.0, 3.0 * s, 0.0],
        )],
        fillet_brep: Vec::new(),
        vertices: verts,
        geoms: Vec::new(),
        edges,
    }
}

/// A cubic or linear B-spline from `a` to `b`, sometimes bent.
fn gen_join_curve(rng: &mut Rng, a: [f64; 3], b: [f64; 3]) -> Crv {
    if rng.chance(0.4) {
        return line(a, b);
    }
    let lerp = |t: f64| {
        [
            a[0] + t * (b[0] - a[0]),
            a[1] + t * (b[1] - a[1]),
            a[2] + t * (b[2] - a[2]),
        ]
    };
    let bend = (b[0] - a[0]).abs().max(1e-3) * rng.uniform(-0.3, 0.3);
    let p1 = lerp(1.0 / 3.0);
    let p2 = lerp(2.0 / 3.0);
    Crv {
        dim: 3,
        cpts: vec![
            [a[0], a[1], a[2], 1.0],
            [p1[0], p1[1] + bend, p1[2], 1.0],
            [p2[0], p2[1] - bend, p2[2], 1.0],
            [b[0], b[1], b[2], 1.0],
        ],
        p: 3,
        u: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    }
}

/// Solvers for the generated corner models' geometries: none for most cases (the
/// solver-less guards stay covered), else one per geometry (a few geometries without).
fn gen_geom_solvers(rng: &mut Rng, op: CornerOp, n: usize) -> Vec<Option<SolverIn>> {
    // the patch and the geometry (the operations that read the geometries' solvers
    // through MakeAnalyticCornerSurface); the adjustments' solver uses stay refused
    if !matches!(op, CornerOp::Patch | CornerOp::CalcGeom) || !rng.chance(0.8) {
        return Vec::new();
    }
    let linear = rng.chance(0.3);
    (0..n)
        .map(|_| {
            let sv = gen_solver(rng, linear);
            if rng.chance(0.1) {
                None
            } else {
                Some(sv)
            }
        })
        .collect()
}

/// A corner case. Its geometries' solvers come from a generator of their own, seeded from
/// the case's tolerances, so that the shared stream (and every other case) is the one
/// generated without them.
fn gen_corner(rng: &mut Rng) -> Inputs {
    let mut i = gen_corner_model(rng);
    if let Inputs::Corner {
        op,
        model,
        corner,
        geom_solvers,
    } = &mut i
    {
        let mut own = Rng::new(corner.tol.to_bits() ^ corner.tan.to_bits().rotate_left(17));
        *geom_solvers = gen_geom_solvers(&mut own, *op, model.geoms.len());
    }
    i
}

fn gen_corner_model(rng: &mut Rng) -> Inputs {
    let scale = *rng
        .choose(&[1.0, 1e-3, 1e3, 10.0, 0.1, 1e-6, 1e5])
        .unwrap_or(&1.0);
    let tol = match rng.below(5) {
        0 => 1e-3 * scale,
        1 => 1e-6 * scale,
        2 => 0.0,
        3 => 1e-12,
        _ => scale * det::powf(10f64, rng.uniform(-9.0, -2.0)),
    };
    let tan = rng.uniform(1e-4, 0.2);
    let op = *rng
        .choose(&[
            CornerOp::AdjustTopology,
            CornerOp::AdjustTangent,
            CornerOp::Patch,
            CornerOp::CalcGeom,
        ])
        .unwrap_or(&CornerOp::Patch);
    let eu = |e: usize, w: usize| [e, w];
    match rng.below(10) {
        // Nx2 shaped: the adjustments
        0..=5 => {
            let (model, tsects) = gen_nx2_model(rng, scale);
            let n_all = if rng.chance(0.8) {
                4
            } else {
                rng.below(6) as usize
            };
            let all: Vec<EuSel> = (0..n_all).map(|i| eu(i % 4, usize::from(i >= 4))).collect();
            let solver = match rng.below(10) {
                0 => None,
                1 => Some(vec![eu(1, 0)]),
                _ => Some(vec![eu(1, 0), eu(2, rng.below(2) as usize)]),
            };
            let mut verts: Vec<usize> = vec![0, 3, 4];
            if rng.chance(0.2) {
                verts = vec![0];
            }
            if rng.chance(0.2) {
                verts.reverse();
            }
            let edges = match rng.below(4) {
                0 => vec![4, 5, 2],
                _ => vec![4, 5],
            };
            let kind = if rng.chance(0.85) {
                7
            } else {
                rng.below(11) as usize
            };
            let blending = rng.chance(0.25);
            Inputs::Corner {
                op,
                model: Box::new(model),
                corner: CornerIn {
                    kind,
                    v_edge: if rng.chance(0.9) { 1 } else { -1 },
                    v_sub: 0,
                    solver,
                    all: if rng.chance(0.95) { Some(all) } else { None },
                    verts,
                    edges,
                    bevel: !blending,
                    blending,
                    chamfer: rng.chance(0.1),
                    degenerate: false,
                    ext: rng.chance(0.8),
                    adjusted: false,
                    setback: 0.0,
                    tol,
                    tan,
                    tsects,
                    orig_faces: Vec::new(),
                    line_edges: Vec::new(),
                    arc_edges: Vec::new(),
                },
                geom_solvers: Vec::new(),
            }
        }
        // 3x2 shaped: its patch
        6..=7 => {
            let model = gen_3x2_model(rng, scale);
            let nv = model.vertices.len();
            let mut verts: Vec<usize> = (0..nv).collect();
            if rng.chance(0.3) {
                verts.retain(|&v| v != 0);
            }
            let mut edges: Vec<usize> = vec![0, 1, 2, 3];
            if rng.chance(0.15) {
                edges.pop();
            }
            if rng.chance(0.15) {
                edges.swap(0, 2);
            }
            let kind = if rng.chance(0.8) {
                6
            } else {
                rng.below(11) as usize
            };
            Inputs::Corner {
                op: if rng.chance(0.7) { CornerOp::Patch } else { op },
                model: Box::new(model),
                corner: CornerIn {
                    kind,
                    v_edge: 0,
                    v_sub: 0,
                    solver: Some(vec![eu(0, 0)]),
                    all: Some(vec![eu(0, 0), eu(0, 1)]),
                    verts,
                    edges,
                    bevel: rng.chance(0.3),
                    blending: false,
                    chamfer: false,
                    degenerate: false,
                    ext: rng.chance(0.7),
                    adjusted: false,
                    setback: 0.0,
                    tol,
                    tan,
                    tsects: Vec::new(),
                    orig_faces: if rng.chance(0.85) {
                        vec![[3, 0]]
                    } else {
                        Vec::new()
                    },
                    line_edges: Vec::new(),
                    arc_edges: Vec::new(),
                },
                geom_solvers: Vec::new(),
            }
        }
        // p1's random model: early outs and state checks of every kind
        _ => {
            let model = gen_model(rng);
            let nv = model.vertices.len();
            let ne = model.edges.len();
            let nt = model.targets.len();
            let pick = |rng: &mut Rng, n: usize, k: usize| -> Vec<usize> {
                if n == 0 {
                    return Vec::new();
                }
                (0..k).map(|_| rng.below(n as u64) as usize).collect()
            };
            let kv = rng.below(5) as usize;
            let verts = pick(rng, nv, kv);
            let ke = rng.below(7) as usize;
            let edges = pick(rng, ne, ke);
            let eus = |rng: &mut Rng, k: usize| -> Option<Vec<EuSel>> {
                if nt == 0 {
                    return if rng.chance(0.5) {
                        None
                    } else {
                        Some(Vec::new())
                    };
                }
                Some(
                    (0..k)
                        .map(|_| eu(rng.below(nt as u64) as usize, rng.below(2) as usize))
                        .collect(),
                )
            };
            let k1 = rng.below(4) as usize;
            let k2 = rng.below(6) as usize;
            Inputs::Corner {
                op,
                corner: CornerIn {
                    kind: rng.below(11) as usize,
                    v_edge: if nt > 0 && rng.chance(0.7) {
                        rng.below(nt as u64) as i64
                    } else {
                        -1
                    },
                    v_sub: 0,
                    solver: eus(rng, k1),
                    all: eus(rng, k2),
                    verts,
                    edges,
                    bevel: rng.chance(0.4),
                    blending: rng.chance(0.3),
                    chamfer: rng.chance(0.1),
                    degenerate: rng.chance(0.1),
                    ext: rng.chance(0.7),
                    adjusted: rng.chance(0.1),
                    setback: if rng.chance(0.2) {
                        rng.uniform(0.0, 1.0)
                    } else {
                        0.0
                    },
                    tol,
                    tan,
                    tsects: Vec::new(),
                    orig_faces: Vec::new(),
                    line_edges: Vec::new(),
                    arc_edges: Vec::new(),
                },
                model: Box::new(model),
                geom_solvers: Vec::new(),
            }
        }
    }
}

// ---- runner ----------------------------------------------------------------------------

fn rust(k: &Kernel, i: &Inputs) -> Result<Output, HarnessError> {
    match i {
        Inputs::Create {
            brep,
            validate_only,
            init_gaps,
            eu,
            more,
            solvers,
        } => create_rust(brep, *validate_only, *init_gaps, *eu, more, solvers),
        Inputs::Corner {
            op,
            model,
            corner,
            geom_solvers,
        } => {
            if !corner_contract(Op::CalcGeom, &corner_input_with(model, corner, geom_solvers)?) {
                return Err(harness("input outside the contract"));
            }
            corner_rust(k, *op, model, corner, geom_solvers)
        }
    }
}

/// Whether `AdjustTopology` on `corner` reaches `TestAndConvertBigRadFillet`, deleted with
/// #2400: a blending Nx2 corner that does not have the three edges of the concave
/// adjustment. The pipeline builds no such corner (the Join, which blends, adjusts
/// nothing); its cases compared only the conversion, so they are retired.
pub(super) fn reaches_big_rad_conversion(corner: &CornerIn) -> bool {
    corner.blending
        && KINDS.get(corner.kind).copied().flatten() == Some(FilletCornerKind::NByTwo)
        && corner.edges.len() != 3
}

impl UnitDiff for Runner {
    fn id(&self) -> &'static str {
        "blend.fillet_corner_p3"
    }

    fn run_rust(&self, case: &Case) -> Result<Output, HarnessError> {
        let k = &Kernel::default();
        rust(k, &case.parse::<Inputs>()?)
    }

    fn generate(&self, rng: &mut Rng) -> Option<Value> {
        // keep inputs that keep the contract
        for _ in 0..32 {
            let inputs = if rng.chance(0.5) {
                gen_create(rng)
            } else {
                gen_corner(rng)
            };
            // keep corner inputs the case builds (the model block rejects some tiny
            // geometry, as blend.fillet_geom_p1's does)
            let ok = match &inputs {
                Inputs::Corner {
                    op,
                    model,
                    corner,
                    geom_solvers,
                } => corner_input_with(model, corner, geom_solvers)
                    .is_ok_and(|v| corner_contract(op.ffi(), &v))
                    && corner_builds(model, corner),
                Inputs::Create { .. } => true,
            };
            if ok {
                return serde_json::to_value(inputs).ok();
            }
        }
        None
    }

    fn cases(&self, ctx: &CaseContext) -> Result<Vec<Case>, HarnessError> {
        let ctx = CaseContext {
            seeds: ctx.seeds.max(MIN_GENERATED),
            ..ctx.clone()
        };
        let mut out = default_cases(self, &ctx)?;
        out.retain(|case| !retired(case));
        out.retain(|case| {
            !matches!(
                case.parse::<Inputs>(),
                Ok(Inputs::Corner { op: CornerOp::AdjustTopology, corner, .. })
                    if reaches_big_rad_conversion(&corner)
            )
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_round_trip() {
        let mut rng = Rng::new(7);
        for _ in 0..20 {
            let i = gen_corner(&mut rng);
            let v = serde_json::to_value(&i).unwrap();
            let back: Inputs = serde_json::from_value(v).unwrap();
            assert!(matches!(back, Inputs::Corner { .. }));
            let c = gen_create(&mut rng);
            let v = serde_json::to_value(&c).unwrap();
            let _: Inputs = serde_json::from_value(v).unwrap();
        }
    }

    /// gen0276 dispatches `CalcGeom` to `CreateCornerPatch`, whose old Nx1 branch
    /// returned success without calling a patch builder. Its
    /// six boundary references repeat three edges, ext=false, and the output
    /// B-rep starts empty: there is no complete valid cap to preserve.
    #[test]
    fn gen0276_refuses_an_unbuilt_cap_instead_of_reporting_success() {
        let seed = CaseContext::seed_for("blend.fillet_corner_p3", 276);
        let value = Runner.generate(&mut Rng::new(seed)).unwrap();
        let inputs: Inputs = serde_json::from_value(value).unwrap();
        let Inputs::Corner {
            op,
            model,
            corner,
            geom_solvers,
        } = &inputs
        else {
            panic!("gen0276 must be a corner case");
        };
        assert_eq!(*op, CornerOp::CalcGeom);
        assert_eq!(kind_of(corner.kind).unwrap(), FilletCornerKind::NByOne);
        assert_eq!(corner.edges, [0, 2, 2, 0, 3, 2]);
        assert!(!corner.ext);
        let k = Kernel::default();
        // Preserve CalcGeom's real early-out predicate. It reaches the patch
        // callback; only the old Nx1 patch dispatch silently skipped the cap.
        let mut reached_patch = false;
        let bodies = corner_bodies(&k, model, corner, |c, env, _| {
            c.calc_corner_geom_with(env, |c, env| {
                reached_patch = true;
                assert_eq!(c.kind, FilletCornerKind::NByOne);
                assert_eq!(c.edges.len(), 6);
                assert!(!c.extended_surface_patch);
                assert!(c.surfaces.is_empty());
                assert!(env.fillet.as_ref().unwrap().brep.face_list().is_empty());
                // The complete pre-guard Nx1 predicate: false means no end
                // patch or default patch was built before returning Ok(()).
                assert!(c.is_end_on_end_face());
                let wide_cap = c.edges.len() > 3;
                assert!(!(c.edges.len() == 3 || (wide_cap && c.extended_surface_patch)));
                Ok(())
            })
            .map(|()| 0.0)
        })
        .unwrap()
        .unwrap_or_else(|out| panic!("case construction failed: {out:?}"));
        assert!(reached_patch, "CalcGeom must reach CreateCornerPatch");
        assert!(bodies.fillet.face_list().is_empty());
        assert!(bodies.surfaces.is_empty());
        let out = corner_rust(&k, *op, model, corner, geom_solvers).unwrap();
        assert_eq!(out.ints.get("status"), Some(&vec![1001]));
        assert_eq!(out.ints.get("surfaces"), Some(&vec![0]));
    }

    /// The eight cases whose status went from 0 to 1006 when a failing analytic corner
    /// exit started to read as `FALSE` (WR-254): each corner has an edge with no 3D curve
    /// in its input model, so no Coons patch can be bounded there.
    #[test]
    fn analytic_exit_cases_have_a_curveless_corner_edge() {
        for idx in [60usize, 89, 104, 145, 170, 189, 282, 326] {
            let seed = CaseContext::seed_for("blend.fillet_corner_p3", idx);
            let v = Runner.generate(&mut Rng::new(seed)).unwrap();
            let i: Inputs = serde_json::from_value(v).unwrap();
            let Inputs::Corner { model, corner, .. } = &i else {
                panic!("gen{idx:04} is not a corner case");
            };
            assert!(
                corner.edges.iter().any(|&e| model.edges[e].curve.is_none()),
                "gen{idx:04}: every corner edge has a curve"
            );
        }
    }
}
