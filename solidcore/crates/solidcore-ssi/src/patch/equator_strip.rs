//! Source-bound equatorial strip for the finite native chart, not the ideal sphere.
//! The guarded terminal fitter consumes only fully certified single-chart cuts.

#[cfg(test)]
use super::patch_with_exact;
use super::{ExactPatchSource, Patch};
use crate::patches::piece::{add_dn, add_up, sub_dn, sub_up, Piece};
use crate::patches::surface3::Surf;
#[cfg(test)]
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::vector3d::Vec3;
#[cfg(test)]
use solidcore::surface::sphere::{Sphere, SphereOptions};
use solidcore::{surface::surface::Surface, Kernel};

type Ivl = (f64, f64);

/// The two source-bound bands meet at the native latitude knot. Each is
/// parameterized locally by [0,1]^2. Keep actual world UV ranges in Piece for
/// subsequent homogeneous plane-rectangle event isolation.
struct StripColumn {
    lower: Piece,
    upper: Piece,
}

fn controls(piece: &Piece) -> Option<Vec<Ivl>> {
    if piece
        .c_err
        .as_ref()
        .is_some_and(|e| e.len() != piece.c.len())
    {
        return None;
    }
    piece
        .c
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let e = match &piece.c_err {
                Some(e) => *e.get(i)?,
                None => piece.hom_err,
            };
            if !(h[2].is_finite()
                && h[3].is_finite()
                && e[2].is_finite()
                && e[2] >= 0.0
                && e[3].is_finite()
                && e[3] >= 0.0
                && sub_dn(h[3], e[3]) > 0.0)
            {
                return None;
            }
            let a = if e[2] == 0.0 {
                (h[2], h[2])
            } else {
                (sub_dn(h[2], e[2]), add_up(h[2], e[2]))
            };
            (a.0.is_finite() && a.1.is_finite()).then_some(a)
        })
        .collect()
}

fn increases(piece: &Piece) -> Option<bool> {
    let controls = controls(piece)?;
    let width = piece.dv.checked_add(1)?;
    if width < 2 || controls.len() != (piece.du + 1).checked_mul(width)? {
        return None;
    }
    // d/dt numerator Bernstein controls are dv*(b[k+1]-b[k]).
    // The degree is positive, so only the directed difference sign is needed.
    Some(controls.chunks_exact(width).all(|column| {
        column.windows(2).all(|p| match p {
            [a, b] => sub_dn(b.0, a.1) > 0.0,
            _ => false,
        })
    }))
}

fn prove(patch: &Patch, source: &ExactPatchSource) -> Option<Vec<StripColumn>> {
    prove_with_cut(patch, source, None)
}

// The expansion gives the exact source Q = X - cut·W as main + error - product tail.
// Restrict this signed scalar itself, not unrelated X and W interval hulls.
fn cut_control(x: f64, w: f64, cut: f64) -> Option<(f64, Ivl)> {
    use solidcore::geom::expansion::{two_product, two_sum};
    if !(x.is_finite() && w.is_finite() && cut.is_finite()) {
        return None;
    }
    let (prod, tail) = if cut == 0.0 {
        (0.0, 0.0)
    } else {
        two_product(cut, w)?
    };
    let (main, error) = two_sum(x, -prod);
    let (lo, hi) = if error == tail {
        (main, main)
    } else {
        (
            add_dn(main, sub_dn(error, tail)),
            add_up(main, sub_up(error, tail)),
        )
    };
    (main.is_finite() && lo.is_finite() && hi.is_finite()).then_some((main, (lo, hi)))
}

fn prove_with_cut(
    patch: &Patch,
    source: &ExactPatchSource,
    cut: Option<f64>,
) -> Option<Vec<StripColumn>> {
    if !matches!(patch.analytic, Some(Surf::Sphere { .. }))
        || source.clip_domain.is_some()
        || patch.domain()? != [0.0, 1.0, 0.0, 1.0]
        || (source.u_degree, source.v_degree) != (2, 2)
        // Canonical sweep has four C0-connected Bézier quarters. This guards
        // interior chart continuity but does not claim periodic endpoint identity.
        || source.u_knots != [0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0]
        // Single interior v knot with C0 continuity (no independent side).
        || source.v_knots != [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]
        || !source
            .hom_poles
            .iter()
            .all(|h| h.iter().all(|x| x.is_finite()) && h[3] > 0.0)
    {
        return None;
    }
    let mut raw = source.hom_poles.clone();
    let mut exact: Vec<_> = raw.iter().map(|h| h.map(|v| (v, v))).collect();
    if let Some(cut) = cut {
        for (h, i) in raw.iter_mut().zip(&mut exact) {
            let (q, bound) = cut_control(h[0], h[3], cut)?;
            h[0] = q;
            i[0] = bound;
        }
    }
    let mut pieces = patch.bezier_pieces_from_hom(0, &raw, &exact).ok()?;
    pieces.sort_by(|a, b| a.u0.total_cmp(&b.u0).then_with(|| a.v0.total_cmp(&b.v0)));
    let mut columns = Vec::new();
    let mut u_end = 0.0;
    for group in pieces.chunks(2) {
        let [south, north] = group else {
            return None;
        };
        if south.u0 != u_end
            || south.u0 != north.u0
            || south.u1 != north.u1
            || !(south.u1 > south.u0)
            || [south.v0, south.v1, north.v0, north.v1] != [0.0, 0.5, 0.5, 1.0]
        {
            return None;
        }
        u_end = south.u1;
        // Since both parent latitude spans are length 1/2, these local dyadic
        // cuts are exact in native v. No rounded gap at the strip boundary.
        let outside_s = south.restrict(0.0, 1.0, 0.0, 0.875);
        let outside_n = north.restrict(0.0, 1.0, 0.125, 1.0);
        if !controls(&outside_s)?.iter().all(|p| p.1 < 0.0)
            || !controls(&outside_n)?.iter().all(|p| p.0 > 0.0)
        {
            return None;
        }
        let lower = south.restrict(0.0, 1.0, 0.875, 1.0);
        let upper = north.restrict(0.0, 1.0, 0.0, 0.125);
        if !increases(&lower)? || !increases(&upper)? {
            return None;
        }
        // The continuous signed numerator has one root per u in this strip,
        // independently of whether the shared v=0.5 control row is zero.
        columns.push(StripColumn { lower, upper });
    }
    (u_end == 1.0).then_some(columns)
}

#[cfg(test)]
fn native_sphere(k: &Kernel, center: Vec3) -> Surface {
    let mut sphere = Sphere::new(
        k,
        center,
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
        1.0,
        SphereOptions::default(),
    )
    .unwrap();
    sphere.make_nurb(k).unwrap();
    Surface::from(sphere)
}

#[test]
fn native_equator_strip_hands_actual_homogeneous_cells_to_event_isolation() {
    let k = Kernel::default();
    let sphere = native_sphere(&k, Vec3::new(0.0, 0.0, 0.0));
    let (p, source) = patch_with_exact(&k, &sphere, &sphere.natural_uv_domain_if_built()).unwrap();
    let columns = prove(
        &p,
        &source.expect("untouched original homogeneous controls"),
    )
    .expect("finite native sphere should admit a certified transverse strip");
    assert!(!columns.is_empty());
    for c in columns {
        assert_eq!(
            [c.lower.v0, c.lower.v1, c.upper.v0, c.upper.v1],
            [0.4375, 0.5, 0.5, 0.5625]
        );
    }
}

#[test]
fn native_equator_strip_refuses_when_the_fixed_strip_does_not_contain_the_root() {
    let k = Kernel::default();
    let sphere = native_sphere(&k, Vec3::new(0.0, 0.0, 0.5));
    let (p, source) = patch_with_exact(&k, &sphere, &sphere.natural_uv_domain_if_built()).unwrap();
    assert!(prove(&p, &source.unwrap()).is_none());
}

#[test]
fn native_equator_strip_refuses_trimmed_source() {
    let k = Kernel::default();
    let sphere = native_sphere(&k, Vec3::new(0.0, 0.0, 0.0));
    let (p, source) =
        patch_with_exact(&k, &sphere, &Extent2d::from_bounds(0.125, 0.0, 1.0, 1.0)).unwrap();
    assert!(prove(&p, &source.unwrap()).is_none());
}

/// A finite cardinal plane rectangle whose source maps (u,v) exactly to (u,v,0).
/// Its limits are the source's *effective* clip, after the public A3 adapter
/// decides whether endpoint snapping is appropriate.
fn rectangle(patch: &Patch, source: &ExactPatchSource) -> Option<[f64; 4]> {
    if !matches!(patch.analytic, Some(Surf::Plane { .. }))
        || (
            source.u_degree,
            source.v_degree,
            source.u_count,
            source.v_count,
        ) != (1, 1, 2, 2)
    {
        return None;
    }
    let ([u0a, u0, u1, u1b], [v0a, v0, v1, v1b]) =
        (source.u_knots.as_slice(), source.v_knots.as_slice())
    else {
        return None;
    };
    if ![u0, u1, v0, v1].iter().all(|x| x.is_finite())
        || !(u0a == u0 && u1 == u1b && u0 < u1 && v0a == v0 && v1 == v1b && v0 < v1)
        || source.hom_poles.as_slice()
            != [
                [*u0, *v0, 0.0, 1.0],
                [*u0, *v1, 0.0, 1.0],
                [*u1, *v0, 0.0, 1.0],
                [*u1, *v1, 0.0, 1.0],
            ]
    {
        return None;
    }
    let [a, b, c, d] = source.clip_domain.unwrap_or([*u0, *u1, *v0, *v1]);
    if !(*u0 <= a && a < b && b <= *u1 && *v0 <= c && c < d && d <= *v1)
        || patch.domain()? != [a, b, c, d]
    {
        return None;
    }
    Some([a, b, c, d])
}

/// Prove the first and last sweep edge *curves* equal by a common positive
/// projective scale, not by independent per-pole weights. Independent scales
/// would preserve their control positions but can change parameterization.
fn exact_sweep_seam(source: &ExactPatchSource) -> Option<()> {
    use solidcore::geom::expansion::two_product;
    let (m, n) = (source.u_count, source.v_count);
    if m < 2 || n < 2 || source.hom_poles.len() != m.checked_mul(n)? {
        return None;
    }
    let first = source.hom_poles.get(..n)?;
    let last = source.hom_poles.get((m - 1).checked_mul(n)?..)?;
    let (aw, bw) = (first.first()?[3], last.first()?[3]);
    if !(aw > 0.0 && bw > 0.0) {
        return None;
    }
    for (a, b) in first.iter().zip(last) {
        for (&x, &y) in a.iter().zip(b) {
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            if x == y && aw == bw {
                continue;
            }
            // Option-returning error-free products refuse unreliable ranges.
            if two_product(x, bw)? != two_product(y, aw)? {
                return None;
            }
        }
    }
    Some(())
}

#[test]
fn near_ellipse_cuts_use_authoritative_plane_rectangle_and_native_seam_proof() {
    use solidcore::geom::vector2d::Vec2;
    use solidcore::surface::plane::Plane;
    let k = Kernel::default();
    let sphere = native_sphere(&k, Vec3::new(0.0, 0.0, 0.0));
    let (p, source) = patch_with_exact(&k, &sphere, &sphere.natural_uv_domain_if_built()).unwrap();
    let source = source.unwrap();
    assert!(prove(&p, &source).is_some());
    assert!(
        exact_sweep_seam(&source).is_some(),
        "native seam must prove, not snap"
    );

    let mut plane = Plane::new(
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec2::new(1.0, 1.0),
        &Extent2d::from_bounds(-8.0, -8.0, 8.0, 8.0),
    );
    plane.make_nurb().unwrap();
    let plane = Surface::from(plane);
    let lo = 1.0 - 2.0_f64.powi(-50);
    let hi = 1.0 - 2.0_f64.powi(-40);
    for x in [[lo, 2.0], [-2.0, hi]] {
        let (p, source) =
            patch_with_exact(&k, &plane, &Extent2d::from_bounds(x[0], -2.0, x[1], 2.0)).unwrap();
        assert_eq!(
            rectangle(&p, &source.unwrap()),
            Some([x[0], x[1], -2.0, 2.0])
        );
    }

    let mut near_seam = source.clone();
    let i = (near_seam.u_count - 1) * near_seam.v_count + 2;
    let h = near_seam.hom_poles.get_mut(i).unwrap();
    h[1] += 2.0_f64.powi(-48);
    assert!(exact_sweep_seam(&near_seam).is_none());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenBox {
    Empty,
    Inside,
    Outside,
}

fn coordinate_controls(piece: &Piece, axis: usize) -> Option<Vec<Ivl>> {
    if piece
        .c_err
        .as_ref()
        .is_some_and(|e| e.len() != piece.c.len())
    {
        return None;
    }
    piece
        .c
        .iter()
        .enumerate()
        .map(|(i, pole)| {
            let v = *pole.get(axis)?;
            let err = match &piece.c_err {
                Some(e) => *e.get(i)?.get(axis)?,
                None => *piece.hom_err.get(axis)?,
            };
            if !(v.is_finite() && err.is_finite() && err >= 0.0) {
                return None;
            }
            let bound = if err == 0.0 {
                (v, v)
            } else {
                (sub_dn(v, err), add_up(v, err))
            };
            (bound.0.is_finite() && bound.1.is_finite()).then_some(bound)
        })
        .collect()
}

fn merged(a: OpenBox, b: OpenBox) -> Option<OpenBox> {
    match (a, b) {
        (OpenBox::Empty, x) | (x, OpenBox::Empty) => Some(x),
        (a, b) if a == b => Some(a),
        _ => None,
    }
}

/// Prove an event-free open sweep interval is all inside or all outside the
/// rectangle, or decline. Unresolved boxes never become event witnesses.
/// At each step prune by the Bernstein control hull of G=Z; on remaining
/// rectangles evaluate the four homogeneous halfspaces X−cW or Y−cW.
/// Split only local latitude; restrict directly from the parent to avoid
/// carrying accumulative rounding through the recursive subdivision tree.
fn classify_open(column: &StripColumn, u: [f64; 2], rect: [f64; 4]) -> Option<OpenBox> {
    use crate::patches::piece::{mul_dn, mul_up};
    fn visit(
        piece: &Piece,
        u: [f64; 2],
        v: [f64; 2],
        rect: [f64; 4],
        budget: &mut usize,
    ) -> Option<OpenBox> {
        *budget = budget.checked_sub(1)?;
        let box_piece = piece.restrict(u[0], u[1], v[0], v[1]);
        let z = controls(&box_piece)?;
        if z.iter().all(|p| p.0 > 0.0) || z.iter().all(|p| p.1 < 0.0) {
            return Some(OpenBox::Empty);
        }
        let w = coordinate_controls(&box_piece, 3)?;
        if !w.iter().all(|p| p.0 > 0.0) {
            return None;
        }
        let mut inside_all = true;
        for (axis, cut, lower) in [
            (0, rect[0], true),
            (0, rect[1], false),
            (1, rect[2], true),
            (1, rect[3], false),
        ] {
            let x = coordinate_controls(&box_piece, axis)?;
            let mut inside = true;
            let mut outside = true;
            for (&(xl, xh), &(wl, wh)) in x.iter().zip(&w) {
                let (lo, hi) = if cut >= 0.0 { (wl, wh) } else { (wh, wl) };
                let q = (sub_dn(xl, mul_up(cut, hi)), sub_up(xh, mul_dn(cut, lo)));
                if !q.0.is_finite() || !q.1.is_finite() {
                    return None;
                }
                inside &= if lower { q.0 > 0.0 } else { q.1 < 0.0 };
                outside &= if lower { q.1 < 0.0 } else { q.0 > 0.0 };
            }
            if outside {
                return Some(OpenBox::Outside);
            }
            inside_all &= inside;
        }
        if inside_all {
            return Some(OpenBox::Inside);
        }
        let mid = 0.5 * (v[0] + v[1]);
        if !(v[0] < mid && mid < v[1]) {
            return None;
        }
        let a = visit(piece, u, [v[0], mid], rect, budget)?;
        let b = visit(piece, u, [mid, v[1]], rect, budget)?;
        merged(a, b)
    }
    if !(0.0 <= u[0] && u[0] <= u[1] && u[1] <= 1.0) {
        return None;
    }
    let mut budget = 160;
    let lower = visit(&column.lower, u, [0.0, 1.0], rect, &mut budget)?;
    let upper = visit(&column.upper, u, [0.0, 1.0], rect, &mut budget)?;
    // Empty on both sides contradicts the transverse existence proof.
    merged(lower, upper).filter(|result| *result != OpenBox::Empty)
}

#[test]
fn native_equator_proves_the_far_complement_for_both_near_cuts() {
    let k = Kernel::default();
    let sphere = native_sphere(&k, Vec3::new(0.0, 0.0, 0.0));
    let (p, source) = patch_with_exact(&k, &sphere, &sphere.natural_uv_domain_if_built()).unwrap();
    let columns = prove(&p, &source.unwrap()).unwrap();
    let far = columns.get(1).expect("second quarter");
    let lo = 1.0 - 2.0_f64.powi(-50);
    let hi = 1.0 - 2.0_f64.powi(-40);
    assert_eq!(
        classify_open(far, [0.25, 0.75], [lo, 2.0, -2.0, 2.0]),
        Some(OpenBox::Outside)
    );
    assert_eq!(
        classify_open(far, [0.25, 0.75], [-2.0, hi, -2.0, 2.0]),
        Some(OpenBox::Inside)
    );
}

fn interval_mul(a: Ivl, b: Ivl) -> Ivl {
    use crate::patches::piece::{mul_dn, mul_up};
    let pairs = [(a.0, b.0), (a.0, b.1), (a.1, b.0), (a.1, b.1)];
    (
        pairs
            .iter()
            .fold(f64::INFINITY, |v, &(x, y)| v.min(mul_dn(x, y))),
        pairs
            .iter()
            .fold(f64::NEG_INFINITY, |v, &(x, y)| v.max(mul_up(x, y))),
    )
}

fn interval_sub(a: Ivl, b: Ivl) -> Ivl {
    (sub_dn(a.0, b.1), sub_up(a.1, b.0))
}

/// Derivative interval from the homogeneous Bernstein numerator coefficients.
fn deriv_hull(p: &Piece, c: &[Ivl], v: bool) -> Option<Ivl> {
    let deg = if v { p.dv } else { p.du };
    if deg == 0 || c.len() != (p.du + 1).checked_mul(p.dv + 1)? {
        return None;
    }
    let mut bound = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..=p.du {
        for j in 0..=p.dv {
            if (v && j == p.dv) || (!v && i == p.du) {
                continue;
            }
            let index = i * (p.dv + 1) + j;
            let next = if v { index + 1 } else { index + p.dv + 1 };
            let d = interval_mul(
                interval_sub(*c.get(next)?, *c.get(index)?),
                (deg as f64, deg as f64),
            );
            bound.0 = bound.0.min(d.0);
            bound.1 = bound.1.max(d.1);
        }
    }
    (bound.0.is_finite() && bound.1.is_finite() && bound.0 <= bound.1).then_some(bound)
}

/// Sign of derivative along Z=0 for X−cut W. Zero is an empty Z box only.
fn transverse(column: &StripColumn, u: [f64; 2]) -> Option<i8> {
    fn combine(a: i8, b: i8) -> Option<i8> {
        if a == 0 || a == b {
            Some(b)
        } else if b == 0 {
            Some(a)
        } else {
            None
        }
    }
    fn visit(p: &Piece, u: [f64; 2], v: [f64; 2], budget: &mut usize) -> Option<i8> {
        *budget = budget.checked_sub(1)?;
        let b = p.restrict(u[0], u[1], v[0], v[1]);
        let g = controls(&b)?;
        if g.iter().all(|p| p.0 > 0.0) || g.iter().all(|p| p.1 < 0.0) {
            return Some(0);
        }
        let q = coordinate_controls(&b, 0)?;
        let gv = deriv_hull(&b, &g, true)?;
        let det = interval_sub(
            interval_mul(deriv_hull(&b, &q, false)?, gv),
            interval_mul(deriv_hull(&b, &q, true)?, deriv_hull(&b, &g, false)?),
        );
        if gv.0 > 0.0 && det.0.is_finite() && det.1.is_finite() {
            if det.0 > 0.0 {
                return Some(1);
            }
            if det.1 < 0.0 {
                return Some(-1);
            }
        }
        let m = 0.5 * (v[0] + v[1]);
        if !(v[0] < m && m < v[1]) {
            return None;
        }
        combine(
            visit(p, u, [v[0], m], budget)?,
            visit(p, u, [m, v[1]], budget)?,
        )
    }
    let mut budget = 96;
    combine(
        visit(&column.lower, u, [0.0, 1.0], &mut budget)?,
        visit(&column.upper, u, [0.0, 1.0], &mut budget)?,
    )
    .filter(|&x| x != 0)
}

/// Certify all simple events for one active x-edge. The other three rectangle
/// sides must first be certified inactive over the entire transverse strip.
/// Returned intervals are in chart u. On any unresolved cell, discard every
/// accumulated bracket and report precisely that Unknown interval.
fn isolate_x(
    columns: &[StripColumn],
    cut_columns: &[StripColumn],
    rect: [f64; 4],
    lower: bool,
    max_span: f64,
) -> Result<Vec<[f64; 2]>, [f64; 2]> {
    if columns.len() != cut_columns.len() {
        return Err([0.0, 1.0]);
    }
    let inactive = if lower {
        [-4.0, rect[1], rect[2], rect[3]]
    } else {
        [rect[0], 4.0, rect[2], rect[3]]
    };
    // The extra artificial x halfspace is only a conservative gate; requiring
    // strict Inside here proves the other three real halfspaces everywhere.
    let mut out = Vec::new();
    let mut budget = 600usize;
    let q_box = if lower {
        [0.0, 4.0, -4.0, 4.0]
    } else {
        [-4.0, 0.0, -4.0, 4.0]
    };
    // A crossing at a shared knot cannot be counted by two independent
    // cells. Prove one bracket spanning adjacent exact C0 Bezier pieces and
    // reserve both halves from the remainder partition. Only x=0 extends
    // supported scope here.
    let mut starts = vec![0.0; cut_columns.len()];
    let mut ends = vec![1.0; cut_columns.len()];
    if !lower && rect[1] == 0.0 {
        // Dyadic exactly representable in each canonical quarter; half-width
        // is within the requested terminal event bracket span.
        let h = max_span * 0.25;
        for (i, ab) in cut_columns.windows(2).enumerate() {
            let [a, b] = ab else {
                continue;
            };
            if a.lower.u1 != b.lower.u0
                || a.lower.u1 - a.lower.u0 != 0.25
                || b.lower.u1 - b.lower.u0 != 0.25
            {
                return Err([a.lower.u0, b.lower.u1]);
            }
            let left = classify_open(a, [1.0 - h, 1.0 - h], q_box);
            let right = classify_open(b, [h, h], q_box);
            let wanted = match (left, right) {
                (Some(OpenBox::Outside), Some(OpenBox::Inside)) => -1,
                (Some(OpenBox::Inside), Some(OpenBox::Outside)) => 1,
                _ => continue,
            };
            if transverse(a, [1.0 - h, 1.0]) != Some(wanted)
                || transverse(b, [0.0, h]) != Some(wanted)
            {
                continue;
            }
            ends[i] = 1.0 - h;
            starts[i + 1] = h;
            let k = a.lower.u1;
            out.push([k - h * 0.25, k + h * 0.25]);
        }
    }
    for (i, (c, q)) in columns.iter().zip(cut_columns).enumerate() {
        let world = |u| c.lower.u0 + (c.lower.u1 - c.lower.u0) * u;
        if [c.lower.u0, c.lower.u1, c.lower.v0, c.upper.v1]
            != [q.lower.u0, q.lower.u1, q.lower.v0, q.upper.v1]
        {
            return Err([world(0.0), world(1.0)]);
        }
        // Certify that the added slack faces of the artificial Q box cannot
        // themselves generate an event. No asserted bound on Q/W is assumed.
        if classify_open(q, [0.0, 1.0], [-4.0, 4.0, -4.0, 4.0]) != Some(OpenBox::Inside) {
            return Err([world(0.0), world(1.0)]);
        }
        if classify_open(c, [0.0, 1.0], inactive) != Some(OpenBox::Inside) {
            return Err([world(0.0), world(1.0)]);
        }
        let mut stack = vec![([starts[i], ends[i]], 0)];
        while let Some(([a, b], depth)) = stack.pop() {
            budget = budget.checked_sub(1).ok_or([world(a), world(b)])?;
            if classify_open(q, [a, b], q_box).is_some() {
                continue;
            }
            if b - a <= max_span {
                let start = classify_open(q, [a, a], q_box);
                let end = classify_open(q, [b, b], q_box);
                let cross = matches!(
                    (start, end),
                    (Some(OpenBox::Inside), Some(OpenBox::Outside))
                        | (Some(OpenBox::Outside), Some(OpenBox::Inside))
                );
                if cross && transverse(q, [a, b]).is_some() {
                    out.push([world(a), world(b)]);
                    continue;
                }
            }
            let m = 0.5 * (a + b);
            if depth >= 43 || !(a < m && m < b) {
                return Err([world(a), world(b)]);
            }
            stack.push(([m, b], depth + 1));
            stack.push(([a, m], depth + 1));
        }
    }
    out.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if !out.windows(2).all(|w| match w {
        [a, b] => a[1] < b[0],
        _ => false,
    }) {
        return Err([0.0, 1.0]);
    }
    Ok(out)
}

#[test]
fn native_near_cut_certificate_is_exactly_two_events_or_an_explicit_unknown() {
    let k = Kernel::default();
    let s = native_sphere(&k, Vec3::new(0.0, 0.0, 0.0));
    let (p, src) = patch_with_exact(&k, &s, &s.natural_uv_domain_if_built()).unwrap();
    let src = src.unwrap();
    assert!(exact_sweep_seam(&src).is_some());
    let strips = prove(&p, &src).unwrap();
    for (rect, lower) in [
        ([1.0 - 2f64.powi(-50), 2.0, -2.0, 2.0], true),
        ([-2.0, 1.0 - 2f64.powi(-40), -2.0, 2.0], false),
    ] {
        let cut = if lower { rect[0] } else { rect[1] };
        let Some(q) = prove_with_cut(&p, &src, Some(cut)) else {
            eprintln!("native cut {rect:?} Unknown in [0,1]: source Q strip refused");
            continue;
        };
        match isolate_x(&strips, &q, rect, lower, 2f64.powi(-29)) {
            Ok(roots) => {
                assert_eq!(roots.len(), 2);
                assert!(
                    0.0 < roots[0][0]
                        && roots[0][1] < 0.25
                        && 0.75 < roots[1][0]
                        && roots[1][1] < 1.0
                );
                eprintln!("certified native cut {rect:?}: {roots:?}");
            }
            Err([a, b]) => {
                assert!(0.0 <= a && a < b && b <= 1.0);
                eprintln!("native cut {rect:?} Unknown in [{a:.17e},{b:.17e}]");
            }
        }
    }
}

#[test]
fn cut_first_keeps_the_exact_signed_clearance_at_a_unit_seam_pole() {
    for delta in [2.0_f64.powi(-50), 2.0_f64.powi(-40)] {
        let cut = 1.0 - delta;
        assert_eq!(cut_control(1.0, 1.0, cut), Some((delta, (delta, delta))));
        assert_eq!(cut_control(cut, 1.0, cut), Some((0.0, (0.0, 0.0))));
        let (_, signed) = cut_control(1.0, 1.0, 1.0 + delta).unwrap();
        assert!(signed.1 < 0.0);
    }
}

/// Produce sampled output only after all exact near-cut events and their
/// complement certify. The native latitude root is unique by StripColumn;
/// numeric native evaluation is used for fit samples, never for event proof.
fn lift_sample(k: &Kernel, sphere: &Surface, u: f64, tolerance: f64) -> Option<(Vec3, f64)> {
    use solidcore::geom::vector2d::Point2;
    let (mut lo, mut hi) = (0.4375, 0.5625);
    for _ in 0..52 {
        let v = (lo + hi) * 0.5;
        let p = sphere.evaluate_point(k, Point2::new(u, v)).ok()?;
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return None;
        }
        if p.z.abs() <= tolerance.min(2e-14) {
            return Some((p, v));
        }
        if !(lo < v && v < hi) {
            return None;
        }
        if p.z < 0.0 {
            lo = v;
        } else {
            hi = v;
        }
    }
    None
}

fn fitted_spans_exclude_gap(curve: &solidcore::curve::curve::Curve, gate: f64) -> bool {
    use solidcore::curve::curve::CurveKind;
    let CurveKind::BSpline(bs) = curve.kind() else {
        return false;
    };
    let Some(net) = bs.gw_nurb() else {
        return false;
    };
    let (degree, knots, controls) = (net.degree(), net.knots(), net.cpts());
    if net.is_rational()
        || degree == 0
        || controls.len() <= degree
        || knots.len() != controls.len() + degree + 1
    {
        return false;
    }
    let mut spans = 0;
    for i in degree..controls.len() {
        let (Some(&a), Some(&b)) = (knots.get(i), knots.get(i + 1)) else {
            return false;
        };
        if !(a.is_finite() && b.is_finite() && a <= b) {
            return false;
        }
        if a == b {
            continue;
        }
        let Some(active) = controls.get(i - degree..=i) else {
            return false;
        };
        if !active.iter().all(|p| p.x.is_finite() && p.y.is_finite())
            || !(active.iter().all(|p| p.x <= 0.5)
                || active.iter().all(|p| p.y >= gate)
                || active.iter().all(|p| p.y <= -gate))
        {
            return false;
        }
        spans += 1;
    }
    spans > 0
}

/// Directed omitted-tail bounds [XYZ L1, plane UV L1, sphere UV L1].
/// The sweep root graph satisfies v'=-G_u/G_v in each latitude piece.
/// At their exact shared knot use the maximum bound across both sides.
fn terminal_tail_bound(columns: &[StripColumn], [u0, u1]: [f64; 2]) -> Option<[f64; 3]> {
    let mut covered = u0;
    let mut total = [0.0; 3];
    for c in columns {
        let a = u0.max(c.lower.u0);
        let b = u1.min(c.lower.u1);
        if a >= b {
            continue;
        }
        if a != covered {
            return None;
        }
        let bound = terminal_tail_column(c, [a, b])?;
        for (sum, x) in total.iter_mut().zip(bound) {
            *sum = add_up(*sum, x);
        }
        covered = b;
    }
    (u0 < u1 && covered == u1 && total.iter().all(|v| v.is_finite())).then_some(total)
}

fn terminal_tail_column(c: &StripColumn, [u0, u1]: [f64; 2]) -> Option<[f64; 3]> {
    use crate::patches::piece::{div_dn, div_up, mul_up};
    let mut xyz: f64 = 0.0;
    let mut plate_uv: f64 = 0.0;
    let mut sphere_v: f64 = 0.0;
    let abs = |(a, b): Ivl| a.abs().max(b.abs());
    for p in [&c.lower, &c.upper] {
        // Canonical u spans have width 1/4; multiplication is exact and
        // subtraction first rounded outward. The widened box must stay in the cell.
        let width = p.u1 - p.u0;
        if width != 0.25 {
            return None;
        }
        // Stored chart endpoints have exact local coordinates. Generic
        // quotient_bounds rounds a nonzero quotient outward even for 1,
        // which would put the conservative box outside its source cell.
        let a = if u0 == p.u0 {
            0.0
        } else {
            div_dn(sub_dn(u0, p.u0), width)
        };
        let b = if u1 == p.u1 {
            1.0
        } else {
            div_up(sub_up(u1, p.u0), width)
        };
        if !(0.0 <= a && a < b && b <= 1.0) {
            return None;
        }
        let q = p.restrict(a, b, 0.0, 1.0);
        let g = controls(&q)?;
        let gv = deriv_hull(&q, &g, true)?;
        if gv.0 <= 0.0 {
            return None;
        }
        let ratio = div_up(abs(deriv_hull(&q, &g, false)?), gv.0);
        let (ps, pt) = q.deriv_bounds_on(0.0, 1.0, 0.0, 1.0)?;
        let d = std::array::from_fn::<_, 3, _>(|i| add_up(abs(ps[i]), mul_up(abs(pt[i]), ratio)));
        plate_uv = plate_uv.max(add_up(d[0], d[1]));
        xyz = xyz.max(add_up(add_up(d[0], d[1]), d[2]));
        sphere_v = sphere_v.max(mul_up(sub_up(q.v1, q.v0), ratio));
    }
    let answer = [xyz, plate_uv, add_up(sub_up(u1, u0), sphere_v)];
    answer.iter().all(|v| v.is_finite()).then_some(answer)
}

pub(crate) fn terminal_pair(
    k: &Kernel,
    surfaces: [&Surface; 2],
    patches: [&Patch; 2],
    exact: [Option<&ExactPatchSource>; 2],
    requested_tol: Option<f64>,
    requested_turn: Option<f64>,
) -> Option<solidcore::surface::surface::p2::SurfaceIntersection> {
    use crate::patches::{CurvePoint, Param};
    use solidcore::surface::surface::SurfaceKind;
    let s = match (surfaces[0].kind(), surfaces[1].kind()) {
        (SurfaceKind::Sphere(_), SurfaceKind::Plane(_)) => 0,
        (SurfaceKind::Plane(_), SurfaceKind::Sphere(_)) => 1,
        _ => return None,
    };
    let p = 1 - s;
    let plane_source = exact[p]?;
    let sphere_source = exact[s]?;
    let rect = rectangle(patches[p], plane_source)?;
    let lower = if rect[0] > 0.5 && rect[1] > 1.25 {
        true
    } else if (rect[1] > 0.5 || rect[1] == 0.0) && rect[0] < -1.25 {
        false
    } else {
        return None;
    };
    let tol = requested_tol.unwrap_or(1e-8);
    if !(tol.is_finite() && tol >= 1e-13) {
        return None;
    }
    if requested_turn.is_some_and(|turn| !turn.is_finite() || turn < 0.02) {
        return None;
    }
    exact_sweep_seam(sphere_source)?;
    let original = prove(patches[s], sphere_source)?;
    let cut = if lower { rect[0] } else { rect[1] };
    let line = prove_with_cut(patches[s], sphere_source, Some(cut))?;
    let events = isolate_x(&original, &line, rect, lower, 2f64.powi(-37)).ok()?;
    for &event in &events {
        let bounds = terminal_tail_bound(&original, event)?;
        if [bounds[0], bounds[1], bounds[2]]
            .iter()
            .any(|b| *b > tol * 0.25)
        {
            return None;
        }
    }
    let [first, last] = events.as_slice() else {
        return None;
    };
    let layout = if !lower && rect[1] == 0.0 {
        0.0 < first[0]
            && first[0] < 0.25
            && 0.25 < first[1]
            && last[0] < 0.75
            && 0.75 < last[1]
            && last[1] < 1.0
    } else {
        0.0 < first[0] && first[1] < 0.25 && 0.75 < last[0] && last[1] < 1.0
    };
    if !layout {
        return None;
    }
    let q_box = if lower {
        [0.0, 4.0, -4.0, 4.0]
    } else {
        [-4.0, 0.0, -4.0, 4.0]
    };
    let at0 = classify_open(line.first()?, [0.0, 0.0], q_box)?;
    let at1 = classify_open(line.last()?, [1.0, 1.0], q_box)?;
    let seam_state = if lower {
        OpenBox::Inside
    } else {
        OpenBox::Outside
    };
    if at0 != seam_state || at1 != seam_state {
        return None;
    }
    let ranges = if lower {
        vec![[0.0, first[0]], [last[1], 1.0]]
    } else {
        vec![[first[1], last[0]]]
    };
    // Output orientation is nA × nB. Canonical sweep direction is verified
    // from interior native sample determinant, not assumed for every sphere.
    let (at0, _) = lift_sample(k, surfaces[s], 0.0, tol)?;
    let (next, _) = lift_sample(k, surfaces[s], 0.125, tol)?;
    if !(at0.x > 0.0 && next.y > 0.0) {
        return None;
    }
    let mut runs = Vec::new();
    let mut gap_gate = None;
    for [a, b] in ranges {
        let n = 4.max(((b - a) * 512.0).ceil() as u32);
        let mut run = Vec::new();
        for j in 0..=n {
            let u = if j == n {
                b
            } else {
                a + (b - a) * f64::from(j) / f64::from(n)
            };
            let (xyz, v) = lift_sample(k, surfaces[s], u, tol)?;
            let sphere_uv = Param { patch: 0, u, v };
            let plane_uv = Param {
                patch: 0,
                u: xyz.x,
                v: xyz.y,
            };
            let (pa, pb) = if s == 0 {
                (sphere_uv, plane_uv)
            } else {
                (plane_uv, sphere_uv)
            };
            run.push(CurvePoint {
                p: [xyz.x, xyz.y, 0.0],
                a: pa,
                b: pb,
            });
        }
        if !lower {
            let y0 = run.first()?.p[1];
            let y1 = run.last()?.p[1];
            if !(y0 > 0.0 && y1 < 0.0) {
                return None;
            }
            gap_gate = Some(0.5 * y0.min(-y1));
        }
        if s == 0 {
            run.reverse();
        }
        runs.push(run);
    }
    let fitted = crate::curves::build_terminal_open(k, surfaces, patches, &runs, tol * 0.5).ok()?;
    if fitted.curves_3d.len() != runs.len()
        || fitted.deviations.len() != runs.len()
        || fitted.deviations.iter().any(|d| !d.is_finite() || *d > tol)
        || gap_gate.is_some_and(|gate| {
            fitted
                .curves_3d
                .iter()
                .any(|c| !fitted_spans_exclude_gap(c, gate))
        })
    {
        return None;
    }
    Some(fitted)
}

#[test]
fn native_half_circle_has_one_event_at_each_shared_quarter_boundary() {
    let k = Kernel::default();
    let s = native_sphere(&k, Vec3::new(0.0, 0.0, 0.0));
    let (p, src) = patch_with_exact(&k, &s, &s.natural_uv_domain_if_built()).unwrap();
    let src = src.unwrap();
    let origin = prove(&p, &src).unwrap();
    let q = prove_with_cut(&p, &src, Some(0.0)).unwrap();
    let roots = isolate_x(&origin, &q, [-2.0, 0.0, -2.0, 2.0], false, 2f64.powi(-37))
        .expect("both shared quarter-knot events must certify");
    assert_eq!(roots.len(), 2);
    for (bracket, knot) in roots.into_iter().zip([0.25, 0.75]) {
        assert!(bracket[0] < knot && knot < bracket[1]);
        let bounds = terminal_tail_bound(&origin, bracket).unwrap();
        assert!(bounds.iter().all(|&x| x <= 2.5e-11), "{bounds:?}");
    }
}
