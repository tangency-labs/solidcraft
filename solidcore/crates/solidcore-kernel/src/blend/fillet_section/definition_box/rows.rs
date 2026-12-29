//! A round's definition read by its rows, for the mass enclosure (not upstream, #13644).
//!
//! A round of one radius between NURBS faces ([`super::definition_enclosable`]) is, over its
//! `(s, t)`, the ball's centre plus a rational quadratic arc about it, `S = m(s) + A / W`
//! with `A = H0(s) B0(t) + H1(s) B1(t) + H2(s) B2(t)` and `W = B0(t) + w(s) B1(t) + B2(t)`
//! in the quadratic Bernstein basis: the rows `H0 = rho1 - m`, `H1 = w (P1 - m)`,
//! `H2 = rho2 - m` about the centre `m(s)` itself, and `w = cos(theta / 2)` ([`arc_rows`]).
//! About the centre every row is a radius long, whatever the leaf's length: taken about a
//! fixed point, the three rows share the centre's travel `m(s) - o` over a box's s, which the
//! interval quotient does not cancel, and the partials across the arc are then as wide as
//! that travel, not as the radius (a round of radius 0.1 along a long edge had no cell's
//! normal proved off zero until the cell was a fraction of the radius long). The centre and
//! the rows depend on s alone, so they are enclosed once per leaf (a part of s inside one
//! piece of the net and one piece of the leader), and the partials over any box of the leaf
//! follow from them in rounded interval arithmetic, with no further enclosure of the feet:
//!
//! - at the leaf's middle `s_m`, the centre's and the rows' Taylor coefficients to order
//!   `MAX_S - 1`, from the feet's series there;
//! - over the leaf, their coefficients to order `MAX_S`, from Taylor models of the feet's
//!   series centred at `s_m` ([`centred_tm_n`]): their ranges hold each coefficient at every s
//!   of the leaf (the rails less the centre taken on the models, which keeps what they
//!   share);
//! - over a box's s, each coefficient by Taylor's theorem about `s_m`, the top one's term
//!   from its range over the leaf (the Lagrange remainder), met with that range;
//! - over the box's t, the Taylor coefficients of the quotient `A / W` by the recursion of a
//!   rational function's derivatives (Piegl and Tiller, A4.4), in interval arithmetic, and
//!   the centre's added to those of order 0 in t: they hold the partials at every point of
//!   the box.
//!
//! A G^n section ([`super::section_enclosable`]) is read the same way
//! on its feet's jets `c_ik` (jet k of face i, `k <= n`), which one rational form in t takes
//! to the section, `S = m(s) + sum_ik c_ik(s) G_ik(t) / W(t)` with the feet (`k = 0`) about
//! the centre (the form's weights of the feet add up to `W`, so a translation moves the feet
//! alone): a leaf holds the jets' coefficients, and over a box's t the form's `G_ik / W` by
//! the same recursion, in t alone ([`form_quotient`]). At the equal area thumbweight, which
//! the definition resolves at every station, a leaf holds w's coefficients too, from the
//! feet's series ([`super::equal_area_w`]), and over a box the form over w's series varies
//! with s as well: `sum_ik c_ik G_ik` over `W` by the recursion in s and t together
//! ([`varying_quotient`]), to the [`super::super::tay::TAY`] orders w's series hold.
//!
//! Taylor's theorem takes the definition smooth over the leaf: where the feet's box crosses
//! a face's knot line, they are enclosed on the faces' pieces the net's piece holds,
//! continued (`on_the_held_pieces`'s reading, here at every line). A leaf not proved is
//! halved, at most [`MAX_DEPTH`] times; a box's part on a leaf still open takes the direct
//! enclosure ([`partials_on`]) where its range is asked for, and nothing where a Taylor form
//! is. A box much narrower than its leaf halves the leaf first (`RowFace::sharpen`): the
//! order-`MAX_S` term a box takes from its leaf scales with the leaf's width, not the box's.

use core::array::from_fn;

use super::super::certificate::{
    arc_rows, centred_tm_n, crosses_a_knot, gn_enclose_over_using, gn_wedge_cos_over,
    partials_hull, touch_offset, ArcRows, Enclosure, NurbsCurve, SpanAt,
};
use super::super::form::{binom, gn_form_t, Crossing, GnSectionForm};
use super::super::interval::{cmax, cmin, Ivl};
use super::super::series::{GnScalar, VSer, MAX_S, V3};
use super::super::station::{knot, span, Nurbs, Partials};
use super::super::tay::{Tay, TayN, TayScalar, WedgeRule, TAY};
use super::super::taylor_model::TmN;
use super::{
    bern_range_over, bern_taylor_ivl_over, bern_taylor_over, box_st, def_piece_at,
    definition_partials_naive, equal_area_w, leader_parts, partials_on, DefPiece, GnDefFace, OP,
};
use crate::error::blend::BlendFailure;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;

/// The rows' Taylor coefficients a leaf holds at its middle: orders `0..AT`.
const AT: usize = MAX_S;

/// The rows' coefficients a leaf holds over itself: orders `0..=AT`, so a box's partials to
/// total order `MAX_S`.
const OVER: usize = MAX_S + 1;

/// The coefficients of the Taylor models the rows over a leaf are made on (degree 2): the
/// rails and the centre share their travel along the leaf to first order, which these keep;
/// the rest of a coefficient's change over a leaf is in the model's remainder, and a model's
/// product costs with the square of its length.
const MODEL: usize = 3;

/// The most halvings of a leaf whose rows are not enclosed (on the round of #13644 every
/// leaf is proved after one).
pub const MAX_DEPTH: u32 = 6;

/// How much longer than a box a leaf it is read on may be before the box halves it
/// ([`RowFace::sharpen`]). A box's partials hold the term of order `MAX_S` from the leaf's
/// range at the box's distance from the leaf's middle, up to the leaf's half width, not the
/// box's: on a leaf at most this many times the box, that term shrinks with the box at
/// order `MAX_S` as the box is cut, which a fixed leaf does not. The box's size is its
/// larger extent on the round, along the spine or across the arc, as a width of s
/// ([`Proved::across`] turns a width of t into one): a box narrow in s alone (a cell along
/// a line of constant s) is cut along t, where a finer leaf does not narrow it, and the
/// widths of s and t as numbers do not compare (a round of radius 0.1 whose leader runs
/// over a few units had its leaves never halved, whatever the cell). On `wr698`'s rooted
/// pipe (radius 2) `enclose_volume(1e-3)` evaluates 3 477 cells on 52 leaves' proofs at 16,
/// 2 743 on 80 at 8 and 2 407 on 124 at 4; the area of the round of radius 0.1 on
/// `Fillet/bottle.smb`'s edge 8 takes 69 408 cells at 16 and 53 342 at 8.
const SHARPEN: f64 = 8.0;

/// The most the top term of a leaf's Taylor forms may add to a box's first partial along s
/// (at the leaf's ends, where it is largest), as a part of the speed the round moves at
/// along s, before the leaf is halved whatever the box ([`Proved::resolved`]). Past it the
/// partials over a box at the leaf's end are no narrower for a smaller box, and a cell there
/// is cut along s again and again without its leaf ever being halved for it: one leaf of
/// the round of radius 0.1 on `Fillet/bottle.smb`'s edge 8 holds a coefficient of order 7
/// of 4e13 over 8.6e-3 of s, a top term of 4 200 times the speed at its ends, and 2 702 of
/// the area's cells had no normal proved there (141 with such leaves halved, on 47 600
/// cells for 53 342). On `wr698`'s rooted pipe two leaves of 5 of s read 11 and 334 times
/// the speed. A bound of 1 halves the same leaves on both.
const RESOLVED: f64 = 0.25;

/// The most halvings of a leaf, those for its proof and those a box asks for together.
pub const MAX_SHARPEN: u32 = 16;

/// A box no wider than this many ulps of its s, in s and in t, is a point up to the
/// roundings that made it (a curve's point enclosed in intervals, the strips' ends): it
/// halves no leaf, as a point does not.
const ROUNDED_ULPS: f64 = 1024.0;

/// A leaf's rows' coefficients: by row (`H0`, `H1`, `H2`), by component (x, y, z, and the
/// weight), by order in s (normalized: the `i`-th derivative over `i!`).
type Rows<const N: usize> = [[[Ivl; N]; 4]; 3];

/// The ball's centre's coefficients: by component, by order in s (normalized).
type Centre<const N: usize> = [[Ivl; N]; 3];

/// One jet `c_ik` of a G^n section's feet (#13644): by component, by order in s
/// (normalized); the feet themselves (`k = 0`) about the ball's centre.
type Jet<const N: usize> = [[Ivl; N]; 3];

/// A rail about the centre: by component, by order in s (normalized).
type Rail<'a, const N: usize> = &'a [[Ivl; N]];

/// A leaf's section in s: the arc's rows ([`super::definition_enclosable`]), or a G^n
/// section's jets, `[i (n + 1) + k]` for jet k of face i, which one fixed form over t
/// takes to the section ([`super::section_enclosable`]): `S = m + sum_ik c_ik(s) G_ik(t) /
/// W(t)`, the feet's terms about the centre since the form's weights of the feet add up
/// to `W` (a translation moves only the feet).
#[derive(Clone, Debug)]
enum Section<const N: usize> {
    /// The arc's rows, about the centre.
    Arc(Rows<N>),
    /// The jets.
    Form(Vec<Jet<N>>),
}

impl<const N: usize> Section<N> {
    /// Every coefficient.
    fn coefficients(&self) -> impl Iterator<Item = &Ivl> {
        let (rows, jets): (&[[[Ivl; N]; 4]], &[Jet<N>]) = match self {
            Self::Arc(r) => (r, &[]),
            Self::Form(j) => (&[], j),
        };
        rows.iter()
            .flatten()
            .flatten()
            .chain(jets.iter().flatten().flatten())
    }

    /// Every point's components (a row's, not its weight; a jet's), by order.
    fn points(&self) -> impl Iterator<Item = &[Ivl; N]> {
        let (rows, jets): (&[[[Ivl; N]; 4]], &[Jet<N>]) = match self {
            Self::Arc(r) => (r, &[]),
            Self::Form(j) => (&[], j),
        };
        rows.iter()
            .flat_map(|row| row.iter().take(3))
            .chain(jets.iter().flatten())
    }

    /// The two rails about the centre, by component and order: the arc's end rows, the
    /// form's feet. `None` where there is no foot (no form's jet).
    fn rails(&self) -> Option<(Rail<'_, N>, Rail<'_, N>)> {
        match self {
            Self::Arc([h0, _, h2]) => Some((h0.get(..3)?, h2.get(..3)?)),
            Self::Form(j) => {
                let width = j.len() / 2;
                Some((j.first()?, j.get(width)?))
            }
        }
    }
}

/// The centre and the rows of a proved leaf.
#[derive(Clone, Debug)]
struct Proved {
    /// The leaf's middle `s_m`.
    mid: f64,
    /// The order of the remainder. For a varying radius, the centre's tangent uses
    /// one more order of the feet's series than the rows do.
    order: usize,
    /// The centre's coefficients at `s_m`.
    centre_at: Centre<AT>,
    /// The centre's coefficients over the leaf.
    centre_over: Centre<OVER>,
    /// The section's coefficients at `s_m`.
    at: Section<AT>,
    /// The section's coefficients over the leaf.
    over: Section<OVER>,
    /// A G^n section at the equal area thumbweight: its w's coefficients at `s_m` and over
    /// the leaf ([`super::equal_area_w`]), which the form's rows follow along s.
    thumb: Option<([Ivl; AT], [Ivl; OVER])>,
    /// The width of s the arc's chord is as long as, at `s_m`: the chord over the speed of
    /// the centre along s (infinite where the centre stands still).
    across: f64,
    /// Whether the top term of the Taylor forms adds at most [`RESOLVED`] of the round's
    /// speed along s to a first partial along s at the leaf's ends.
    resolved: bool,
}

/// A part of s inside one piece of the net and one of the leader.
#[derive(Clone, Debug)]
struct Leaf {
    /// Its s.
    s: Ivl,
    /// The leader's piece it lies on.
    leader: usize,
    /// Its rows, `None` where they are not enclosed.
    rows: Option<Proved>,
    /// The halvings from the part of the leader's piece it lies in.
    depth: u32,
    /// Not to be halved again: a half's rows were not enclosed.
    firm: bool,
}

/// A round read by its rows: its definition and, by the net's piece along s, the leaves
/// once built.
#[derive(Clone, Debug)]
pub struct RowFace<'a> {
    /// The definition.
    def: GnDefFace<'a>,
    /// By the net's piece along s, its leaves in ascending s.
    leaves: Vec<Option<Vec<Leaf>>>,
}

impl<'a> RowFace<'a> {
    /// The round `def`, no leaf built yet.
    #[must_use]
    pub fn new(def: GnDefFace<'a>) -> Self {
        Self {
            def,
            leaves: Vec::new(),
        }
    }

    /// Whether the round's s runs along its net's v (its t along u), as [`GnDefFace::swapped`].
    #[must_use]
    pub fn swapped(&self) -> bool {
        self.def.swapped
    }

    pub(crate) fn max_partials_order(&self) -> usize {
        self.def.max_partials_order()
    }

    /// The leaves of the net's piece `kk` along s, built on the first read.
    fn leaves_of(&mut self, k: &Kernel, net: &Nurbs, kk: usize) -> Result<&[Leaf]> {
        // a piece the net has (`kk + 1` one of its knots), before anything is sized by it
        let knots = if self.def.swapped { &net.v } else { &net.u };
        if kk >= knots.len().saturating_sub(1) {
            return Ok(&[]);
        }
        if self.leaves.len() <= kk {
            self.leaves.resize(kk + 1, None);
        }
        if self.leaves.get(kk).is_some_and(Option::is_none) {
            let built = build_leaves(k, &mut self.def, net, kk)?;
            if let Some(slot) = self.leaves.get_mut(kk) {
                *slot = Some(built);
            }
        }
        Ok(self
            .leaves
            .get(kk)
            .and_then(Option::as_deref)
            .unwrap_or(&[]))
    }

    /// The leaves of the net's piece `kk` that meet `s` halved while their Taylor forms are
    /// not resolved ([`Proved::resolved`], at most [`MAX_DEPTH`] halvings deep) or they are
    /// wider than [`SHARPEN`] times the size
    /// of the box `s` by a width `dt` of t (its larger extent as a width of s on that leaf;
    /// a point or a box of a few roundings, [`ROUNDED_ULPS`], has no size), both halves
    /// proved, at most [`MAX_SHARPEN`] halvings deep; a leaf whose half is not proved is
    /// kept whole and not halved again.
    fn sharpen(&mut self, k: &Kernel, net: &Nurbs, kk: usize, s: Ivl, dt: f64) -> Result<()> {
        let rounded = ROUNDED_ULPS * f64::EPSILON * cmax(1.0, cmax(s.lo.abs(), s.hi.abs()));
        let ds = s.hi - s.lo;
        let sized = ds > rounded || dt > rounded;
        let mut i = first_meeting(self.leaves_of(k, net, kk)?, s);
        let mut piece = None;
        while let Some(leaf) = self
            .leaves
            .get(kk)
            .and_then(Option::as_ref)
            .and_then(|l| l.get(i))
        {
            if leaf.s.lo > s.hi {
                break;
            }
            if leaf.s.hi < s.lo {
                // the left half of a leaf just halved
                i += 1;
                continue;
            }
            k.check_cancelled(OP)?;
            let (lo, hi, m) = (leaf.s.lo, leaf.s.hi, leaf.s.mid());
            // the box's extent across the arc as a width of s on this leaf
            let across = match &leaf.rows {
                Some(rows) if dt > rounded => dt * rows.across,
                _ => 0.0,
            };
            // (a leaf not resolved is halved as often as one not enclosed)
            let coarse =
                leaf.depth < MAX_DEPTH && leaf.rows.as_ref().is_some_and(|rows| !rows.resolved);
            let long = sized && hi - lo > SHARPEN * cmax(ds, across);
            let halve = leaf.rows.is_some()
                && !leaf.firm
                && leaf.depth < MAX_SHARPEN
                && (coarse || long)
                && lo < m
                && m < hi;
            if !halve {
                i += 1;
                continue;
            }
            let (leader, depth) = (leaf.leader, leaf.depth + 1);
            if piece.is_none() {
                piece = proving(def_piece_at(k, &mut self.def, net, kk))?;
            }
            let halves = match &piece {
                Some(p) => (
                    prove(k, &self.def, net, kk, p, Ivl::new(lo, m), leader)?,
                    prove(k, &self.def, net, kk, p, Ivl::new(m, hi), leader)?,
                ),
                None => (None, None),
            };
            let Some(list) = self.leaves.get_mut(kk).and_then(Option::as_mut) else {
                break;
            };
            let leaf = |lo: f64, hi: f64, rows| Leaf {
                s: Ivl::new(lo, hi),
                leader,
                rows: Some(rows),
                depth,
                firm: false,
            };
            match (halves, list.get_mut(i)) {
                ((Some(a), Some(b)), Some(slot)) => {
                    *slot = leaf(lo, m, a);
                    list.insert(i + 1, leaf(m, hi, b));
                }
                (_, Some(slot)) => {
                    slot.firm = true;
                    i += 1;
                }
                (_, None) => break,
            }
        }
        Ok(())
    }
}

/// The first of `leaves` (in ascending s, apart) that does not end below `s`.
fn first_meeting(leaves: &[Leaf], s: Ivl) -> usize {
    leaves.partition_point(|l| l.s.hi < s.lo)
}

/// The round's partials over the box `u x v` of its `(u, v)` in the net's piece `(ku, kv)`,
/// to total order `lk` (at most `MAX_S`), enclosed: `P[a][b]` holds `d^(a+b) S / du^a dv^b`
/// at every point of the box, from the rows of the leaves the box meets, hulled. Where
/// `smooth`, the definition smooth over the box as well (for a Taylor form): `None` where it
/// crosses a leader's knot or meets a leaf not proved. Else the box's part on a leaf not
/// proved takes the direct enclosure ([`partials_on`]), and a box the leaves do not cover
/// the whole of it ([`definition_partials_naive`]).
///
/// # Errors
///
/// A box whose ends are not finite; those of the leaves' feet that are not a failure to
/// prove (a defect, the kernel's cancel) and of the direct enclosure, as they come.
#[allow(clippy::too_many_arguments)]
pub fn rows_partials(
    k: &Kernel,
    f: &mut RowFace<'_>,
    net: &Nurbs,
    (ku, kv): (usize, usize),
    u: Ivl,
    v: Ivl,
    lk: usize,
    smooth: bool,
) -> Result<Option<Partials<Ivl>>> {
    if lk > f.max_partials_order() {
        return Ok(None);
    }
    let kk = if f.def.swapped { kv } else { ku };
    let (b, swapped) = (f.def.b, f.def.swapped);
    let (s, t) = st_of(&f.def, u.lo, u.hi, v.lo, v.hi)?;
    let point = s.lo == s.hi;
    let (form, n) = (f.def.form.clone(), f.def.n);
    let crossing = WedgeRule::crossing_of(f.def.area.as_ref().map(|cells| cells.rule));
    f.sharpen(k, net, kk, s, t.hi - t.lo)?;
    let leaves = f.leaves_of(k, net, kk)?;
    let mut out: Option<Partials<Ivl>> = None;
    // the parts of s on a leaf not proved, with the leader's piece, enclosed directly below
    let mut open = Vec::new();
    let mut leader = None;
    let mut covered = s.lo;
    let mut whole = true;
    for leaf in leaves.iter().skip(first_meeting(leaves, s)) {
        if leaf.s.lo > s.hi {
            break;
        }
        k.check_cancelled(OP)?;
        let (lo, hi) = (cmax(s.lo, leaf.s.lo), cmin(s.hi, leaf.s.hi));
        if !(lo < hi || (point && lo == hi)) {
            continue;
        }
        // a gap between the leaves, or (for a Taylor form) a leader's knot inside the box
        if lo > covered || (smooth && leader.is_some_and(|l| l != leaf.leader)) {
            whole = false;
            break;
        }
        let got = match &leaf.rows {
            Some(r) => r.partials(
                form.as_deref(),
                (n, crossing),
                Ivl::new(lo, hi),
                t,
                lk,
                b,
                swapped,
            )?,
            None => None,
        };
        match got {
            Some(p) => {
                out = Some(match out {
                    None => p,
                    Some(h) => partials_hull(h, &p, lk),
                });
            }
            None if smooth => return Ok(None),
            None => open.push((Ivl::new(lo, hi), leaf.leader)),
        }
        covered = hi;
        leader = Some(leaf.leader);
        if point {
            break;
        }
    }
    if whole && covered >= s.hi {
        for (part, leader) in open {
            let (p, _, _) = partials_on(k, &mut f.def, net, kk, part, leader, t, lk, lk)?;
            out = Some(match out {
                None => p,
                Some(h) => partials_hull(h, &p, lk),
            });
        }
        return Ok(out);
    }
    if smooth {
        return Ok(None);
    }
    definition_partials_naive(k, &mut f.def, net, ku, kv, u.lo, u.hi, v.lo, v.hi, lk).map(Some)
}

/// `a + b p` where it is a float exactly: the product's rounding error zero (by a fused
/// multiply-add) and the sum's (Knuth's two-sum). The fused residual is the product's error
/// exactly where that error is a float: the exact product is a multiple of `ulp(b) ulp(p)`,
/// at least the smallest subnormal `2^-1074` where `|b p| >= 2^-968` (for normal `b` and
/// `p`, `|b p| < 2^(e_b + e_p + 2)` gives `e_b + e_p >= -969`, so that unit
/// `2^(e_b + e_p - 104)` is at least `2^-1073`; a subnormal factor needs the other past
/// `2^54`, an ulp of at least 4). Below it the residual may round to zero though the product
/// was rounded.
fn exact_image(a: f64, b: f64, p: f64) -> Option<f64> {
    let prod = b * p;
    let zero = b == 0.0 || p == 0.0;
    let normal = zero || prod.abs() >= 4.0 * f64::MIN_POSITIVE / f64::EPSILON;
    if !normal || b.mul_add(p, -prod) != 0.0 {
        return None;
    }
    let sum = a + prod;
    let back = sum - a;
    let err = (a - (sum - back)) + (prod - back);
    (err == 0.0 && sum.is_finite()).then_some(sum)
}

/// The box `[ua, ub] x [va, vb]`'s `(s, t)` as `box_st` takes it, each end of its s exact
/// where the map takes that end to a float exactly (`box_st` rounds every end outward): there
/// a box on a net's piece whose knots map to the leader's knots lies on the leader's pieces,
/// not a few roundings past them. An end the map does not take exactly keeps `box_st`'s
/// rounded end, which holds the exact one, so the other end stays exact (a box at the start
/// of a net reparameterized onto `[0, 3]` starts at the leader's start, though its other
/// end is rounded).
fn st_of(d: &GnDefFace<'_>, ua: f64, ub: f64, va: f64, vb: f64) -> Result<(Ivl, Ivl)> {
    let (s, t) = box_st(d, ua, ub, va, vb)?;
    let (pa, pb) = if d.swapped { (va, vb) } else { (ua, ub) };
    let at = |p: f64| exact_image(d.a[0], d.b[0], p);
    // the ends of s from the low end of p and the high one (a falling map swaps them)
    let (from_a, from_b) = (at(pa), at(pb));
    let (lo, hi) = if d.b[0] < 0.0 {
        (from_b, from_a)
    } else {
        (from_a, from_b)
    };
    Ok((Ivl::new(lo.unwrap_or(s.lo), hi.unwrap_or(s.hi)), t))
}

/// The cuts a sweep of the round `d` takes at its leader's knots, and whether they are in
/// its v (its s along v, `swapped`) or its u: about each knot inside the leader's domain,
/// the parameter whose s ([`st_of`]'s) is the knot where the map is exact, else one just
/// below it in s and one just above, a few ulps off, each walked to its own side (a
/// parameter whose s is past the knot does not cut the box before it). A box between two
/// cuts then lies on one piece of the leader (where the definition is smooth), but one a
/// few roundings wide about a knot the map does not take exactly.
#[must_use]
pub fn leader_cuts(d: &GnDefFace<'_>) -> (bool, Vec<f64>) {
    // the most steps of an ulp or two (of the parameter or of s, the larger) from a knot's
    // parameter to a cut (box_st rounds a few times)
    const STEPS: usize = 64;
    let l = &d.leader;
    let inner = l.u.get(l.p + 1..l.n).unwrap_or(&[]);
    let mut cuts = Vec::new();
    let slope = d.b[0];
    for (i, &knot) in inner.iter().enumerate() {
        if i > 0 && inner.get(i - 1) == Some(&knot) {
            continue;
        }
        let p = (knot - d.a[0]) / slope;
        // a parameter whose s lies on the knot or above it (`above`), or on it or below it
        let side = |x: f64, above: bool| {
            st_of(d, x, x, x, x).is_ok_and(|(s, _)| if above { s.lo >= knot } else { s.hi <= knot })
        };
        let walk = |up: bool| {
            // up the parameter is up in s where the map rises
            let above = up == (slope > 0.0);
            let mut x = p;
            for _ in 0..STEPS {
                if x.is_finite() && side(x, above) {
                    return Some(x);
                }
                // a step of one or two ulps of the parameter, or of s over the slope where
                // that is larger (a parameter near zero with s far from it: an ulp of the
                // parameter moves s by less than its own ulp)
                let step = cmax(
                    x.abs().max(f64::MIN_POSITIVE) * f64::EPSILON,
                    knot.abs() * f64::EPSILON / slope.abs(),
                );
                x = if up { x + step } else { x - step };
            }
            None
        };
        if let (Some(lo), Some(hi)) = (walk(false), walk(true)) {
            cuts.push(lo);
            cuts.push(hi);
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    (d.swapped, cuts)
}

/// Whether the round `d` over its net `net` is read by its rows: the net's domain along s,
/// as [`st_of`] maps it, lies on the leader's knots. A map that takes an end of the net past
/// the leader's ends, even by a rounding (as a reparameterized round's or an offset's map
/// may), leaves a box there that no leaf holds and that the direct enclosure refuses (a box
/// past the leader's knots); such a round is read on its net. A linear law can use
/// its one polynomial span past its ends if the law permits extrapolation.
#[must_use]
pub fn on_the_leader(d: &GnDefFace<'_>, net: &Nurbs) -> bool {
    let (knots, p, n) = if d.swapped {
        (&net.v, net.q, net.nv)
    } else {
        (&net.u, net.p, net.nu)
    };
    let l = &d.leader;
    let (Some(&lo), Some(&hi), Some(&first), Some(&last)) =
        (knots.get(p), knots.get(n), l.u.get(l.p), l.u.get(l.n))
    else {
        return false;
    };
    st_of(d, lo, hi, lo, hi).is_ok_and(|(s, _)| s.lo >= first && s.hi <= last && d.law_covers(s))
}

/// Whether the round `d`'s feet stay on its supports' domains as its seeds lay them out (the
/// feet's `(u, v)` on each support over s, which every station's solve starts from): each
/// seed's control points, enclosed, inside its support's net's domain in every direction
/// the support's kind does not continue past it ([`super::super::certificate::EndContinuation`]).
/// A round whose feet run past such an end (a round across a cylinder's seam: a cylinder
/// continues along its lines only) has no definition the feet's enclosure proves there,
/// however short the part of s: a cell there is never proved on it and is cut again and
/// again (on `blend_seam_band`'s centred hole of radius 0.5, 6 003 refusals of a foot past
/// its support's end before the test was stopped at 902 s). Such a round is read on its net,
/// as one whose map leaves its leader's knots is ([`on_the_leader`]).
#[must_use]
pub fn feet_on_supports(d: &GnDefFace<'_>) -> bool {
    (0..2).all(|i| {
        let (Some(seed), Some(n), Some(ends)) = (d.def.seed(i), d.sup_n.get(i), d.ends.get(i))
        else {
            return false;
        };
        let Ok(c) = NurbsCurve::of(seed) else {
            return false;
        };
        let (u0, u1) = (knot(&n.u, n.p as isize), knot(&n.u, n.nu as isize));
        let (v0, v1) = (knot(&n.v, n.q as isize), knot(&n.v, n.nv as isize));
        c.pw.chunks_exact(4).all(|p| match *p {
            [xw, yw, _, w] => {
                let (x, y) = (Ivl::from(xw) / Ivl::from(w), Ivl::from(yw) / Ivl::from(w));
                (ends.u || (x.lo >= u0 && x.hi <= u1)) && (ends.v || (y.lo >= v0 && y.hi <= v1))
            }
            _ => false,
        })
    })
}

impl Proved {
    /// The partials over `s x t` (`s` inside the leaf) to total order `lk` in `(u, v)`
    /// (`s = a + b[0] p`, `t = a + b[1] q`, `(u, v) = (q, p)` where `swapped`); `None` where
    /// the weight is not proved positive over the box or an enclosure is not finite.
    ///
    /// # Errors
    ///
    /// A defect where two enclosures of one coefficient are disjoint ([`taylor_over`]).
    #[allow(clippy::too_many_arguments)]
    fn partials(
        &self,
        form: Option<&GnSectionForm>,
        (n, crossing): (usize, Crossing),
        s: Ivl,
        t: Ivl,
        lk: usize,
        b: [f64; 2],
        swapped: bool,
    ) -> Result<Option<Partials<Ivl>>> {
        let Some((centre, local, thumb)) = self.over_s(s - Ivl::from(self.mid))? else {
            return Ok(None);
        };
        let st = match (&local, form, thumb) {
            (Section::Arc(rows), _, _) => quotient(rows, t, lk),
            (Section::Form(jets), _, Some(w)) => varying_quotient(jets, n, crossing, &w, t, lk),
            (Section::Form(jets), Some(form), None) => form_quotient(jets, &centre, form, t, lk),
            (Section::Form(_), None, None) => None,
        };
        Ok(st.and_then(|st| scaled(&centre, &st, lk, b, swapped)))
    }
}

/// [`Proved::partials`] from the centre's coefficients over the box's s and the section's
/// about it over the box (`st[i][j]`, normalized in s and t).
fn scaled(
    centre: &Centre<OVER>,
    st: &[[[Ivl; 3]; OVER]; OVER],
    lk: usize,
    b: [f64; 2],
    swapped: bool,
) -> Option<Partials<Ivl>> {
    // to (u, v): d^i / dp^i = i! b^i times the normalized coefficient
    let fact = |slope: f64| {
        let mut m = [Ivl::from(1.0); OVER];
        let mut x = Ivl::from(1.0);
        for (i, slot) in m.iter_mut().enumerate().skip(1) {
            x = x * Ivl::from(slope) * Ivl::from(i as f64);
            *slot = x;
        }
        m
    };
    let (fs, ft) = (fact(b[0]), fact(b[1]));
    let mut out = Partials::with_order(lk);
    for (i, row) in st.iter().enumerate() {
        for (j, c) in row.iter().enumerate().take((lk + 1).saturating_sub(i)) {
            let scale = *fs.get(i)? * *ft.get(j)?;
            // the centre moves with s alone
            let mut c = *c;
            if j == 0 {
                for (x, m) in c.iter_mut().zip(centre) {
                    *x = *x + *m.get(i)?;
                }
            }
            let [x, y, z] = c.map(|x| x * scale);
            let (a, bb) = if swapped { (j, i) } else { (i, j) };
            out.set(a, bb, V3 { x, y, z });
        }
    }
    let finite = (0..=lk).all(|a| {
        (0..=lk - a).all(|bb| {
            let c = out.at(a, bb);
            c.x.is_finite() && c.y.is_finite() && c.z.is_finite()
        })
    });
    finite.then_some(out)
}

impl Proved {
    /// The centre's and the rows' coefficients at every s of `s_m + ds` ([`taylor_over`]),
    /// and the equal area thumbweight's; `None` where one is not finite.
    #[allow(clippy::type_complexity)]
    fn over_s(
        &self,
        ds: Ivl,
    ) -> Result<Option<(Centre<OVER>, Section<OVER>, Option<[Ivl; OVER]>)>> {
        let mut centre = self.centre_over;
        for (lq, aq) in centre.iter_mut().zip(&self.centre_at) {
            if taylor_over(lq, aq, ds, self.order)?.is_none() {
                return Ok(None);
            }
        }
        let mut local = self.over.clone();
        let finite = match (&mut local, &self.at) {
            (Section::Arc(lo), Section::Arc(at)) => all_over(
                lo.iter_mut()
                    .zip(at)
                    .flat_map(|(lj, aj)| lj.iter_mut().zip(aj)),
                ds,
                self.order,
            )?,
            (Section::Form(lo), Section::Form(at)) => all_over(
                lo.iter_mut()
                    .zip(at)
                    .flat_map(|(lj, aj)| lj.iter_mut().zip(aj)),
                ds,
                self.order,
            )?,
            _ => false,
        };
        let thumb = match &self.thumb {
            Some((at, over)) => {
                let mut w = *over;
                if taylor_over(&mut w, at, ds, self.order)?.is_none() {
                    return Ok(None);
                }
                Some(w)
            }
            None => None,
        };
        Ok(finite.then_some((centre, local, thumb)))
    }
}

/// A function's coefficients at every s of `s_m + ds`, in `over`, from those at `s_m` (`at`)
/// and those over the leaf (`over`, as given): each by Taylor's theorem about `s_m`, the top
/// term from the top coefficient's range over the leaf, met with its own range over the
/// leaf; the top one that range. `None` where one is not finite.
///
/// # Errors
///
/// A defect where the two are disjoint: both hold the coefficient, so one of them is not an
/// enclosure.
fn taylor_over(
    over: &mut [Ivl; OVER],
    at: &[Ivl; AT],
    ds: Ivl,
    order: usize,
) -> Result<Option<()>> {
    let Some(top) = over.get(order).copied() else {
        return Ok(None);
    };
    for (a, x) in over.iter_mut().enumerate().take(order) {
        // sum over i of C(i, a) c_i ds^(i - a), the last from the top's range
        let mut h = top.mul_f64(binom(order, a));
        for (i, c) in at.iter().enumerate().take(order).skip(a).rev() {
            h = h * ds + c.mul_f64(binom(i, a));
        }
        match meet(h, *x) {
            Some(z) => *x = z,
            None if h.lo <= h.hi && x.lo <= x.hi && cmax(h.lo, x.lo) > cmin(h.hi, x.hi) => {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::Defect {
                        why: "a leaf's Taylor form and its range of one row coefficient are \
                              disjoint: both enclose the coefficient over the box's s, so one \
                              of them is not an enclosure",
                    },
                ));
            }
            None => return Ok(None),
        }
    }
    Ok(Some(()))
}

/// The interval both `x` and `y` hold, `None` where they do not meet.
fn meet(x: Ivl, y: Ivl) -> Option<Ivl> {
    let z = Ivl::new(cmax(x.lo, y.lo), cmin(x.hi, y.hi));
    z.is_finite().then_some(z)
}

/// The square of every number in `x`.
fn square(x: Ivl) -> Ivl {
    let m = Ivl::new(x.mig(), x.mag());
    m * m
}

/// The normalized Taylor coefficients (`d^(i+j) / ds^i dt^j` over `i! j!`) of `A / W` (the
/// arc about the ball's centre) over the s of `rows` and every t of `t`, to total order `lk`,
/// about no point: `A`'s and
/// `W`'s coefficients from the rows and the quadratic Bernstein basis's, then the quotient's
/// by the recursion `W Q = A` (Piegl and Tiller, A4.4), with a point `c` near the box's
/// value taken out and put back so the recursion works on small numbers. `None` where `W` is
/// not proved positive over the box.
fn quotient(rows: &Rows<OVER>, t: Ivl, lk: usize) -> Option<[[[Ivl; 3]; OVER]; OVER]> {
    let (z, one) = (Ivl::from(0.0), Ivl::from(1.0));
    // B1 = 2 t (1 - t) = 1/2 - 2 (t - 1/2)^2, with the square taken as one
    let b1 = Ivl::from(0.5) - square(t - Ivl::from(0.5)).mul_f64(2.0);
    let basis: [[Ivl; 3]; 3] = [
        [square(one - t), b1, square(t)],
        [
            (one - t).mul_f64(-2.0),
            (one - t.mul_f64(2.0)).mul_f64(2.0),
            t.mul_f64(2.0),
        ],
        [one, Ivl::from(-2.0), one],
    ];
    let [h0, h1, h2] = rows;
    let w = h1.get(3)?;
    let w0 = *w.first()?;
    // W = 1 + (w - 1) B1, and over t in [0, 1] (B1 in [0, 1/2]) between 1 and w
    let mut denom = one + (w0 - one) * b1;
    if t.lo >= 0.0 && t.hi <= 1.0 {
        denom = meet(denom, Ivl::new(cmin(1.0, w0.lo), cmax(1.0, w0.hi)))?;
    }
    if !denom.is_positive() {
        return None;
    }
    // A's coefficient of order (i, j) (zero past j = 2), and W's
    let a_of = |i: usize, j: usize| -> Option<[Ivl; 3]> {
        let Some(bj) = basis.get(j) else {
            return Some([z; 3]);
        };
        let [c0, c1, c2] = *bj;
        let mut v = [z; 3];
        for (q, x) in v.iter_mut().enumerate() {
            let g = |h: &[[Ivl; OVER]; 4]| h.get(q).and_then(|r| r.get(i)).copied();
            *x = g(h0)? * c0 + g(h1)? * c1 + g(h2)? * c2;
        }
        Some(v)
    };
    let w_of = |i: usize, j: usize| -> Option<Ivl> {
        let Some(bj) = basis.get(j) else {
            return Some(z);
        };
        Some(match (i, j) {
            (0, 0) => denom,
            (0, _) => (w0 - one) * bj[1],
            _ => *w.get(i)? * bj[1],
        })
    };
    let a00 = a_of(0, 0)?;
    let c = a00.map(|x| {
        let c = x.mid() / denom.mid();
        Ivl::from(if c.is_finite() { c } else { 0.0 })
    });
    let inv = one / denom;
    let mut out = [[[z; 3]; OVER]; OVER];
    for i in 0..=lk.min(AT) {
        for j in 0..=(lk - i) {
            let (aij, wij) = (a_of(i, j)?, w_of(i, j)?);
            let mut v = aij;
            for (x, cq) in v.iter_mut().zip(c) {
                *x = *x - cq * wij;
            }
            for a in 0..=i {
                for bb in 0..=j.min(2) {
                    if a == 0 && bb == 0 {
                        continue;
                    }
                    let wab = w_of(a, bb)?;
                    let prev = *out.get(i - a)?.get(j - bb)?;
                    for (x, y) in v.iter_mut().zip(prev) {
                        *x = *x - y * wab;
                    }
                }
            }
            *out.get_mut(i)?.get_mut(j)? = v.map(|x| x * inv);
        }
    }
    let first = out.first_mut()?.first_mut()?;
    for (x, cq) in first.iter_mut().zip(c) {
        *x = *x + cq;
    }
    Some(out)
}

/// [`taylor_over`] on every pair of coefficients over the leaf and at its middle: whether
/// each is finite.
///
/// # Errors
///
/// As [`taylor_over`].
fn all_over<'a>(
    pairs: impl Iterator<Item = (&'a mut [Ivl; OVER], &'a [Ivl; AT])>,
    ds: Ivl,
    order: usize,
) -> Result<bool> {
    for (lq, aq) in pairs {
        if taylor_over(lq, aq, ds, order)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The normalized Taylor coefficients of a G^n section about the ball's centre over the s
/// of `jets` and every t of `t`, to total order `lk` (#13644): `sum_ik c_ik(s) phi_ik(t)`
/// with `phi_ik = G_ik / W`, whose coefficients in t over `t` follow from the form's rows'
/// and weights' ([`super::bern_taylor_over`]) by the recursion `W phi = G` (Piegl and
/// Tiller, A4.4), in interval arithmetic. The form is fixed, so `phi` depends on t alone
/// and the product separates. The feet are taken about the centre `m` since their weights
/// add up to `W`; in doubles they do so only to a few roundings, so the rows hold the
/// section as `EvaluateDefinition` makes it plus `m R / W`, `R = W - G_00 - G_10`, which is
/// taken off, `R`'s Bernstein coefficients enclosed as differences of the form's doubles
/// (a quotient of each foot's `phi` would lose what the two share, times the centre's size).
/// `None` where `W` is not proved positive over `t`.
fn form_quotient(
    jets: &[Jet<OVER>],
    centre: &Centre<OVER>,
    form: &GnSectionForm,
    t: Ivl,
    lk: usize,
) -> Option<[[[Ivl; 3]; OVER]; OVER]> {
    let z = Ivl::from(0.0);
    let lt = lk.min(AT);
    let w = bern_taylor_over(&form.w, t, lt);
    let w0 = *w.first()?;
    if !w0.is_positive() {
        return None;
    }
    let rows: Vec<&Vec<f64>> = form.g.iter().flatten().collect();
    if rows.len() != jets.len() {
        return None;
    }
    // the quotient by W of a polynomial's Taylor coefficients over t (W phi = G)
    let over_w = |g: &[Ivl]| -> Option<[Ivl; OVER]> {
        let mut phi = [z; OVER];
        for j in 0..=lt {
            let mut x = *g.get(j)?;
            for a in 1..=j {
                x = x - *w.get(a)? * *phi.get(j - a)?;
            }
            *phi.get_mut(j)? = x / w0;
        }
        Some(phi)
    };
    let mut out = [[[z; 3]; OVER]; OVER];
    for (jet, gk) in jets.iter().zip(rows) {
        let phi = over_w(&bern_taylor_over(gk, t, lt))?;
        for i in 0..=lt {
            for j in 0..=(lk - i).min(AT) {
                let (p, slot) = (*phi.get(j)?, out.get_mut(i)?.get_mut(j)?);
                for (x, c) in slot.iter_mut().zip(jet) {
                    *x = *x + *c.get(i)? * p;
                }
            }
        }
    }
    // R / W, R = W - G_00 - G_10 coefficient by coefficient
    let (g00, g10) = (form.g.first()?.first()?, form.g.get(1)?.first()?);
    let r: Vec<Ivl> = form
        .w
        .iter()
        .zip(g00)
        .zip(g10)
        .map(|((&wq, &a), &b)| Ivl::from(wq) - Ivl::from(a) - Ivl::from(b))
        .collect();
    if r.len() != form.w.len() {
        return None;
    }
    let rho = over_w(&bern_taylor_ivl_over(&r, t, lt))?;
    for i in 0..=lt {
        for j in 0..=(lk - i).min(AT) {
            let (f, slot) = (*rho.get(j)?, out.get_mut(i)?.get_mut(j)?);
            for (x, c) in slot.iter_mut().zip(centre) {
                *x = *x - *c.get(i)? * f;
            }
        }
    }
    Some(out)
}

/// The normalized Taylor coefficients of a G^n section of order `n` at the equal area
/// thumbweight about the ball's centre, over the s of `jets` and of `w` (the thumbweight's
/// coefficients there) and every t of `t`, to total order `lk` (#13644). The form's rows
/// `G_ik` and weights `W` over w's series ([`gn_form_t`]) are series in s of Bernstein
/// coefficients in t, so `N = sum_ik c_ik G_ik` and `W` both vary along s, and the quotient
/// `N / W` follows by the recursion `W Q = N` in s and t together (Piegl and Tiller, A4.4),
/// in interval arithmetic. `G_00 + G_10 = W` as polynomials in w, so with the feet taken
/// about the centre the section is the centre plus `N / W`, with no remainder to take off
/// ([`form_quotient`] takes off the one doubles leave). `None` where `W` is not proved
/// positive over the box.
fn varying_quotient(
    jets: &[Jet<OVER>],
    n: usize,
    crossing: Crossing,
    w: &[Ivl; OVER],
    t: Ivl,
    lk: usize,
) -> Option<[[[Ivl; 3]; OVER]; OVER]> {
    let z = Ivl::from(0.0);
    let ls = lk.min(TAY);
    let mut series = Tay::<Ivl>::zero();
    for (i, c) in w.iter().enumerate().take(TAY + 1) {
        series.set(i, *c);
    }
    let form = gn_form_t(n, crossing, series);
    // a row's coefficients by order in s, each by order in t over `t`
    let over_t = |b: &[Tay<Ivl>]| -> Vec<Vec<Ivl>> {
        (0..=ls)
            .map(|i| {
                let row: Vec<Ivl> = b.iter().map(|c| c.at(i)).collect();
                bern_taylor_ivl_over(&row, t, lk - i)
            })
            .collect()
    };
    let at =
        |m: &[Vec<Ivl>], i: usize, j: usize| m.get(i).and_then(|r| r.get(j)).copied().unwrap_or(z);
    let weights = over_t(&form.w);
    // W over the box, its lower end kept by the hull of its Bernstein coefficients there
    let range: Vec<Ivl> = form.w.iter().map(|c| c.at(0)).collect();
    let w00 = at(&weights, 0, 0);
    let w00 = match bern_range_over(&range, t) {
        Some(r) => meet(w00, r)?,
        None => w00,
    };
    if !w00.is_positive() {
        return None;
    }
    let rows: Vec<&Vec<Tay<Ivl>>> = form.g.iter().flatten().collect();
    if rows.len() != jets.len() {
        return None;
    }
    // N = sum_ik c_ik G_ik
    let mut num = [[[z; 3]; OVER]; OVER];
    for (jet, gk) in jets.iter().zip(rows) {
        let g = over_t(gk);
        for i in 0..=ls {
            for j in 0..=(lk - i) {
                let slot = num.get_mut(i)?.get_mut(j)?;
                for (x, c) in slot.iter_mut().zip(jet) {
                    for l in 0..=i {
                        *x = *x + *c.get(l)? * at(&g, i - l, j);
                    }
                }
            }
        }
    }
    // W Q = N, by ascending order in s, then in t
    let mut out = [[[z; 3]; OVER]; OVER];
    for i in 0..=ls {
        for j in 0..=(lk - i) {
            let mut v = *num.get(i)?.get(j)?;
            for a in 0..=i {
                for bb in 0..=j {
                    if a == 0 && bb == 0 {
                        continue;
                    }
                    let wab = at(&weights, a, bb);
                    let prev = *out.get(i - a)?.get(j - bb)?;
                    for (x, y) in v.iter_mut().zip(prev) {
                        *x = *x - y * wab;
                    }
                }
            }
            *out.get_mut(i)?.get_mut(j)? = v.map(|x| x / w00);
        }
    }
    Some(out)
}

/// The leaves of the net's piece `kk` along s: its s cut at the leader's knots, each part
/// proved ([`prove`]) or halved, at most [`MAX_DEPTH`] times, in ascending s.
fn build_leaves(k: &Kernel, d: &mut GnDefFace<'_>, net: &Nurbs, kk: usize) -> Result<Vec<Leaf>> {
    let knots = if d.swapped { &net.v } else { &net.u };
    let (Some(&k0), Some(&k1)) = (knots.get(kk), knots.get(kk + 1)) else {
        return Ok(Vec::new());
    };
    // the piece's s as a box's (rounded the same way), so every box in it is in it
    let (s, _) = st_of(d, k0, k1, k0, k1)?;
    let piece = proving(def_piece_at(k, d, net, kk))?;
    let mut out = Vec::new();
    for (part, leader) in leader_parts(d, s)? {
        let mut stack = vec![(part, 0)];
        while let Some((s, depth)) = stack.pop() {
            k.check_cancelled(OP)?;
            let rows = match &piece {
                Some(piece) => prove(k, d, net, kk, piece, s, leader)?,
                None => None,
            };
            let m = s.mid();
            if rows.is_none() && piece.is_some() && depth < MAX_DEPTH && s.lo < m && m < s.hi {
                stack.push((Ivl::new(m, s.hi), depth + 1));
                stack.push((Ivl::new(s.lo, m), depth + 1));
                continue;
            }
            out.push(Leaf {
                s,
                leader,
                rows,
                depth,
                firm: false,
            });
        }
    }
    Ok(out)
}

/// `r`'s value, `None` where it failed to prove (a narrower box may); a defect and a
/// caller's stop (cancel or fuel) as they come.
fn proving<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(x) => Ok(Some(x)),
        Err(e) if e.is_defect() || e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The rows of the leaf `s` (on the leader's piece `leader`, in the net's piece `kk`, whose
/// middle station `piece` seeds the feet): `None` where the feet are not proved over it or
/// at its middle, the definition is not smooth over it, or the arc is not one.
fn prove(
    k: &Kernel,
    d: &GnDefFace<'_>,
    net: &Nurbs,
    kk: usize,
    piece: &DefPiece,
    s: Ivl,
    leader: usize,
) -> Result<Option<Proved>> {
    let mid = s.mid();
    let Some(at_mid) = feet(k, d, net, kk, piece, Ivl::from(mid), leader, AT - 1)? else {
        return Ok(None);
    };
    let Some(over) = feet(k, d, net, kk, piece, s, leader, AT)? else {
        return Ok(None);
    };
    let coeff = |v: &VSer<Ivl>, q: usize, i: usize, kk: usize| {
        v.a.get(q).map_or_else(Ivl::whole, |x| x.at(i, kk))
    };
    let [m0, m1, mc] = series(&at_mid);
    let [w0, w1, wc] = series(&over);
    let order = d.max_partials_order();
    // the equal area thumbweight at the middle and over the leaf, from the cosine of the
    // ball's radii in its Taylor form at the middle (the feet's and the centre's absolute
    // ranges over the leaf would lose the travel they share)
    let thumb = match &d.area {
        Some(cells) => {
            let mut cells = cells.clone();
            let (fm, vm) = (&at_mid.f, &at_mid.v);
            let x_at = gn_wedge_cos_over(fm, vm, fm, vm, d.r, Ivl::from(0.0));
            let x_over = gn_wedge_cos_over(&over.f, &over.v, fm, vm, d.r, s - Ivl::from(mid));
            let (Some(w_at), Some(w_over)) = (
                equal_area_w(k, &mut cells, d.n, &x_at)?,
                equal_area_w(k, &mut cells, d.n, &x_over)?,
            ) else {
                return Ok(None);
            };
            let zero = Ivl::from(0.0);
            Some((
                from_fn(|i| if i < order { w_at.at(i) } else { zero }),
                from_fn(|i| if i <= order { w_over.at(i) } else { zero }),
            ))
        }
        None => None,
    };
    let coeff_at = |v: &VSer<Ivl>, q, i, kk, derivative: bool| {
        if derivative {
            coeff(v, q, i + 1, kk).mul_f64((i + 1) as f64)
        } else {
            coeff(v, q, i, kk)
        }
    };
    let mid_coeffs = |v: &VSer<Ivl>, q, kk, derivative| {
        from_fn(|i| {
            if i < order {
                coeff_at(v, q, i, kk, derivative)
            } else {
                Ivl::from(0.0)
            }
        })
    };
    let at_k = |v: &VSer<Ivl>, kk, derivative| -> [TayN<Ivl, AT>; 3] {
        from_fn(|q| TayN {
            c: mid_coeffs(v, q, kk, derivative),
        })
    };
    let delta = (s - Ivl::from(mid)).mag();
    let tm_k = |vm: &VSer<Ivl>, vo: &VSer<Ivl>, kk, derivative| -> [TayN<TmN<MODEL>, OVER>; 3] {
        from_fn(|q| {
            let c = mid_coeffs(vm, q, kk, derivative);
            centred_tm_n(&c, coeff_at(vo, q, order, kk, derivative), order, delta)
        })
    };
    let (centre_at, centre_tm) = (at_k(mc, 0, false), tm_k(mc, wc, 0, false));
    let (at, over) = if d.form.is_none() && d.area.is_none() {
        let tangent_at = d.law.as_ref().map(|_| at_k(mc, 0, true));
        let tangent_tm = d.law.as_ref().map(|_| tm_k(mc, wc, 0, true));
        let (Some(at), Some(over)) = (
            rows_about(
                &at_k(m0, 0, false),
                &at_k(m1, 0, false),
                &centre_at,
                tangent_at.as_ref(),
            ),
            rows_about(
                &tm_k(m0, w0, 0, false),
                &tm_k(m1, w1, 0, false),
                &centre_tm,
                tangent_tm.as_ref(),
            ),
        ) else {
            return Ok(None);
        };
        (
            Section::Arc(pack(at, |x| x)),
            Section::Arc(pack(over, |x| x.range())),
        )
    } else {
        // the jets c_ik, the feet (k = 0) less the centre, taken on the models where they
        // share its travel
        let mut at = Vec::new();
        let mut over = Vec::new();
        for (vm, vo) in [(m0, w0), (m1, w1)] {
            for kk in 0..=d.n {
                let (mut a, mut o) = (at_k(vm, kk, false), tm_k(vm, vo, kk, false));
                if kk == 0 {
                    for ((aq, oq), (ca, co)) in a
                        .iter_mut()
                        .zip(o.iter_mut())
                        .zip(centre_at.iter().zip(&centre_tm))
                    {
                        *aq = *aq - *ca;
                        *oq = *oq - *co;
                    }
                }
                at.push(a.map(|x| x.c));
                over.push(o.map(|x| x.c.map(|c| c.range())));
            }
        }
        (Section::Form(at), Section::Form(over))
    };
    let centre_at: Centre<AT> = centre_at.map(|x| x.c);
    let centre_over: Centre<OVER> = centre_tm.map(|x| x.c.map(|c| c.range()));
    let finite = centre_at.iter().flatten().all(|x| x.is_finite())
        && centre_over.iter().flatten().all(|x| x.is_finite())
        && at.coefficients().all(|x| x.is_finite())
        && over.coefficients().all(|x| x.is_finite())
        && thumb
            .iter()
            .all(|(a, o)| a.iter().chain(o).all(|x| x.is_finite()));
    // the arc's chord (its end rows' difference) and the centre's speed, at the middle
    let middle = |c: Option<&Ivl>| c.map_or(f64::NAN, |x| x.mid());
    let Some((h0, h2)) = at.rails() else {
        return Ok(None);
    };
    let chord = h0.iter().zip(h2).take(3).fold(0.0_f64, |sum, (a, b)| {
        let d = middle(b.first()) - middle(a.first());
        sum + d * d
    });
    let speed = centre_at.iter().fold(0.0_f64, |sum, c| {
        let d = middle(c.get(1));
        sum + d * d
    });
    // (where both are zero, no width of s: the box's extent across the arc halves no leaf)
    let across = crate::geom::vector3d::sqrt(chord) / crate::geom::vector3d::sqrt(speed);
    let across = if across.is_nan() {
        f64::INFINITY
    } else {
        across
    };
    // the speed the round moves at along s: the centre's or a rail's about it, the largest
    let rail = |h: &[[Ivl; AT]]| {
        h.iter().take(3).fold(0.0_f64, |sum, c| {
            let d = middle(c.get(1));
            sum + d * d
        })
    };
    let moves = crate::geom::vector3d::sqrt(cmax(speed, cmax(rail(h0), rail(h2))));
    // The top term's contribution to the first partial along s at the leaf's ends.
    let top = |c: &[Ivl; OVER]| c.get(order).map_or(f64::NAN, |x| x.mag());
    let largest = centre_over
        .iter()
        .chain(over.points())
        .fold(0.0_f64, |m, c| cmax(m, top(c)));
    let mut term = order as f64 * largest;
    for _ in 1..order {
        term *= delta;
    }
    let resolved = term <= RESOLVED * moves;
    Ok(finite.then_some(Proved {
        mid,
        order,
        centre_at,
        centre_over,
        at,
        over,
        thumb,
        across,
        resolved,
    }))
}

/// The arc's rows about the ball's centre `m` ([`arc_rows`] of the rails less the centre,
/// about the origin): the difference is taken in the ring, so on Taylor models it keeps
/// what a rail and the centre share.
fn rows_about<S: TayScalar + GnScalar, const N: usize>(
    rho1: &[TayN<S, N>; 3],
    rho2: &[TayN<S, N>; 3],
    m: &[TayN<S, N>; 3],
    tangent: Option<&[TayN<S, N>; 3]>,
) -> Option<ArcRows<S, N>> {
    let less = |rho: &[TayN<S, N>; 3]| -> [TayN<S, N>; 3] {
        let mut out = *rho;
        for (x, c) in out.iter_mut().zip(m) {
            *x = *x - *c;
        }
        out
    };
    let r1 = less(rho1);
    let offset = match tangent {
        Some(tangent) => touch_offset(&r1, tangent)?,
        None => [TayN::zero(); 3],
    };
    arc_rows(&r1, &less(rho2), &offset, [0.0; 3])
}

/// An enclosure's rails' and the ball centre's series.
fn series(e: &Enclosure) -> [&VSer<Ivl>; 3] {
    let [f0, f1] = &e.f;
    [f0, f1, &e.v]
}

/// A leaf's arc rows as their coefficients' ranges, by row, component and order.
fn pack<S: Copy, const N: usize>((h, w): ArcRows<S, N>, range: impl Fn(S) -> Ivl) -> Rows<N> {
    let mut out = [[[Ivl::whole(); N]; 4]; 3];
    for ((row, hj), wj) in out.iter_mut().zip(&h).zip(&w) {
        for (slot, src) in row.iter_mut().zip(hj.iter().chain(core::iter::once(wj))) {
            for (x, c) in slot.iter_mut().zip(src.c) {
                *x = range(c);
            }
        }
    }
    out
}

/// The feet's enclosure over `s` (on the leader's piece `leader`) to order `lk` in s, as
/// the definition's partials take it ([`super::partials_on`]), seeded from the net's piece
/// `kk`'s middle station; where it is not proved, or its feet's box crosses a face's knot
/// line (the definition there only as smooth as the face, which Taylor's theorem does not
/// take), on the faces' pieces that station holds, continued ([`held`]). `None` where
/// neither is proved.
#[allow(clippy::too_many_arguments)]
fn feet(
    k: &Kernel,
    d: &GnDefFace<'_>,
    net: &Nurbs,
    kk: usize,
    piece: &DefPiece,
    s: Ivl,
    leader: usize,
    lk: usize,
) -> Result<Option<Enclosure>> {
    // the feet at the ends of s, guessed from the piece's middle
    let [x0, x1, x2] = piece.ax;
    let mut at = SpanAt {
        s,
        xa: [0.0; 4],
        xb: [0.0; 4],
        ku: [0; 2],
        kv: [0; 2],
        leader: Some(leader),
        piecewise: true,
    };
    let (da, db) = (s.lo - piece.s, s.hi - piece.s);
    for (q, (xa, xb)) in at.xa.iter_mut().zip(at.xb.iter_mut()).enumerate() {
        let c = |x: &[f64; 4]| x.get(q).copied().unwrap_or(f64::NAN);
        let (c0, c1, c2) = (c(&x0), c(&x1), c(&x2));
        *xa = c0 + da * (c1 + da * c2);
        *xb = c0 + db * (c1 + db * c2);
    }
    let [n0, n1] = &d.sup_n;
    let got = gn_enclose_over_using(
        k,
        [n0, n1],
        &d.leader,
        &at,
        d.r,
        d.side,
        d.n,
        lk,
        d.enclosure_law(),
        None,
        d.ends,
        lk,
    );
    if let Some(e) = proving(got)?.flatten() {
        let crossed = d
            .sup_n
            .iter()
            .zip(d.ends)
            .enumerate()
            .any(|(f, (n, ends))| {
                let x = |i: usize| e.x.get(i).map_or_else(Ivl::whole, |x| x.at(0, 0));
                crosses(&n.u, n.p, n.nu, x(2 * f), ends.u)
                    || crosses(&n.v, n.q, n.nv, x(2 * f + 1), ends.v)
            });
        if !crossed {
            return Ok(Some(e));
        }
    }
    if d.law.is_some() {
        return Ok(None);
    }
    held(k, d, net, kk, piece, at, lk)
}

/// Whether `x` lies on more than one piece of `knots` ([`crosses_a_knot`]), its part past
/// an end left out in a direction the support's kind `continues` (`EndContinuation`): there
/// the end piece continued is the face, the same polynomial, and the feet were enclosed on
/// it.
fn crosses(knots: &[f64], p: usize, n: usize, x: Ivl, continues: bool) -> bool {
    if x.lo.is_nan() || x.hi.is_nan() || x.lo > x.hi {
        return true;
    }
    let (lo, hi) = if continues {
        let (first, last) = (knot(knots, p as isize), knot(knots, n as isize));
        (cmin(cmax(x.lo, first), last), cmax(cmin(x.hi, last), first))
    } else {
        (x.lo, x.hi)
    };
    crosses_a_knot(knots, p, n, lo, hi)
}

/// The feet over `at` on the faces' pieces the net's piece `kk`'s middle station holds,
/// continued, for a part whose piecewise feet's box ([`feet`]) is too wide to stay off a
/// knot line: the definition as [`super::on_the_held_pieces`] reads it (T-4812). Between
/// two of the net's knots the feet stay on those pieces (the station invariant: the net
/// has a station wherever a foot crosses a face's knot line, which a net the kernel builds
/// keeps), so they are roots of the continued system, whose root Krawczyk's operator
/// proves unique in the box. A foot's box is not asked to lie inside its piece: at a
/// station the foot is on the knot, and its box, however narrow, reaches past it. `None`
/// where it is not proved, the part's middle is outside the net's piece, or a foot's box
/// misses its own piece (a root off the piece is not on the face).
#[allow(clippy::too_many_arguments)]
fn held(
    k: &Kernel,
    d: &GnDefFace<'_>,
    net: &Nurbs,
    kk: usize,
    piece: &DefPiece,
    mut at: SpanAt,
    lk: usize,
) -> Result<Option<Enclosure>> {
    let knots = if d.swapped { &net.v } else { &net.u };
    let (Some(&k0), Some(&k1)) = (knots.get(kk), knots.get(kk + 1)) else {
        return Ok(None);
    };
    let (e0, e1) = (d.a[0] + d.b[0] * k0, d.a[0] + d.b[0] * k1);
    let m = at.s.mid();
    if !(m >= cmin(e0, e1) && m <= cmax(e0, e1)) {
        return Ok(None);
    }
    let [x0, _, _] = piece.ax;
    let [u0, v0, u1, v1] = x0;
    let [n0, n1] = &d.sup_n;
    at.piecewise = false;
    at.ku = [span(&n0.u, n0.p, n0.nu, u0), span(&n1.u, n1.p, n1.nu, u1)];
    at.kv = [span(&n0.v, n0.q, n0.nv, v0), span(&n1.v, n1.q, n1.nv, v1)];
    let got = gn_enclose_over_using(
        k,
        [n0, n1],
        &d.leader,
        &at,
        d.r,
        d.side,
        d.n,
        lk,
        d.closes.as_ref(),
        None,
        d.ends,
        lk,
    );
    let Some(e) = proving(got)?.flatten() else {
        return Ok(None);
    };
    let own = d.sup_n.iter().enumerate().all(|(f, n)| {
        let x = |i: usize| e.x.get(i).map_or_else(Ivl::whole, |x| x.at(0, 0));
        let (xu, xv) = (x(2 * f), x(2 * f + 1));
        let ku = at.ku.get(f).copied().unwrap_or(0) as isize;
        let kv = at.kv.get(f).copied().unwrap_or(0) as isize;
        xu.lo <= knot(&n.u, ku + 1)
            && xu.hi >= knot(&n.u, ku)
            && xv.lo <= knot(&n.v, kv + 1)
            && xv.hi >= knot(&n.v, kv)
    });
    Ok(own.then_some(e))
}
