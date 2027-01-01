//! Interval enclosures of a NURBS surface's partial derivatives over a box of its
//! parameters: one polynomial piece ([`nurbs_partials_over_piece`]) and a box cut at the
//! knot lines inside it ([`nurbs_partials_over_box`]).
//!
//! Fork: `sm_NurbsPartialsOverPiece` and its helpers in
//! `source/SMLib/src/SmFilletSection.cpp` (tangency-labs/smlib); the box form and the knot
//! cuts are not upstream. Moved, unchanged, from `blend::fillet_section::certificate`, which
//! re-exports them: they are read by the blend's certificate, the offset's reach, the
//! surface intersector's contact identity and the certified line/surface solve
//! ([`crate::surface::surface::certified_line`]), none of which should reach into the blend
//! for a surface's enclosure. They sit beside [`crate::geom::krawczyk`], whose tests they
//! feed.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`nurbs_partials_over_piece`], [`nurbs_partials_over_piece_about`], `partials_over_piece` | `sm_NurbsPartialsOverPiece` (the fork's) |
//! | [`nurbs_partials_over_box`], `knot_cuts`, `below_continuity`, `partials_hull` | (not upstream) |
//!
//! Deviations: none from where they were, but two refusals: an order past `MAX_K` (the
//! highest a `Partials` holds, which the fork never asked for) is refused before any table
//! is sized by it, and a span index outside the net's spans before an offset is taken
//! from it. The errors keep the operation name they had there, so no message
//! changes. Knots and nets are read by checked indices (a knot or a
//! coordinate outside reads NaN, which shows in the result). No recursion.

use crate::blend::fillet_section::certificate::no_part_of_the_box;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::{v_hull, MAX_K, V3, VZ};
use crate::blend::fillet_section::station::{ders_basis_into, knot, span, Nurbs, Partials};
use crate::error::blend::{BlendFailure, SectionProof};
use crate::error::geom::GeomFailure;
use crate::error::{Result, SolidError};

/// The operation the errors name: where these functions were, kept so that no message
/// changes with the move.
const OP: &str = "blend::fillet_section::certificate";

/// `crPw[i]` (NaN outside).
#[inline]
pub fn pw_at(pw: &[f64], i: usize) -> f64 {
    pw.get(i).copied().unwrap_or(f64::NAN)
}

/// `v[i]` of a vector (0 outside).
#[inline]
pub fn at1<T: Copy>(v: &[T], i: usize, zero: T) -> T {
    v.get(i).copied().unwrap_or(zero)
}

/// The point interval 0.
pub const IZ: Ivl = Ivl::new(0.0, 0.0);

/// One piece's `Hm` table at a middle, as a [`MiddleMemo`] holds it.
type MiddleTable = std::rc::Rc<Vec<[Ivl; 4]>>;

/// A memo of the homogeneous point derivatives at a piece's middle (`Hm` of
/// [`partials_over_piece`], before any shift) for one net, keyed by the spans and the
/// middle's bits. They read the net, the spans and the middle alone, so an enclosure that
/// takes them from the memo is the one computed afresh, bit for bit. The certified line
/// pass encloses the same box at its middle point and over the box, and again in its
/// exclusion phase and drop, all at one middle (not upstream).
#[derive(Debug, Default)]
pub(crate) struct MiddleMemo {
    held: core::cell::RefCell<std::collections::HashMap<[u64; 4], MiddleTable>>,
}

impl Clone for MiddleMemo {
    /// A clone starts empty: the memo is a cache, not part of the value.
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// The most middles a [`MiddleMemo`] holds; past it the memo is emptied and starts again
/// (a bicubic piece's table is about 1 KiB).
const MIDDLE_MEMO_CAP: usize = 1 << 11;

/// Exact zero interval check.
#[inline]
fn is_iz(x: Ivl) -> bool {
    x.lo == 0.0 && x.hi == 0.0
}

/// Adds `b` to `a`, avoiding `1e-300` widening when either operand is exact zero.
#[inline]
fn add_nz(a: Ivl, b: Ivl) -> Ivl {
    if is_iz(b) {
        a
    } else if is_iz(a) {
        b
    } else {
        a + b
    }
}

/// Whether span `(ku, kv)` is non-empty and all `(p+1)*(q+1)` control weights on it are
/// identically `1.0` (so `W(u, v) == 1` identically as a polynomial on the piece).
pub(crate) fn is_span_non_rational(cn: &Nurbs, ku: usize, kv: usize) -> bool {
    if ku < cn.p
        || ku >= cn.nu
        || kv < cn.q
        || kv >= cn.nv
        || !(knot(&cn.u, ku as isize) < knot(&cn.u, ku as isize + 1)
            && knot(&cn.v, kv as isize) < knot(&cn.v, kv as isize + 1))
    {
        return false;
    }
    for i in 0..=cn.p {
        let row = (ku + i - cn.p) * cn.nv;
        for j in 0..=cn.q {
            let li = 4 * (row + (kv + j - cn.q));
            if pw_at(&cn.pw, li + 3) != 1.0 {
                return false;
            }
        }
    }
    true
}

/// Separable computation of `Hm[a][b]` (x, y, z, w) at `(um, vm)` into `hm` (length at least
/// `(p + 1) * (q + 1)`), summing over `j` first and then `i`: `O(p^2 q + p q^2)` instead of
/// `O(p^2 q^2)`. When `non_rational` is true, only `(x, y, z)` are computed and `hm[0][3] = 1`.
/// When `about` is given, each control point `(x, y, z, w)` is shifted to
/// `(x − o_x w, y − o_y w, z − o_z w, w)` before summing the basis products, avoiding
/// `O(|P| * eps)` rounding bloat for surfaces far from the origin.
/// Returns `true` when the zero-order basis functions are all finite (valid non-degenerate span).
pub(crate) fn middle_derivatives_into(
    cn: &Nurbs,
    ku: usize,
    kv: usize,
    um: f64,
    vm: f64,
    about: Option<[f64; 3]>,
    non_rational: bool,
    hm: &mut [[Ivl; 4]],
) -> bool {
    const STACK_DEG: usize = 8;
    const MAX_DIM: usize = STACK_DEG + 1;
    let (la, lb) = (cn.p, cn.q);
    let nu_cols = la + 1;
    let nv_cols = lb + 1;
    let dims = if non_rational { 3 } else { 4 };
    let total = nu_cols * nv_cols;
    if let Some(s) = hm.get_mut(..total) {
        s.fill([IZ; 4]);
    } else {
        hm.fill([IZ; 4]);
    }

    let mut nu_stack = [IZ; MAX_DIM * MAX_DIM];
    let mut nv_stack = [IZ; MAX_DIM * MAX_DIM];
    let mut tmp_stack = [[IZ; 4]; MAX_DIM * MAX_DIM];
    let mut nu_heap = Vec::new();
    let mut nv_heap = Vec::new();
    let mut tmp_heap = Vec::new();

    let (nu, nv, tmp): (&mut [Ivl], &mut [Ivl], &mut [[Ivl; 4]]) =
        if la <= STACK_DEG && lb <= STACK_DEG {
            let (Some(nu), Some(nv), Some(tmp)) = (
                nu_stack.get_mut(..nu_cols * nu_cols),
                nv_stack.get_mut(..nv_cols * nv_cols),
                tmp_stack.get_mut(..total),
            ) else {
                return false;
            };
            (nu, nv, tmp)
        } else {
            nu_heap.resize(nu_cols * nu_cols, IZ);
            nv_heap.resize(nv_cols * nv_cols, IZ);
            tmp_heap.resize(total, [IZ; 4]);
            (&mut nu_heap, &mut nv_heap, &mut tmp_heap)
        };

    ders_basis_into(&cn.u, ku, la, Ivl::from(um), la, nu);
    ders_basis_into(&cn.v, kv, lb, Ivl::from(vm), lb, nv);
    let basis_ok = nu
        .get(..nu_cols)
        .is_some_and(|r| r.iter().all(|x| x.is_finite()))
        && nv
            .get(..nv_cols)
            .is_some_and(|r| r.iter().all(|x| x.is_finite()));

    // Pass 1: sum over j for each (i, b): tmp[i][b] = sum_j nv[b, j] * pw[ku + i - p, kv + j - q]
    for i in 0..=la {
        let base_row = (ku + i - la) * cn.nv;
        for b in 0..=lb {
            let mut h = [IZ; 4];
            let nv_row = b * nv_cols;
            for j in 0..=lb {
                let c = nv.get(nv_row + j).copied().unwrap_or(IZ);
                if is_iz(c) {
                    continue;
                }
                // ku >= p and kv >= q (sm_Span)
                let li = 4 * (base_row + (kv + j - lb));
                let w = pw_at(&cn.pw, li + 3);
                for (e, he) in h.iter_mut().enumerate().take(dims) {
                    let v = pw_at(&cn.pw, li + e);
                    let term = match about.and_then(|o| o.get(e).copied()) {
                        Some(oe) if w == 1.0 => c * (Ivl::from(v) - Ivl::from(oe)),
                        Some(oe) => c * (Ivl::from(v) - Ivl::from(oe) * Ivl::from(w)),
                        None => c.mul_f64(v),
                    };
                    *he = add_nz(*he, term);
                }
            }
            if let Some(slot) = tmp.get_mut(i * nv_cols + b) {
                *slot = h;
            }
        }
    }

    // Pass 2: sum over i for each (a, b): hm[a][b] = sum_i nu[a, i] * tmp[i][b]
    for a in 0..=la {
        let nu_row = a * nu_cols;
        for b in 0..=lb {
            let mut h = [IZ; 4];
            for i in 0..=la {
                let c = nu.get(nu_row + i).copied().unwrap_or(IZ);
                if is_iz(c) {
                    continue;
                }
                let tib = tmp.get(i * nv_cols + b).copied().unwrap_or([IZ; 4]);
                for (he, &t) in h.iter_mut().zip(&tib).take(dims) {
                    if !is_iz(t) {
                        *he = add_nz(*he, c * t);
                    }
                }
            }
            if let Some(hab) = hm.get_mut(a * nv_cols + b) {
                *hab = h;
            }
        }
    }
    if non_rational {
        if let Some(h0) = hm.first_mut() {
            h0[3] = Ivl::from(1.0);
        }
    }
    basis_ok
}

/// The table of [`middle_derivatives`] summed one direction at a time
/// ([`middle_derivatives_into`]).
fn middle_derivatives_separable(
    cn: &Nurbs,
    ku: usize,
    kv: usize,
    um: f64,
    vm: f64,
    about: Option<[f64; 3]>,
) -> Vec<[Ivl; 4]> {
    let mut hm = vec![[IZ; 4]; (cn.p + 1) * (cn.q + 1)];
    if !middle_derivatives_into(cn, ku, kv, um, vm, about, false, &mut hm) {
        // an empty span has no basis, and so no enclosure
        hm.fill([Ivl::whole(); 4]);
    }
    hm
}

/// `Hm[a][b]` (x, y, z, w) of [`partials_over_piece`]: the homogeneous point derivatives of
/// the piece (spans `ku`, `kv`) at `(um, vm)`, `a <= p`, `b <= q`, row by row. When `about` is
/// given, each control point `(x, y, z, w)` is shifted to `(x − o_x w, y − o_y w, z − o_z w, w)`
/// before summing the basis products, avoiding `O(|P| * eps)` rounding bloat for surfaces far
/// from the origin.
fn middle_derivatives(
    cn: &Nurbs,
    ku: usize,
    kv: usize,
    um: f64,
    vm: f64,
    about: Option<[f64; 3]>,
) -> Vec<[Ivl; 4]> {
    let (la, lb) = (cn.p, cn.q);
    let nu_cols = la + 1;
    let nv_cols = lb + 1;
    let mut nu = vec![IZ; nu_cols * nu_cols];
    let mut nv = vec![IZ; nv_cols * nv_cols];
    ders_basis_into(&cn.u, ku, la, Ivl::from(um), la, &mut nu);
    ders_basis_into(&cn.v, kv, lb, Ivl::from(vm), lb, &mut nv);
    let hm_cols = lb + 1;
    let mut hm = vec![[IZ; 4]; (la + 1) * hm_cols];
    for a in 0..=la {
        for b in 0..=lb {
            let mut h = [IZ; 4];
            for i in 0..=la {
                let nui = nu.get(a * nu_cols + i).copied().unwrap_or(IZ);
                if about.is_some() && is_iz(nui) {
                    continue;
                }
                for j in 0..=lb {
                    let nvj = nv.get(b * nv_cols + j).copied().unwrap_or(IZ);
                    if about.is_some() && is_iz(nvj) {
                        continue;
                    }
                    // ku >= p and kv >= q (sm_Span)
                    let li = 4 * ((ku + i - la) * cn.nv + (kv + j - lb));
                    let c = nui * nvj;
                    if let Some(o) = about {
                        let w = pw_at(&cn.pw, li + 3);
                        let w_ivl = Ivl::from(w);
                        for (e, (he, &oe)) in h.iter_mut().zip(&o).enumerate() {
                            let x = Ivl::from(pw_at(&cn.pw, li + e));
                            let shifted = if w == 1.0 {
                                x - Ivl::from(oe)
                            } else {
                                x - Ivl::from(oe) * w_ivl
                            };
                            *he = add_nz(*he, c * shifted);
                        }
                        h[3] = add_nz(h[3], c * w_ivl);
                    } else {
                        for (e, he) in h.iter_mut().enumerate() {
                            *he = *he + c * Ivl::from(pw_at(&cn.pw, li + e));
                        }
                    }
                }
            }
            if let Some(hab) = hm.get_mut(a * hm_cols + b) {
                *hab = h;
            }
        }
    }
    hm
}

/// `sm_NurbsPartialsOverPiece`: the partials `P[a][b]`, `a + b <= lk`, of one polynomial
/// piece (spans `ku`, `kv`) over `[ua, ub] x [va, vb]`, enclosed: the homogeneous surface's
/// Taylor polynomials at the box's middle, from exact point derivatives (it is of degree
/// p, q there), then the rational quotient's (the NURBS book's A4.4) in intervals.
///
/// # Errors
///
/// `SM_ERR` where the weights are not proved positive over the box ("a face's weights are
/// not positive over a box"); [`SolidError::Unsupported`] for an order `lk` past
/// [`MAX_K`], the highest a [`Partials`] holds; [`GeomFailure::SpanOutsideNet`] for a span
/// `ku` outside `p ..= nu − 1` or `kv` outside `q ..= nv − 1` (the box itself may lie past
/// the span: the piece is continued over it).
#[allow(clippy::too_many_arguments)]
pub fn nurbs_partials_over_piece(
    cn: &Nurbs,
    ku: usize,
    kv: usize,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
) -> Result<Partials<Ivl>> {
    partials_over_piece(cn, ku, kv, ua, ub, va, vb, lk, None, Shift::None)
}

/// [`nurbs_partials_over_piece`] of the surface moved by `−about`: the partials of
/// `S − about`, the homogeneous net's point derivatives taken less `about` times the
/// weight's, in intervals, before the quotient. The partials of order above 0 are those of
/// `S`; enclosed about a point near the box they are far narrower where the weights vary
/// (the quotient's `w_ij S` terms are of the size of `S − about`, not of `S`'s distance
/// from the origin).
///
/// # Errors
///
/// As [`nurbs_partials_over_piece`].
#[allow(clippy::too_many_arguments)]
pub fn nurbs_partials_over_piece_about(
    cn: &Nurbs,
    ku: usize,
    kv: usize,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
    about: [f64; 3],
) -> Result<Partials<Ivl>> {
    partials_over_piece(cn, ku, kv, ua, ub, va, vb, lk, None, Shift::About(about))
}

/// The point the rational quotient of [`partials_over_piece`] is taken about.
#[derive(Clone, Copy)]
pub enum Shift {
    /// The origin: the partials of `S`.
    None,
    /// `about`: the partials of `S − about` ([`nurbs_partials_over_piece_about`]).
    About([f64; 3]),
    /// `about`: the partials of `S − about`, with each control point shifted by `−about * w`
    /// before summing the basis products so a surface far from the origin does not incur
    /// `O(|P| * eps)` rounding bloat in the point enclosure.
    ControlAbout([f64; 3]),
    /// The surface's point at the box's middle `o`, added back: the partials of `S`
    /// (`nurbs_partials_within_span_centred` of the blend's certificate).
    Middle,
}

/// [`nurbs_partials_over_piece`], the weight's enclosure cut to `weights` where given, the
/// quotient taken about the point `shift` names.
#[allow(clippy::too_many_arguments)]
pub fn partials_over_piece(
    cn: &Nurbs,
    ku: usize,
    kv: usize,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
    weights: Option<Ivl>,
    shift: Shift,
) -> Result<Partials<Ivl>> {
    partials_over_piece_memo(cn, ku, kv, ua, ub, va, vb, lk, weights, shift, None, false)
}

/// [`partials_over_piece`], its middle's point derivatives taken from `memo` where it holds
/// them (and kept there otherwise): the same enclosure bit for bit ([`MiddleMemo`]).
///
/// With `separable` those derivatives are summed one direction at a time
/// ([`middle_derivatives_into`]): `O(p^2 q + p q^2)` products instead of `O(p^2 q^2)`, for an
/// enclosure of the same partials that differs in its last digits. One memo holds the tables
/// of one kind of sum, so its callers all give the same `separable`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn partials_over_piece_memo(
    cn: &Nurbs,
    ku: usize,
    kv: usize,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
    weights: Option<Ivl>,
    shift: Shift,
    memo: Option<&MiddleMemo>,
    separable: bool,
) -> Result<Partials<Ivl>> {
    // A Partials holds the orders up to MAX_K; a higher one is refused before any table
    // is sized by it (an order near usize::MAX would overflow `lk + 1` or loop for ever).
    if lk > MAX_K {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "partial derivatives past the highest order an enclosure holds",
        });
    }
    // A span names the control points ku − p ..= ku (and kv − q ..= kv), whatever box it is
    // continued over (an end span past the knots' range is the end piece's continuation):
    // one before the first span or past the last is refused before an offset is taken from
    // it (`ku + i − p` would wrap).
    for (in_v, span, first, count) in [(false, ku, cn.p, cn.nu), (true, kv, cn.q, cn.nv)] {
        if span < first || span >= count {
            return Err(SolidError::geom(
                OP,
                GeomFailure::SpanOutsideNet {
                    in_v,
                    span,
                    first,
                    last: count.saturating_sub(1),
                },
            ));
        }
    }
    let um = 0.5 * (ua + ub);
    let vm = 0.5 * (va + vb);
    let (la, lb) = (cn.p, cn.q);
    let hm_cols = lb + 1;
    // homogeneous point derivatives Hm[a][b] (x, y, z, w) at the middle
    let sum = if separable {
        middle_derivatives_separable
    } else {
        middle_derivatives
    };
    let mut hm = match (shift, memo) {
        (Shift::ControlAbout(o), _) => sum(cn, ku, kv, um, vm, Some(o)),
        (_, None) => sum(cn, ku, kv, um, vm, None),
        (_, Some(memo)) => {
            let key = [ku as u64, kv as u64, um.to_bits(), vm.to_bits()];
            let held = memo
                .held
                .try_borrow()
                .ok()
                .and_then(|h| h.get(&key).cloned());
            if let Some(hm) = held {
                (*hm).clone()
            } else {
                let hm = sum(cn, ku, kv, um, vm, None);
                // (a borrow refused keeps nothing: the next enclosure computes it again)
                if let Ok(mut held) = memo.held.try_borrow_mut() {
                    if held.len() >= MIDDLE_MEMO_CAP {
                        held.clear();
                    }
                    held.insert(key, std::rc::Rc::new(hm.clone()));
                }
                hm
            }
        }
    };
    // the point the quotient is taken about, and whether it is added back to P[0][0]
    let (about, add_back) = match shift {
        Shift::None | Shift::ControlAbout(_) => (None, false),
        Shift::About(o) => (Some(o), false),
        Shift::Middle => {
            // the surface's point at the middle, as doubles: any finite point is sound,
            // this one makes S − o smallest over the box
            let h = hm.first().copied().unwrap_or([IZ; 4]);
            let w = h[3].mid();
            let o = [h[0].mid() / w, h[1].mid() / w, h[2].mid() / w];
            let finite = o.iter().all(|x| x.is_finite());
            (finite.then_some(o), finite)
        }
    };
    if let Some(o) = about {
        for h in &mut hm {
            // (A − o w): the homogeneous form of S − o
            let w = h[3];
            for (he, &oe) in h.iter_mut().zip(&o) {
                *he = *he - Ivl::from(oe) * w;
            }
        }
    }
    let du = Ivl::new(ua, ub) - Ivl::from(um);
    let dv = Ivl::new(va, vb) - Ivl::from(vm);
    let mut pu = vec![IZ; la + 1];
    let mut pv = vec![IZ; lb + 1];
    if let (Some(u0), Some(v0)) = (pu.first_mut(), pv.first_mut()) {
        *u0 = Ivl::from(1.0);
        *v0 = Ivl::from(1.0);
    }
    for i in 1..=la {
        let x = at1(&pu, i - 1, IZ) * du * (Ivl::from(1.0) / Ivl::from(i as f64));
        if let Some(pi) = pu.get_mut(i) {
            *pi = x;
        }
    }
    for j in 1..=lb {
        let x = at1(&pv, j - 1, IZ) * dv * (Ivl::from(1.0) / Ivl::from(j as f64));
        if let Some(pj) = pv.get_mut(j) {
            *pj = x;
        }
    }
    let k_cols = lk + 1;
    let mut av = vec![VZ; k_cols * k_cols];
    let mut wv = vec![IZ; k_cols * k_cols];
    for a in 0..=lk {
        for b in 0..=(lk - a) {
            let mut h = [IZ; 4];
            for i in a..=la {
                for j in b..=lb {
                    let c = at1(&pu, i - a, IZ) * at1(&pv, j - b, IZ);
                    let hij = hm.get(i * hm_cols + j).copied().unwrap_or([IZ; 4]);
                    for (he, &x) in h.iter_mut().zip(&hij) {
                        *he = *he + x * c;
                    }
                }
            }
            let idx = a * k_cols + b;
            if let (Some(ab), Some(wab)) = (av.get_mut(idx), wv.get_mut(idx)) {
                let [x, y, z, w] = h;
                *ab = V3 { x, y, z };
                *wab = w;
            }
        }
    }
    let w00 = wv.first().copied().unwrap_or(IZ);
    let w00 = match weights {
        Some(h) => Ivl::new(w00.lo.max(h.lo), w00.hi.min(h.hi)),
        None => w00,
    };
    let positive = w00.lo > 0.0;
    if !positive {
        // "SmGnSectionFSG: a face's weights are not positive over a box" (the UV lift's
        // `is_weight_not_proved` subdivides a wide box on this cause)
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotProved(SectionProof::FaceWeightPositive),
        ));
    }
    let mut out = Partials::with_order(lk);
    for a in 0..=lk {
        for b in 0..=(lk - a) {
            let mut v3 = av.get(a * k_cols + b).copied().unwrap_or(VZ);
            let mut cka = 1.0_f64;
            for i in 0..=a {
                if i > 0 {
                    cka = cka * (a - i + 1) as f64 / i as f64;
                }
                let mut cbj = 1.0_f64;
                for j in 0..=b {
                    if j > 0 {
                        cbj = cbj * (b - j + 1) as f64 / j as f64;
                    }
                    if i == 0 && j == 0 {
                        continue;
                    }
                    let c = Ivl::from(cka * cbj) * wv.get(i * k_cols + j).copied().unwrap_or(IZ);
                    let pij = out.at(a - i, b - j);
                    v3.x = v3.x - c * pij.x;
                    v3.y = v3.y - c * pij.y;
                    v3.z = v3.z - c * pij.z;
                }
            }
            out.set(
                a,
                b,
                V3 {
                    x: v3.x / w00,
                    y: v3.y / w00,
                    z: v3.z / w00,
                },
            );
        }
    }
    if let (true, Some(o)) = (add_back, about) {
        // S = (S − o) + o, rounded outward
        let p = out.at(0, 0);
        out.set(
            0,
            0,
            V3 {
                x: p.x + Ivl::from(o[0]),
                y: p.y + Ivl::from(o[1]),
                z: p.z + Ivl::from(o[2]),
            },
        );
    }
    Ok(out)
}

/// The parts of `[lo, hi]` between the knots strictly inside it, each with the span whose
/// closed interval holds it: a knot crossed where the direction is continuous to less than
/// `continuity` (degree minus multiplicity) is refused, and so is an interval past the
/// knots' range (the face or curve is not defined there). A point `lo = hi` on an inner
/// knot lies in both spans' closed intervals: it is returned twice, once with each, so a
/// hull over the parts holds both one-sided values there (#2570).
pub fn knot_cuts(
    knots: &[f64],
    p: usize,
    n: usize,
    lo: f64,
    hi: f64,
    continuity: usize,
) -> Result<Vec<(f64, f64, usize)>> {
    let refused = |reason| SolidError::Unsupported {
        operation: OP,
        reason,
    };
    let (first, last) = (knot(knots, p as isize), knot(knots, n as isize));
    if !(lo >= first && hi <= last && lo <= hi) {
        return Err(refused("a box past the face's knots"));
    }
    let after = span(knots, p, n, lo);
    if lo == hi && after > p && knot(knots, after as isize) == lo {
        // the span that ends at the knot: the last one before it that is not empty
        let mut before = after - 1;
        while before > p && knot(knots, before as isize) >= knot(knots, before as isize + 1) {
            before -= 1;
        }
        return Ok(vec![(lo, hi, before), (lo, hi, after)]);
    }
    let mut at = vec![lo];
    let mut prev = f64::NAN;
    let inside = knots
        .get(knots.partition_point(|&x| x <= lo)..knots.partition_point(|&x| x < hi))
        .unwrap_or(&[]);
    for &x in inside {
        if x != prev {
            if below_continuity(knots, p, x, continuity) {
                return Err(refused(
                    "a box crosses a knot line where the face or curve is not continuous enough",
                ));
            }
            at.push(x);
        }
        prev = x;
    }
    at.push(hi);
    Ok(at
        .iter()
        .zip(at.iter().skip(1))
        // The left endpoint selects the span to its right. A rounded midpoint
        // can land on the next knot when the subinterval is only one ulp wide.
        .map(|(&a, &b)| (a, b, span(knots, p, n, a)))
        .collect())
}

/// A NURBS face's partials `P[a][b]`, `a + b <= lk`, over `[ua, ub] x [va, vb]` wherever
/// it lies on the face's knots, enclosed (not upstream): the box cut at the knot lines
/// strictly inside it, each part enclosed on its own polynomial piece
/// ([`nurbs_partials_over_piece`] over the part, its closed span), and the enclosures'
/// hull. Every point of the box lies in some closed part, where that piece is the face, so
/// the hull holds, at every point, each partial the face has there: an enclosure point by
/// point, whatever the continuity. On a knot line strictly inside the box, and for a box
/// of zero width on a knot line, it holds the partials from either side; a box of nonzero
/// width that ends on a knot line holds there only the partials from its own side (the
/// piece the box lies on), not the other piece's one-sided values. A use that also
/// integrates over the box (a mean-value form) needs the face continuous to some order
/// across the lines it crosses: a crossed line where the face's continuity (degree minus
/// the knot's multiplicity) is below `continuity` is refused, as is a box past the knots'
/// range. No station invariant is assumed.
///
/// # Errors
///
/// [`SolidError::Unsupported`] for a crossed knot line of too low a continuity or a box
/// past the knots; those of [`nurbs_partials_over_piece`].
#[allow(clippy::too_many_arguments)]
pub fn nurbs_partials_over_box(
    cn: &Nurbs,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
    continuity: usize,
) -> Result<Partials<Ivl>> {
    over_box(cn, ua, ub, va, vb, lk, continuity, Shift::None)
}

/// [`nurbs_partials_over_box`], each piece's quotient taken about the point `shift` names.
#[allow(clippy::too_many_arguments)]
fn over_box(
    cn: &Nurbs,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
    continuity: usize,
    shift: Shift,
) -> Result<Partials<Ivl>> {
    over_box_memo(cn, ua, ub, va, vb, lk, continuity, shift, None)
}

/// [`over_box`] with each piece's middle taken from `memo` ([`MiddleMemo`]).
#[allow(clippy::too_many_arguments)]
fn over_box_memo(
    cn: &Nurbs,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
    continuity: usize,
    shift: Shift,
    memo: Option<&MiddleMemo>,
) -> Result<Partials<Ivl>> {
    let us = knot_cuts(&cn.u, cn.p, cn.nu, ua, ub, continuity)?;
    let vs = knot_cuts(&cn.v, cn.q, cn.nv, va, vb, continuity)?;
    let mut out: Option<Partials<Ivl>> = None;
    for &(a0, a1, ku) in &us {
        for &(b0, b1, kv) in &vs {
            let p =
                partials_over_piece_memo(cn, ku, kv, a0, a1, b0, b1, lk, None, shift, memo, false)?;
            out = Some(match out {
                None => p,
                Some(h) => partials_hull(h, &p, lk),
            });
        }
    }
    out.ok_or_else(|| no_part_of_the_box(OP))
}

/// The hull of two enclosures of partials, `a + b <= lk`.
pub fn partials_hull(mut h: Partials<Ivl>, p: &Partials<Ivl>, lk: usize) -> Partials<Ivl> {
    for a in 0..=lk {
        for b in 0..=(lk - a) {
            h.set(a, b, v_hull(h.at(a, b), p.at(a, b)));
        }
    }
    h
}

/// Whether the knot `x` of `knots` (degree `p`) is below `continuity` by count: degree minus
/// its multiplicity. [`knot_cuts`] refuses a crossed line by it, and the cell path's
/// trigger reads it, so the two cannot drift apart.
pub fn below_continuity(knots: &[f64], p: usize, x: f64, continuity: usize) -> bool {
    let m = knots
        .partition_point(|&y| y <= x)
        .saturating_sub(knots.partition_point(|&y| y < x));
    p.checked_sub(m).is_none_or(|c| c < continuity)
}

/// [`nurbs_partials_over_box`] of the surface moved by `−about`
/// ([`nurbs_partials_over_piece_about`] on each part): the partials of `S − about`, far
/// narrower than those of `S` where the box lies far from the origin, with the same
/// contract on knot lines (an endpoint of a box of nonzero width takes its own side's
/// piece). Not upstream.
///
/// # Errors
///
/// As [`nurbs_partials_over_box`].
#[allow(clippy::too_many_arguments)]
pub fn nurbs_partials_over_box_about(
    cn: &Nurbs,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
    continuity: usize,
    about: [f64; 3],
) -> Result<Partials<Ivl>> {
    over_box(cn, ua, ub, va, vb, lk, continuity, Shift::About(about))
}

/// [`nurbs_partials_over_box`], each piece's rational quotient taken about the surface's
/// point at that piece's middle ([`Shift::Middle`]): far narrower than from the origin where
/// a rational surface stands far from it and its weights vary, with the same contract on knot
/// lines. Not upstream.
///
/// # Errors
///
/// As [`nurbs_partials_over_box`].
#[allow(clippy::too_many_arguments)]
pub fn nurbs_partials_over_box_centred(
    cn: &Nurbs,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
    continuity: usize,
) -> Result<Partials<Ivl>> {
    over_box(cn, ua, ub, va, vb, lk, continuity, Shift::Middle)
}

/// [`nurbs_partials_over_box_about`] with each piece's middle taken from `memo`: the same
/// enclosure bit for bit ([`MiddleMemo`]). Not upstream.
///
/// # Errors
///
/// As [`nurbs_partials_over_box`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn nurbs_partials_over_box_about_memo(
    cn: &Nurbs,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
    continuity: usize,
    about: [f64; 3],
    memo: &MiddleMemo,
) -> Result<Partials<Ivl>> {
    over_box_memo(
        cn,
        ua,
        ub,
        va,
        vb,
        lk,
        continuity,
        Shift::About(about),
        Some(memo),
    )
}

#[cfg(test)]
mod memo_tests {
    use super::*;
    use crate::math::det;

    /// A bicubic rational patch over [0, 2] x [0, 1] with interior knots, its points and
    /// weights spread so that no table entry is trivial.
    fn net() -> Nurbs {
        let (p, q, nu, nv) = (3, 3, 5, 4);
        let u = vec![0.0, 0.0, 0.0, 0.0, 0.7, 2.0, 2.0, 2.0, 2.0];
        let v = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let mut pw = Vec::new();
        for i in 0..nu {
            for j in 0..nv {
                let w = 1.0 + 0.1 * ((i * 7 + j * 3) % 5) as f64;
                let (x, y, z) = (
                    i as f64 * 1.3,
                    j as f64 * 0.9,
                    ((i + 2 * j) % 3) as f64 * 0.4,
                );
                pw.extend([x * w, y * w, z * w, w]);
            }
        }
        Nurbs {
            p,
            q,
            nu,
            nv,
            u,
            v,
            pw,
        }
    }

    /// An enclosure taken through the memo, filled or not, is the one computed afresh, bit
    /// for bit, for every order, box and point the certified pass asks of a net.
    #[test]
    fn the_memo_gives_the_fresh_enclosure_bit_for_bit() {
        let n = net();
        let memo = MiddleMemo::default();
        let boxes = [
            (0.1, 0.6, 0.2, 0.9),
            (0.7, 1.9, 0.0, 1.0),
            (0.3, 0.3, 0.4, 0.4),
            (0.5, 1.2, 0.25, 0.75),
            (1.25, 1.25, 0.5, 0.5),
        ];
        let about = [0.7, -0.2, 0.1];
        for _ in 0..2 {
            for &(ua, ub, va, vb) in &boxes {
                for (lk, cont) in [(0, 0), (1, 0), (2, 1)] {
                    let fresh = nurbs_partials_over_box_about(&n, ua, ub, va, vb, lk, cont, about);
                    let held = nurbs_partials_over_box_about_memo(
                        &n, ua, ub, va, vb, lk, cont, about, &memo,
                    );
                    match (fresh, held) {
                        (Ok(f), Ok(h)) => {
                            for a in 0..=lk {
                                for b in 0..=(lk - a) {
                                    let (x, y) = (f.at(a, b), h.at(a, b));
                                    for (s, t) in [(x.x, y.x), (x.y, y.y), (x.z, y.z)] {
                                        assert_eq!(s.lo.to_bits(), t.lo.to_bits());
                                        assert_eq!(s.hi.to_bits(), t.hi.to_bits());
                                    }
                                }
                            }
                        }
                        (Err(_), Err(_)) => {}
                        (f, h) => panic!("fresh {:?} against memo {:?}", f.is_ok(), h.is_ok()),
                    }
                }
            }
        }
    }

    /// Every point derivative of a rational patch of degree 6 x 10 (a STEP file's round, whose
    /// table has 77 entries of 77 control points) is enclosed closely, about the origin and
    /// about a point, summed one direction at a time or over both at once.
    /// The homogeneous patch is `x = u^6 v^10`, `y = (1 - u)^6 v^10`, `z = u^6 (1 - v)^10`,
    /// `w = 1 + x`, whose derivatives at `(1/2, 1/2)` are exact doubles.
    #[test]
    fn a_high_degree_patch_has_its_closed_form_derivatives() {
        let (p, q) = (6_usize, 10_usize);
        let (nu, nv) = (p + 1, q + 1);
        let clamped = |d: usize| [vec![0.0; d + 1], vec![1.0; d + 1]].concat();
        let mut pw = Vec::new();
        for i in 0..nu {
            for j in 0..nv {
                let x = f64::from(u8::from(i == p && j == q));
                let y = f64::from(u8::from(i == 0 && j == q));
                let z = f64::from(u8::from(i == p && j == 0));
                pw.extend([x, y, z, 1.0 + x]);
            }
        }
        let n = Nurbs {
            p,
            q,
            nu,
            nv,
            u: clamped(p),
            v: clamped(q),
            pw,
        };
        // `d (d - 1) .. (d - k + 1)`, and with it the `k`-th derivative of `t^d` at 1/2
        let falling = |d: usize, k: usize| (d - k + 1..=d).map(|f| f as f64).product::<f64>();
        let power = |d: usize, k: usize| falling(d, k) * det::powi(0.5, (d - k) as i32);
        let sign = |k: usize| if k % 2 == 0 { 1.0 } else { -1.0 };
        for (about, sum) in [
            (None, middle_derivatives as fn(_, _, _, _, _, _) -> _),
            (Some([3.0, -2.0, 0.5]), middle_derivatives),
            (None, middle_derivatives_separable),
            (Some([3.0, -2.0, 0.5]), middle_derivatives_separable),
        ] {
            let table: Vec<[Ivl; 4]> = sum(&n, p, q, 0.5, 0.5, about);
            let o = about.unwrap_or([0.0; 3]);
            for a in 0..=p {
                for b in 0..=q {
                    let d = power(p, a) * power(q, b);
                    let w = if a + b == 0 { 1.0 + d } else { d };
                    let exact = [
                        d - o[0] * w,
                        sign(a) * d - o[1] * w,
                        sign(b) * d - o[2] * w,
                        w,
                    ];
                    // (the basis' own derivatives, at most this over 1e-12, cancel in the sums)
                    let close =
                        1e-12 * falling(p, a) * falling(q, b) * det::powi(2.0, (a + b) as i32);
                    for (h, x) in table[a * nv + b].iter().zip(exact) {
                        assert!(
                            h.lo <= x && x <= h.hi && h.hi - h.lo <= close,
                            "({a}, {b}) about {about:?}: {h:?} against {x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn control_about_stays_narrow_far_from_origin() {
        let mut n = net();
        let shift = [100_000.0, -200_000.0, 50_000.0];
        for c in n.pw.chunks_exact_mut(4) {
            let w = c[3];
            c[0] += shift[0] * w;
            c[1] += shift[1] * w;
            c[2] += shift[2] * w;
        }
        let (u, v) = (0.37, 0.61);
        let ku = span(&n.u, n.p, n.nu, u);
        let kv = span(&n.v, n.q, n.nv, v);
        let unshifted = partials_over_piece(&n, ku, kv, u, u, v, v, 0, None, Shift::None).unwrap();
        let pt = unshifted.at(0, 0);
        let about = [pt.x.mid(), pt.y.mid(), pt.z.mid()];
        let post =
            partials_over_piece(&n, ku, kv, u, u, v, v, 0, None, Shift::About(about)).unwrap();
        let pre = partials_over_piece(&n, ku, kv, u, u, v, v, 0, None, Shift::ControlAbout(about))
            .unwrap();
        let pre_p = pre.at(0, 0);
        let post_p = post.at(0, 0);
        let pre_w = (pre_p.x.hi - pre_p.x.lo)
            .max(pre_p.y.hi - pre_p.y.lo)
            .max(pre_p.z.hi - pre_p.z.lo);
        let post_w = (post_p.x.hi - post_p.x.lo)
            .max(post_p.y.hi - post_p.y.lo)
            .max(post_p.z.hi - post_p.z.lo);
        assert!(
            pre_w < 1e-10 && pre_w < post_w * 0.05,
            "ControlAbout width {pre_w:e} should be much narrower than post-shift {post_w:e}"
        );
        for (a, b) in [
            (pre_p.x, post_p.x),
            (pre_p.y, post_p.y),
            (pre_p.z, post_p.z),
        ] {
            assert!(
                a.lo <= b.hi && b.lo <= a.hi,
                "intervals must overlap: {a:?} vs {b:?}"
            );
        }
    }
}
