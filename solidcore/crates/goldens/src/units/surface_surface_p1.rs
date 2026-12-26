//! Runner for unit `surface.surface_p1`: the `SmSurface` members of the unit (evaluation
//! wrappers, degeneracy, periodicity and boundary tests, domain conversions, sizes, the
//! surface cache maker and the base `CalculateBoundingBox` / `GetDomainWithContinuity`),
//! `SmSTEPSurface`, and the file-local helpers of `SmSurface.cpp` the unit owns.
//!
//! Ported from upstream `source/SMLib/src/SmSurface.cpp`; checked against its golden.
//! Rust: `solidcore::surface::surface::p1`.
//!
//! A case is a surface `surf` (a B-spline, a plane or a curve-bounded surface), wrapped in
//! a STEP surface when `wrap`, and an `op` with its parameters. The Rust side produces a
//! flat record; the runner reports its first entry as the `status`
//! (`0` = `SM_SUCCESS`, else the `SmStatus`; `1007` for a Rust `InvalidInput`, `-1` for a
//! Rust error upstream cannot produce) and the rest as the `out` values.
//!
//! `Sil` runs `CreateSilhouetteCurves` on an unwrapped B-spline or plane (translated first
//! by `Transform` when asked) and records every 3D and UV curve in full; the
//! `upstream_sil_adv.json` fixtures are the `prog_test` `my_test_sil_adv` faces
//! (`fixtures/surface.surface_p1/upstream_sil_adv.py`), and `silNNNN` cases come from their own seed stream.
//!
//! `DomCont` calls `GetDomainWithContinuity` (UB-83: upstream reads a null cache unless
//! one was made first; the port's reads none). `history` runs real calls before it: the
//! surface's cache requested during a Boolean operation (so its tree is deferred and its
//! continuity arrays are empty), then its tree built or not, and the call made during the
//! Boolean operation or after it. The `domhistNNNN` cases (their own seed stream) cover
//! those histories, half of them at points off the surface domain, where the end-knot
//! discontinuities clamp the domain. Upstream's answer there depends on the history (its
//! arrays are empty until the tree is built); the port's must not, so every
//! `domhistNNNN` expectation is the answer without history (finding "surface
//! cache history"); the harness checks it on every run: a case with history also queries
//! a fresh surface without history and fails on any difference. The `history` values
//! (their meaning changed with #20054; before, they seeded the modelled tree state):
//! `0`, the query alone, outside a Boolean operation; `1`, the surface's cache requested
//! during a Boolean operation (its tree deferred), then the query during it; `2`, as `1`
//! with the cache's `GetTree` before the query; `3`, the cache requested during a Boolean
//! operation, then the query after it. A history step that fails writes `-1`
//! (`DOM_CONT_HISTORY_FAILED`) before the query's record: only `GetTree` of a
//! curve-bounded surface fails there (0052, 0074, 0075); any other failed step is a
//! harness error. A curve-bounded surface answers for its basis (#20054). Off the
//! domain the end knots clamp from the side the start point is on (#20239; upstream
//! compared the direction's component, WR-20239), so such a start gets the span next to
//! it whatever the direction: the test
//! `domcont_answers_are_the_span_next_to_the_start_point` works every such answer out
//! from the knots and continuities.
//!
//! Deferred cases: the paths into unported units (every surface cache build needs
//! `SmSurface::CalculateContinuities`, `surface.surface_p6`: `Cache`, `BBox` of
//! curve-bounded and STEP surfaces, `DomCont` of every kind but STEP surfaces; the
//! iso curves of `ApproximateSize` over kinds other than B-splines).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use solidcore::curve::curve::{Curve as SmCurve, CurveKind};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::extent1d::Extent1d;
use solidcore::geom::geom_utility::p2::ContinuityType;
use solidcore::geom::vector2d::{Point2, Vec2};
use solidcore::geom::vector3d::Vec3;
use solidcore::kernel::Kernel;
use solidcore::nurbs::b_spline_surface::SurfParamType;
use solidcore::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use solidcore::nurbs::knots::Side;
use solidcore::surface::surface::p1::{
    base_is_degenerate_curve, base_is_degenerate_point, crossed_seam_or_pole,
    evaluate_normal_section, find_uv_curve_ivl_in_domain, get_surface_cache, make_surface_cache,
    make_trim_srf_cache, FindSingularParamWithGivenTangentDir, StepSurface,
};
use solidcore::surface::surface::p2::IsoCurveLengthIntegrand;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::surface::surface_cache::p1::SurfaceCache;
use solidcore::SolidError;

use super::surface_surface_cache_p1::{
    curve_of, dom_of, fin, flag, gen_knots, gen_sub_dom, gvec, harness, push3, push_box,
    push_dom, status, v3, vec3, CrvIn, LIMITS,
};
use super::surface_surface_cache_p3::{
    gen_surf, sized_surface, surf_domain, surf_size, surface_in, SurfIn,
};
use super::surface_surface_p2::Handle;
use crate::case::CaseContext;
use crate::cases::contract;
use crate::runner::default_cases;
use crate::{Case, HarnessError, Output, Rng, UnitDiff};
use solidcore::math::det;

/// Highest directional derivative order a case may ask for.
const MAX_DIR_DERIV: usize = 7;

/// Generated cases per run, whatever `--seeds` says (it can only raise this).
pub const MIN_GENERATED: usize = 800;

/// `surface.surface_p1` runner.
pub struct Runner;

/// The surface handle of the caches.
const SURFACE_HANDLE: i64 = -7;

// ---- inputs -----------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum OpIn {
    Eval {
        uv: [f64; 2],
        ul: bool,
        vl: bool,
    },
    Periodic {
        dom: [f64; 4],
        v: bool,
    },
    DegenPoint {
        tol: f64,
        dom: Option<[f64; 4]>,
    },
    DegenCurve {
        ang: f64,
        dom: Option<[f64; 4]>,
        tol: f64,
    },
    Flat {
        uv: [f64; 2],
        ang: f64,
    },
    OnBoundary {
        dom: [f64; 4],
        uv: [f64; 2],
        tol: Option<f64>,
    },
    InDomain {
        dom: [f64; 4],
        uv: [f64; 2],
        tol: Option<f64>,
    },
    Misc {
        other_wrap: bool,
        other: SurfIn,
    },
    Snap {
        uv: [f64; 2],
        tol: f64,
    },
    NSect {
        e: Vec<[f64; 3]>,
        dir: [f64; 3],
    },
    ParamDir {
        uv: [f64; 2],
        vec: [f64; 3],
    },
    DirDerivs {
        uv: [f64; 2],
        dir: [f64; 2],
        h: usize,
        ul: bool,
        vl: bool,
    },
    Convert {
        dom: [f64; 4],
    },
    Size {
        dom: Option<[f64; 4]>,
    },
    FindIvl {
        curve: CrvIn,
        ivl: [f64; 2],
        param: f64,
        dom: [f64; 4],
    },
    Sing {
        uv: [f64; 2],
        dir: [f64; 3],
        v: bool,
        tol: f64,
        s: f64,
    },
    Seam {
        prev: [f64; 2],
        curr: [f64; 2],
        dom: [f64; 4],
    },
    IsoLen {
        u: f64,
        t: f64,
    },
    Step {
        v: bool,
        ivl: Option<[f64; 2]>,
    },
    Cache {
        trim: bool,
    },
    BBox {
        dom: [f64; 4],
        normal: bool,
        pseudo: bool,
        expand: bool,
        /// Only for unwrapped B-splines and planes (upstream recurses on the others,
        /// UB-84).
        #[serde(default)]
        polar: bool,
    },
    DomCont {
        cont: u8,
        uv: [f64; 2],
        vec: [f64; 2],
        /// What ran before the call: `0` nothing; otherwise the surface's cache was
        /// requested during a Boolean operation (its tree deferred), then `1` the call
        /// made during that Boolean operation, `2` the cache's tree built (`GetTree`)
        /// and the call made during the Boolean operation, `3` the call made after it.
        #[serde(default)]
        history: u8,
    },
    /// `CreateSilhouetteCurves` on the (unwrapped) surface, translated first by
    /// `translate` (`Transform`) when given.
    Sil {
        dom: [f64; 4],
        eye: [f64; 3],
        perspective: bool,
        tol: Option<f64>,
        ang: Option<f64>,
        #[serde(default)]
        translate: Option<[f64; 3]>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Inputs {
    /// Wrap the surface in an `SmSTEPSurface` (unused by `Step`, `NSect`, `FindIvl`).
    #[serde(default)]
    wrap: bool,
    /// The surface (unused by `NSect`, `FindIvl`).
    surf: SurfIn,
    #[serde(flatten)]
    op: OpIn,
}

fn to_output(flat: &[f64]) -> Output {
    let (status, rest) = flat
        .split_first()
        .map_or((f64::NAN, &[][..]), |(s, r)| (*s, r));
    Output::new()
        .values("status", vec![status])
        .values("out", rest.to_vec())
}

// ---- Rust side ----------------------------------------------------------------------

fn wrapped_of(wrap: bool, s: &SurfIn) -> Result<Surface, HarnessError> {
    let s = surface_in(s)?;
    Ok(if wrap {
        Surface::from(StepSurface::new(s, true).map_err(|e| HarnessError::new(e.to_string()))?)
    } else {
        s
    })
}

fn p2(uv: [f64; 2]) -> Point2 {
    Point2::new(uv[0], uv[1])
}

fn dir_of(v: bool) -> SurfParamType {
    if v {
        SurfParamType::V
    } else {
        SurfParamType::U
    }
}

fn side(left: bool) -> Side {
    if left {
        Side::Left
    } else {
        Side::Right
    }
}

fn continuity(code: u8) -> Result<ContinuityType, HarnessError> {
    use ContinuityType as C;
    Ok(match code {
        0 => C::Undefined,
        1 => C::Discontinuous,
        2 => C::C0,
        3 => C::G1,
        4 => C::G1R,
        5 => C::G1G2,
        6 => C::G1G2G3,
        7 => C::C1,
        8 => C::C1G2,
        9 => C::C1G2G3,
        10 => C::C1C2,
        11 => C::C1C2G3,
        12 => C::C1C2C3,
        13 => C::CInfinity,
        _ => return Err(harness(format!("bad continuity {code}"))),
    })
}

/// `D[i][j]` of an evaluation matrix (zero when not filled).
fn at(m: &[Vec<Vec3>], i: usize, j: usize) -> Vec3 {
    m.get(i)
        .and_then(|r| r.get(j))
        .copied()
        .unwrap_or(Vec3::ZERO)
}

/// The upper half of a `2 x 2` evaluation, as the shim's `put_upper`.
fn push_upper(o: &mut Vec<f64>, m: &[Vec<Vec3>]) {
    for i in 0..=2 {
        for j in 0..=(2 - i) {
            push3(o, at(m, i, j));
        }
    }
}

/// A sub-step result: `status [values]`, or the unported error.
fn sub<T>(
    o: &mut Vec<f64>,
    r: solidcore::Result<T>,
    put: impl FnOnce(&mut Vec<f64>, T),
) -> Result<(), SolidError> {
    match r {
        Ok(v) => {
            o.push(0.0);
            put(o, v);
            Ok(())
        }
        Err(e) if e.is_unported() => Err(e),
        Err(e) => {
            o.push(status(&e));
            Ok(())
        }
    }
}

/// `0 flags..` from boolean results (an error ends the record with its status).
fn flags(r: solidcore::Result<Vec<bool>>) -> Result<Vec<f64>, SolidError> {
    match r {
        Ok(v) => {
            let mut o = vec![0.0];
            o.extend(v.into_iter().map(flag));
            Ok(o)
        }
        Err(e) if e.is_unported() => Err(e),
        Err(e) => Ok(vec![status(&e)]),
    }
}

/// The outcome of a Rust op: the record, or an unported error.
type Run = Result<Vec<f64>, SolidError>;

fn top_box<O: Copy + PartialEq>(o: &mut Vec<f64>, c: &SurfaceCache<O>) {
    if let Some(t) = c.tree() {
        if let Some(n) = t.top_node().and_then(|id| t.node(id).ok()) {
            push_box(o, &n.bbox);
        }
    }
}

#[allow(clippy::too_many_lines)]
fn rust_op(i: &Inputs) -> Result<Run, HarnessError> {
    let k = Kernel::default();
    let run = || wrapped_of(i.wrap, &i.surf);
    Ok(match &i.op {
        OpIn::Eval { uv, ul, vl } => {
            let s = run()?;
            let uv = p2(*uv);
            let fl = EvaluateFlags {
                u_side: side(*ul),
                v_side: side(*vl),
                only_upper_half: true,
                non_zero_tangents: true,
            };
            let mut o = Vec::new();
            let r = (|| -> Result<(), SolidError> {
                sub(&mut o, s.evaluate_1st_derivatives(&k, uv, *ul, *vl), |o, (p, du, dv)| {
                    push3(o, p);
                    push3(o, du);
                    push3(o, dv);
                })?;
                sub(&mut o, s.evaluate_2nd_derivatives(&k, uv, *ul, *vl), |o, d| {
                    for v in d {
                        push3(o, v);
                    }
                })?;
                sub(&mut o, s.evaluate_step(&k, uv, 2, 2, fl), |o, m| push_upper(o, &m))?;
                sub(&mut o, s.evaluate_step_point(&k, uv), push3)?;
                sub(&mut o, s.evaluate_simple(&k, uv, 2, 2, fl), |o, m| push_upper(o, &m))
            })();
            r.map(|()| o)
        }
        OpIn::Periodic { dom, v } => {
            let s = run()?;
            flags(s.is_periodic(&k, &dom_of(*dom), dir_of(*v)).map(|b| vec![b]))
        }
        OpIn::DegenPoint { tol, dom } => {
            let s = run()?;
            let d = dom.map(dom_of);
            flags((|| {
                Ok(vec![
                    base_is_degenerate_point(&k, &s, *tol, d.as_ref())?,
                    s.is_degenerate_point(&k, *tol, d.as_ref())?,
                ])
            })())
        }
        OpIn::DegenCurve { ang, dom, tol } => {
            let s = run()?;
            let d = dom.map(dom_of);
            flags((|| {
                Ok(vec![
                    base_is_degenerate_curve(&k, &s, *ang, d.as_ref(), *tol)?,
                    s.is_degenerate_curve(&k, *ang, d.as_ref(), *tol)?,
                ])
            })())
        }
        OpIn::Flat { uv, ang } => {
            let s = run()?;
            flags(s.is_flat_corner(&k, p2(*uv), *ang).map(|b| vec![b]))
        }
        OpIn::OnBoundary { dom, uv, tol } => {
            let s = run()?;
            match s.is_on_boundary(&k, &dom_of(*dom), p2(*uv), *tol) {
                Ok((on, side, ou, ov)) => Ok(vec![
                    0.0,
                    flag(on),
                    f64::from(side as u8),
                    ou.unwrap_or(0.0),
                    ov.unwrap_or(0.0),
                ]),
                Err(e) if e.is_unported() => Err(e),
                Err(e) => Ok(vec![status(&e)]),
            }
        }
        OpIn::InDomain { dom, uv, tol } => {
            let s = run()?;
            flags(s.is_in_domain(&k, &dom_of(*dom), p2(*uv), *tol).map(|b| vec![b]))
        }
        OpIn::Misc { other_wrap, other } => {
            let a = run()?;
            let b = wrapped_of(*other_wrap, other)?;
            match (a.approx_eq(&k, &b), a.is_analytic(), a.face()) {
                (Ok(eq), Ok(an), Ok(face)) => Ok(vec![
                    0.0,
                    flag(eq),
                    flag(a.base_eq(&b)),
                    flag(an),
                    flag(face.is_none()),
                    a.type_code() as f64,
                ]),
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
                    if e.is_unported() {
                        Err(e)
                    } else {
                        Ok(vec![status(&e)])
                    }
                }
            }
        }
        OpIn::Snap { uv, tol } => {
            let s = run()?;
            let mut o = Vec::new();
            sub(&mut o, s.snap_to_knots(&k, p2(*uv), *tol), |o, p| {
                o.extend([p.x, p.y]);
            })
            .map(|()| o)
        }
        OpIn::NSect { e, dir } => {
            let mut m = [[Vec3::ZERO; 3]; 3];
            for (k, v) in e.iter().enumerate() {
                if let Some(slot) = m.get_mut(k / 3).and_then(|r| r.get_mut(k % 3)) {
                    *slot = v3(*v);
                }
            }
            match evaluate_normal_section(&mut m, v3(*dir)) {
                Ok((t, curv)) => {
                    let mut o = vec![0.0];
                    push3(&mut o, t);
                    o.push(curv);
                    for row in m {
                        for v in row {
                            push3(&mut o, v);
                        }
                    }
                    Ok(o)
                }
                Err(e) if e.is_unported() => Err(e),
                Err(e) => Ok(vec![status(&e)]),
            }
        }
        OpIn::ParamDir { uv, vec } => {
            let s = run()?;
            let mut o = Vec::new();
            sub(&mut o, s.compute_param_direction(&k, p2(*uv), v3(*vec)), |o, d| {
                o.extend([d.x, d.y]);
            })
            .map(|()| o)
        }
        OpIn::DirDerivs { uv, dir, h, ul, vl } => {
            if *h > MAX_DIR_DERIV {
                return Err(harness("derivative order too high"));
            }
            let s = run()?;
            let mut o = Vec::new();
            let r = s.evaluate_directional_derivs(
                &k, p2(*uv),
                Vec2::new(dir[0], dir[1]),
                *h,
                *ul,
                *vl,
            );
            let n = *h + 1;
            sub(&mut o, r, |o, d| {
                for v in d.into_iter().take(n) {
                    push3(o, v);
                }
            })
            .map(|()| o)
        }
        OpIn::Convert { dom } => {
            let s = run()?;
            let d = dom_of(*dom);
            let mut o = vec![0.0];
            (|| -> Result<(), SolidError> {
                sub(&mut o, s.convert_domain_from_step_to_nurbs(&k, &d), |o, x| {
                    push_dom(o, &x);
                })?;
                sub(&mut o, s.convert_domain_from_nurbs_to_step(&k, &d), |o, x| {
                    push_dom(o, &x);
                })
            })()
            .map(|()| o)
        }
        OpIn::Size { dom } => {
            let s = run()?;
            let d = dom.map(dom_of);
            let mut o = Vec::new();
            sub(&mut o, s.approximate_size(&k, d.as_ref()), |o, v| {
                o.extend([v.x, v.y]);
            })
            .map(|()| o)
        }
        OpIn::FindIvl {
            curve,
            ivl,
            param,
            dom,
        } => {
            let c = SmCurve::from(curve_of(curve)?);
            let mut o = Vec::new();
            let r = find_uv_curve_ivl_in_domain::<Handle>(
                &k,
                &c,
                &Extent1d::from_min_max(ivl[0], ivl[1]),
                *param,
                &dom_of(*dom),
            );
            sub(&mut o, r, |o, x| o.extend([x.min(), x.max()])).map(|()| o)
        }
        OpIn::Sing { uv, dir, v, tol, s: t } => {
            let s = run()?;
            let f = FindSingularParamWithGivenTangentDir::new(&k, &s, p2(*uv), v3(*dir), dir_of(*v), *tol);
            let mut o = Vec::new();
            sub(&mut o, f.evaluate(*t), |o, (a, b, found)| {
                o.extend([a, b, flag(found)]);
            })
            .map(|()| o)
        }
        OpIn::Seam { prev, curr, dom } => {
            let s = run()?;
            crossed_seam_or_pole(&k, &s, p2(*prev), p2(*curr), &dom_of(*dom))
                .map(|crossed| vec![0.0, flag(crossed)])
        }
        OpIn::IsoLen { u, t } => {
            let s = run()?;
            let mut o = Vec::new();
            sub(&mut o, IsoCurveLengthIntegrand::new(&s, *u).evaluate(&k, *t), |o, v| {
                o.push(v);
            })
            .map(|()| o)
        }
        OpIn::Step { v, ivl } => {
            let s = StepSurface::new(surface_in(&i.surf)?, true).map_err(|e| HarnessError::new(e.to_string()))?;
            let mut o = vec![0.0];
            push_dom(&mut o, &s.natural_uv_domain());
            match s.domain_with_continuity() {
                Ok(d) => push_dom(&mut o, &d),
                Err(e) => return Ok(Err(e)),
            }
            let iv = ivl.map(|[a, b]| Extent1d::from_raw(a, b));
            sub(&mut o, s.knots(dir_of(*v), iv.as_ref()), |o, (knots, mults)| {
                o.push(knots.len() as f64);
                o.extend(&knots);
                o.extend(mults.iter().map(|m| *m as f64));
            })
            .map(|()| o)
        }
        OpIn::Cache { trim } => {
            let s = run()?;
            let mut o = Vec::new();
            if *trim {
                sub(&mut o, make_trim_srf_cache(&k, &s, Some(SURFACE_HANDLE)), |o, c| {
                    top_box(o, c.base());
                })
                .map(|()| o)
            } else {
                sub(&mut o, make_surface_cache(&k, &s, Some(SURFACE_HANDLE)), |o, c| {
                    top_box(o, &c);
                })
                .map(|()| o)
            }
        }
        OpIn::BBox {
            dom,
            normal,
            pseudo,
            expand,
            polar,
        } => {
            let s = run()?;
            let mut o = Vec::new();
            let r = s.calculate_bounding_box(&k, &dom_of(*dom), [*normal, *pseudo, *polar], *expand);
            sub(&mut o, r, |o, b| {
                if let Some(n) = b.normal_box.filter(|_| *normal) {
                    push_box(o, &n);
                }
                if let Some(p) = b.pseudo_box.filter(|_| *pseudo) {
                    for i in 0..3 {
                        push3(o, p.basis_vector(i).unwrap_or(Vec3::ZERO));
                    }
                    for i in 0..3 {
                        let iv = p.interval(i).unwrap_or_default();
                        o.extend([iv.min(), iv.max()]);
                    }
                }
                if let Some(pl) = b.polar_box.as_ref().filter(|_| *polar) {
                    o.push(f64::from(pl.state().code()));
                    for v in pl.basis() {
                        push3(o, *v);
                    }
                    push_dom(o, &pl.domain());
                }
            })
            .map(|()| o)
        }
        OpIn::Sil {
            dom,
            eye,
            perspective,
            tol,
            ang,
            translate,
        } => {
            let mut s = surface_in(&i.surf)?;
            if let Some(t) = translate {
                let mut ax = Axis2Placement::default();
                ax.translate(v3(*t));
                match s.transform(&k, &ax, None) {
                    Ok(()) => {}
                    Err(e) if e.is_unported() => return Ok(Err(e)),
                    Err(e) => return Ok(Ok(vec![status(&e)])),
                }
            }
            match s.create_silhouette_curves(&k, &dom_of(*dom), v3(*eye), *perspective, *tol, *ang) {
                Ok((c3, cuv)) => {
                    let mut o = vec![0.0, c3.len() as f64, cuv.len() as f64];
                    for c in c3.iter().chain(&cuv) {
                        push_sil_curve(&mut o, c);
                    }
                    Ok(o)
                }
                Err(e) if e.is_unported() => Err(e),
                Err(e) => Ok(vec![status(&e)]),
            }
        }
        OpIn::DomCont {
            cont,
            uv,
            vec,
            history,
        } => {
            let s = run()?;
            let c = continuity(*cont)?;
            let (uv, vec) = (p2(*uv), Vec2::new(vec[0], vec[1]));
            // the query's record: status 0 and the domain, or the failure's status
            let query = |s: &Surface, k: &Kernel| -> solidcore::Result<Vec<f64>> {
                match s.domain_with_continuity(k, c, uv, vec) {
                    Ok(d) => {
                        let mut o = vec![0.0];
                        push_dom(&mut o, &d);
                        Ok(o)
                    }
                    Err(e) if e.is_unported() => Err(e),
                    Err(e) => Ok(vec![status(&e)]),
                }
            };
            let mut k = Kernel::default();
            let mut failed_step = false;
            if *history != 0 && !matches!(s.kind(), SurfaceKind::Step(_)) {
                // the cache history: the surface's cache, requested while doing a
                // Boolean operation (its tree deferred), its tree then built for 2
                k.context.set_doing_boolean(true);
                let made = get_surface_cache::<()>(&k, &s, None);
                if made.as_ref().is_ok_and(|cache| cache.tree().is_some()) {
                    return Err(harness("dom_cont: a cache requested during a Boolean operation has its tree"));
                }
                let built = made.and_then(|mut cache| {
                    if *history == 2 {
                        cache.get_tree(&k)?;
                    }
                    Ok(())
                });
                match built {
                    Ok(()) => {}
                    Err(e) if e.is_unported() => return Ok(Err(e)),
                    // a failed history step is not a failed query: its own marker, then
                    // the query's record. Only a curve-bounded surface is expected to fail
                    // here (its `GetTree` needs the knots it does not answer, as it did
                    // before #20054: #20163)
                    Err(_) if matches!(s.kind(), SurfaceKind::CurveBounded(_)) => {
                        failed_step = true;
                    }
                    Err(e) => {
                        return Err(harness(format!("dom_cont: a history step failed: {e}")));
                    }
                }
            }
            k.context.set_doing_boolean(matches!(history, 1 | 2));
            let got = query(&s, &k);
            // the standing check: under every history the answer is the one without
            // history (a fresh surface, outside a Boolean operation)
            if *history != 0 {
                let fresh = run()?;
                let without = query(&fresh, &Kernel::default());
                let same = match (&got, &without) {
                    (Ok(a), Ok(b)) => a.len() == b.len()
                        && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits()),
                    (Err(a), Err(b)) => a.to_string() == b.to_string(),
                    _ => false,
                };
                if !same {
                    return Err(harness(format!(
                        "dom_cont: history {history} answers {got:?}, without history {without:?}"
                    )));
                }
            }
            if failed_step {
                return Ok(got.map(|o| std::iter::once(DOM_CONT_HISTORY_FAILED).chain(o).collect()));
            }
            got
        }
    })
}

/// A silhouette curve as the shim's `put_sil_curve`: its type code, then for a B-spline
/// `dim hasNurb [n p m cpts(x y z w) knots]`.
fn push_sil_curve(o: &mut Vec<f64>, c: &SmCurve) {
    o.push(c.type_code() as f64);
    let CurveKind::BSpline(b) = c.kind() else {
        return;
    };
    o.push(b.dim() as f64);
    o.push(flag(b.gw_nurb().is_some()));
    if let Some(cur) = b.gw_nurb() {
        o.extend([cur.n() as f64, cur.degree() as f64, cur.m() as f64]);
        for p in cur.cpts() {
            o.extend([p.x, p.y, p.z, p.w]);
        }
        o.extend_from_slice(cur.knots());
    }
}

fn rust(i: &Inputs) -> Result<Output, HarnessError> {
    Ok(match rust_op(i)? {
        Ok(o) => to_output(&o),
        Err(e) => Output::unported(&e).unwrap_or_else(|| to_output(&[status(&e)])),
    })
}

// ---- input contract -----------------------------------------------------------------

/// The smallest silhouette approximation tolerance, relative to the surface size.
const MIN_SIL_TOL: f64 = 1e-6;
/// The smallest silhouette angle tolerance.
const MIN_SIL_ANG: f64 = 1e-3;
/// The largest continuity code.
const MAX_CONTINUITY: u8 = 13;
/// The longest cache history of a `dom_cont` case.
const MAX_DOM_CONT_HISTORY: u8 = 3;

/// The first value of the record of a `DomCont` case whose history step (the cache
/// request or its `GetTree`) failed: distinct from every status. The query's own record
/// follows it. Only a curve-bounded surface's `GetTree` fails there; any other failure
/// is a harness error.
const DOM_CONT_HISTORY_FAILED: f64 = -1.0;

fn fins(vs: &[f64]) -> bool {
    vs.iter().all(|&v| fin(v))
}

/// Whether `uv` is finite and inside `d`, or with `reach > 0` within `reach` times its sides
/// of it.
fn uv_within(uv: [f64; 2], d: &[f64; 4], reach: f64) -> bool {
    let [u, v] = uv;
    let (w, h) = (reach * (d[2] - d[0]), reach * (d[3] - d[1]));
    fin(u) && fin(v) && u >= d[0] - w && u <= d[2] + w && v >= d[1] - h && v <= d[3] + h
}

/// An optional domain: inside the surface's when given.
fn opt_dom(dom: Option<&[f64; 4]>, d: &[f64; 4]) -> bool {
    dom.is_none_or(|x| contract::domain_in(x, d, false, LIMITS.max_coord))
}

/// An optional tolerance: positive when given.
fn opt_tol(t: Option<f64>) -> bool {
    t.is_none_or(|t| fin(t) && t > 0.0)
}

/// Whether a case keeps the input contract ported from the reference's wrapper: a surface
/// as `surface_cache_p3` takes it (`sized_surface`) and the op's parameters: finite values,
/// points and domains inside the surface domain where upstream evaluates (within one side
/// of it for the boundary queries of planes and clamping B-splines and for a `dom_cont`
/// after a cache history), positive optional tolerances, directional derivative orders up
/// to 7, a `b_box` asking for a box and no polar box of a wrapped or curve bounded surface
/// (UB-84), nine `n_sect` vectors; a 2D `find_ivl` curve with an interval inside its domain
/// and a trim domain of sides at least `1e-6`; a `sil` surface (not wrapped, not curve
/// bounded) over a domain of non-degenerate sides inside its domain, a non-zero view vector
/// for a parallel projection, an approximation tolerance of at least `1e-6` times the
/// surface size and an angle tolerance in `[1e-3, pi]`.
fn keeps_contract(i: &Inputs) -> bool {
    let max = LIMITS.max_coord;
    match &i.op {
        OpIn::NSect { e, dir } => e.len() == 9 && e.iter().all(vec3) && vec3(dir),
        OpIn::FindIvl {
            curve,
            ivl,
            param,
            dom,
        } => {
            let [lo, hi] = *ivl;
            curve.dim == 2
                && contract::curve_block(curve.dim, &curve.cpts, curve.p, &curve.u, &LIMITS)
                && curve.u.first().is_some_and(|&c0| lo >= c0)
                && curve.u.last().is_some_and(|&c1| hi <= c1)
                && fin(lo)
                && fin(hi)
                && lo < hi
                && fin(*param)
                && contract::domain(dom, max)
                && dom[2] - dom[0] >= 1e-6
                && dom[3] - dom[1] >= 1e-6
        }
        op => {
            let Some((d, bounded, size)) = sized_surface(&i.surf) else {
                return false;
            };
            let d = &d;
            match op {
                OpIn::NSect { .. } | OpIn::FindIvl { .. } => false,
                OpIn::Eval { uv, .. } => uv_within(*uv, d, 0.0),
                OpIn::IsoLen { u, t } => uv_within([*u, *t], d, 0.0),
                OpIn::Periodic { dom, .. } | OpIn::Convert { dom } => {
                    contract::domain_in(dom, d, false, max)
                }
                OpIn::DegenPoint { tol, dom } => fin(*tol) && opt_dom(dom.as_ref(), d),
                OpIn::DegenCurve { ang, dom, tol } => {
                    fin(*ang) && fin(*tol) && opt_dom(dom.as_ref(), d)
                }
                OpIn::Flat { uv, ang } => uv_within(*uv, d, 0.0) && fin(*ang),
                OpIn::OnBoundary { dom, uv, tol } | OpIn::InDomain { dom, uv, tol } => {
                    let near = match &i.surf {
                        SurfIn::Plane(_) => true,
                        SurfIn::Bspline(b) => !b.oob,
                        SurfIn::CurveBounded(_) => false,
                    };
                    contract::domain(dom, max)
                        && uv_within(*uv, d, if near { 1.0 } else { 0.0 })
                        && opt_tol(*tol)
                }
                OpIn::Misc { other, .. } => sized_surface(other).is_some(),
                OpIn::Snap { uv, tol } => uv_within(*uv, d, 0.0) && fin(*tol) && *tol >= 0.0,
                OpIn::ParamDir { uv, vec } => uv_within(*uv, d, 0.0) && vec3(vec),
                OpIn::DirDerivs { uv, dir, h, .. } => {
                    uv_within(*uv, d, 0.0) && fins(dir) && *h <= MAX_DIR_DERIV
                }
                OpIn::Size { dom } => opt_dom(dom.as_ref(), d),
                OpIn::Sing { uv, dir, v, tol, s } => {
                    let (a, b) = if *v { (d[1], d[3]) } else { (d[0], d[2]) };
                    uv_within(*uv, d, 0.0)
                        && vec3(dir)
                        && fin(*tol)
                        && fin(*s)
                        && (a..=b).contains(s)
                }
                OpIn::Seam { prev, curr, dom } => {
                    fins(prev) && fins(curr) && contract::domain(dom, max)
                }
                OpIn::Step { ivl, .. } => {
                    let [lo, hi] = ivl.unwrap_or([0.0, 0.0]);
                    fin(lo) && fin(hi) && lo <= hi
                }
                OpIn::Cache { .. } => true,
                OpIn::BBox {
                    dom,
                    normal,
                    pseudo,
                    polar,
                    ..
                } => {
                    contract::domain_in(dom, d, false, max)
                        && (*normal || *pseudo || *polar)
                        && !(*polar && (i.wrap || bounded))
                }
                OpIn::DomCont {
                    cont,
                    uv,
                    vec,
                    history,
                } => {
                    let reach = if *history == 0 { 0.0 } else { 1.0 };
                    *cont <= MAX_CONTINUITY
                        && fins(vec)
                        && *history <= MAX_DOM_CONT_HISTORY
                        && uv_within(*uv, d, reach)
                }
                OpIn::Sil {
                    dom,
                    eye,
                    perspective,
                    tol,
                    ang,
                    translate,
                } => {
                    !i.wrap
                        && !bounded
                        && contract::domain_in(dom, d, true, max)
                        && vec3(eye)
                        && (*perspective || eye.iter().any(|&x| x != 0.0))
                        && fin(tol.unwrap_or(0.0))
                        && tol.is_none_or(|t| t >= MIN_SIL_TOL * size)
                        && fin(ang.unwrap_or(0.0))
                        && ang.is_none_or(|a| (MIN_SIL_ANG..=std::f64::consts::PI).contains(&a))
                        && vec3(&translate.unwrap_or([0.0; 3]))
                }
            }
        }
    }
}

// ---- generated cases ----------------------------------------------------------------

/// A point of `d`: a corner, a point on a side, or inside.
fn gen_uv(rng: &mut Rng, d: [f64; 4]) -> [f64; 2] {
    let pick = |rng: &mut Rng, a: f64, b: f64| -> f64 {
        match rng.below(6) {
            0 => a,
            1 => b,
            _ => a + (b - a) * rng.unit(),
        }
    };
    [pick(rng, d[0], d[2]), pick(rng, d[1], d[3])]
}

/// A point in `d` or, half the time, up to 20 % of the side outside it.
fn gen_uv_near(rng: &mut Rng, d: [f64; 4]) -> [f64; 2] {
    let [u, v] = gen_uv(rng, d);
    if rng.chance(0.5) {
        return [u, v];
    }
    let off = |rng: &mut Rng, lo: f64, hi: f64| -> f64 {
        let w = (hi - lo) * det::powf(10f64, rng.uniform(-6.0, -0.7));
        if rng.chance(0.5) {
            lo - w
        } else {
            hi + w
        }
    };
    match rng.below(3) {
        0 => [off(rng, d[0], d[2]), v],
        1 => [u, off(rng, d[1], d[3])],
        _ => [off(rng, d[0], d[2]), off(rng, d[1], d[3])],
    }
}

fn gen_opt_dom(rng: &mut Rng, d: [f64; 4]) -> Option<[f64; 4]> {
    rng.chance(0.6).then(|| gen_sub_dom(rng, d))
}

/// A tolerance relative to the surface size: zero, tiny, moderate or large.
fn gen_tol(rng: &mut Rng, size: f64) -> f64 {
    match rng.below(5) {
        0 => 1e-12,
        1 => size * 1e-7,
        2 => size * rng.uniform(1e-6, 1e-3),
        3 => size * rng.uniform(1e-3, 0.3),
        _ => 1e-5,
    }
}

/// A 2D curve through the domain `d` (and a bit beyond it).
fn gen_uv_curve(rng: &mut Rng, d: [f64; 4]) -> CrvIn {
    let p = 1 + rng.below(3) as usize;
    let n = p + rng.below(4) as usize;
    let (w, h) = (d[2] - d[0], d[3] - d[1]);
    let cpts = (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            [
                d[0] + w * (-0.3 + 1.6 * t + rng.uniform(-0.1, 0.1)),
                d[1] + h * rng.uniform(-0.3, 1.3),
                0.0,
                1.0,
            ]
        })
        .collect();
    CrvIn {
        dim: 2,
        cpts,
        p,
        u: gen_knots(rng, p, n),
    }
}

#[allow(clippy::too_many_lines)]
fn gen_case(rng: &mut Rng) -> Result<Inputs, HarnessError> {
    let surf = gen_surf(rng);
    let wrap = rng.chance(0.3);
    let d = surf_domain(&surf)?;
    let size = surf_size(&surf)?;
    // B-splines that clamp outside their domain and planes evaluate anywhere
    let outside_ok = match &surf {
        SurfIn::Bspline(b) => !b.oob,
        SurfIn::Plane(_) => true,
        SurfIn::CurveBounded(_) => false,
    };
    // upstream's base CalculateBoundingBox recurses on a polar box (UB-84)
    let polar_ok = !wrap && !matches!(surf, SurfIn::CurveBounded(_));
    let op = match rng.below(46) {
        0..=5 => OpIn::Eval {
            uv: gen_uv(rng, d),
            ul: rng.chance(0.5),
            vl: rng.chance(0.5),
        },
        6..=7 => OpIn::Periodic {
            dom: if rng.chance(0.5) { d } else { gen_sub_dom(rng, d) },
            v: rng.chance(0.5),
        },
        8..=9 => OpIn::DegenPoint {
            tol: gen_tol(rng, size),
            dom: gen_opt_dom(rng, d),
        },
        10..=11 => OpIn::DegenCurve {
            ang: match rng.below(3) {
                0 => 1e-3,
                1 => rng.uniform(0.01, 5.0),
                _ => rng.uniform(5.0, 60.0),
            },
            dom: gen_opt_dom(rng, d),
            tol: gen_tol(rng, size),
        },
        12..=13 => OpIn::Flat {
            uv: gen_uv(rng, d),
            ang: rng.uniform(0.01, 30.0),
        },
        14..=15 => {
            let dom = if rng.chance(0.5) { d } else { gen_sub_dom(rng, d) };
            OpIn::OnBoundary {
                dom,
                uv: if outside_ok { gen_uv_near(rng, dom) } else { gen_uv(rng, dom) },
                tol: rng.chance(0.6).then(|| gen_tol(rng, size)),
            }
        }
        16..=17 => {
            let dom = if rng.chance(0.5) { d } else { gen_sub_dom(rng, d) };
            OpIn::InDomain {
                dom,
                uv: if outside_ok { gen_uv_near(rng, d) } else { gen_uv(rng, d) },
                tol: rng.chance(0.6).then(|| gen_tol(rng, size)),
            }
        }
        18..=19 => OpIn::Misc {
            other_wrap: rng.chance(0.3),
            other: if rng.chance(0.3) {
                surf.clone()
            } else {
                gen_surf(rng)
            },
        },
        20..=21 => OpIn::Snap {
            uv: gen_uv(rng, d),
            tol: match rng.below(3) {
                0 => 0.0,
                1 => 1e-9,
                _ => rng.uniform(0.0, 0.2) * (d[2] - d[0]).max(d[3] - d[1]),
            },
        },
        22..=23 => OpIn::NSect {
            e: (0..9)
                .map(|k| if k == 0 || rng.chance(0.85) { gvec(rng, 2.0) } else { [0.0; 3] })
                .collect(),
            dir: gvec(rng, 1.0),
        },
        24..=25 => OpIn::ParamDir {
            uv: gen_uv(rng, d),
            vec: gvec(rng, 1.0),
        },
        26..=27 => OpIn::DirDerivs {
            uv: gen_uv(rng, d),
            dir: [rng.uniform(-1.0, 1.0), rng.uniform(-1.0, 1.0)],
            h: rng.below(4) as usize,
            ul: rng.chance(0.5),
            vl: rng.chance(0.5),
        },
        28..=29 => OpIn::Convert {
            dom: gen_sub_dom(rng, d),
        },
        30..=31 => OpIn::Size {
            dom: gen_opt_dom(rng, d),
        },
        32..=33 => {
            let curve = gen_uv_curve(rng, d);
            let (a, b) = (
                curve.u.first().copied().unwrap_or(0.0),
                curve.u.last().copied().unwrap_or(1.0),
            );
            let (lo, hi) = if rng.chance(0.5) {
                (a, b)
            } else {
                let x = a + (b - a) * rng.uniform(0.0, 0.4);
                (x, x + (b - x) * rng.uniform(0.3, 1.0))
            };
            OpIn::FindIvl {
                curve,
                ivl: [lo, hi],
                param: lo + (hi - lo) * rng.unit(),
                dom: if rng.chance(0.5) { d } else { gen_sub_dom(rng, d) },
            }
        }
        34..=35 => {
            let v = rng.chance(0.5);
            let (a, b) = if v { (d[1], d[3]) } else { (d[0], d[2]) };
            OpIn::Sing {
                uv: gen_uv(rng, d),
                dir: gvec(rng, 1.0),
                v,
                tol: gen_tol(rng, size),
                s: a + (b - a) * rng.unit(),
            }
        }
        36..=37 => OpIn::Seam {
            prev: gen_uv(rng, d),
            curr: gen_uv(rng, d),
            dom: if rng.chance(0.5) { d } else { gen_sub_dom(rng, d) },
        },
        38..=39 => {
            let [u, t] = gen_uv(rng, d);
            OpIn::IsoLen { u, t }
        }
        40..=41 => {
            let v = rng.chance(0.5);
            let (a, b) = if v { (d[1], d[3]) } else { (d[0], d[2]) };
            OpIn::Step {
                v,
                ivl: rng.chance(0.5).then(|| {
                    // sometimes just inside a domain end (ContainsValue has no tolerance)
                    let near = |rng: &mut Rng, x: f64| x + (b - a) * det::powf(10f64, rng.uniform(-14.0, -11.0));
                    match rng.below(5) {
                        0 => [near(rng, a), a + (b - a) * rng.uniform(0.2, 0.8)],
                        1 => [a + (b - a) * rng.uniform(0.2, 0.8), b - (near(rng, a) - a)],
                        _ => {
                            let x = a + (b - a) * rng.uniform(-0.2, 0.6);
                            [x, x + (b - a) * rng.uniform(0.0, 0.8)]
                        }
                    }
                }),
            }
        }
        42 => OpIn::Cache {
            trim: rng.chance(0.5),
        },
        43..=44 => {
            let pseudo = rng.chance(0.5);
            let polar = polar_ok && rng.chance(0.6);
            OpIn::BBox {
                dom: if rng.chance(0.5) { d } else { gen_sub_dom(rng, d) },
                normal: (!pseudo && !polar) || rng.chance(0.5),
                pseudo,
                expand: rng.chance(0.5),
                polar,
            }
        }
        _ => OpIn::DomCont {
            cont: rng.below(14) as u8,
            uv: gen_uv(rng, d),
            vec: [rng.uniform(-1.0, 1.0), rng.uniform(-1.0, 1.0)],
            history: 0,
        },
    };
    Ok(Inputs { wrap, surf, op })
}

/// Generated `Sil` cases (their own seed stream, `surface.surface_p1:sil`).
pub const SIL_CASES: usize = 64;

/// A `Sil` case: a B-spline or plane over its domain or a sub-domain; a parallel view
/// (axis-aligned or random) or an eye point near or far from the surface; default, fine,
/// coarse or near-limit tolerances; sometimes translated.
fn gen_sil(rng: &mut Rng) -> Result<Inputs, HarnessError> {
    let surf = gen_surf(rng);
    if matches!(surf, SurfIn::CurveBounded(_)) {
        return Err(harness("sil: a B-spline or a plane"));
    }
    let d = surf_domain(&surf)?;
    let size = surf_size(&surf)?;
    // tiny surfaces split their surface cache past MAX_SUBDIVISION_NODES on the Rust side
    // (an InvalidInput where upstream subdivides on; finding surface.surface_cache_p3)
    if size < 1e-2 {
        return Err(harness("sil: surface too small for the Rust subdivision bound"));
    }
    let dom = if rng.chance(0.5) { d } else { gen_sub_dom(rng, d) };
    let perspective = rng.chance(0.4);
    let eye = if perspective {
        let r = size * if rng.chance(0.7) { rng.uniform(2.0, 10.0) } else { rng.uniform(1.05, 1.5) };
        let v = gvec(rng, 1.0);
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-3);
        [v[0] / n * r, v[1] / n * r, v[2] / n * r]
    } else {
        match rng.below(6) {
            0 => [1.0, 0.0, 0.0],
            1 => [0.0, 1.0, 0.0],
            2 => [0.0, 0.0, 1.0],
            3 => [1.0, 0.0, 1e-7],
            _ => gvec(rng, 1.0),
        }
    };
    let tol = match rng.below(5) {
        0 => None,
        1 => Some(size * 2e-6),
        2 => Some(size * rng.uniform(1e-4, 1e-2)),
        3 => Some(size * rng.uniform(0.05, 0.5)),
        _ => Some(1e-3),
    };
    let ang = match rng.below(5) {
        0 => None,
        1 => Some(20f64.to_radians()),
        2 => Some(rng.uniform(1e-3, 0.1)),
        3 => Some(core::f64::consts::PI),
        _ => Some(rng.uniform(0.1, 1.0)),
    };
    let translate = rng.chance(0.3).then(|| gvec(rng, size * 10.0));
    Ok(Inputs {
        wrap: false,
        surf,
        op: OpIn::Sil {
            dom,
            eye,
            perspective,
            tol,
            ang,
            translate,
        },
    })
}

/// Generated `DomCont` cases with a cache history (their own seed stream,
/// `surface.surface_p1:domhist`).
pub const DOM_HIST_CASES: usize = 96;

/// A `DomCont` case after a cache history (`1` to `3`, see [`OpIn::DomCont`]): half the
/// points in the domain, half off it (up to 90 % of a side out in u, v or both), where
/// the end-knot discontinuities clamp the domain only when the cache's continuity
/// arrays are filled.
fn gen_dom_hist(rng: &mut Rng) -> Result<Inputs, HarnessError> {
    let surf = gen_surf(rng);
    // tiny surfaces split their surface cache past MAX_SUBDIVISION_NODES on the Rust side
    // (an InvalidInput where upstream subdivides on; finding surface.surface_cache_p3)
    if surf_size(&surf)? < 1e-2 {
        return Err(harness("domhist: surface too small for the Rust subdivision bound"));
    }
    let wrap = rng.chance(0.1);
    let d = surf_domain(&surf)?;
    let [u, v] = gen_uv(rng, d);
    let out = |rng: &mut Rng, lo: f64, hi: f64| -> f64 {
        let w = (hi - lo) * rng.uniform(1e-3, 0.9);
        if rng.chance(0.5) {
            lo - w
        } else {
            hi + w
        }
    };
    let uv = match rng.below(6) {
        0..=2 => [u, v],
        3 => [out(rng, d[0], d[2]), v],
        4 => [u, out(rng, d[1], d[3])],
        _ => [out(rng, d[0], d[2]), out(rng, d[1], d[3])],
    };
    let component = |rng: &mut Rng| {
        if rng.chance(0.15) {
            0.0
        } else {
            rng.uniform(-1.0, 1.0)
        }
    };
    let vec = [component(rng), component(rng)];
    Ok(Inputs {
        wrap,
        surf,
        op: OpIn::DomCont {
            cont: rng.below(14) as u8,
            uv,
            vec,
            history: 1 + rng.below(3) as u8,
        },
    })
}

fn generate_dom_hist(rng: &mut Rng) -> Option<Value> {
    (0..64)
        .find_map(|_| gen_dom_hist(rng).ok().filter(keeps_contract))
        .and_then(|i| serde_json::to_value(i).ok())
}

fn generate_sil(rng: &mut Rng) -> Option<Value> {
    (0..64)
        .find_map(|_| gen_sil(rng).ok().filter(keeps_contract))
        .and_then(|i| serde_json::to_value(i).ok())
}

impl UnitDiff for Runner {
    fn id(&self) -> &'static str {
        "surface.surface_p1"
    }

    fn generate(&self, rng: &mut Rng) -> Option<Value> {
        (0..64)
            .find_map(|_| gen_case(rng).ok().filter(keeps_contract))
            .and_then(|i| serde_json::to_value(i).ok())
    }

    fn cases(&self, ctx: &CaseContext) -> Result<Vec<Case>, HarnessError> {
        let main = CaseContext {
            seeds: ctx.seeds.max(MIN_GENERATED),
            ..ctx.clone()
        };
        let mut v = default_cases(self, &main)?;
        // CreateSilhouetteCurves cases: their own seed stream (`<unit>:sil`), so the other
        // ops' generated cases are unchanged; named `silNNNN`.
        let sil = CaseContext {
            seeds: ctx.seeds.max(SIL_CASES),
            ..ctx.clone()
        };
        for mut c in sil.generated_cases("surface.surface_p1:sil", generate_sil) {
            c.name = c.name.replacen("gen", "sil", 1);
            c.unit = self.id().to_string();
            v.push(c);
        }
        // GetDomainWithContinuity after a cache history: their own seed stream
        // (`<unit>:domhist`); named `domhistNNNN`.
        let hist = CaseContext {
            seeds: ctx.seeds.max(DOM_HIST_CASES),
            ..ctx.clone()
        };
        for mut c in hist.generated_cases("surface.surface_p1:domhist", generate_dom_hist) {
            c.name = c.name.replacen("gen", "domhist", 1);
            c.unit = self.id().to_string();
            v.push(c);
        }
        Ok(v)
    }

    fn run_rust(&self, case: &Case) -> Result<Output, HarnessError> {
        rust(&case.parse()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The case's inputs with the surface replaced by the bare basis when it is
    /// curve-bounded, and no history.
    fn fresh_basis(inputs: &Inputs) -> Inputs {
        let mut v = serde_json::to_value(inputs).expect("json");
        let basis = v["surf"]["curve_bounded"].clone();
        if !basis.is_null() {
            v["surf"] = serde_json::json!({ "bspline": basis });
        }
        v["history"] = serde_json::json!(0);
        serde_json::from_value(v).expect("fresh")
    }

    /// How far the case's start point is off the natural domain of its (bare) surface, in
    /// u and v.
    fn off_domain(inputs: &Inputs) -> (f64, f64) {
        let OpIn::DomCont { uv, .. } = &inputs.op else {
            panic!("not a DomCont case");
        };
        let fresh = fresh_basis(inputs);
        let d = wrapped_of(fresh.wrap, &fresh.surf)
            .expect("surface")
            .natural_uv_domain_with_nurb(&Kernel::default())
            .expect("domain");
        let off = |x: f64, lo: f64, hi: f64| (lo - x).max(x - hi).max(0.0);
        (off(uv[0], d.min().x, d.max().x), off(uv[1], d.min().y, d.max().y))
    }

    /// The positive factors the direction is scaled by in the evidence of #20239: the same
    /// direction, so the same request about the same surface.
    const SCALINGS: [f64; 3] = [1e-3, 1.0, 1e3];

    /// `GetDomainWithContinuity` of the case's surface made fresh (the bare basis for a
    /// curve-bounded one; no history, outside a Boolean operation), with the direction
    /// scaled by each of [`SCALINGS`]: each domain as `[u0, u1] x [v0, v1]`, or the error.
    fn scaled_answers(inputs: &Inputs) -> Vec<String> {
        let OpIn::DomCont { cont, uv, vec, .. } = &inputs.op else {
            panic!("not a DomCont case");
        };
        let fresh = fresh_basis(inputs);
        let s = wrapped_of(fresh.wrap, &fresh.surf).expect("surface");
        let c = continuity(*cont).expect("continuity");
        SCALINGS
            .iter()
            .map(|f| {
                let v = Vec2::new(vec[0] * f, vec[1] * f);
                match s.domain_with_continuity(&Kernel::default(), c, p2(*uv), v) {
                    Ok(d) => format!(
                        "[{}, {}] x [{}, {}]",
                        d.min().x,
                        d.max().x,
                        d.min().y,
                        d.max().y
                    ),
                    Err(e) => format!("error: {e}"),
                }
            })
            .collect()
    }

    /// The blessed `GetDomainWithContinuity` cases on a curve-bounded surface answer what
    /// the bare basis answers made fresh (no history, outside a Boolean operation)
    /// (#20054). Each start point is on the natural domain except domhist0052's, which is
    /// off it in u (it gets the span next to it: #20239). Where the history step failed
    /// (`GetTree` of the kind), the record is the marker followed by that answer.
    #[test]
    fn curve_bounded_domhist_rows_answer_as_the_fresh_basis() {
        for (name, on_domain) in [
            ("domhist0017", true),
            ("domhist0052", false),
            ("domhist0070", true),
            ("domhist0074", true),
            ("domhist0075", true),
            ("gen0471", true),
        ] {
            let case = crate::case::regression_case(&Runner, name);
            let inputs: Inputs = case.parse().expect("inputs");
            assert!(
                matches!(inputs.surf, SurfIn::CurveBounded(_)) && !inputs.wrap,
                "{name}: not curve-bounded"
            );
            let (du, dv) = off_domain(&inputs);
            assert_eq!((du, dv) == (0.0, 0.0), on_domain, "{name}: off by ({du}, {dv})");
            let got = rust(&inputs).expect("rust");
            let want = rust(&fresh_basis(&inputs)).expect("fresh");
            if got.values["status"] == [DOM_CONT_HISTORY_FAILED] {
                let mut record = want.values["status"].clone();
                record.extend_from_slice(&want.values["out"]);
                assert_eq!(got.values["out"], record, "{name}");
            } else {
                assert_eq!(got.values, want.values, "{name}");
            }
        }
    }

    /// The `[lo, hi]` span of `knots` in one direction that `GetDomainWithContinuity`
    /// answers for a start parameter `x` off that direction's natural domain, worked
    /// from the knots and their continuities alone (#20239): the knots where the
    /// surface is less continuous than `c` are its breaks, and the end knots bound the
    /// domain whatever `c` is. A start before the first knot gets the span from the
    /// first knot to the next break (the last knot when there is none, as for `c` =
    /// `Discontinuous`, which no knot is less continuous than); one after the last knot
    /// gets the span from the break before it (else the first knot) to the last. `None`
    /// when `x` is on the domain.
    fn end_span(knots: &[f64], conts: &[ContinuityType], c: ContinuityType, x: f64) -> Option<(f64, f64)> {
        let breaks: Vec<f64> = knots
            .iter()
            .zip(conts)
            .filter(|(_, k)| (**k as i32) < (c as i32))
            .map(|(k, _)| *k)
            .collect();
        let (first, last) = (*knots.first()?, *knots.last()?);
        if x < first {
            Some((first, breaks.iter().copied().find(|b| *b > first).unwrap_or(last)))
        } else if x > last {
            Some((breaks.iter().copied().rev().find(|b| *b < last).unwrap_or(first), last))
        } else {
            None
        }
    }

    /// Every `DomCont` case (STEP surfaces included) answers by construction after the
    /// fix of #20239 (`GetDomainWithContinuity` clamps at an end knot from the side of it
    /// the start point is on, not from the direction's component):
    /// - the answer is the same under every positive scaling of the direction (the same
    ///   request about the same surface), and a domain is a box of positive width in both
    ///   directions;
    /// - in a direction where the start point is off the natural domain, the answer is
    ///   the span next to it, [`end_span`], worked from the knots and continuities, and
    ///   does not depend on the direction's sign either;
    /// - no `DomCont` case is known failing.
    ///
    /// Before the fix 30 cases (all off the domain) answered a zero-width box or changed
    /// with the direction's length; every one of them is among the cases checked here.
    #[test]
    fn domcont_answers_are_the_span_next_to_the_start_point() {
        let k = &Kernel::default();
        let tol = solidcore::math::EFF_ZERO_SQRT;
        let dir = crate::case::repo_root().join("crates/goldens/expected");
        let listed = crate::golden::known_failing(&dir, Runner.id()).expect("known failing");
        let cases = Runner
            .cases(&CaseContext {
                root: crate::case::repo_root(),
                seeds: 16,
            })
            .expect("cases");
        let (mut seen, mut off_seen) = (0, 0);
        let mut off_names = std::collections::BTreeSet::new();
        for case in cases {
            let Ok(inputs) = case.parse::<Inputs>() else {
                continue;
            };
            let OpIn::DomCont { uv, cont, vec, .. } = &inputs.op else {
                continue;
            };
            let name = &case.name;
            seen += 1;
            assert!(!listed.contains_key(name), "{name}: listed known failing");
            let answers = scaled_answers(&inputs);
            assert!(answers.iter().all(|a| *a == answers[1]), "{name}: {answers:?}");
            let fresh = fresh_basis(&inputs);
            let s = wrapped_of(fresh.wrap, &fresh.surf).expect("surface");
            let c = continuity(*cont).expect("continuity");
            let ask = |f: f64| {
                s.domain_with_continuity(k, c, p2(*uv), Vec2::new(vec[0] * f, vec[1] * f))
            };
            let Ok(got) = ask(1.0) else {
                continue;
            };
            assert!(
                got.min().x < got.max().x && got.min().y < got.max().y,
                "{name}: {got:?}"
            );
            let (du, dv) = off_domain(&inputs);
            let reversed = ask(-1.0).expect("reversed");
            for (param, off, x, lo, hi, rlo, rhi) in [
                (SurfParamType::U, du, uv[0], got.min().x, got.max().x, reversed.min().x, reversed.max().x),
                (SurfParamType::V, dv, uv[1], got.min().y, got.max().y, reversed.min().y, reversed.max().y),
            ] {
                if off <= tol {
                    continue;
                }
                off_seen += 1;
                off_names.insert(name.clone());
                let (knots, _) = s.knots_with_nurb(k, param, None).expect("knots");
                let (_, conts) = s.calculate_continuities(k, param).expect("continuities");
                let want = end_span(&knots, &conts, c, x).unwrap_or_else(|| {
                    panic!("{name} {param:?}: start {x} off by {off}, knots {knots:?}, conts {conts:?}, got {got:?}")
                });
                assert_eq!((lo, hi), want, "{name} {param:?}: start {x}");
                assert_eq!((rlo, rhi), want, "{name} {param:?}: reversed direction");
            }
        }
        assert!(seen > 0 && off_seen >= 30, "{seen} cases, {off_seen} off the domain");
        // the 30 cases known failing before the fix, each checked off the domain here
        for n in [
            2, 4, 6, 9, 11, 21, 23, 28, 29, 35, 43, 49, 51, 57, 61, 62, 63, 67, 68, 71, 73,
            79, 81, 82, 86, 88, 89, 90, 93, 95,
        ] {
            let name = format!("domhist{n:04}");
            assert!(off_names.contains(&name), "{name}: not checked off the domain");
        }
    }

    /// WR-441 (`crate::bstuv_trim_rows`): the silhouette rows whose UV curves keep their short
    /// end spans. A parallel projection splits each traced curve at its interior points with
    /// a tangent parallel to the view, and trims its UV curve at the same intervals. Each
    /// moved UV curve's end spans are certified on the 3D curve within the trace's
    /// tolerance (`pOptApproxTol3d`): a rounded-interval Hausdorff bound between `C` and
    /// `S(W)`. The moved curves are listed by their control point counts, the ones the row
    /// records.
    #[test]
    fn bstuv_silhouette_kept_spans_lie_on_their_curves() {
        use solidcore::geom::tol::{zone_tol_3d, SmallTopoType};
        let moved: [(&str, &[(usize, usize)]); 2] = [
            ("sil0048", &[(4, 1389)]),
            ("sil_adv_20_torus_f0", &[(2, 96), (3, 96), (5, 108)]),
        ];
        for (name, curves) in moved {
            let case = crate::case::regression_case(&Runner, name);
            let i: Inputs = case.parse().expect("inputs");
            let OpIn::Sil { dom, eye, perspective, tol, ang, translate } = &i.op else {
                panic!("{name}: not a silhouette case")
            };
            let k = Kernel::default();
            let mut s = surface_in(&i.surf).unwrap();
            if let Some(t) = translate {
                let mut ax = Axis2Placement::default();
                ax.translate(v3(*t));
                s.transform(&k, &ax, None).unwrap();
            }
            let (c3, cuv) = s
                .create_silhouette_curves(&k, &dom_of(*dom), v3(*eye), *perspective, *tol, *ang)
                .unwrap();
            let tol = tol.expect("a trace tolerance");
            for &(j, n) in curves {
                let cleanup = tol.max(zone_tol_3d(&k, SmallTopoType::NormalSize));
                let ends = crate::bstuv_trim_rows::trim_end_spans(&k, &s, &c3[j], &cuv[j], cleanup);
                eprintln!("BSTUV {name} curve {j}: {ends:?} (tolerance {tol:e})");
                assert_eq!(ends.n, n, "{name} curve {j}: the row's UV curve");
                for b in ends.bound.into_iter().chain(ends.degen.iter().map(|d| d.1)) {
                    assert!(b <= tol, "{name} curve {j}: an end span {b:e} off its curve");
                }
            }
        }
    }

    /// The join of `find_uv_curve_ivl_in_domain` takes a neighbouring piece only where it lies
    /// inside the domain within the kernel's UV point tolerance, `EFF_ZERO_SQRT * (1 + |uv|)`,
    /// the one its offset caller accepts the same curve with (#33275). The curve runs (5, 5),
    /// (10, 5), (10 + d, 9) over [0, 2], with the split at the vertex x = 10 (t = 1) and the
    /// point asked for at t = 0.5: the neighbour [1, 2] ends d outside, at |uv| = 10 + d, where
    /// the tolerance is 1e-6 * (11 + d), just over 1.1e-5. For d up to 1e-6 (the domain's
    /// `scaled_zero`, twice it, the 1e-9 that a trim's fitting noise reaches) it is inside, so
    /// the interval is joined to [0, 2]; for d = 1e-4 and d = 1 its end is outside the domain
    /// by more than the tolerance, so the piece stays alone, [0, 1].
    #[test]
    fn find_ivl_joins_a_neighbour_only_inside_the_domain_tolerance() {
        use solidcore::geom::extent2d::Extent2d;
        use solidcore::geom::tol::ScaledZero as _;
        let dom = Extent2d::from_bounds(0.0, 0.0, 10.0, 10.0);
        let sz = dom.scaled_zero();
        let k = Kernel::default();
        for (d, joined) in
            [(0.0, true), (sz, true), (2.0 * sz, true), (1e-9, true), (1e-6, true), (1e-4, false), (1.0, false)]
        {
            let cpts = vec![[5.0, 5.0, 0.0, 1.0], [10.0, 5.0, 0.0, 1.0], [10.0 + d, 9.0, 0.0, 1.0]];
            let c = SmCurve::from(curve_of(&CrvIn { dim: 2, cpts, p: 1, u: vec![0.0, 0.0, 1.0, 2.0, 2.0] }).expect("curve"));
            let got = find_uv_curve_ivl_in_domain::<Handle>(&k, &c, &Extent1d::from_min_max(0.0, 2.0), 0.5, &dom)
                .expect("interval");
            let want = if joined { 2.0 } else { 1.0 };
            assert_eq!((got.min(), got.max()), (0.0, want), "end {d} outside");
        }
    }

    /// A trim that runs along a side of its face's domain keeps its whole length when it
    /// strays outside by fitting noise (#33275). The trim runs along v = 1 of [0, 1]^2 through
    /// (0, 1), (0.25, 1 + d), (0.5, 1), (0.75, 1 - d), (1, 1), over [0, 1], and is extended
    /// to [-10, 11] as the offset extends its trims (G1G2, both ends). Its first half strays
    /// d outside between the touches at t = 0 and t = 0.5, and the point asked for is the
    /// midpoint, t = 0.5. For d = 1.5e-10, a fitted trim's wiggle, the first half lies inside
    /// within the UV tolerance (1e-6 * (1 + |uv|), about 2e-6 here), so the interval is the
    /// whole trim, [0, 1]: the extensions leave through u = 0 and u = 1 and are cut. It was
    /// [0.5, 1], half the edge, and the offset then found a 15 mm gap at its corner. For
    /// d = 1e-4 the first half leaves the domain, and the interval stays [0.5, 1].
    #[test]
    fn find_ivl_keeps_a_trim_along_a_side_that_strays_by_fitting_noise() {
        use solidcore::geom::extent2d::Extent2d;
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let k = Kernel::default();
        for (d, from) in [(1.5e-10, 0.0), (1e-4, 0.5)] {
            let cpts = vec![
                [0.0, 1.0, 0.0, 1.0],
                [0.25, 1.0 + d, 0.0, 1.0],
                [0.5, 1.0, 0.0, 1.0],
                [0.75, 1.0 - d, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
            ];
            let trim = curve_of(&CrvIn { dim: 2, cpts, p: 1, u: vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0] })
                .expect("curve");
            let ext = trim
                .create_extended_curve(-10.0, ContinuityType::G1G2, true)
                .expect("extension")
                .expect("extended curve")
                .create_extended_curve(11.0, ContinuityType::G1G2, true)
                .expect("extension")
                .expect("extended curve");
            let ivl = ext.natural_interval();
            let got = find_uv_curve_ivl_in_domain::<Handle>(&k, &SmCurve::from(ext), &ivl, 0.5, &dom)
                .expect("interval");
            assert!(
                (got.min() - from).abs() < 1e-9 && (got.max() - 1.0).abs() < 1e-9,
                "stray {d}: [{}, {}], want [{from}, 1]",
                got.min(),
                got.max()
            );
        }
    }

    /// A trim that runs along a side of its face's domain a hair outside it keeps its whole
    /// length up to the domain's corners (#36577). It runs along u = 0 of [0, 1]^2 from (0, 0)
    /// to (0, 1) over [0, 1], d outside from v = 0.75 on, or all along, and is extended to
    /// [-10, 11] as the offset extends its trims. Where it is outside it passes the corner d
    /// past the end of the side v = 0 or v = 1 and never meets that side's line: the offset
    /// then found a 15 mm gap at the edge's end. For d = 2e-9, a fitted trim's noise, the
    /// interval is the whole trim, [0, 1], from either end. For d = 1e-3 the trim leaves the
    /// domain, and the interval reaches past its end, as before.
    #[test]
    fn find_ivl_keeps_a_trim_that_passes_the_domains_corner_by_fitting_noise() {
        use solidcore::geom::extent2d::Extent2d;
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let k = Kernel::default();
        for (near, d) in [(0.0, 2e-9), (2e-9, 2e-9), (0.0, 1e-3)] {
            for back in [false, true] {
                let mut cpts =
                    vec![[-near, 0.0, 0.0, 1.0], [-near, 0.25, 0.0, 1.0], [-d, 0.75, 0.0, 1.0], [-d, 1.0, 0.0, 1.0]];
                if back {
                    cpts.reverse();
                }
                let trim =
                    curve_of(&CrvIn { dim: 2, cpts, p: 1, u: vec![0.0, 0.0, 0.25, 0.75, 1.0, 1.0] }).expect("curve");
                let ext = trim
                    .create_extended_curve(-10.0, ContinuityType::G1G2, true)
                    .expect("extension")
                    .expect("extended curve")
                    .create_extended_curve(11.0, ContinuityType::G1G2, true)
                    .expect("extension")
                    .expect("extended curve");
                let ivl = ext.natural_interval();
                let inside = if back { 0.9 } else { 0.1 };
                let got = find_uv_curve_ivl_in_domain::<Handle>(&k, &SmCurve::from(ext), &ivl, inside, &dom)
                    .expect("interval");
                let whole = got.min().abs() < 1e-8 && (got.max() - 1.0).abs() < 1e-8;
                assert_eq!(whole, d < 1e-6, "{near} then {d} outside, back {back}: {got:?}");
            }
        }
    }
}
