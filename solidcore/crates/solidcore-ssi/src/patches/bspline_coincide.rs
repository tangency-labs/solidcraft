//! Certified exact B-spline/B-spline coincidence for `solidcore-ssi` (`patches`).
//!
//! Wraps `solidcore::surface::bspline_coincide` (`X_A W_B - X_B W_A == 0` over an explicit
//! axis-aligned affine map `phi: A -> B`) to emit exact `CurveKind::RegionBoundary` arcs for both
//! full-overlap and partial-overlap (peel-line) coincidences without requiring an analytic `Field`
//! and without thresholding distances.

use std::collections::{HashMap, HashSet};

use solidcore::surface::bspline_coincide::{
    certify_bspline_coincidence_exact, BezCell, CertifiedCoincidence, ExactBoundarySegment,
    ExactSpanCurve, SurfaceNet,
};

use crate::patch::ExactPatchSource;
use crate::patches::coincide::Spacing;
use crate::patches::intersect::{Curve, CurveKind, CurvePoint, Param};
use crate::patches::patch::Patch;
use crate::patches::piece::{sub, Piece, V3};

/// Result of certified exact B-spline/B-spline coincidence on one fully-resolved patch pair `(ia, ib)`.
pub(crate) struct BSplineCoincidence {
    /// Exact topologically-stitched `RegionBoundary` curves oriented counterclockwise in patch `A`'s
    /// `(u, v)` parameters (including peel lines for partial coincidence). Built strictly from
    /// exact grid vertex IDs (never deduplicated or short-circuited by 3D proximity).
    pub curves: Vec<Curve>,
    /// Number of non-collapsed boundary segments stitched into `curves`.
    pub arc_count: usize,
}

/// Checks whether exact B-spline patches `a` (index `ia`) and `b` (index `ib`) share a certified
/// exact coincident region whose entire overlap is fully resolved (`Identical` / `GraphPeelApart`,
/// zero `Unresolved` cells).
///
/// When `require_exact_source` is `true` (the `global_surface_intersect` surface-adapter route),
/// both `exact_a` and `exact_b` MUST be present so `ExactRat` inspects the untouched original
/// homogeneous control nets and clips inside `ExactRat` (zero `c / w` round-trip or float
/// `split_srf`). When `require_exact_source` is `false` (direct `intersect_bodies` calls where
/// `Patch` itself is the canonical Cartesian+weights input), `ExactRat` multiplies `pt * w`
/// exactly with zero floating-point rounding.
///
/// Returns `None` whenever no exact coincident span is proved, ANY overlap cell remains
/// `Unresolved` (leaving the original unmodified patch pair to the general SSI solver with zero
/// rounded-cell handoff), or any boundary/UV consistency check fails.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check(
    a: &Patch,
    ia: usize,
    pa: &[Piece],
    exact_a: Option<&ExactPatchSource>,
    require_exact_source: bool,
    b: &Patch,
    ib: usize,
    pb: &[Piece],
    exact_b: Option<&ExactPatchSource>,
    spacing: &Spacing,
) -> Option<BSplineCoincidence> {
    let dom_a = a.domain()?;
    let dom_b = b.domain()?;
    let build_net = |p: &Patch,
                     pieces: &[Piece],
                     dom: [f64; 4],
                     exact: Option<&ExactPatchSource>|
     -> Option<SurfaceNet> {
        let bez: Vec<BezCell> = pieces.iter().map(piece_to_bez).collect();
        if require_exact_source {
            let src = exact?;
            SurfaceNet::from_exact_homogeneous_restricted(
                src.u_degree,
                src.v_degree,
                src.u_count,
                src.v_count,
                src.u_knots.clone(),
                src.v_knots.clone(),
                src.hom_poles.clone(),
                src.clip_domain,
                dom,
                bez,
            )
        } else {
            SurfaceNet::from_cartesian_patch_and_pieces(
                p.u_degree,
                p.v_degree,
                p.u_count,
                p.v_count,
                p.u_knots.clone(),
                p.v_knots.clone(),
                p.poles.clone(),
                p.weights.clone(),
                dom,
                bez,
            )
        }
    };
    let net_a = build_net(a, pa, dom_a, exact_a)?;
    let net_b = build_net(b, pb, dom_b, exact_b)?;

    let cert = certify_bspline_coincidence_exact(&net_a, &net_b)?;
    // Intercept ONLY when the entire patch pair is rigorously resolved (`fully_resolved`):
    // every overlap cell is proved `Identical` or `GraphPeelApart` and overhangs are disjoint.
    // Whenever any cell remains `Unresolved`, return `None` so the unmodified original patches
    // run through the general SSI solver without any rounded-cell handoff.
    if !cert.fully_resolved() {
        return None;
    }
    // Ensure EVERY exact grid breakpoint on BOTH `A` and its exact `ExactRat` image on `B`
    // remains strictly ordered in `f64` (never collapsing distinct exact spans).
    if !cert.exact_grids_f64_strictly_ordered() {
        return None;
    }
    let segments = cert.exact_boundary_segments_with_closed(a.closed())?;

    // Identify grid vertices connected by exact collapsed edges (proved identically one 3D point
    // in `ExactRat`) so skipping collapsed pole edges preserves exact topological cycle closure
    // without using any 3D proximity heuristic.
    let mut parent: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    let find_root = |map: &mut HashMap<(usize, usize), (usize, usize)>,
                     mut v: (usize, usize)|
     -> (usize, usize) {
        while let Some(&p) = map.get(&v) {
            if p == v {
                break;
            }
            v = p;
        }
        v
    };
    let mut collapsed_roots: HashSet<(usize, usize)> = HashSet::new();
    for seg in &segments {
        if seg.exact_collapsed {
            let r0 = find_root(&mut parent, seg.start_vertex);
            let r1 = find_root(&mut parent, seg.end_vertex);
            if r0 != r1 {
                parent.insert(r1, r0);
            }
            collapsed_roots.insert(r0);
        }
    }
    let collapsed_vertices: HashSet<(usize, usize)> = collapsed_roots
        .into_iter()
        .map(|v| find_root(&mut parent, v))
        .collect();

    let mut sampled: Vec<SampledExactSegment> = Vec::new();
    for seg in &segments {
        // Skip a boundary segment ONLY when exact `ExactRat` arithmetic proved every homogeneous
        // control point on that boundary segment represents the exact same point in R^3.
        if seg.exact_collapsed {
            continue;
        }
        // Never silently drop a non-collapsed boundary segment: refuse interception if sampling
        // or independent exact `ExactRat` 3D/UV verification fails.
        let (points, chord_certs) = sample_exact_segment(seg, &cert, ia, ib, spacing)?;
        let v_start = find_root(&mut parent, seg.start_vertex);
        let v_end = find_root(&mut parent, seg.end_vertex);
        sampled.push(SampledExactSegment {
            start_vertex: v_start,
            end_vertex: v_end,
            grid_dir: seg.grid_dir,
            points,
            chord_certs,
        });
    }

    // Detect which axes actually had periodic seams identified by `exact_verify.rs`
    // (`norm_vtx` maps `iu = mu -> 0` or `iv = nv -> 0` ONLY after proving exact `ExactRat`
    // one-sided edge agreement across the seam).
    let mut periodic_a = [false, false];
    for seg in &segments {
        if let (Some(&ka0), Some(&ka1)) = (seg.knots_a.first(), seg.knots_a.last()) {
            if (seg.start_vertex.0 == 0 && ka0.0 == dom_a[1])
                || (seg.end_vertex.0 == 0 && ka1.0 == dom_a[1])
            {
                periodic_a[0] = true;
            }
            if (seg.start_vertex.1 == 0 && ka0.1 == dom_a[3])
                || (seg.end_vertex.1 == 0 && ka1.1 == dom_a[3])
            {
                periodic_a[1] = true;
            }
        }
    }
    let periodic_b = if cert.map.swap_uv {
        [periodic_a[1], periodic_a[0]]
    } else {
        periodic_a
    };

    let arc_count = sampled.len();
    let curves = stitch_exact_segments(
        &sampled,
        &collapsed_vertices,
        dom_a,
        dom_b,
        periodic_a,
        periodic_b,
        a.closed(),
        b.closed(),
        spacing,
    )?;
    Some(BSplineCoincidence { curves, arc_count })
}

#[derive(Clone, Copy)]
struct ChordCert {
    orig_q0: V3,
    orig_q1: V3,
    sag_bound: f64,
    hull_err: f64,
}

struct SampledExactSegment {
    start_vertex: (usize, usize),
    end_vertex: (usize, usize),
    grid_dir: u8,
    points: Vec<CurvePoint>,
    chord_certs: Vec<ChordCert>,
}

/// Re-certifies one final emitted chord `[p0, p1]` against the owning leaf's certified
/// `(orig_q0, orig_q1, sag_bound, hull_err)` under the triangle inequality:
/// replacing `(orig_q0, orig_q1)` by `(p0, p1)` shifts any convex-combination point on the
/// chord by at most `||p0 - orig_q0|| + ||p1 - orig_q1||`. Refuses (`false`) whenever the
/// actual emitted chord exceeds `spacing.max_step` or the shifted sag exceeds `spacing.max_sag`.
fn recertify_final_chord(p0: V3, p1: V3, cert: &ChordCert, spacing: &Spacing) -> bool {
    let shift = sag_up(norm_up(sub(p0, cert.orig_q0)) + norm_up(sub(p1, cert.orig_q1)));
    let actual_chord = norm_up(sub(p1, p0));
    let sag_ok = sag_up(cert.sag_bound + shift) <= spacing.max_sag;
    let step_ok = sag_up(actual_chord + 2.0 * cert.hull_err) <= spacing.max_step;
    sag_ok && step_ok
}

/// Checks whether two joined segment endpoints `(end_pt, start_pt)` have compatible UV
/// parameters at topological grid vertex `v_join`:
/// - At a proved `ExactRat` collapsed pole vertex (`collapsed_vertices.contains(&v_join)`),
///   the degenerate parameter along the collapsed pole edge may jump freely.
/// - At an ordinary grid join, ALL FOUR UV coordinates (`a.u`, `a.v`, `b.u`, `b.v`) must
///   match bit-for-bit.
/// - At an identified periodic-seam wrap join (`periodic_a` / `periodic_b` proved in
///   `ExactRat`), ONLY the wrapped periodic axis may lift between its exact opposite domain
///   endpoints `{dom_lo, dom_hi}`; all non-wrapped axes must match bit-for-bit.
#[allow(clippy::too_many_arguments)]
fn uv_join_compatible(
    end_pt: &CurvePoint,
    start_pt: &CurvePoint,
    v_join: (usize, usize),
    is_collapsed: bool,
    dom_a: [f64; 4],
    dom_b: [f64; 4],
    periodic_a: [bool; 2],
    periodic_b: [bool; 2],
) -> bool {
    if is_collapsed {
        return true;
    }
    let axis_ok = |x: f64, y: f64, allow_wrap: bool, lo: f64, hi: f64| -> bool {
        x == y || (allow_wrap && ((x == lo && y == hi) || (x == hi && y == lo)))
    };
    let wrap_au = periodic_a[0] && v_join.0 == 0;
    let wrap_av = periodic_a[1] && v_join.1 == 0;
    let wrap_bu = periodic_b[0] && (wrap_au || wrap_av);
    let wrap_bv = periodic_b[1] && (wrap_au || wrap_av);
    axis_ok(end_pt.a.u, start_pt.a.u, wrap_au, dom_a[0], dom_a[1])
        && axis_ok(end_pt.a.v, start_pt.a.v, wrap_av, dom_a[2], dom_a[3])
        && axis_ok(end_pt.b.u, start_pt.b.u, wrap_bu, dom_b[0], dom_b[1])
        && axis_ok(end_pt.b.v, start_pt.b.v, wrap_bv, dom_b[2], dom_b[3])
}

/// Returns `true` when joining `end_pt` to `start_pt` introduces a UV jump that downstream
/// consumers (such as `curves::build -> Domains::of`, which reads `Patch::closed()`) cannot
/// split automatically — specifically any collapsed-pole UV jump or any periodic-seam UV wrap
/// on an axis where `Patch::closed()` is `false` (e.g. non-proportional periodic weights
/// `W = 1` vs `W = 1 + 2v`). Splitting at such joins preserves BOTH exact one-sided UV
/// endpoints as an open `Curve { closed: false }` so no consumer ever fits across a UV jump.
fn join_needs_uv_split(
    end_pt: &CurvePoint,
    start_pt: &CurvePoint,
    is_collapsed: bool,
    a_closed: [bool; 2],
    b_closed: [bool; 2],
) -> bool {
    let jump_au = end_pt.a.u != start_pt.a.u;
    let jump_av = end_pt.a.v != start_pt.a.v;
    let jump_bu = end_pt.b.u != start_pt.b.u;
    let jump_bv = end_pt.b.v != start_pt.b.v;
    if !(jump_au || jump_av || jump_bu || jump_bv) {
        return false;
    }
    if is_collapsed {
        return true;
    }
    (jump_au && !a_closed[0])
        || (jump_av && !a_closed[1])
        || (jump_bu && !b_closed[0])
        || (jump_bv && !b_closed[1])
}

/// Stitches certified exact `RegionBoundary` segments strictly by exact topological grid
/// vertex identity `(start_vertex, end_vertex)` and a precomputed half-edge successor
/// permutation, validating that every resulting cycle or chain is **graph-simple in the exact
/// parameter-grid topology** (zero repeated grid vertices per walk).
///
/// - Never deduplicates by 3D proximity, never runs `unfolded`, and never closes a loop by
///   3D distance (`ctx.link`) — so thin patches whose distinct rims are `< ctx.link` apart
///   (e.g. `2^-25` or `2^-42`) keep every rim intact.
/// - Precomputes the canonical half-edge successor permutation `next[i]`: at 4-valent
///   uncollapsed pinch vertices (`in_deg == 2 && out_deg == 2`), pairs incoming `grid_dir`
///   with the unique outgoing `(grid_dir + 1) % 4` (CCW +90° left turn around the incident
///   coincident sector) and refuses (`None`) any ambiguous or non-bijective valence.
/// - Validates EVERY resulting chain and cycle for parameter-grid vertex simplicity: if any
///   cycle visits the same grid vertex twice before returning to its starting half-edge (e.g.
///   a pinched-annulus 3×3 grid `011 / 101 / 111` where an interior hole kisses the outer rim
///   at `(1, 1)`), refuses (`None`) rather than emitting a self-touching figure-eight walk.
///   Note: this guarantees topological graph simplicity on the parameter grid; 3D
///   self-intersections inside edges of non-embedded immersed surfaces are not excluded by
///   parameter-grid graph simplicity.
/// - Preserves BOTH exact one-sided UV endpoints by splitting into open UV-continuous curves
///   (`closed: false`) at any collapsed-pole UV jump or any `ExactRat`-proved periodic seam
///   that `Patch::closed()` does not flag, so downstream B-spline fitting (`curves::build`)
///   never fits across an unrepresented UV wrap.
#[allow(clippy::too_many_arguments)]
fn stitch_exact_segments(
    segments: &[SampledExactSegment],
    collapsed_vertices: &HashSet<(usize, usize)>,
    dom_a: [f64; 4],
    dom_b: [f64; 4],
    periodic_a: [bool; 2],
    periodic_b: [bool; 2],
    a_closed: [bool; 2],
    b_closed: [bool; 2],
    spacing: &Spacing,
) -> Option<Vec<Curve>> {
    let n = segments.len();
    let mut starts: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    let mut in_deg: HashMap<(usize, usize), usize> = HashMap::new();
    let mut out_deg: HashMap<(usize, usize), usize> = HashMap::new();
    for (idx, seg) in segments.iter().enumerate() {
        starts.entry(seg.start_vertex).or_default().push(idx);
        *out_deg.entry(seg.start_vertex).or_insert(0) += 1;
        *in_deg.entry(seg.end_vertex).or_insert(0) += 1;
    }
    // Validate vertex valences up front: refuse any ambiguous multi-valent vertex.
    for (&v, &od) in &out_deg {
        let id = in_deg.get(&v).copied().unwrap_or(0);
        if od > 2 || id > 2 {
            return None;
        }
        if (od == 2 || id == 2) && (od != id || collapsed_vertices.contains(&v)) {
            return None;
        }
    }
    for (&v, &id) in &in_deg {
        let od = out_deg.get(&v).copied().unwrap_or(0);
        if id > 2 || (id == 2 && (od != 2 || collapsed_vertices.contains(&v))) {
            return None;
        }
    }

    // Precompute the canonical half-edge successor permutation `next[i]` and verify
    // injectivity (every half-edge has at most one predecessor).
    let mut next: Vec<Option<usize>> = vec![None; n];
    let mut has_pred: Vec<bool> = vec![false; n];
    for (idx, seg) in segments.iter().enumerate() {
        let v = seg.end_vertex;
        let od = out_deg.get(&v).copied().unwrap_or(0);
        if od == 0 {
            continue;
        }
        let cands = starts.get(&v)?;
        let succ = if od == 1 {
            *cands.first()?
        } else if od == 2 {
            // Coincident interior sits strictly on the left of every directed segment:
            // turning +90° CCW (`(seg.grid_dir + 1) % 4`) selects the unique outgoing
            // half-edge bounding the same incident coincident sector.
            let want_dir = (seg.grid_dir + 1) % 4;
            let mut matches = cands
                .iter()
                .copied()
                .filter(|&c| segments.get(c).is_some_and(|s| s.grid_dir == want_dir));
            let picked = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            picked
        } else {
            return None;
        };
        if has_pred.get(succ).copied().unwrap_or(true) {
            return None;
        }
        if let Some(slot) = has_pred.get_mut(succ) {
            *slot = true;
        }
        if let Some(slot) = next.get_mut(idx) {
            *slot = Some(succ);
        }
    }

    // Walk open chains first (`!has_pred[i]`), then closed cycles, validating that every
    // emitted walk is simple (never visits any physical grid vertex twice).
    let mut used = vec![false; n];
    let mut curves: Vec<Curve> = Vec::new();
    let walk_from = |first: usize,
                     expect_closed: bool,
                     used: &mut [bool],
                     curves: &mut Vec<Curve>|
     -> Option<()> {
        let first_seg = segments.get(first)?;
        let chain_start = first_seg.start_vertex;
        let mut visited_vertices: HashSet<(usize, usize)> = HashSet::new();
        visited_vertices.insert(chain_start);
        let mut chain: Vec<usize> = Vec::new();
        let mut cur = first;
        let mut closed_cycle = false;
        loop {
            if used.get(cur).copied().unwrap_or(true) {
                return None;
            }
            if let Some(slot) = used.get_mut(cur) {
                *slot = true;
            }
            chain.push(cur);
            let seg = segments.get(cur)?;
            let succ = next.get(cur).copied().flatten();
            if succ == Some(first) {
                if seg.end_vertex != chain_start {
                    return None;
                }
                closed_cycle = true;
                break;
            }
            // Any intermediate vertex (or open-chain endpoint) must be distinct from all
            // vertices already visited on this walk — refuses figure-eight walks that visit
            // a 4-valent pinch vertex twice before closing.
            if !visited_vertices.insert(seg.end_vertex) {
                return None;
            }
            match succ {
                Some(nxt) => cur = nxt,
                None => break,
            }
        }
        if closed_cycle != expect_closed {
            return None;
        }
        // Validate every join in `chain` and check whether any join crosses a UV jump that
        // `Patch::closed()` / `Domains::of` cannot represent (e.g. non-proportional periodic
        // weights or collapsed poles), requiring a split into open UV-continuous curves.
        let k = chain.len();
        if k == 0 {
            return None;
        }
        let mut split_before = vec![false; k];
        let mut any_split = false;
        let check_join = |prev_idx: usize, next_idx: usize| -> Option<bool> {
            let prev_seg = segments.get(prev_idx)?;
            let next_seg = segments.get(next_idx)?;
            let end_pt = prev_seg.points.last()?;
            let start_pt = next_seg.points.first()?;
            let is_collapsed = collapsed_vertices.contains(&next_seg.start_vertex);
            if !uv_join_compatible(
                end_pt,
                start_pt,
                next_seg.start_vertex,
                is_collapsed,
                dom_a,
                dom_b,
                periodic_a,
                periodic_b,
            ) {
                return None;
            }
            Some(join_needs_uv_split(
                end_pt,
                start_pt,
                is_collapsed,
                a_closed,
                b_closed,
            ))
        };
        for j in 1..k {
            let prev_idx = *chain.get(j - 1)?;
            let next_idx = *chain.get(j)?;
            if check_join(prev_idx, next_idx)? {
                if let Some(slot) = split_before.get_mut(j) {
                    *slot = true;
                }
                any_split = true;
            }
        }
        if closed_cycle {
            let last_idx = *chain.last()?;
            let first_idx = *chain.first()?;
            if check_join(last_idx, first_idx)? {
                if let Some(slot) = split_before.first_mut() {
                    *slot = true;
                }
                any_split = true;
            }
        }

        let emit_subchain =
            |sub: &[usize], make_closed: bool, curves: &mut Vec<Curve>| -> Option<()> {
                let mut points: Vec<CurvePoint> = Vec::new();
                let mut chord_certs: Vec<ChordCert> = Vec::new();
                for &idx in sub {
                    let skip = usize::from(!points.is_empty());
                    let seg = segments.get(idx)?;
                    if seg.points.len() != seg.chord_certs.len() + 1 {
                        return None;
                    }
                    if let Some(part) = seg.points.get(skip..) {
                        points.extend_from_slice(part);
                    }
                    chord_certs.extend_from_slice(&seg.chord_certs);
                }
                let closed = make_closed && points.len() > 2;
                if closed {
                    points.pop()?;
                }
                if points.len() > 1 {
                    let expected_chords = if closed {
                        points.len()
                    } else {
                        points.len().saturating_sub(1)
                    };
                    if chord_certs.len() != expected_chords {
                        return None;
                    }
                    for (i, cert_i) in chord_certs.iter().enumerate() {
                        let p0 = points.get(i)?.p;
                        let p1 = points.get((i + 1) % points.len())?.p;
                        if !recertify_final_chord(p0, p1, cert_i, spacing) {
                            return None;
                        }
                    }
                    curves.push(Curve {
                        closed,
                        kind: CurveKind::RegionBoundary,
                        points,
                        exact_certified: true,
                    });
                }
                Some(())
            };

        if any_split {
            if closed_cycle {
                let rot = split_before.iter().position(|&s| s)?;
                chain.rotate_left(rot);
                split_before.rotate_left(rot);
            }
            let mut start = 0usize;
            for j in 1..k {
                if split_before.get(j).copied().unwrap_or(false) {
                    emit_subchain(chain.get(start..j)?, false, curves)?;
                    start = j;
                }
            }
            emit_subchain(chain.get(start..k)?, false, curves)?;
        } else {
            emit_subchain(&chain, closed_cycle, curves)?;
        }
        Some(())
    };

    for i in 0..n {
        if !has_pred.get(i).copied().unwrap_or(true) && !used.get(i).copied().unwrap_or(true) {
            walk_from(i, false, &mut used, &mut curves)?;
        }
    }
    for i in 0..n {
        if !used.get(i).copied().unwrap_or(true) {
            walk_from(i, true, &mut used, &mut curves)?;
        }
    }
    if !used.iter().all(|&u| u) {
        return None;
    }
    Some(curves)
}

fn piece_to_bez(p: &Piece) -> BezCell {
    BezCell {
        u0: p.u0,
        u1: p.u1,
        v0: p.v0,
        v1: p.v1,
        du: p.du,
        dv: p.dv,
        c: p.c.clone(),
        err_xyz: 0.0,
        err_w: 0.0,
    }
}

/// Error-free transformation `a + b = s + e` (`s = fl(a + b)`, `e = exact rounding remainder`).
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let z = s - a;
    (s, (a - (s - z)) + (b - z))
}

/// Scale-safe outward upper bound on `||v||_2` that never underflows to `0.0` for tiny
/// non-zero vectors (e.g. `2^-600`) and never overflows for huge vectors (e.g. `2^600`),
/// without calling `f64::hypot` or platform `libm`.
fn norm_up(v: V3) -> f64 {
    let ax = v[0].abs();
    let ay = v[1].abs();
    let az = v[2].abs();
    let m = ax.max(ay).max(az);
    if !m.is_finite() {
        return f64::INFINITY;
    }
    if m == 0.0 {
        return 0.0;
    }
    let sx = ax / m;
    let sy = ay / m;
    let sz = az / m;
    let raw = m * (sx * sx + sy * sy + sz * sz).sqrt();
    if raw.is_finite() {
        let up = raw * (1.0 + 16.0 * f64::EPSILON);
        if up > raw {
            up
        } else {
            raw + f64::MIN_POSITIVE
        }
    } else {
        f64::INFINITY
    }
}

/// Outward-rounded upper bound for non-negative values in the Bézier sag prover (scale-safe
/// across normal and subnormal magnitudes without inflating tiny tolerances).
fn sag_up(x: f64) -> f64 {
    if !x.is_finite() {
        f64::INFINITY
    } else if x == 0.0 {
        0.0
    } else {
        let up = x + 8.0 * f64::EPSILON * x.abs();
        if up > x {
            up
        } else {
            x + f64::MIN_POSITIVE
        }
    }
}

/// Scale-safe outward upper bound on the Euclidean distance from `p` to the finite segment
/// `[a, b]`. Scales `ab` and `ap` by their `L∞` norms before squaring so `d = 2^-600` never
/// underflows `ab^2` to `0.0` and `d = 2^600` never overflows.
fn dist_point_to_segment_up(p: V3, a: V3, b: V3) -> f64 {
    let ab = sub(b, a);
    let ap = sub(p, a);
    let m_ab = ab[0].abs().max(ab[1].abs()).max(ab[2].abs());
    let d = if m_ab > 0.0 && m_ab.is_finite() {
        let u = [ab[0] / m_ab, ab[1] / m_ab, ab[2] / m_ab];
        let u2 = u[0] * u[0] + u[1] * u[1] + u[2] * u[2];
        if u2 > 0.0 && u2.is_finite() {
            let m_ap = ap[0].abs().max(ap[1].abs()).max(ap[2].abs());
            let t = if m_ap == 0.0 {
                0.0
            } else if !m_ap.is_finite() {
                return f64::INFINITY;
            } else {
                let v = [ap[0] / m_ap, ap[1] / m_ap, ap[2] / m_ap];
                let dot_vu = v[0] * u[0] + v[1] * u[1] + v[2] * u[2];
                ((dot_vu / u2) * (m_ap / m_ab)).clamp(0.0, 1.0)
            };
            let proj = [a[0] + t * ab[0], a[1] + t * ab[1], a[2] + t * ab[2]];
            norm_up(sub(p, proj))
        } else {
            norm_up(ap)
        }
    } else {
        norm_up(ap)
    };
    let scale = norm_up(ap).max(norm_up(sub(p, b))).max(norm_up(ab));
    sag_up(d + 16.0 * f64::EPSILON * scale)
}

type HomCurve = Vec<[f64; 4]>;

/// Midpoint de Casteljau split of a homogeneous 1D Bézier curve `c` into left (`[0, 1/2]`)
/// and right (`[1/2, 1]`) halves.
fn split_hom_curve(c: &[[f64; 4]]) -> Option<(HomCurve, HomCurve)> {
    let n = c.len();
    if n == 0 {
        return None;
    }
    let mut work: Vec<[f64; 4]> = c.to_vec();
    let mut left: Vec<[f64; 4]> = Vec::with_capacity(n);
    let mut right: Vec<[f64; 4]> = vec![[0.0; 4]; n];
    left.push(*work.first()?);
    if let Some(slot) = right.get_mut(n - 1) {
        *slot = *work.last()?;
    }
    for r in 1..n {
        for i in 0..(n - r) {
            let a = *work.get(i)?;
            let b = *work.get(i + 1)?;
            let mid = [
                0.5 * (a[0] + b[0]),
                0.5 * (a[1] + b[1]),
                0.5 * (a[2] + b[2]),
                0.5 * (a[3] + b[3]),
            ];
            if !mid.iter().all(|x| x.is_finite()) {
                return None;
            }
            if let Some(dst) = work.get_mut(i) {
                *dst = mid;
            }
        }
        left.push(*work.first()?);
        if let Some(slot) = right.get_mut(n - 1 - r) {
            *slot = *work.get(n - 1 - r)?;
        }
    }
    Some((left, right))
}

/// One certified leaf sub-interval `[s0, s1]` emitted directly by `certify_bezier_span_nodes`,
/// carrying the exact world endpoints `(q0, q1)` that were proved against `max_sag` and `max_step`
/// (eliminating any re-evaluation rounding discrepancy).
struct CertifiedSpanLeaf {
    s0: f64,
    s1: f64,
    cert: ChordCert,
}

/// Certifies a subdivision `0.0 = s_0 < s_1 < ... < s_m = 1.0` of a pre-normalized,
/// origin-recentered rational Bézier span `span` (`W_i ∈ (0, 1]`, exact `ExactRat` conversion
/// error `span.conv_err`) such that EVERY point on the exact curve over each sub-interval
/// `[s_i, s_{i+1}]` is mathematically proved (by the rational Bézier convex-hull property +
/// exact `conv_err` + exact `two_sum` emission remainders + outward de Casteljau rounding
/// bounds) to lie within `spacing.max_sag` of the **actual emitted chord** `[q_first, q_last]`
/// AND the actual emitted chord has length `<= spacing.max_step`.
///
/// Carries the actual certified leaf endpoints `(q_first, q_last)` directly out of the prover
/// so the sampler emits the exact same `f64` world points that were certified.
/// Refuses (`None`) cleanly whenever weights are non-positive/non-finite, `spacing` is
/// invalid, or the depth/point cap is reached before proving both bounds.
fn certify_bezier_span_leaves(
    span: &ExactSpanCurve,
    deg: usize,
    local_extent: f64,
    spacing: &Spacing,
) -> Option<Vec<CertifiedSpanLeaf>> {
    const MAX_DEPTH: usize = 20;
    const MAX_NODES: usize = 8192;

    if span.rel_curve.len() < 2
        || !span.origin.iter().all(|x| x.is_finite())
        || !(span.conv_err.is_finite() && span.conv_err >= 0.0)
        || !(spacing.max_sag.is_finite()
            && spacing.max_sag > 0.0
            && spacing.max_step.is_finite()
            && spacing.max_step > 0.0)
    {
        return None;
    }
    for h in &span.rel_curve {
        if !(h.iter().all(|x| x.is_finite()) && h[3] > 0.0) {
            return None;
        }
    }
    // Enforce minimum dyadic refinement on curved spans (`deg >= 2`) so closed single-span
    // periodic rims and ULP-narrow bowed spans always resolve interior nodes.
    let min_depth = if deg <= 1 {
        0usize
    } else if deg <= 3 {
        2usize
    } else {
        3usize
    };

    let mut leaves: Vec<CertifiedSpanLeaf> = Vec::new();
    let mut stack: Vec<(Vec<[f64; 4]>, f64, f64, usize)> =
        vec![(span.rel_curve.clone(), 0.0, 1.0, 0)];
    while let Some((cur, s0, s1, depth)) = stack.pop() {
        let mut pts: Vec<V3> = Vec::with_capacity(cur.len());
        let mut w_min_cur = f64::INFINITY;
        for h in &cur {
            if !(h[3] > 0.0 && h[3].is_finite()) {
                return None;
            }
            w_min_cur = w_min_cur.min(h[3]);
            let p = [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
            if !p.iter().all(|x| x.is_finite()) {
                return None;
            }
            pts.push(p);
        }
        let w_cond = 1.0 / w_min_cur;
        if !w_cond.is_finite() {
            return None;
        }
        let p_first = *pts.first()?;
        let p_last = *pts.last()?;
        let mut max_dev = 0.0_f64;
        for &pt in pts.iter().skip(1).take(pts.len().saturating_sub(2)) {
            max_dev = max_dev.max(dist_point_to_segment_up(pt, p_first, p_last));
        }
        // Capture exact `two_sum` rounding remainders when reconstructing the actual emitted
        // world endpoints `origin + p_first` / `origin + p_last` and certify against the
        // actual emitted chord `[q_first, q_last]`.
        let (q0x, e0x) = two_sum(span.origin[0], p_first[0]);
        let (q0y, e0y) = two_sum(span.origin[1], p_first[1]);
        let (q0z, e0z) = two_sum(span.origin[2], p_first[2]);
        let (q1x, e1x) = two_sum(span.origin[0], p_last[0]);
        let (q1y, e1y) = two_sum(span.origin[1], p_last[1]);
        let (q1z, e1z) = two_sum(span.origin[2], p_last[2]);
        let q_first = [q0x, q0y, q0z];
        let q_last = [q1x, q1y, q1z];
        if !(q_first.iter().all(|x| x.is_finite()) && q_last.iter().all(|x| x.is_finite())) {
            return None;
        }
        let emit_err = norm_up([e0x, e0y, e0z]).max(norm_up([e1x, e1y, e1z]));
        let chord_out = norm_up(sub(q_last, q_first));
        let chord_rel = norm_up(sub(p_last, p_first));
        let subdiv_raw = 16.0
            * ((deg.saturating_add(1) * (depth + 1)) as f64)
            * f64::EPSILON
            * local_extent
            * w_cond;
        let subdiv_err = if local_extent > 0.0 && subdiv_raw == 0.0 {
            f64::MIN_POSITIVE
        } else {
            sag_up(subdiv_raw)
        };
        let hull_err = sag_up(sag_up(span.conv_err + subdiv_err) + emit_err);
        let sag_bound = sag_up(max_dev + 2.0 * hull_err);
        let step_bound = sag_up(chord_out.max(chord_rel) + 2.0 * hull_err);
        let certified =
            depth >= min_depth && sag_bound <= spacing.max_sag && step_bound <= spacing.max_step;
        if certified {
            if leaves.len() + 1 >= MAX_NODES {
                return None;
            }
            if let Some(prev) = leaves.last() {
                if prev.cert.orig_q1 != q_first || prev.s1 != s0 {
                    return None;
                }
            }
            leaves.push(CertifiedSpanLeaf {
                s0,
                s1,
                cert: ChordCert {
                    orig_q0: q_first,
                    orig_q1: q_last,
                    sag_bound,
                    hull_err,
                },
            });
        } else {
            if depth >= MAX_DEPTH {
                return None;
            }
            let sm = 0.5 * (s0 + s1);
            if !(sm > s0 && sm < s1) {
                return None;
            }
            let (left, right) = split_hom_curve(&cur)?;
            // Push right first so left sub-intervals pop first (strictly increasing `s`).
            stack.push((right, sm, s1, depth + 1));
            stack.push((left, s0, sm, depth + 1));
        }
    }
    (!leaves.is_empty()).then_some(leaves)
}

/// Samples one exact non-collapsed boundary segment span-by-span in the owning exact span's
/// local coordinates `s ∈ [0, 1]` (`seg.span_curves[k]`), carrying the actual certified leaf
/// endpoints directly out of `certify_bezier_span_leaves`, re-certifying every chord on the
/// final assembled point stream (including span joins where the prior span's endpoint is
/// retained), and validating every emitted `(p_out, ua, va, ub, vb)` independently inside
/// `ExactRat` on the untouched original surfaces `A` and `B`.
fn sample_exact_segment(
    seg: &ExactBoundarySegment,
    cert: &CertifiedCoincidence,
    ia: usize,
    ib: usize,
    spacing: &Spacing,
) -> Option<(Vec<CurvePoint>, Vec<ChordCert>)> {
    let n_spans = seg.span_degrees.len();
    if n_spans == 0
        || seg.knots_a.len() != n_spans + 1
        || seg.knots_b.len() != n_spans + 1
        || seg.span_curves.len() != n_spans
    {
        return None;
    }
    let mut points: Vec<CurvePoint> = Vec::new();
    let mut chord_certs: Vec<ChordCert> = Vec::new();
    for k in 0..n_spans {
        let a0 = *seg.knots_a.get(k)?;
        let a1 = *seg.knots_a.get(k + 1)?;
        let b0 = *seg.knots_b.get(k)?;
        let b1 = *seg.knots_b.get(k + 1)?;
        let deg = *seg.span_degrees.get(k)?;
        let span = seg.span_curves.get(k)?;

        // Compute translation-invariant local bounding extent from the pre-normalized,
        // origin-recentered `ExactSpanCurve` (never world-coordinate magnitude like `2^40`,
        // never underflowing on `d = 2^-600`).
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for h in &span.rel_curve {
            if !(h[3].is_finite() && h[3] > 0.0) {
                return None;
            }
            for ((l_slot, h_slot), &coord) in lo.iter_mut().zip(&mut hi).zip(h.iter().take(3)) {
                let c = coord / h[3];
                if !c.is_finite() {
                    return None;
                }
                *l_slot = l_slot.min(c);
                *h_slot = h_slot.max(c);
            }
        }
        let local_extent = norm_up(sub(hi, lo));
        let leaves = certify_bezier_span_leaves(span, deg, local_extent, spacing)?;
        let sag_cap = 0.1 * spacing.max_sag;
        let local_tol = (1e-11 * local_extent).max(span.conv_err).min(sag_cap);
        let uv_at_local = |s: f64| -> [f64; 4] {
            // Return stored grid knot UVs verbatim at `s = 0` and `s = 1` so affine
            // subtraction `a0 + 1 * (a1 - a0)` can never suffer cancellation (e.g.
            // `-1 + (2^-60 - (-1)) == 0 != 2^-60`), and use monotonic convex interpolation
            // `(1 - s) * a0 + s * a1` on interior nodes. Note: for non-dyadic exact
            // breakpoints (e.g. `1/3`), the stored `f64` knots are nearest-`f64` tolerance
            // witnesses independently verified inside `ExactRat` by `verify_exact_uv_point`.
            if s == 0.0 {
                [a0.0, a0.1, b0.0, b0.1]
            } else if s == 1.0 {
                [a1.0, a1.1, b1.0, b1.1]
            } else {
                let omt = 1.0 - s;
                [
                    omt * a0.0 + s * a1.0,
                    omt * a0.1 + s * a1.1,
                    omt * b0.0 + s * b1.0,
                    omt * b0.1 + s * b1.1,
                ]
            }
        };

        let emit_node = |s: f64, p_out: V3, points: &mut Vec<CurvePoint>| -> Option<()> {
            let [ua, va, ub, vb] = uv_at_local(s);
            if !(ua.is_finite()
                && va.is_finite()
                && ub.is_finite()
                && vb.is_finite()
                && p_out.iter().all(|x| x.is_finite()))
            {
                return None;
            }
            // Validate the ACTUAL emitted stream: every consecutive emitted point
            // (including endpoints) must carry strictly distinct `f64` UVs on BOTH A and B.
            if let Some(prev) = points.last() {
                if (ua == prev.a.u && va == prev.a.v) || (ub == prev.b.u && vb == prev.b.v) {
                    return None;
                }
            }
            // Independently verify inside `ExactRat` on the untouched original control nets
            // of BOTH `A` and `B` that `(ua, va)` and `(ub, vb)` evaluate strictly inside
            // their exact pieces and agree with `p_out` (never relying on rounded float `Piece`s).
            let axis_tol = [
                local_tol.max(16.0 * f64::EPSILON * p_out[0].abs()),
                local_tol.max(16.0 * f64::EPSILON * p_out[1].abs()),
                local_tol.max(16.0 * f64::EPSILON * p_out[2].abs()),
            ];
            let max_l2_err = sag_cap.max(norm_up([
                16.0 * f64::EPSILON * p_out[0].abs(),
                16.0 * f64::EPSILON * p_out[1].abs(),
                16.0 * f64::EPSILON * p_out[2].abs(),
            ]));
            if !cert.verify_exact_uv_point(p_out, ua, va, ub, vb, axis_tol, max_l2_err) {
                return None;
            }
            points.push(CurvePoint {
                p: p_out,
                a: Param {
                    patch: ia,
                    u: ua,
                    v: va,
                },
                b: Param {
                    patch: ib,
                    u: ub,
                    v: vb,
                },
            });
            Some(())
        };

        if points.is_empty() {
            let first_leaf = leaves.first()?;
            emit_node(first_leaf.s0, first_leaf.cert.orig_q0, &mut points)?;
        }
        for leaf in leaves {
            let prev_p = points.last()?.p;
            emit_node(leaf.s1, leaf.cert.orig_q1, &mut points)?;
            // Re-certify the ACTUAL emitted chord `[prev_p, leaf.cert.orig_q1]` right at the
            // span join (where `prev_p` may differ from `leaf.cert.orig_q0` due to differing
            // span recentering origins, e.g. Doot Round 7h `T = 2^50, L = 2^40, j = 1/16`).
            if !recertify_final_chord(prev_p, leaf.cert.orig_q1, &leaf.cert, spacing) {
                return None;
            }
            chord_certs.push(leaf.cert);
        }
    }
    (points.len() > 1 && chord_certs.len() + 1 == points.len()).then_some((points, chord_certs))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Doot Round 7d #1: two identical unit-weight degree-`(2, 1)` patches on clamped
    /// `U = [1, 1 + 2^-52]`, `V = [0, 1]` with `S(s, v) = (s, v, 3s(1 - s))` (midpoint `z = 0.75`).
    /// Calling `sample_exact_segment` and `bspline_coincide::check` DIRECTLY MUST refuse (`None`)
    /// rather than emitting `z = 0` everywhere from collapsed `f64` UV samples.
    #[test]
    fn doot_r7d_narrow_ulp_uv_span_sampler_refuses_not_z_zero() {
        let u0 = 1.0_f64;
        let u1 = 1.0_f64 + f64::EPSILON;
        let patch = Patch {
            u_degree: 2,
            v_degree: 1,
            u_count: 3,
            v_count: 2,
            poles: vec![
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.5, 0.0, 1.5],
                [0.5, 1.0, 1.5],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
            weights: Some(vec![1.0; 6]),
            u_knots: vec![u0, u0, u0, u1, u1, u1],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let spacing = Spacing {
            max_step: 0.1,
            max_sag: 0.01,
        };
        let net = SurfaceNet::from_cartesian_patch_and_pieces(
            patch.u_degree,
            patch.v_degree,
            patch.u_count,
            patch.v_count,
            patch.u_knots.clone(),
            patch.v_knots.clone(),
            patch.poles.clone(),
            patch.weights.clone(),
            patch.domain().unwrap(),
            pieces.iter().map(piece_to_bez).collect(),
        )
        .unwrap();
        let cert = certify_bspline_coincidence_exact(&net, &net).unwrap();
        let seg = ExactBoundarySegment {
            knots_a: vec![(u0, 0.0), (u1, 0.0)],
            knots_b: vec![(u0, 0.0), (u1, 0.0)],
            span_degrees: vec![2],
            span_curves: vec![ExactSpanCurve {
                origin: [0.0, 0.0, 0.0],
                rel_curve: vec![
                    [0.0, 0.0, 0.0, 1.0],
                    [0.5, 0.0, 1.5, 1.0],
                    [1.0, 0.0, 0.0, 1.0],
                ],
                conv_err: 0.0,
            }],
            start_vertex: (0, 0),
            end_vertex: (1, 0),
            grid_dir: 0,
            exact_collapsed: false,
        };
        assert!(
            sample_exact_segment(&seg, &cert, 0, 0, &spacing).is_none(),
            "ULP-wide bowed span `[1, 1 + 2^-52]` must be refused rather than emitting z=0 points"
        );
        assert!(
            check(&patch, 0, &pieces, None, false, &patch, 0, &pieces, None, &spacing).is_none(),
            "bspline_coincide::check must refuse ULP-wide bowed span where UV cannot represent interior"
        );
    }

    /// Doot Round 7e #1: `S(s, v) = (2^40 + s, v, 3s(1 - s))` on `U = [1, 1 + 4·2^-52]`.
    /// Even though the 4 initial nodes `s = 0, 1/3, 2/3, 1` have 4 distinct U values,
    /// adaptive subdivision emits `s = 1/6` and `s = 5/24` which BOTH round to `1 + 2^-52`
    /// while disagreeing in z by ~0.146. `sample_exact_segment` and `check` MUST refuse!
    #[test]
    fn doot_r7e_translated_2_pow_40_adaptive_duplicate_uv_refused() {
        let base = solidcore::math::det::powi(2.0, 40);
        let u0 = 1.0_f64;
        let u1 = 1.0_f64 + 4.0 * f64::EPSILON;
        let patch = Patch {
            u_degree: 2,
            v_degree: 1,
            u_count: 3,
            v_count: 2,
            poles: vec![
                [base, 0.0, 0.0],
                [base, 1.0, 0.0],
                [base + 0.5, 0.0, 1.5],
                [base + 0.5, 1.0, 1.5],
                [base + 1.0, 0.0, 0.0],
                [base + 1.0, 1.0, 0.0],
            ],
            weights: Some(vec![1.0; 6]),
            u_knots: vec![u0, u0, u0, u1, u1, u1],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let spacing = Spacing {
            max_step: 0.1,
            max_sag: 0.01,
        };
        let net = SurfaceNet::from_cartesian_patch_and_pieces(
            patch.u_degree,
            patch.v_degree,
            patch.u_count,
            patch.v_count,
            patch.u_knots.clone(),
            patch.v_knots.clone(),
            patch.poles.clone(),
            patch.weights.clone(),
            patch.domain().unwrap(),
            pieces.iter().map(piece_to_bez).collect(),
        )
        .unwrap();
        let cert = certify_bspline_coincidence_exact(&net, &net).unwrap();
        let seg = ExactBoundarySegment {
            knots_a: vec![(u0, 0.0), (u1, 0.0)],
            knots_b: vec![(u0, 0.0), (u1, 0.0)],
            span_degrees: vec![2],
            span_curves: vec![ExactSpanCurve {
                origin: [base, 0.0, 0.0],
                rel_curve: vec![
                    [0.0, 0.0, 0.0, 1.0],
                    [0.5, 0.0, 1.5, 1.0],
                    [1.0, 0.0, 0.0, 1.0],
                ],
                conv_err: 0.0,
            }],
            start_vertex: (0, 0),
            end_vertex: (1, 0),
            grid_dir: 0,
            exact_collapsed: false,
        };
        assert!(
            sample_exact_segment(&seg, &cert, 0, 0, &spacing).is_none(),
            "adaptive duplicate UVs and 0.146 z-mismatch at 2^40 MUST be refused"
        );
        assert!(
            check(&patch, 0, &pieces, None, false, &patch, 0, &pieces, None, &spacing).is_none(),
            "bspline_coincide::check MUST refuse translated 4-ULP span with adaptive UV collapse"
        );
    }

    /// Doot Round 7f #1: identical unit-weight clamped degree-`(3, 1)` graphs on `[0, 1]^2`
    /// with u-row x controls `[0, 1/4, 1/2, 3/4]`, y = v, and z controls `[0, 64, -1408, 20160]`
    /// (`z(u) = 24576 u (u - 1/16)(u - 1/8)`), `max_step = 100`, `max_sag = 1/8`.
    /// Pointwise midpoint sampling missed the `z(1/32) = 9/4` lobe (`18 × max_sag`) because
    /// `z(0) = z(1/16) = z(1/8) = 0`. Certified Bézier convex-hull sampling MUST resolve the
    /// lobe so EVERY point on `u ∈ [0, 1/8]` lies within `max_sag = 1/8` of the emitted polyline!
    #[test]
    fn doot_r7f_cubic_lobe_certified_bezier_sag_never_misses_peak() {
        let xs = [0.0_f64, 0.25, 0.5, 0.75];
        let zs = [0.0_f64, 64.0, -1408.0, 20160.0];
        let mut poles = Vec::with_capacity(8);
        for (&x, &z) in xs.iter().zip(&zs) {
            poles.push([x, 0.0, z]);
            poles.push([x, 1.0, z]);
        }
        let patch = Patch {
            u_degree: 3,
            v_degree: 1,
            u_count: 4,
            v_count: 2,
            poles,
            weights: Some(vec![1.0; 8]),
            u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let spacing = Spacing {
            max_step: 100.0,
            max_sag: 0.125,
        };
        let net = SurfaceNet::from_cartesian_patch_and_pieces(
            patch.u_degree,
            patch.v_degree,
            patch.u_count,
            patch.v_count,
            patch.u_knots.clone(),
            patch.v_knots.clone(),
            patch.poles.clone(),
            patch.weights.clone(),
            patch.domain().unwrap(),
            pieces.iter().map(piece_to_bez).collect(),
        )
        .unwrap();
        let cert = certify_bspline_coincidence_exact(&net, &net).unwrap();
        let seg = ExactBoundarySegment {
            knots_a: vec![(0.0, 0.0), (1.0, 0.0)],
            knots_b: vec![(0.0, 0.0), (1.0, 0.0)],
            span_degrees: vec![3],
            span_curves: vec![ExactSpanCurve {
                origin: [0.0, 0.0, 0.0],
                rel_curve: vec![
                    [0.0, 0.0, 0.0, 1.0],
                    [0.25, 0.0, 64.0, 1.0],
                    [0.5, 0.0, -1408.0, 1.0],
                    [0.75, 0.0, 20160.0, 1.0],
                ],
                conv_err: 0.0,
            }],
            start_vertex: (0, 0),
            end_vertex: (1, 0),
            grid_dir: 0,
            exact_collapsed: false,
        };
        let (pts, _) = sample_exact_segment(&seg, &cert, 0, 0, &spacing)
            .expect("certified Bézier sampler must resolve cubic lobe within depth cap");
        // Verify the lobe peak at u = 1/32 (x = 3/128, z = 9/4 = 2.25) lies within max_sag = 1/8
        // of the emitted polyline!
        let peak = [3.0 / 128.0, 0.0, 2.25];
        let mut min_dist = f64::INFINITY;
        for w in pts.windows(2) {
            if let [p0, p1] = w {
                min_dist = min_dist.min(dist_point_to_segment_up(peak, p0.p, p1.p));
            }
        }
        assert!(
            min_dist <= spacing.max_sag,
            "emitted polyline missed u=1/32 lobe peak (z=2.25) by {min_dist} > max_sag {}",
            spacing.max_sag
        );
    }

    /// Doot Round 7f #2: 3×3 biquadratic C0 grid (`[0,0,0,1,1,2,2,3,3,3]` on both axes) with
    /// coincident mask (bottom->top) `011 / 101 / 111`: the two coincident sectors at `(1, 1)`
    /// connect around the far side into a pinched annulus whose left-turn boundary walk visits
    /// `(1, 1)` twice. `bspline_coincide::check` MUST validate cycle vertex simplicity and refuse
    /// (`None`) rather than emitting a non-simple figure-eight loop!
    #[test]
    fn doot_r7f_pinched_annulus_non_simple_cycle_refused() {
        let coords = [0.0_f64, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0];
        let mut poles_a = Vec::with_capacity(49);
        let mut poles_b = Vec::with_capacity(49);
        for (iu, &u) in coords.iter().enumerate() {
            for (iv, &v) in coords.iter().enumerate() {
                poles_a.push([u, v, 0.0]);
                let f = if iu <= 2 && iv <= 2 {
                    let fu = [1.0, 0.5, 0.0][iu];
                    let fv = [1.0, 0.5, 0.0][iv];
                    fu * fv
                } else if iu == 3 && iv == 3 {
                    0.25
                } else {
                    0.0
                };
                poles_b.push([u, v, f]);
            }
        }
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 3.0];
        let patch_a = Patch {
            u_degree: 2,
            v_degree: 2,
            u_count: 7,
            v_count: 7,
            poles: poles_a,
            weights: None,
            u_knots: knots.clone(),
            v_knots: knots,
            analytic: None,
        };
        let patch_b = Patch {
            poles: poles_b,
            ..patch_a.clone()
        };
        let pa = patch_a.bezier_pieces(0).unwrap();
        let pb = patch_b.bezier_pieces(0).unwrap();
        let spacing = Spacing {
            max_step: 0.25,
            max_sag: 0.01,
        };
        assert!(
            check(&patch_a, 0, &pa, None, false, &patch_b, 0, &pb, None, &spacing).is_none(),
            "pinched annulus 011/101/111 whose left-turn walk repeats (1,1) MUST be refused"
        );
    }

    /// Doot Round 7g #1: identical Cartesian `Patch` of degree `(1, 1)` on `[0, 1]^2` with poles
    /// `(u / 64, v, 0)` and subnormal weights `w = 2^-1070`, `max_step = 2.0`, `max_sag = 1e-3`.
    /// Normalizing weights and recentering INSIDE `ExactRat` before converting to `f64` — plus
    /// validating emitted UV points independently on the untouched `ExactRat` nets — MUST preserve
    /// the true rim at `x = 1/64` (never underflowing `X = 2^-1076 -> 0`!).
    #[test]
    fn doot_r7g_subnormal_weight_2_pow_neg1070_preserves_true_rim() {
        let w = f64::from_bits(1u64 << 4); // 2^-1070 (subnormal)
        assert_eq!(w, solidcore::math::det::powi(2.0, -1070));
        let patch = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0 / 64.0, 0.0, 0.0],
                [1.0 / 64.0, 1.0, 0.0],
            ],
            weights: Some(vec![w; 4]),
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let spacing = Spacing {
            max_step: 2.0,
            max_sag: 1e-3,
        };
        let res = check(
            &patch, 0, &pieces, None, false, &patch, 1, &pieces, None, &spacing,
        )
        .expect("subnormal weight 2^-1070 exact coincidence must preserve true rim");
        assert_eq!(res.curves.len(), 1);
        assert!(res.curves[0].closed);
        let max_x = res.curves[0]
            .points
            .iter()
            .fold(0.0_f64, |acc, pt| acc.max(pt.p[0]));
        assert!(
            (max_x - 1.0 / 64.0).abs() <= 1e-15,
            "expected true rim x = 1/64 = 0.015625, got max_x = {max_x}"
        );
        for pt in &res.curves[0].points {
            assert!(
                (pt.p[0] - pt.a.u / 64.0).abs() <= 1e-15
                    && (pt.p[1] - pt.a.v).abs() <= 1e-15
                    && pt.p[2].abs() <= 1e-15,
                "emitted point {:?} disagrees with true surface at UV ({}, {})",
                pt.p,
                pt.a.u,
                pt.a.v
            );
        }
    }

    /// Doot Round 7g #2: identical degree-`(1, 1)` patches of side `d = 2^-600` with
    /// `max_step = max_sag = 2^-602`. Scale-safe `norm_up` MUST NOT underflow `d^2 = 2^-1200`
    /// to `0.0`: every emitted chord must be subdivided so `norm_up(p_{i+1} - p_i) <= 2^-602`.
    #[test]
    fn doot_r7g_underflowing_chord_2_pow_neg600_respects_max_step() {
        let d = solidcore::math::det::powi(2.0, -600);
        let max_step = solidcore::math::det::powi(2.0, -602);
        let patch = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![[0.0, 0.0, 0.0], [0.0, d, 0.0], [d, 0.0, 0.0], [d, d, 0.0]],
            weights: Some(vec![1.0; 4]),
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let spacing = Spacing {
            max_step,
            max_sag: max_step,
        };
        let res = check(
            &patch, 0, &pieces, None, false, &patch, 1, &pieces, None, &spacing,
        )
        .expect("2^-600 patch with max_step = 2^-602 must subdivide cleanly");
        assert_eq!(res.curves.len(), 1);
        assert!(res.curves[0].closed);
        let pts = &res.curves[0].points;
        assert!(
            pts.len() >= 16,
            "each of 4 edges of length 4*max_step must subdivide to >= 4 segments, got {} pts",
            pts.len()
        );
        for i in 0..pts.len() {
            let p0 = pts[i].p;
            let p1 = pts[(i + 1) % pts.len()].p;
            let len = norm_up(sub(p1, p0));
            assert!(
                len <= max_step * (1.0 + 32.0 * f64::EPSILON),
                "chord {i} has length {len:e} > max_step {max_step:e}"
            );
        }
    }

    /// Doot Round 7h #1: identical unit-weight degree-`(1, 1)` folded strip on
    /// `U = [0, 0, 1, 2, 2]`, `V = [0, 0, 1, 1]` with u rows `(T, v, 1)`, `(j, v, 0)`,
    /// `(L + j, v, 0)` where `T = 2^50`, `L = 2^40`, `j = 1/16`, `max_sag = 4096`,
    /// `max_step = L + 1/32`. Span 1 recenters at `T` so its final point rounds to `0`
    /// instead of `j`; replacing span 2's first node `j` with `0` would make span 2's chord
    /// `[0, L + j]` have length `L + 1/16 > max_step`. Post-assembly final-stream chord
    /// re-certification MUST either subdivide or refuse (`None`) — never emit a chord exceeding
    /// `max_step`!
    #[test]
    fn doot_r7h_span_join_replaced_endpoint_never_exceeds_max_step() {
        let t = solidcore::math::det::powi(2.0, 50);
        let l = solidcore::math::det::powi(2.0, 40);
        let j = 1.0 / 16.0;
        let max_step = l + 1.0 / 32.0;
        let patch = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 3,
            v_count: 2,
            poles: vec![
                [t, 0.0, 1.0],
                [t, 1.0, 1.0],
                [j, 0.0, 0.0],
                [j, 1.0, 0.0],
                [l + j, 0.0, 0.0],
                [l + j, 1.0, 0.0],
            ],
            weights: Some(vec![1.0; 6]),
            u_knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let spacing = Spacing {
            max_step,
            max_sag: 4096.0,
        };
        if let Some(res) = check(
            &patch, 0, &pieces, None, false, &patch, 1, &pieces, None, &spacing,
        ) {
            for curve in &res.curves {
                let n = curve.points.len();
                let chords = if curve.closed { n } else { n - 1 };
                for i in 0..chords {
                    let p0 = curve.points[i].p;
                    let p1 = curve.points[(i + 1) % n].p;
                    let len = norm_up(sub(p1, p0));
                    assert!(
                        len <= max_step,
                        "emitted chord {i} ({p0:?} -> {p1:?}) has length {len} > max_step {max_step}"
                    );
                }
            }
        }
    }

    /// Doot Round 7i: identical unit-weight bilinear planes with `U = [-1, -1, δ, δ]`,
    /// `V = [0, 0, 1, 1]`, `δ = 2^-60`, and poles `(0, v, 0)` / `(1, v, 0)`,
    /// `max_step = 2, max_sag = 1e-3`. Returning stored UV knots verbatim at `s = 0` and
    /// `s = 1` MUST preserve the exact representable corner UV `(δ, 0)` (never cancelling
    /// `-1 + (δ - (-1))` to `0.0` and distorting the right edge into a diagonal in UV space!).
    #[test]
    fn doot_r7i_exact_uv_endpoint_preserved_at_small_delta() {
        let delta = solidcore::math::det::powi(2.0, -60);
        let patch = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
            weights: Some(vec![1.0; 4]),
            u_knots: vec![-1.0, -1.0, delta, delta],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let spacing = Spacing {
            max_step: 2.0,
            max_sag: 1e-3,
        };
        let res = check(
            &patch, 0, &pieces, None, false, &patch, 1, &pieces, None, &spacing,
        )
        .expect("bilinear rectangle with U = [-1, 2^-60] must certify cleanly");
        assert_eq!(res.curves.len(), 1);
        assert!(res.curves[0].closed);
        let pts = &res.curves[0].points;
        assert!(
            pts.iter()
                .any(|pt| pt.a.u == delta && pt.a.v == 0.0 && pt.b.u == delta && pt.b.v == 0.0),
            "bottom-right corner must carry exact UV (delta, 0.0), got: {:?}",
            pts.iter().map(|pt| (pt.a.u, pt.a.v)).collect::<Vec<_>>()
        );
        assert!(
            pts.iter()
                .any(|pt| pt.a.u == delta && pt.a.v == 1.0 && pt.b.u == delta && pt.b.v == 1.0),
            "top-right corner must carry exact UV (delta, 1.0), got: {:?}",
            pts.iter().map(|pt| (pt.a.u, pt.a.v)).collect::<Vec<_>>()
        );
        for pt in pts {
            let on_u_rim = pt.a.u == -1.0 || pt.a.u == delta;
            let on_v_rim = pt.a.v == 0.0 || pt.a.v == 1.0;
            assert!(
                on_u_rim || on_v_rim,
                "every boundary point must lie on an exact rectangle rim in UV, got ({}, {})",
                pt.a.u,
                pt.a.v
            );
        }
    }
}
