//! The field path: where one patch has an analytic surface S, the intersection
//! is the zero set of g = `f_S`(P(s, t)) on the other patch P's own parameters,
//! and it is found there, in two unknowns, instead of by subdividing both.
//!
//! Each Bézier piece of P gets g as a Bernstein polynomial (`field::compose`),
//! and its square is cut into cells:
//!  - g of one sign on a cell: no intersection there (a proof by coefficients);
//!  - ∂g/∂t of one sign: on every line s = const g has at most one zero, so the
//!    zero set in the cell is a graph t(s) over intervals of s, ends on the
//!    cell's edges, found from the edges' roots; each of its points is the root
//!    of g(s, ·), bracketed, so a trace cannot jump to another branch (and alike
//!    with s and t swapped);
//!  - neither: the cell may hold a critical point of g (∇g = 0), where the
//!    surfaces touch if g is zero there. When the Hessian's determinant has one
//!    sign over the cell and ∇g winds once around its boundary, the cell holds
//!    exactly one, nondegenerate (`critical`): an extremum is a touch point or
//!    proves the cell clear, a saddle a crossing of two branches (`contact`).
//!    Where g is convex along one parameter's lines, or its third or fourth
//!    derivative along them has one sign, the curve of its extrema along them
//!    is a tangent curve, two branches, or none, as proved on its chords
//!    (`valley`, `contact_curve`). Otherwise the cell is halved, until smaller
//!    than the resolution, where nothing proved: refused.
//!
//! Points of the other patch Q come from inverting each point onto Q
//! (`invert::Side`), and Q's domain clips the curves.

use crate::patches::coincide::{sample_points, Spacing};
use crate::patches::field::{
    casteljau, compose_plane, elevate1, restrict1_into, roots, split1, Bern, Field,
};
use crate::patches::intersect::{Arc, CurveKind, CurvePoint, Param};
use crate::patches::invert::{
    edges_exact_equal, exact_hom_eq, exact_prod_eq, proj_chart_inverse, proj_krawczyk_alpha,
    two_prod_exact, BoundaryCarriers, EdgeCarrier, Side,
};
use crate::patches::patch::Patch;
use crate::patches::piece::{
    add_dn, add_up, boxes_apart, cross, curve_at, curve_deriv_bounds_with_err, curve_eval_ivl,
    curve_hom_cartesian_err, curve_hull, div_dn, div_up, dot, hom_proj_ivl, mul_dn, mul_up,
    next_dn_1ulp, next_up_1ulp, norm, restrict_curve_with_err, scale, slab_apart,
    split_curve_with_err, sub, sub_dn, sub_up, HIvl, Piece, H, V3,
};
use crate::patches::small::{solve_damped, System};
use crate::patches::Error;
use solidcore::math::det;

/// What the field path takes from the run.
pub(crate) struct Settings {
    pub resolution: f64,
    /// The gap below which surfaces apart at an extremum of g still touch there.
    pub contact: f64,
    pub spacing: Spacing,
    /// Contact curves of third and fourth order may be traced (`contact_curve`):
    /// they read g's third and fourth derivatives, which a local field bounds
    /// no error of.
    pub contacts: bool,
}

/// Which patch is parametric and which surface implicit: (A parametric, S of
/// B) or (B parametric, S of A), or None when neither has an implicit form.
/// The implicit side is the one with a collapsed edge (a pole stays out of
/// the parameters traced), then the one of lower degree, then B.
fn roles<'f>(
    a: &Patch,
    fa: Option<Field<'f>>,
    b: &Patch,
    fb: Option<Field<'f>>,
) -> Option<(bool, Field<'f>)> {
    match (fa, fb) {
        (None, None) => None,
        (None, Some(sb)) => Some((true, sb)),
        (Some(sa), None) => Some((false, sa)),
        (Some(sa), Some(sb)) => {
            let rank = |patch: &Patch, s: &Field| (!patch.has_collapsed_edge(), s.degree());
            Some(if rank(a, &sa) < rank(b, &sb) {
                (false, sa)
            } else {
                (true, sb)
            })
        }
    }
}

/// The intersection of patches a and b by the field path: Some(arcs, oriented
/// along nA × nB, isolated touch points, and the points where branches cross)
/// when it applies and resolves, None when it does not (neither patch has an
/// implicit form, or a cell it cannot resolve), the caller then subdividing
/// both patches as before. `fa` and `fb` are the patches' implicit forms;
/// `pa` and `pb` are the patches' Bézier pieces.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn trace_pair_with_hom(
    a: &Patch,
    ia: usize,
    fa: Option<Field>,
    pa: &[Piece],
    hom_a: Option<(&[H], &[HIvl])>,
    b: &Patch,
    ib: usize,
    fb: Option<Field>,
    pb: &[Piece],
    hom_b: Option<(&[H], &[HIvl])>,
    settings: &Settings,
) -> Result<Option<(Vec<Arc>, Vec<CurvePoint>, Vec<V3>)>, Error> {
    let Some((p_is_a, field)) = roles(a, fa, b, fb) else {
        return Ok(None);
    };
    let surf = &field;
    let (q, iq, p_pieces, q_pieces, q_hom) = if p_is_a {
        (b, ib, pa, pb, hom_b)
    } else {
        (a, ia, pb, pa, hom_a)
    };
    let side = Side::with_hom_pieces(q, iq, q_pieces.to_vec(), q_hom)?;
    let carriers = side.boundary_carriers();
    // Only pieces whose boxes meet the other patch's are composed: a 31 x 31
    // span plane against a sphere (ssi-corpus c9n_many_spans_plane_sphere) has
    // 961 pieces and a circle crossing a few dozen. Build `q_box` from `q_pieces`
    // bounds so preprocessing `hom_cartesian_err()` is rigorously included.
    let mut q_box = [
        f64::INFINITY,
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for qp in q_pieces {
        let qb = qp.bounds();
        for k in 0..3 {
            if let (Some(dst_lo), Some(&src_lo)) = (q_box.get_mut(k), qb.get(k)) {
                *dst_lo = dst_lo.min(src_lo);
            }
            if let (Some(dst_hi), Some(&src_hi)) = (q_box.get_mut(k + 3), qb.get(k + 3)) {
                *dst_hi = dst_hi.max(src_hi);
            }
        }
    }
    let pad = 1e-9
        * norm([
            q_box[3] - q_box[0],
            q_box[4] - q_box[1],
            q_box[5] - q_box[2],
        ]);
    let mut arcs = Vec::new();
    let mut points = Vec::new();
    let mut vertices = Vec::new();
    for piece in p_pieces {
        if boxes_apart(piece.bounds(), &q_box, pad) {
            continue;
        }
        let Some((raw_g, scale)) = surf.compose(piece) else {
            return Ok(None);
        };
        let (g, poles) = divide_poles(piece, raw_g.clone(), scale);
        let Some(found) = cells(piece, g, scale, surf, settings, None) else {
            return Ok(None);
        };
        let ctx = Emit::new(
            piece,
            &side,
            p_is_a,
            &settings.spacing,
            None,
            None,
            None,
            Some(surf),
            Some((&raw_g, scale, None)),
            &carriers,
            pad,
        );
        let Some((more, touches, met)) = emit_found(&ctx, &found, surf, poles) else {
            return Ok(None);
        };
        arcs.extend(more);
        points.extend(touches);
        vertices.extend(met);
    }
    Ok(Some((arcs, points, vertices)))
}

/// A piece's arcs, touch points and vertices from its cells. Returns `None`
/// when any sweep's domain-boundary clipping hits an unresolved event so the
/// caller falls back cleanly instead of guessing.
#[allow(clippy::type_complexity)]
fn emit_found(
    ctx: &Emit,
    found: &Found,
    surf: &Field,
    poles: Vec<(V3, (f64, f64))>,
) -> Option<(Vec<Arc>, Vec<CurvePoint>, Vec<V3>)> {
    let piece = ctx.piece;
    let (mut arcs, mut points, mut vertices) = (Vec::new(), Vec::new(), Vec::new());
    for sweep in &found.sweeps {
        let allow_tol_contact = sweep.from_zero_edge && ctx.local.is_none();
        arcs.extend(ctx.emit(sweep, true, allow_tol_contact)?.into_iter().map(
            |(points, is_exact)| Arc {
                kind: if is_exact {
                    CurveKind::Crossing
                } else {
                    CurveKind::ToleranceContact
                },
                points,
            },
        ));
    }
    for sweep in &found.tangents {
        let allow_tol_contact = ctx.local.is_none();
        arcs.extend(ctx.emit(sweep, false, allow_tol_contact)?.into_iter().map(
            |(points, is_exact)| Arc {
                kind: if is_exact {
                    CurveKind::Tangent
                } else {
                    CurveKind::ToleranceContact
                },
                points,
            },
        ));
    }
    points.extend(
        found
            .touches
            .iter()
            .filter_map(|&(s, t)| ctx.contact_point(s, t, surf)),
    );
    vertices.extend(
        found
            .meets
            .iter()
            .filter_map(|&(s, t)| ctx.contact_point(s, t, surf))
            .map(|q| q.p),
    );
    // A pole on the other surface where arcs end: they meet there (two
    // branches crossing at the pole leave its edge at different s). One no
    // arc ends at touches the surface there alone: an isolated point, when
    // it is on the other patch (two shells touching at their poles, the
    // field zero to second order along the edge and both factors divided
    // out, ssi-corpus y23_fig1g_three_points).
    let near = 1e-9
        * norm(sub(
            [piece.bounds()[3], piece.bounds()[4], piece.bounds()[5]],
            [piece.bounds()[0], piece.bounds()[1], piece.bounds()[2]],
        ));
    for (pole, (s, t)) in poles {
        if arcs.iter().any(|arc: &Arc| {
            [arc.points.first(), arc.points.last()]
                .into_iter()
                .flatten()
                .any(|end| norm(sub(end.p, pole)) <= near)
        }) {
            vertices.push(pole);
        } else if let Some(q) = ctx.contact_point(s, t, surf) {
            points.push(q);
        }
    }
    for (x, ends) in &found.crossings {
        let Some(center) = ctx.contact_point(x.0, x.1, surf) else {
            continue;
        };
        let segments = ctx.crossing(center, ends);
        if !segments.is_empty() {
            vertices.push(center.p);
        }
        arcs.extend(segments.into_iter().map(|points| Arc {
            kind: CurveKind::Crossing,
            points,
        }));
    }
    Some((arcs, points, vertices))
}

/// The order of a local field's polynomial.
const LOCAL_ORDER: usize = 6;

/// The field path on a pair of pieces where neither patch has an implicit
/// form: A's piece traced against B's on a local field (`taylor`), the
/// separation of A from B along A's normal at the piece's middle, as one
/// polynomial over the piece (grown by `GROW`, the square `critical` reads)
/// with proved bounds on its value's, gradient's and Hessian's errors. The
/// cells read the value's band as their scale, and the derivatives' bands at
/// each cell's width for the tests of derivatives' signs (`Cell::dscale`). One
/// polynomial over the piece, so its cells never disagree; the polynomial
/// proves, and every point emitted is placed on the surfaces themselves
/// (inverted onto B, clipped to B's piece: a neighboring pair owns the rest).
/// None when the field cannot be proved over the piece (too large: the pair
/// is halved instead) or a cell is unresolved.
#[allow(clippy::type_complexity)]
pub(crate) fn trace_local(
    a: &Piece,
    b: &Piece,
    side: &Side,
    settings: &Settings,
) -> Option<(Vec<Arc>, Vec<CurvePoint>, Vec<V3>)> {
    let dir = crate::patches::taylor::normal(a, 0.5, 0.5);
    let start = [(0.5, 0.5), (0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
        .iter()
        .find_map(|&(u, v)| {
            crate::patches::taylor::separation(a, b, dir, (0.5, 0.5), (u, v, 0.0))
        })?;
    let grown = (-GROW, 1.0 + GROW, -GROW, 1.0 + GROW);
    let local = crate::patches::taylor::local_field(a, b, dir, grown, start, LOCAL_ORDER)?;
    let (lo, hi) = (GROW / (1.0 + 2.0 * GROW), (1.0 + GROW) / (1.0 + 2.0 * GROW));
    let raw_g = local.g.restrict(lo, hi, lo, hi);
    // The value's band as the cells' scale; the derivatives' at each cell's width.
    let scale = local.band / CLEAR;
    let field = Field::Local(b, dir);
    let local_settings = Settings {
        resolution: settings.resolution,
        contact: settings.contact,
        spacing: Spacing {
            max_step: settings.spacing.max_step,
            max_sag: settings.spacing.max_sag,
        },
        contacts: false,
    };
    let (g, poles) = divide_poles(a, raw_g.clone(), scale);
    let found = cells(
        a,
        g,
        scale,
        &field,
        &local_settings,
        Some((local.gradient, local.hessian)),
    )?;
    // In `trace_local`, clip directly against B's exact 3D boundary edges rather
    // than composing planes against the Taylor field `g_T`, so Taylor remainder
    // cannot shift or erase grazing boundary entries.
    let carriers = BoundaryCarriers {
        planes: Vec::new(),
        edges: (0..4)
            .map(|e| EdgeCarrier {
                curve: b.edge(e),
                min_stretch: side.certified_subpiece_edge_min_stretch(b, e),
                side_edge: e,
                piece_idx: None,
                exact_from_patch: b.is_exact_from_patch(),
                hom_err_3d: b.hom_cartesian_err().unwrap_or(f64::INFINITY),
                hom_err: b.edge_hom_err(e),
                c_err: b.edge_c_err(e),
            })
            .collect(),
    };
    let pad = 1e-9 * a.size().max(b.size()).max(1.0);
    let ctx = Emit::new(
        a,
        side,
        true,
        &settings.spacing,
        Some([b.u0, b.u1, b.v0, b.v1]),
        Some((b, dir)),
        Some((local.gradient, local.hessian)),
        None,
        Some((&raw_g, raw_g.max_abs(), Some(local.band))),
        &carriers,
        pad,
    );
    emit_found(&ctx, &found, &field, poles)
}

/// g with the factor of each collapsed edge of the piece (a pole) divided out
/// where the pole lies on the surface, and those poles. There g is zero along
/// the whole edge, one point in space: every cell beside it is a tangency to
/// the cell test, and two branches crossing at the pole cross there in the
/// parameters too (ssi-corpus `y23_t3_ex3_torus_ellipsoid`, an ellipsoid's pole
/// on a torus). Divided out, the branches leave the edge apart. An edge that
/// is a curve on the surface is not divided: it is part of the zero set.
/// Each pole with the piece-local (s, t) of its edge's middle.
#[allow(clippy::type_complexity)]
fn divide_poles(piece: &Piece, mut g: Bern, scale: f64) -> (Bern, Vec<(V3, (f64, f64))>) {
    let mut poles = Vec::new();
    for e in 0..4 {
        let edge: Vec<V3> = piece
            .edge(e)
            .iter()
            .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
            .collect();
        let collapsed = edge.windows(2).all(|w| match w {
            [a, b] => a
                .iter()
                .zip(b)
                .all(|(x, y)| (x - y).abs() <= 1e-12 * (1.0 + x.abs())),
            _ => true,
        });
        if !collapsed {
            continue;
        }
        let mut divided = false;
        while (if e < 2 { g.du } else { g.dv }) > 0
            && g.edge(e).iter().all(|x| x.abs() <= 1e-11 * scale)
        {
            g = g.divide_edge(e);
            divided = true;
        }
        if divided {
            let at = match e {
                0 => (0.0, 0.5),
                1 => (1.0, 0.5),
                2 => (0.5, 0.0),
                _ => (0.5, 1.0),
            };
            if let Some(&pole) = edge.first() {
                poles.push((pole, at));
            }
        }
    }
    (g, poles)
}

/// A cell of a piece's square [s0, s1] × [t0, t1], with g over it as a Bernstein polynomial on its own [0, 1]^2.
struct Cell {
    s0: f64,
    s1: f64,
    t0: f64,
    t1: f64,
    g: Bern,
    depth: u32,
    /// Proved free of critical points of g: halving resolves it, however small
    /// it must get (beside a crossing), so the resolution does not stop it.
    free: bool,
    /// The piece-local critical point the cell holds, already proved its only
    /// one and clear of the zero set (`Contact::Open`): its halves are not
    /// tested again, the ones without it being free.
    open: Option<(f64, f64)>,
    /// The scale of g's coefficients that its rounding bands are read in: the
    /// field's, times what dividing out zero edges multiplied the rounding by
    /// (`zero_edges`).
    scale: f64,
    /// The same for g's derivatives' coefficients, which the tests of their
    /// signs read (monotone, the Hessian's determinant, the gradient's turns,
    /// a valley's lines): `scale` for an implicit form's g, whose rounding is
    /// its coefficients'; for a local field, the proved bands of its gradient
    /// and Hessian at the cell's width (`cells`).
    dscale: f64,
    /// g has its zero edges divided out already: dividing it again would read
    /// its rows in the band the first division widened.
    divided: bool,
}

impl Cell {
    /// The piece-local (s, t) of cell-local (cs, ct).
    fn at(&self, cs: f64, ct: f64) -> (f64, f64) {
        (
            self.s0 + cs * (self.s1 - self.s0),
            self.t0 + ct * (self.t1 - self.t0),
        )
    }

    fn holds(&self, (s, t): (f64, f64)) -> bool {
        (self.s0..=self.s1).contains(&s) && (self.t0..=self.t1).contains(&t)
    }
}

/// A crossing's piece-local point and where its branches leave the box about it.
type Crossing = ((f64, f64), Vec<(f64, f64)>);

/// What a piece's cells come to.
#[derive(Default)]
struct Found {
    sweeps: Vec<Sweep>,
    /// Tangent curves: valleys of g on its zero level, each a sweep of g's
    /// derivative across them (`valley`).
    tangents: Vec<Sweep>,
    /// Piece-local (s, t) of touch points: extrema of g on its zero level.
    touches: Vec<(f64, f64)>,
    /// Crossings: a saddle of g on its zero level, and the piece-local points
    /// where its branches leave the small box about it.
    crossings: Vec<Crossing>,
    /// Piece-local (s, t) of points where two branches meet tangent to each other.
    meets: Vec<(f64, f64)>,
}

/// A cell's critical point of g, cell-local, with its index (+1 an extremum,
/// -1 a saddle) and the Hessian there, (`g_ss`, `g_st`, `g_tt`).
pub(crate) struct Critical {
    pub s: f64,
    pub t: f64,
    pub index: i32,
    pub hessian: (f64, f64, f64),
}

pub(crate) enum Inside {
    /// No critical point in the cell.
    Free,
    /// Exactly one, nondegenerate.
    One(Critical),
    /// Not proved either way.
    Unknown,
}

/// The critical points of g in a cell, when its coefficients prove how many.
/// The Hessian's determinant of one sign over the cell (Bernstein bounds) makes
/// every critical point nondegenerate, of index that sign; the turns ∇g makes
/// around the cell's boundary count them, as the sum of their indices
/// (Poincaré–Hopf, the degree of ∇g). Turns 0: none; turns equal to the sign:
/// one, found by Newton on ∇g. Otherwise unknown.
///
/// Where ∇g vanishes on the boundary (a critical point on a knot line or a
/// cell's edge, as in most symmetric models) the turns are undefined, and the
/// count is taken over the square grown by `GROW` on each side, g's polynomial
/// running on past the cell: its one critical point is the cell's when on the
/// closed cell, and the cell has none when it is outside.
///
/// Signs are read against rounding bands absolute in g's `scale` (the
/// magnitude of its terms), not relative to each polynomial: in a cell 1e-7
/// across on a tangent curve the determinant and ∇g are rounding throughout,
/// and relative bands read that as signs, a cell free of critical points
/// (ssi-corpus `c2n_quartic_circle`).
#[cfg(test)]
pub(crate) fn critical(g: &Bern, scale: f64) -> Inside {
    critical_claiming(g, scale, false)
}

/// `critical`, a critical point found past the closed cell claimed within its
/// position's uncertainty when `uncertain`: a local field's polynomial differs
/// from the field by its bands, and from its neighbor's, so one on the edge
/// between two cells may lie just outside each by its own polynomial, and
/// neither claimed it (a crossing on a knot line, ssi-corpus
/// `y23_fig1a_two_loops_cross`, at order 4). The uncertainty is the gradient's
/// band over the Hessian's smaller eigenvalue there; both cells may then claim
/// it, and duplicates are merged.
fn critical_claiming(g: &Bern, scale: f64, uncertain: bool) -> Inside {
    if let Ok(found) = critical_on(g, scale) {
        found
    } else {
        let (lo, hi) = (-GROW, 1.0 + GROW);
        match critical_on(&g.restrict(lo, hi, lo, hi), scale) {
            Ok(Inside::One(c)) => {
                let (s, t) = (lo + c.s * (hi - lo), lo + c.t * (hi - lo));
                let slack = if uncertain {
                    let (h11, h12, h22) = c.hessian;
                    let (mean, spread) = (
                        0.5 * (h11 + h22),
                        (0.25 * (h11 - h22) * (h11 - h22) + h12 * h12).sqrt(),
                    );
                    let weaker = (mean + spread).abs().min((mean - spread).abs());
                    (4.0 * 1e-13 * scale / weaker).clamp(1e-9, 0.5 * GROW)
                } else {
                    1e-9
                };
                if !(-slack..=1.0 + slack).contains(&s) || !(-slack..=1.0 + slack).contains(&t) {
                    return Inside::Free;
                }
                let (s, t) = (s.clamp(0.0, 1.0), t.clamp(0.0, 1.0));
                Inside::One(Critical {
                    s,
                    t,
                    index: c.index,
                    hessian: Hessian::of(g).at(s, t),
                })
            }
            Ok(found) => found,
            Err(()) => Inside::Unknown,
        }
    }
}

/// How far `critical` grows a cell whose boundary ∇g vanishes on: not a dyadic
/// fraction, so that it does not land on the next symmetric point.
const GROW: f64 = 1.0 / 24.0;

/// g's second derivatives as polynomials; one is zero where g is of degree 1 in its direction.
struct Hessian {
    ss: Option<Bern>,
    st: Bern,
    tt: Option<Bern>,
}

impl Hessian {
    fn of(g: &Bern) -> Hessian {
        let (gs, gt) = (g.derivative(0), g.derivative(1));
        Hessian {
            ss: (g.du >= 2).then(|| gs.derivative(0)),
            st: gs.derivative(1),
            tt: (g.dv >= 2).then(|| gt.derivative(1)),
        }
    }

    fn at(&self, s: f64, t: f64) -> (f64, f64, f64) {
        let value = |b: &Option<Bern>| b.as_ref().map_or(0.0, |b| b.at(s, t));
        (value(&self.ss), self.st.at(s, t), value(&self.tt))
    }

    /// The determinant `g_ss` `g_tt` - `g_st`^2 as a polynomial.
    fn det(&self) -> Bern {
        let square = self.st.mul(&self.st);
        match (&self.ss, &self.tt) {
            (Some(ss), Some(tt)) => Bern::sum(&[(1.0, &ss.mul(tt)), (-1.0, &square)]),
            _ => Bern::sum(&[(-1.0, &square)]),
        }
    }
}

/// `critical` on the cell's own boundary: Err where ∇g vanishes on it, or too nearly to tell.
fn critical_on(g: &Bern, scale: f64) -> Result<Inside, ()> {
    if g.du < 1 || g.dv < 1 {
        return Ok(Inside::Unknown);
    }
    let (gs, gt) = (g.derivative(0), g.derivative(1));
    let hessian = Hessian::of(g);
    // Second derivatives' rounding, and the determinant's from it.
    let band = 1e-12 * scale;
    let largest = hessian
        .ss
        .iter()
        .chain(hessian.tt.iter())
        .fold(hessian.st.max_abs(), |m, b| m.max(b.max_abs()));
    let floor = band * (2.0 * largest + band);
    // The determinant's signs at the corners and middle first: where they
    // differ it has no one sign, known before its polynomial, a product of
    // two of degree 30 or so on a free-form pair's field.
    let at = |s: f64, t: f64| {
        let (a, b, c) = hessian.at(s, t);
        a * c - b * b
    };
    let samples = [
        at(0.0, 0.0),
        at(1.0, 0.0),
        at(0.0, 1.0),
        at(1.0, 1.0),
        at(0.5, 0.5),
    ];
    if samples.iter().any(|&d| d > floor) && samples.iter().any(|&d| d < -floor) {
        return Ok(Inside::Unknown);
    }
    let det = hessian.det();
    if !det.one_sign((1e-12 * det.max_abs()).max(floor)) {
        return Ok(Inside::Unknown);
    }
    let sign = if det.c.first().is_some_and(|&x| x > 0.0) {
        1
    } else {
        -1
    };
    let turns = winding(&gs, &gt, 1e-13 * scale).ok_or(())?;
    if turns == 0 {
        return Ok(Inside::Free);
    }
    if turns != sign {
        return Ok(Inside::Unknown);
    }
    let newton = |mut s: f64, mut t: f64| -> Option<Critical> {
        for _ in 0..60 {
            let (a, b) = (gs.at(s, t), gt.at(s, t));
            let (h11, h12, h22) = hessian.at(s, t);
            let d = h11 * h22 - h12 * h12;
            let (ds, dt) = ((h22 * a - h12 * b) / d, (h11 * b - h12 * a) / d);
            (s, t) = (s - ds, t - dt);
            if !s.is_finite()
                || !t.is_finite()
                || !(-0.5..=1.5).contains(&s)
                || !(-0.5..=1.5).contains(&t)
            {
                return None;
            }
            if ds.abs().max(dt.abs()) <= 4.0 * f64::EPSILON {
                break;
            }
        }
        let slack = 1e-9;
        if !(-slack..=1.0 + slack).contains(&s) || !(-slack..=1.0 + slack).contains(&t) {
            return None;
        }
        let (s, t) = (s.clamp(0.0, 1.0), t.clamp(0.0, 1.0));
        Some(Critical {
            s,
            t,
            index: sign,
            hessian: hessian.at(s, t),
        })
    };
    Ok([
        (0.5, 0.5),
        (0.25, 0.25),
        (0.75, 0.25),
        (0.25, 0.75),
        (0.75, 0.75),
    ]
    .into_iter()
    .find_map(|(s, t)| newton(s, t))
    .map_or(Inside::Unknown, Inside::One))
}

/// The turns (`g_s`, `g_t`) makes around a cell's boundary, counterclockwise; None
/// where it vanishes on the boundary, or too nearly to tell: coefficients
/// within 1e-10 of the gradient's size, or within the rounding `floor`, count
/// as zero (a critical point on a cell's corner leaves rounding there, of
/// either sign, and taken for signs it gave 0 turns about a touch point,
/// ssi-corpus `c3n_four_points`).
fn winding(gs: &Bern, gt: &Bern, floor: f64) -> Option<i32> {
    let clear = (1e-10 * gs.max_abs().max(gt.max_abs())).max(floor);
    // Counterclockwise: t = 0 along s, s = 1 along t, t = 1 back along s, s = 0 back along t.
    let mut total = 0.0;
    for (e, way) in [(2, 1.0), (1, 1.0), (3, -1.0), (0, -1.0)] {
        total += way * turn(&gs.edge(e), &gt.edge(e), clear, 0)?;
    }
    let turns = total / std::f64::consts::TAU;
    let whole = turns.round();
    ((turns - whole).abs() < 1e-3).then_some(whole as i32)
}

/// The angle (u, v) turns through from x = 0 to 1, for one-variable Bernstein
/// polynomials u and v: halved until u or v has coefficients of one sign on
/// each part, where (u, v) keeps to a half-plane and the angle is the one
/// between its ends.
fn turn(u: &[f64], v: &[f64], clear: f64, depth: u32) -> Option<f64> {
    let strict = |c: &[f64]| c.iter().all(|&x| x > clear) || c.iter().all(|&x| x < -clear);
    if strict(u) || strict(v) {
        let (Some(&u0), Some(&v0), Some(&u1), Some(&v1)) =
            (u.first(), v.first(), u.last(), v.last())
        else {
            return None;
        };
        let (a, b) = ((u0, v0), (u1, v1));
        return Some(det::atan2(a.0 * b.1 - a.1 * b.0, a.0 * b.0 + a.1 * b.1));
    }
    if depth >= 40 {
        return None;
    }
    let ((u0, u1), (v0, v1)) = (split1(u), split1(v));
    Some(turn(&u0, &v0, clear, depth + 1)? + turn(&u1, &v1, clear, depth + 1)?)
}

/// What the surfaces do at a cell's one critical point x* of g.
enum Contact {
    /// They touch at x*, and nowhere else in the cell.
    Touch,
    /// They do not meet in the cell.
    Apart,
    /// Two branches of the intersection cross at x*.
    Crossing,
    /// The zero set keeps clear of x* by more than the resolution: halving resolves it.
    Open,
}

/// The contact at a cell's critical point. g(x*) and the Hessian H there give
/// the zero set's reach from x*, about sqrt(2 |g(x*)| / |λ|) along H's weaker
/// eigenvector, taken to 3D by the piece's derivatives. At an extremum whose
/// value lies away from zero (a minimum above it, a maximum below), H is
/// definite over the whole cell and that value bounds g there: the surfaces
/// are apart in the cell, or touch at x* when their gap there is within the
/// contact tolerance. An extremum within reach of the resolution is a touch
/// point (the loop about it is smaller than the resolution), a saddle a crossing.
fn contact(
    piece: &Piece,
    cell: &Cell,
    c: &Critical,
    surf: &Field,
    clear: f64,
    settings: &Settings,
) -> Contact {
    let (s, t) = cell.at(c.s, c.t);
    let e = piece.evaluate(s, t);
    let gap = norm(sub(e.point, surf.foot(e.point)));
    let value = cell.g.at(c.s, c.t);
    let (h11, h12, h22) = c.hessian;
    let (mean, spread) = (
        0.5 * (h11 + h22),
        (0.25 * (h11 - h22) * (h11 - h22) + h12 * h12).sqrt(),
    );
    let weaker = (mean + spread).abs().min((mean - spread).abs());
    let per_unit = norm(e.ds) * (cell.s1 - cell.s0) + norm(e.dt) * (cell.t1 - cell.t0);
    let reach = (2.0 * value.abs() / weaker).sqrt() * per_unit;
    // g zero to its rounding at x*: a contact to the input's own precision,
    // whatever the field's curvature makes of the reach (9.8e-13 against a
    // band of 2.1e-12, where a degree-6 form's flatness put the reach past the
    // resolution, ssi-corpus y23_fig1g_three_points).
    if value.abs() <= clear {
        return if c.index > 0 {
            Contact::Touch
        } else {
            Contact::Crossing
        };
    }
    if c.index > 0 {
        let apart = if h11 > 0.0 { value > 0.0 } else { value < 0.0 };
        if apart {
            return if gap <= settings.contact {
                Contact::Touch
            } else {
                Contact::Apart
            };
        }
        return if reach <= settings.resolution {
            Contact::Touch
        } else {
            Contact::Open
        };
    }
    if reach <= settings.resolution {
        Contact::Crossing
    } else {
        Contact::Open
    }
}

/// The rounding band of g's coefficients and its derivatives', in g's scale:
/// values within it are zero. Ten times the coefficients' rounding (a few
/// ulps of the scale); at 1e-12 a cylinder sunk 5e-13 into a plane read as
/// tangent along the knot between its two lines, and one line was lost
/// (ssi-corpus c7_sunk_cyl_1e-6).
const CLEAR: f64 = 1e-14;

/// A crossing at a cell's saddle x*: a box about it (the cell itself when
/// smaller), whose branches are joined to x* by segments from the box's edges;
/// the rest of the cell, free of critical points, cut into up to eight cells
/// about the box. The box is a few resolutions across, and wide enough that g
/// on its edges, of order |H| h^2 at half-width h, stands 1e4 times clear of
/// the rounding band its roots are found against: at a few resolutions it
/// was inside the band, and the box had no roots (ssi-corpus `c4_cone_apex_plane`).
fn crossing(
    piece: &Piece,
    cell: &Cell,
    c: &Critical,
    settings: &Settings,
    clear: f64,
    found: &mut Found,
    stack: &mut Vec<Cell>,
) {
    let e = piece.evaluate(cell.at(c.s, c.t).0, cell.at(c.s, c.t).1);
    let (ws, wt) = (cell.s1 - cell.s0, cell.t1 - cell.t0);
    let (h11, h12, h22) = c.hessian;
    let curvature = (h11 * h11 + 2.0 * h12 * h12 + h22 * h22).sqrt();
    let wide = 100.0 * (clear / curvature).sqrt();
    let (hs, ht) = (
        (2.0 * settings.resolution / (norm(e.ds) * ws)).max(wide),
        (2.0 * settings.resolution / (norm(e.dt) * wt)).max(wide),
    );
    let (bs0, bs1) = ((c.s - hs).max(0.0), (c.s + hs).min(1.0));
    let (bt0, bt1) = ((c.t - ht).max(0.0), (c.t + ht).min(1.0));
    let box_g = cell.g.restrict(bs0, bs1, bt0, bt1);
    let mut ends: Vec<(f64, f64)> = Vec::new();
    for edge in 0..4 {
        let Some(xs) = roots(&box_g.edge(edge), clear) else {
            continue;
        };
        for x in xs {
            let (bs, bt) = match edge {
                0 => (0.0, x),
                1 => (1.0, x),
                2 => (x, 0.0),
                _ => (x, 1.0),
            };
            let (ls, lt) = (bs0 + bs * (bs1 - bs0), bt0 + bt * (bt1 - bt0));
            // A box edge through x* itself (x* on the cell's edge) has a double
            // root there: not a branch's way out.
            if det::powi((ls - c.s) / hs, 2) + det::powi((lt - c.t) / ht, 2) < 0.25 {
                continue;
            }
            let q = cell.at(ls, lt);
            if !ends
                .iter()
                .any(|p| (p.0 - q.0).abs() + (p.1 - q.1).abs() <= 1e-12)
            {
                ends.push(q);
            }
        }
    }
    found.crossings.push((cell.at(c.s, c.t), ends));
    let (s_cuts, t_cuts) = ([0.0, bs0, bs1, 1.0], [0.0, bt0, bt1, 1.0]);
    for (i, s_pair) in s_cuts.windows(2).enumerate() {
        for (j, t_pair) in t_cuts.windows(2).enumerate() {
            let (&[a0, a1], &[b0, b1]) = (s_pair, t_pair) else {
                continue;
            };
            if (i == 1 && j == 1) || !(a1 > a0 && b1 > b0) {
                continue;
            }
            let ((s0, t0), (s1, t1)) = (cell.at(a0, b0), cell.at(a1, b1));
            stack.push(Cell {
                s0,
                s1,
                t0,
                t1,
                g: cell.g.restrict(a0, a1, b0, b1),
                depth: cell.depth + 1,
                free: true,
                open: None,
                scale: cell.scale,
                dscale: cell.dscale,
                divided: false,
            });
        }
    }
}

/// A tangent curve across a cell: where g is convex (or concave) along every
/// line of one parameter, `g_ss` of one sign on the cell, each line s -> g(s, t)
/// has one critical point m(t), the root of `g_s`, and G(t) = g(m(t), t) is its
/// minimum there (maximum, concave). The valley m(t) is swept like any arc,
/// as the zero set of `g_s`; when it crosses the cell from edge to edge and |G|
/// is proved small along all of it, every zero of g in the cell lies within
/// the resolution of the valley, sqrt(2 |G| / |`g_ss`|) along each line, and the
/// valley is the tangent curve. Where the valley leaves the cell by a side
/// (as a curved one does at every cell it cuts the corner of), the lines past
/// it have `g_s` of one sign: g is monotone along each, its one zero bracketed
/// by the line's ends, and those lines are swept as a monotone cell's are.
///
/// Proved on whole intervals, not at points: on a chord of the valley,
/// G <= g there (any point bounds the minimum), and by convexity
/// G >= g - `g_s`^2 / (2 min |`g_ss`|) there, both polynomials along the chord
/// bounded by their coefficients (`Bern::along`); a chord whose bounds do
/// not prove it is halved. Alike with s and t swapped.
///
/// Some(tangent curves, arcs, points where a split valley's two branches
/// meet) when proved; none of any when the valley is
/// the cell's high edge, left to the cell beyond (the ownership of
/// `sweep_cell`; a tangent ruling on a knot line, ssi-corpus
/// `c2_cyl_cyl_external`, otherwise halved the cell beside it to 2^20 cells
/// along the edge). None when neither direction proves one.
#[allow(clippy::type_complexity)]
fn valley(
    piece: &Piece,
    cell: &Cell,
    scale: f64,
    settings: &Settings,
) -> Option<(Vec<Sweep>, Vec<Sweep>, Vec<(f64, f64)>)> {
    for lines in [0, 1] {
        let d = cell.g.derivative(lines);
        let dd = d.derivative(lines);
        if !dd.one_sign(1e-14 * cell.dscale) {
            if !settings.contacts {
                continue;
            }
            if let Some(found) = contact_curve(piece, cell, lines, scale, settings) {
                return Some(found);
            }
            continue;
        }
        let dd_min = dd.c.iter().fold(f64::INFINITY, |m, x| m.min(x.abs()));
        // The band |G| <= limit keeps g's zeros within the resolution of the valley.
        let (cs, ct) = cell.at(0.5, 0.5);
        let e = piece.evaluate(cs, ct);
        let along = if lines == 0 {
            norm(e.ds) * (cell.s1 - cell.s0)
        } else {
            norm(e.dt) * (cell.t1 - cell.t0)
        };
        let limit = 0.5 * dd_min * det::powi(settings.resolution / along, 2);
        // g_s zero along the high edge, s = 1 (t = 1 for lines along t): the valley
        // is that edge, G there is g's edge polynomial, bounded by its coefficients.
        let high = if lines == 0 { 1 } else { 3 };
        let beyond = if lines == 0 {
            cell.s1 < 1.0 || piece.above[0]
        } else {
            cell.t1 < 1.0 || piece.above[1]
        };
        if beyond && roots(&d.edge(high), CLEAR * cell.dscale).is_none() {
            if cell.g.edge(high).iter().all(|x| x.abs() <= limit) {
                return Some((Vec::new(), Vec::new(), Vec::new()));
            }
            continue;
        }
        let mut valleys = Vec::new();
        let d_cell = Cell {
            s0: cell.s0,
            s1: cell.s1,
            t0: cell.t0,
            t1: cell.t1,
            g: d.clone(),
            depth: cell.depth,
            free: false,
            open: None,
            scale: cell.scale,
            dscale: cell.dscale,
            divided: false,
        };
        sweep_cell(piece, &d_cell, 1 - lines, CLEAR * cell.dscale, &mut valleys);
        if valleys.is_empty() {
            continue;
        }
        let sign = dd.c.first().map_or(f64::NAN, |x| x.signum());
        let local = |(s, t): (f64, f64)| {
            (
                (s - cell.s0) / (cell.s1 - cell.s0),
                (t - cell.t0) / (cell.t1 - cell.t0),
            )
        };
        // The bound on |G| over the chord from p to q (cell-local). Along each
        // line g lies between its value and slope at the chord with the
        // curvature at min |g_ss| and at max |g_ss| between the chord and the
        // line's minimum, so (for sign g convex)
        // g - g_s^2 / (2 min) <= sign G <= g - g_s^2 / (2 max) on the chord,
        // each one polynomial, g raised to the square's degree. The minimum is
        // within max |g_s| / min |g_ss| of the chord: g_ss is bounded on that
        // thin box about it, not on the cell, where it varied 5 times over.
        // (Bounded by g alone above and by the cell's g_ss, a curved valley
        // needed 15,000 chords, ssi-corpus c2n_quartic_circle.)
        let bound = |p: (f64, f64), q: (f64, f64)| {
            let a: Vec<f64> = cell.g.along(p, q).into_iter().map(|x| sign * x).collect();
            let b = d.along(p, q);
            let reach = b.iter().fold(0.0_f64, |m, x| m.max(x.abs())) / dd_min;
            let (line, other) = if lines == 0 {
                ((p.0, q.0), (p.1, q.1))
            } else {
                ((p.1, q.1), (p.0, q.0))
            };
            let (l0, l1) = (
                (line.0.min(line.1) - reach).max(0.0),
                (line.0.max(line.1) + reach).min(1.0),
            );
            let (o0, o1) = (other.0.min(other.1), other.0.max(other.1));
            let near = if lines == 0 {
                dd.restrict(l0, l1, o0, o1)
            } else {
                dd.restrict(o0, o1, l0, l1)
            };
            let (k_min, k_max) = near.c.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), x| {
                (lo.min(x.abs()), hi.max(x.abs()))
            });
            let b = Bern {
                du: b.len() - 1,
                dv: 0,
                c: b,
            };
            let square = b.mul(&b);
            let degree = square.du.max(a.len() - 1);
            let (a, square) = (elevate1(&a, degree), elevate1(&square.c, degree));
            let below = |k: f64| a.iter().zip(&square).map(move |(x, y)| x - y / (2.0 * k));
            (
                below(k_min).fold(f64::INFINITY, f64::min),
                below(k_max).fold(f64::NEG_INFINITY, f64::max),
            )
        };
        // What the valley is, proved on chords from one over the whole valley,
        // halved where their bounds do not prove it, to a budget: past it the
        // cell is halved instead, its valley straighter (chords from the emitted
        // samples were 200 bounds a cell, most of 0.2 s on ssi-corpus
        // c2n_quartic_circle). The verdicts are tried as G at the valley's ends
        // and middle allows, before any chord's bound (a transversal cell's
        // valley lies far below zero; bounding its chords first made ssi-corpus
        // c1_sphere_cyl_two_loops 2.3 times slower):
        //  - Split: G at most zero (to rounding) all along and below the band
        //    somewhere: two zeros on each line, meeting where G reaches zero
        //    (two loops tangent at a point, G = -c x^4 about it, were merged
        //    into a tangent stretch where G was within the band, ssi-corpus
        //    y23_fig1e_loops_touching);
        //  - Tangent: G within the band all along;
        //  - Clear: G above it all along.
        let rounding = CLEAR * scale;
        let verdict = |sweep: &Sweep| -> Option<Valley> {
            let point = |x: f64| local(sweep.at(x));
            let (p0, p1) = (point(sweep.x0), point(sweep.x1));
            let middle = point(0.5 * (sweep.x0 + sweep.x1));
            let value = |(s, t): (f64, f64)| sign * cell.g.at(s, t);
            let values = [value(p0), value(middle), value(p1)];
            let prove = |holds: &dyn Fn((f64, f64)) -> bool| {
                let mut chords = vec![(sweep.x0, p0, sweep.x1, p1)];
                let mut budget = CHORDS;
                while let Some((x0, q0, x1, q1)) = chords.pop() {
                    if holds(bound(q0, q1)) {
                        continue;
                    }
                    budget -= 1;
                    if budget == 0 {
                        return false;
                    }
                    let xm = 0.5 * (x0 + x1);
                    let qm = point(xm);
                    chords.push((x0, q0, xm, qm));
                    chords.push((xm, qm, x1, q1));
                }
                true
            };
            if values.iter().all(|&v| v <= rounding)
                && values.iter().any(|&v| v < -limit)
                && prove(&|(_, high)| high <= rounding)
            {
                return Some(Valley::Split);
            }
            if values.iter().all(|&v| v.abs() <= limit)
                && prove(&|(low, high)| low >= -limit && high <= limit)
            {
                return Some(Valley::Tangent);
            }
            if values.iter().all(|&v| v > limit) && prove(&|(low, _)| low > limit) {
                return Some(Valley::Clear);
            }
            None
        };
        // Where a split valley's G reaches zero its two branches meet: the roots
        // of G' = sign g_x (g_s being zero there) between valley points where it
        // turns from rising to falling, each solved by bisection, and the
        // valley's ends where G rises to them (a crossing on a knot line is at
        // the end of the valleys on both sides of it, ssi-corpus
        // c4n_viviani_nurbs); kept where G is zero to rounding. Piece-local.
        let gx = cell.g.derivative(1 - lines);
        let meets = |sweep: &Sweep| -> Vec<(f64, (f64, f64))> {
            let point = |x: f64| local(sweep.at(x));
            let slope = |x: f64| {
                let (s, t) = point(x);
                sign * gx.at(s, t)
            };
            let n = 32;
            let xs: Vec<f64> = (0..=n)
                .map(|i| sweep.x0 + (sweep.x1 - sweep.x0) * f64::from(i) / f64::from(n))
                .collect();
            let mut out = Vec::new();
            for (x, rises) in [
                (sweep.x0, slope(sweep.x0) <= 0.0),
                (sweep.x1, slope(sweep.x1) >= 0.0),
            ] {
                let (s, t) = point(x);
                if rises && sign * cell.g.at(s, t) >= -rounding {
                    out.push((x, cell.at(s, t)));
                }
            }
            let end_tol = 64.0 * f64::EPSILON * (sweep.x1 - sweep.x0);
            for w in xs.windows(2) {
                let &[mut a, mut b] = w else {
                    continue;
                };
                if !(slope(a) > 0.0 && slope(b) <= 0.0) {
                    continue;
                }
                for _ in 0..60 {
                    let m = 0.5 * (a + b);
                    if slope(m) > 0.0 {
                        a = m;
                    } else {
                        b = m;
                    }
                }
                let x_raw = 0.5 * (a + b);
                let x = if x_raw - sweep.x0 <= end_tol {
                    let (s0, t0) = point(sweep.x0);
                    if sign * cell.g.at(s0, t0) >= -rounding {
                        sweep.x0
                    } else {
                        x_raw
                    }
                } else if sweep.x1 - x_raw <= end_tol {
                    let (s1, t1) = point(sweep.x1);
                    if sign * cell.g.at(s1, t1) >= -rounding {
                        sweep.x1
                    } else {
                        x_raw
                    }
                } else {
                    x_raw
                };
                let (s, t) = point(x);
                if sign * cell.g.at(s, t) >= -rounding {
                    out.push((x, cell.at(s, t)));
                }
            }
            out
        };
        let Some(verdicts) = valleys.iter().map(verdict).collect::<Option<Vec<Valley>>>() else {
            continue;
        };
        let mut tangents = Vec::new();
        let mut arcs = Vec::new();
        let mut met = Vec::new();
        for (valley, verdict) in valleys.iter().zip(verdicts) {
            match verdict {
                Valley::Tangent => tangents.push(valley.clone()),
                Valley::Clear => {}
                Valley::Split => {
                    // The side arcs end where the branches meet: below the
                    // valley the arc runs on one branch to the meeting and the
                    // other branch past it, where they cross there (ssi-corpus
                    // y23_t2_ex3_loop_two_curves, a loop crossing two curves).
                    let found = meets(valley);
                    let at: Vec<f64> = found.iter().map(|m| m.0).collect();
                    if !sweep_sides(cell, valley, &d, sign, CLEAR * scale, &at, &mut arcs) {
                        return None;
                    }
                    met.extend(found.into_iter().map(|m| m.1));
                }
            }
        }
        // The lines the valley does not cross: g monotone along each.
        let mut covered: Vec<(f64, f64)> = valleys.iter().map(|v| (v.x0, v.x1)).collect();
        covered.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut gaps = Vec::new();
        let mut from = 0.0;
        for (x0, x1) in covered {
            if x0 > from {
                gaps.push((from, x0));
            }
            from = f64::max(from, x1);
        }
        if from < 1.0 {
            gaps.push((from, 1.0));
        }
        for (x0, x1) in gaps {
            if !sweep_lines(cell, 1 - lines, x0, x1, CLEAR * scale, &mut arcs) {
                return None;
            }
        }
        return Some((tangents, arcs, met));
    }
    None
}

/// A contact curve of higher order across a cell: where g's k-th derivative
/// `d_k` along one parameter's lines has one sign (k = 3 or 4) and `g_ss` does
/// not, each line has at most k zeros, and the curve m where d_(k-1) vanishes
/// is a simple root on each line, swept like an arc. By Taylor's theorem about
/// m, with |`d_j`(m)| <= `B_j` for j <= k - 2 and |`d_k`| >= κ on the cell, g has no
/// zero farther than r from m along the line when
/// Σ `B_j` / (j! r^(k - j)) < κ / k!; with r the resolution the curve is then the
/// surfaces' contact curve to it (two sheets with third-order contact along a
/// line, crossing there with their normals parallel, ssi-corpus
/// `y23_t6_ex1_tangent_line`). `B_j` is proved on chords of the curve, not at
/// points: each `d_i` is bounded along the chord by its coefficients (`A_i`), the
/// curve is within δ = A_(k-1) / κ of the chord on each line, and so
/// |`d_j`(m)| <= Σ_(i = j..k-1) `A_i` δ^(i-j) / (i-j)! + `κ_max` δ^(k-j) / (k-j)!.
/// Only a curve that crosses every line of the cell is taken, or one along the
/// cell's high edge, left to the cell beyond.
#[allow(clippy::type_complexity)]
fn contact_curve(
    piece: &Piece,
    cell: &Cell,
    lines: usize,
    scale: f64,
    settings: &Settings,
) -> Option<(Vec<Sweep>, Vec<Sweep>, Vec<(f64, f64)>)> {
    let degree = if lines == 0 { cell.g.du } else { cell.g.dv };
    let mut ds = vec![cell.g.clone()];
    for _ in 0..4.min(degree) {
        let Some(next) = ds.last().map(|d| d.derivative(lines)) else {
            break;
        };
        ds.push(next);
    }
    let factorial = |n: usize| (1..=n).product::<usize>() as f64;
    let (cs, ct) = cell.at(0.5, 0.5);
    let e = piece.evaluate(cs, ct);
    let along = if lines == 0 {
        norm(e.ds) * (cell.s1 - cell.s0)
    } else {
        norm(e.dt) * (cell.t1 - cell.t0)
    };
    let r = settings.resolution / along;
    for k in 3..=4 {
        if degree < k {
            break;
        }
        let dk = ds.get(k)?;
        if !dk.one_sign(1e-14 * scale) {
            continue;
        }
        let (kappa, kappa_max) = dk.c.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), x| {
            (lo.min(x.abs()), hi.max(x.abs()))
        });
        // Within the resolution by Taylor's theorem, or zero to the rounding of
        // each derivative's coefficients (CLEAR of the scale, times 2n for each
        // differencing): a contact to the input's own precision, where the
        // flatness puts no zero nearer than (rounding / κ)^(1/k) of it.
        let rounding = |j: usize| CLEAR * scale * det::powi(2.0 * degree as f64, j as i32);
        // b holds k - 1 bounds, j = 0 to k - 2.
        let enough = |b: &[f64]| {
            b.iter().enumerate().all(|(j, &bj)| bj <= rounding(j))
                || b.iter()
                    .enumerate()
                    .map(|(j, &bj)| bj / (factorial(j) * det::powi(r, (k - j) as i32)))
                    .sum::<f64>()
                    < kappa / factorial(k)
        };
        let largest = |c: &[f64]| c.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        let curve = ds.get(k - 1)?;
        let high = if lines == 0 { 1 } else { 3 };
        let beyond = if lines == 0 {
            cell.s1 < 1.0 || piece.above[0]
        } else {
            cell.t1 < 1.0 || piece.above[1]
        };
        if beyond && roots(&curve.edge(high), CLEAR * scale).is_none() {
            let b: Vec<f64> = ds
                .iter()
                .take(k - 1)
                .map(|d| largest(&d.edge(high)))
                .collect();
            if enough(&b) {
                return Some((Vec::new(), Vec::new(), Vec::new()));
            }
            continue;
        }
        let mut sweeps = Vec::new();
        let curve_cell = Cell {
            s0: cell.s0,
            s1: cell.s1,
            t0: cell.t0,
            t1: cell.t1,
            g: curve.clone(),
            depth: cell.depth,
            free: false,
            open: None,
            scale: cell.scale,
            dscale: cell.dscale,
            divided: false,
        };
        sweep_cell(piece, &curve_cell, 1 - lines, CLEAR * scale, &mut sweeps);
        let [sweep] = sweeps.as_slice() else {
            continue;
        };
        if sweep.x0 != 0.0 || sweep.x1 != 1.0 {
            continue;
        }
        let local = |(s, t): (f64, f64)| {
            (
                (s - cell.s0) / (cell.s1 - cell.s0),
                (t - cell.t0) / (cell.t1 - cell.t0),
            )
        };
        let point = |x: f64| local(sweep.at(x));
        let chord = |p: (f64, f64), q: (f64, f64)| {
            // a holds k bounds, i = 0 to k - 1.
            let a: Vec<f64> = ds.iter().take(k).map(|d| largest(&d.along(p, q))).collect();
            let delta = a.last().map_or(f64::NAN, |&last| last / kappa);
            let b: Vec<f64> = (0..k - 1)
                .map(|j| {
                    a.iter()
                        .enumerate()
                        .skip(j)
                        .map(|(i, ai)| ai * det::powi(delta, (i - j) as i32) / factorial(i - j))
                        .sum::<f64>()
                        + kappa_max * det::powi(delta, (k - j) as i32) / factorial(k - j)
                })
                .collect();
            enough(&b)
        };
        // At the curve's ends and middle first, where it lies exactly (δ = 0).
        let (p0, p1, middle) = (point(0.0), point(1.0), point(0.5));
        if ![p0, middle, p1].iter().all(|&(s, t)| {
            enough(
                &ds.iter()
                    .take(k - 1)
                    .map(|d| d.at(s, t).abs())
                    .collect::<Vec<f64>>(),
            )
        }) {
            continue;
        }
        let mut chords = vec![(0.0, p0, 1.0, p1)];
        let mut budget = CHORDS;
        let mut proved = true;
        while let Some((x0, q0, x1, q1)) = chords.pop() {
            if chord(q0, q1) {
                continue;
            }
            budget -= 1;
            if budget == 0 {
                proved = false;
                break;
            }
            let xm = 0.5 * (x0 + x1);
            let qm = point(xm);
            chords.push((x0, q0, xm, qm));
            chords.push((xm, qm, x1, q1));
        }
        if proved {
            return Some((sweeps, Vec::new(), Vec::new()));
        }
    }
    None
}

/// The chords `valley` may halve a valley into before halving its cell instead.
const CHORDS: u32 = 64;

/// What a valley of g is, along every line it crosses: within the band of
/// zero (a tangent curve), below it (two zeros on each line, one on each
/// side), or above it (none).
#[derive(Clone, Copy)]
enum Valley {
    Tangent,
    Split,
    Clear,
}

/// The arcs on the two sides of a valley g dips below zero on (sign g convex
/// along the lines, its minimum m below zero): on each line, g is monotone
/// between the line's end and m, and has a zero there where the end's value
/// is of the other sign, bracketed by the end and m. Intervals end at the
/// roots of the line ends' edges, and at the valley's `meets`. False where an
/// edge vanishes throughout.
fn sweep_sides(
    cell: &Cell,
    valley: &Sweep,
    d: &Bern,
    sign: f64,
    clear: f64,
    meets: &[f64],
    out: &mut Vec<Sweep>,
) -> bool {
    let dir = valley.dir;
    let (low_edge, high_edge) = if dir == 0 {
        (cell.g.edge(2), cell.g.edge(3))
    } else {
        (cell.g.edge(0), cell.g.edge(1))
    };
    let value = |x: f64, y: f64| {
        if dir == 0 {
            cell.g.at(x, y)
        } else {
            cell.g.at(y, x)
        }
    };
    for (edge, end, below) in [(low_edge, 0.0, true), (high_edge, 1.0, false)] {
        let Some(found) = roots(&edge, clear) else {
            return false;
        };
        let mut breaks = vec![valley.x0, valley.x1];
        breaks.extend(
            found
                .into_iter()
                .chain(meets.iter().copied())
                .filter(|&x| x > valley.x0 && x < valley.x1),
        );
        breaks.sort_by(f64::total_cmp);
        for w in breaks.windows(2) {
            let &[x0, x1] = w else {
                continue;
            };
            let xm = 0.5 * (x0 + x1);
            let valley_dips = [x0, 0.25 * (3.0 * x0 + x1), xm, 0.25 * (x0 + 3.0 * x1), x1]
                .iter()
                .any(|&xk| {
                    let (vs, vt) = valley.at(xk);
                    let v_s = (vs - cell.s0) / (cell.s1 - cell.s0);
                    let v_t = (vt - cell.t0) / (cell.t1 - cell.t0);
                    sign * cell.g.at(v_s, v_t) < 0.0
                });
            if x1 > x0 && sign * value(xm, end) > 0.0 && valley_dips {
                let bracket = if below {
                    Bracket::Below(Box::new(valley.clone()))
                } else {
                    Bracket::Above(Box::new(valley.clone()))
                };
                out.push(Sweep {
                    cell_s: (cell.s0, cell.s1),
                    cell_t: (cell.t0, cell.t1),
                    g: cell.g.clone(),
                    dg: d.clone(),
                    clear,
                    dir,
                    x0,
                    x1,
                    bracket,
                    from_zero_edge: false,
                });
            }
        }
    }
    true
}

/// The arcs of g over swept values [a, b] of a cell along whose lines g is
/// monotone there (its derivative along them of one sign on each line, not
/// over the cell): each line's one zero, where its ends differ in sign,
/// bracketed by them. Intervals end at the roots of the cell's two edges
/// across the lines. False where an edge vanishes throughout.
fn sweep_lines(cell: &Cell, dir: usize, a: f64, b: f64, clear: f64, out: &mut Vec<Sweep>) -> bool {
    let (low_edge, high_edge) = if dir == 0 {
        (cell.g.edge(2), cell.g.edge(3))
    } else {
        (cell.g.edge(0), cell.g.edge(1))
    };
    let (Some(low), Some(high)) = (roots(&low_edge, clear), roots(&high_edge, clear)) else {
        return false;
    };
    let mut breaks = vec![a, b];
    breaks.extend(low.into_iter().chain(high).filter(|&x| x > a && x < b));
    breaks.sort_by(f64::total_cmp);
    let value = |x: f64, y: f64| {
        if dir == 0 {
            cell.g.at(x, y)
        } else {
            cell.g.at(y, x)
        }
    };
    let dg = cell.g.derivative(1 - dir);
    for w in breaks.windows(2) {
        let &[x0, x1] = w else {
            continue;
        };
        let mid = 0.5 * (x0 + x1);
        let (v0, v1) = (value(mid, 0.0), value(mid, 1.0));
        if x1 > x0 && (v0 > 0.0) != (v1 > 0.0) {
            out.push(Sweep {
                cell_s: (cell.s0, cell.s1),
                cell_t: (cell.t0, cell.t1),
                g: cell.g.clone(),
                dg: dg.clone(),
                clear,
                dir,
                x0,
                x1,
                bracket: Bracket::Whole,
                from_zero_edge: v0.abs() <= clear || v1.abs() <= clear,
            });
        }
    }
    true
}

/// One arc in a monotone cell: g's zero set over [x0, x1] of the swept
/// parameter (cell-local), its other coordinate solved for at each.
#[derive(Clone)]
struct Sweep {
    cell_s: (f64, f64),
    cell_t: (f64, f64),
    g: Bern,
    /// g's derivative along the solved coordinate, of one sign on the cell
    /// (on each side of the valley, for a bracket beside one).
    dg: Bern,
    /// Rounding/approximation band for g's coefficients on this cell.
    clear: f64,
    /// 0: swept along s, solved for t (∂g/∂t of one sign); 1: the reverse.
    dir: usize,
    x0: f64,
    x1: f64,
    bracket: Bracket,
    /// `true` ONLY when constructed from a tolerance-zero cell edge (`divide_zero_edges`
    /// `edge_sweep`, `sweep_cell`'s `roots(&edge, clear).is_none()` branch, or a
    /// `sweep_cell`/`sweep_lines` interval where at least one endpoint lies within the
    /// cell's `clear = 1e-12 * scale` zero band). Permits explicit `ToleranceContact`
    /// classification (never exact `MarginClass::Inside`) when `self.local.is_none()`.
    from_zero_edge: bool,
}

/// Where on each line the root is bracketed: across the cell, or on one side
/// of a valley (its own sweep, of g's derivative along the lines).
#[derive(Clone)]
enum Bracket {
    Whole,
    Below(Box<Sweep>),
    Above(Box<Sweep>),
}

impl Sweep {
    /// The piece-local (s, t) of the zero at swept value x (cell-local): the
    /// root in y of g, bracketed by [0, 1], by Newton steps kept inside the
    /// bracket (bisection where one would leave it), to the last bits.
    ///
    /// Recursion: a bracket's valley is one of `sweep_cell`'s sweeps, whose
    /// bracket is `Whole` (`sweep_sides` is given no other), so this nests once
    /// at most, whatever the input.
    fn at(&self, x: f64) -> (f64, f64) {
        // g and its derivative on the line x, once: each Newton step is then a
        // one-variable evaluation (bivariate ones of a degree-30 field were most
        // of a free-form pair's emission, ssi-corpus y23_fig1b_two_arcs_and_point).
        let (g_line, dg_line) = (self.g.line(self.dir, x), self.dg.line(self.dir, x));
        let at = |b: &[f64], y: f64| casteljau(b, y);
        let valley = |v: &Sweep| {
            let (s, t) = v.at(x);
            if self.dir == 0 {
                (t - self.cell_t.0) / (self.cell_t.1 - self.cell_t.0)
            } else {
                (s - self.cell_s.0) / (self.cell_s.1 - self.cell_s.0)
            }
        };
        let (mut lo, mut hi) = match &self.bracket {
            Bracket::Whole => (0.0_f64, 1.0_f64),
            Bracket::Below(v) => (0.0, valley(v)),
            Bracket::Above(v) => (valley(v), 1.0),
        };
        let (f_lo, f_hi) = (at(&g_line, lo), at(&g_line, hi));
        let y = if f_lo == 0.0 {
            lo
        } else if f_hi == 0.0 {
            hi
        } else if (f_lo > 0.0) == (f_hi > 0.0) {
            // No sign change at this x (an interval's end, by rounding): the nearer end.
            if f_lo.abs() <= f_hi.abs() {
                lo
            } else {
                hi
            }
        } else {
            let mut y = lo - f_lo * (hi - lo) / (f_hi - f_lo);
            for _ in 0..100 {
                let f = at(&g_line, y);
                if f == 0.0 {
                    break;
                }
                if (f > 0.0) == (f_lo > 0.0) {
                    lo = y;
                } else {
                    hi = y;
                }
                let step = f / at(&dg_line, y);
                // Converged before the bracket's update can move the point: a root
                // lands on the bracket's end, and the next point is then no longer
                // strictly inside it (returning the bracket's middle was a bug).
                if step.is_finite() && step.abs() <= 2.0 * f64::EPSILON * y.abs().max(1e-300) {
                    break;
                }
                let next = y - step;
                y = if next > lo && next < hi && step.is_finite() {
                    next
                } else {
                    0.5 * (lo + hi)
                };
                if (hi - lo) <= 4.0 * f64::EPSILON {
                    break;
                }
            }
            y
        };
        let (cs, ct) = if self.dir == 0 { (x, y) } else { (y, x) };
        (
            self.cell_s.0 + cs * (self.cell_s.1 - self.cell_s.0),
            self.cell_t.0 + ct * (self.cell_t.1 - self.cell_t.0),
        )
    }

    /// Whether any point in the certified root box `[x - rx, x + rx] × [y - ry, y + ry]`
    /// can lie on this sweep's certified branch bracket (`Whole`, `Below(valley)`, or
    /// `Above(valley)`). Uses a rigorous 1D Bernstein convex-hull enclosure of
    /// `valley.g` evaluated at `y_lo` / `y_hi` restricted to `[x_lo, x_hi]`, relying
    /// on the strict monotonicity of `valley.g` along `y` (`valley.dg` one-sign).
    /// Returns `false` ONLY when the entire box is mathematically proved disjoint
    /// from the branch side — never drops a valid root by finite-point sampling.
    fn owns_branch_box(&self, x: f64, rx: f64, y: f64, ry: f64) -> bool {
        let (valley, is_below) = match &self.bracket {
            Bracket::Whole => return true,
            Bracket::Below(v) => (v, true),
            Bracket::Above(v) => (v, false),
        };
        if valley.dir != self.dir || valley.cell_s != self.cell_s || valley.cell_t != self.cell_t {
            return true;
        }
        // `valley.dg` is strictly one-sign on the cell, so `s_dg * valley.g(x, y)` is
        // strictly increasing in `y` and vanishes uniquely at `y = y_valley(x)`.
        let s_dg = if valley.dg.c.iter().all(|&c| c > 0.0) {
            1.0_f64
        } else if valley.dg.c.iter().all(|&c| c < 0.0) {
            -1.0_f64
        } else {
            return true;
        };
        let x_lo = round_dn(x - rx).clamp(0.0, 1.0);
        let x_hi = round_up(x + rx).clamp(0.0, 1.0);
        if is_below {
            let y_lo = round_dn(y - ry);
            if y_lo <= 0.0 {
                return true;
            }
            if y_lo > 1.0 {
                return false;
            }
            let mut p = valley.g.line(1 - self.dir, y_lo);
            if x_hi > x_lo {
                let mut work = Vec::with_capacity(p.len());
                restrict1_into(&mut p, x_lo, x_hi, &mut work);
            } else {
                p = vec![casteljau(&p, x_lo)];
            }
            let p_max = p.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
            let err_v = round_up(valley.clear + 64.0 * f64::EPSILON * p_max);
            // Proved `y_lo > y_valley(x*)` for ALL `x* ∈ [x_lo, x_hi]` iff
            // `s_dg * valley.g(x*, y_lo) > 0` for all `x* ∈ [x_lo, x_hi]`.
            !bern1_strict_sign(&p, s_dg, err_v, true, 4)
        } else {
            let y_hi = round_up(y + ry);
            if y_hi >= 1.0 {
                return true;
            }
            if y_hi < 0.0 {
                return false;
            }
            let mut p = valley.g.line(1 - self.dir, y_hi);
            if x_hi > x_lo {
                let mut work = Vec::with_capacity(p.len());
                restrict1_into(&mut p, x_lo, x_hi, &mut work);
            } else {
                p = vec![casteljau(&p, x_lo)];
            }
            let p_max = p.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
            let err_v = round_up(valley.clear + 64.0 * f64::EPSILON * p_max);
            // Proved `y_hi < y_valley(x*)` for ALL `x* ∈ [x_lo, x_hi]` iff
            // `s_dg * valley.g(x*, y_hi) < 0` for all `x* ∈ [x_lo, x_hi]`.
            !bern1_strict_sign(&p, s_dg, err_v, false, 4)
        }
    }
}

/// Rigorous 1D Bernstein strict-sign prover (up to `max_depth` de Casteljau halvings):
/// returns `true` ONLY when every leaf sub-interval's Bernstein control net lies
/// strictly `> err` (when `want_pos`) or strictly `< -err` (when `!want_pos`) after
/// multiplying by `sign` — proving the polynomial never reaches zero anywhere on `[0, 1]`.
fn bern1_strict_sign(p: &[f64], sign: f64, err: f64, want_pos: bool, max_depth: usize) -> bool {
    let mut stack = vec![(p.to_vec(), 0usize)];
    while let Some((cur, depth)) = stack.pop() {
        let cur_err = round_up(
            err + 8.0
                * (depth as f64)
                * f64::EPSILON
                * cur.iter().fold(0.0_f64, |m, v| m.max(v.abs())),
        );
        let ok = if want_pos {
            cur.iter().all(|&c| sign * c > cur_err)
        } else {
            cur.iter().all(|&c| sign * c < -cur_err)
        };
        if ok {
            continue;
        }
        // Fast counterexample: if either endpoint already violates the sign, cannot prove.
        let end_bad = |val: f64| {
            if want_pos {
                sign * val <= cur_err
            } else {
                sign * val >= -cur_err
            }
        };
        if cur.first().is_some_and(|&v| end_bad(v))
            || cur.last().is_some_and(|&v| end_bad(v))
            || depth >= max_depth
        {
            return false;
        }
        let (l, r) = split1(&cur);
        stack.push((r, depth + 1));
        stack.push((l, depth + 1));
    }
    true
}

/// The 3D size of a cell of a piece: its longer diagonal.
fn cell_size(piece: &Piece, c: &Cell) -> f64 {
    let p = |s: f64, t: f64| piece.evaluate(s, t).point;
    norm(sub(p(c.s1, c.t1), p(c.s0, c.t0))).max(norm(sub(p(c.s1, c.t0), p(c.s0, c.t1))))
}

/// What a piece's zero set comes to, or None when a cell cannot be resolved.
///
/// `derivative`: a local field's proved bands of its gradient and Hessian per
/// unit of the piece's parameters, from which each cell's `dscale` follows at
/// its width (a gradient's coefficients scale with it, a Hessian's with its
/// square); None for an implicit form's g, `dscale` then `scale`.
fn cells(
    piece: &Piece,
    g: Bern,
    scale: f64,
    surf: &Field,
    settings: &Settings,
    derivative: Option<(f64, f64)>,
) -> Option<Found> {
    let dscale_at = |width: f64, scale: f64| {
        derivative.map_or(scale, |(gradient, hessian)| {
            ((gradient * width).max(hessian * width * width) / 1e-14).max(scale)
        })
    };
    // An edge row this small is zero: the field's rounding, or the implicit
    // form's residual where that is larger (zero_edges).
    let exact = 2.0 * surf.residual() * scale;
    let mut found = Found::default();
    let mut stack = vec![Cell {
        s0: 0.0,
        s1: 1.0,
        t0: 0.0,
        t1: 1.0,
        g,
        depth: 0,
        free: false,
        open: None,
        scale,
        dscale: dscale_at(1.0, scale),
        divided: false,
    }];
    while let Some(cell) = stack.pop() {
        let (scale, clear) = (cell.scale, CLEAR * cell.scale);
        if cell.g.one_sign(clear) {
            continue;
        }
        let monotone = (0..2)
            .rev()
            .find(|&d| cell.g.derivative(d).one_sign(1e-14 * cell.dscale));
        if let Some(d) = monotone {
            // ∂g/∂t of one sign: sweep along s (dir 0); ∂g/∂s: sweep along t (dir 1).
            let dir = 1 - d;
            sweep_cell(piece, &cell, dir, clear, &mut found.sweeps);
            continue;
        }
        if let Some(divided) = zero_edges(piece, &cell, exact) {
            found.sweeps.extend(divided.crossings);
            found.tangents.extend(divided.tangents);
            found.meets.extend(divided.meets);
            stack.push(Cell {
                g: divided.g,
                scale: divided.scale,
                dscale: cell.dscale.max(divided.scale),
                divided: true,
                ..cell
            });
            continue;
        }
        let mut free = cell.free;
        let mut open = cell.open;
        if !free && open.is_none() {
            match critical_claiming(&cell.g, cell.dscale, matches!(surf, Field::Local(..))) {
                Inside::Free => free = true,
                Inside::One(c) => match contact(piece, &cell, &c, surf, clear, settings) {
                    Contact::Touch => {
                        found.touches.push(cell.at(c.s, c.t));
                        continue;
                    }
                    Contact::Apart => continue,
                    Contact::Crossing => {
                        crossing(piece, &cell, &c, settings, clear, &mut found, &mut stack);
                        continue;
                    }
                    Contact::Open => open = Some(cell.at(c.s, c.t)),
                },
                Inside::Unknown => {
                    if let Some((tangents, arcs, met)) = valley(piece, &cell, scale, settings) {
                        found.tangents.extend(tangents);
                        found.sweeps.extend(arcs);
                        found.meets.extend(met);
                        continue;
                    }
                }
            }
        }
        // A free cell may get far smaller than the resolution (beside a
        // crossing's box), but not without end: to depth 60 the rounding band
        // about a touch point split three cells a level (y23_fig1g).
        let floor = if free {
            settings.resolution / 64.0
        } else {
            settings.resolution
        };
        if cell.depth > if free { 60 } else { 40 } || cell_size(piece, &cell) < floor {
            // Zero to its rounding throughout, free of critical points, and
            // within the resolution of a touch point found: the rounding band
            // about that touch, where no zero set is told from the touch itself
            // (a disk 2e-6 across about one, ssi-corpus y23_fig1g_three_points).
            let center = piece
                .evaluate(cell.at(0.5, 0.5).0, cell.at(0.5, 0.5).1)
                .point;
            let near_touch = found.touches.iter().any(|&(s, t)| {
                norm(sub(piece.evaluate(s, t).point, center)) <= 2.0 * settings.resolution
            });
            if free && near_touch && cell.g.max_abs() <= clear {
                continue;
            }
            return None;
        }
        let (sm, tm) = (0.5 * (cell.s0 + cell.s1), 0.5 * (cell.t0 + cell.t1));
        let (left, right) = cell.g.split(0, 0.5);
        for (g, s0, s1) in [(left, cell.s0, sm), (right, sm, cell.s1)] {
            let (low, high) = g.split(1, 0.5);
            for (g, t0, t1) in [(high, tm, cell.t1), (low, cell.t0, tm)] {
                let mut half = Cell {
                    s0,
                    s1,
                    t0,
                    t1,
                    g,
                    depth: cell.depth + 1,
                    free,
                    open: None,
                    scale,
                    dscale: if derivative.is_some() {
                        dscale_at((s1 - s0).max(t1 - t0), scale)
                    } else {
                        cell.dscale
                    },
                    divided: false,
                };
                match open {
                    Some(x) if half.holds(x) => half.open = Some(x),
                    Some(_) => half.free = true,
                    None => {}
                }
                stack.push(half);
            }
        }
    }
    Some(found)
}

/// The deepest cells whose edges are tried as zero edges: lines 1/16 of the
/// piece apart. Deeper, a cell's rows are small because the cell is, beside
/// the zero set it is near, not because g vanishes on its edge; and every
/// division widens the band its halves read (a cell 2^-23 across divided
/// down to degree 25 from 36 x 54, its band 5e4, ssi-corpus
/// `y23_fig1d_two_quads`).
const ZERO_EDGE_DEPTH: u32 = 4;

/// The highest order of a zero edge: contact of fourth order, as
/// `contact_curve` traces at most.
const MAX_ORDER: usize = 4;

/// A cell's g with its zero edges divided out, and those edges' arcs.
struct Divided {
    g: Bern,
    scale: f64,
    /// Zero edges of order 1: crossing curves.
    crossings: Vec<Sweep>,
    /// Zero edges of higher order: tangent curves.
    tangents: Vec<Sweep>,
    /// Piece-local points where the rest of the zero set reaches a zero edge,
    /// and where two zero edges meet.
    meets: Vec<(f64, f64)>,
}

/// The cell's edges on which g vanishes, divided out: g = x^m h for the
/// factor x of edge e (`Bern::divide_edge`), the edge itself a branch of the
/// zero set and h's zero set the rest of g's. Where a branch lies on a line
/// the cells are split along (the tangent curves of symmetric models, on
/// s = 1/2 or t = 1/2) or on the patch's own edge, g is zero to its rounding
/// on whole cells beside it, and they are unresolved to every other test: a
/// cubic contact ending on a tube's crease, where the other tube's form is
/// singular (ssi-corpus `y23_t2_ex5_two_loops`), and a boundary meeting a
/// tangent curve (`y23_fig1d_two_quads`). An edge is zero to order m when its
/// first m rows of coefficients are (s^m divides g exactly when g's first m
/// rows from s = 0 vanish), each within the cell's rounding or `exact` (the
/// implicit form's residual) where that is larger. The rows are read on g
/// itself, every edge's before any is divided: dividing out one edge
/// multiplies the coefficients beside it by up to the degree, its neighbors'
/// rows with them (a triangle's two zero sides, the second read after the
/// first was divided, was not zero, ssi-corpus `y23_fig1c_boundary_triangle`).
/// Dividing m times in one direction multiplies a coefficient by up to C(n, m),
/// at the edge (by about 1 across the cell from it), its signal and its
/// rounding alike: h's coefficients are as clear of their rounding as g's
/// were, and h's band is the cell's, or the largest row dropped where that is
/// larger (the form's residual). A band times C(n, m) over the whole cell was
/// 1431 times too wide across it, past g's values (`y23_fig1d_two_quads`). A
/// cell that is rounding throughout has no zero edges, only rounding (the
/// band about a touch point).
///
/// The edges are emitted by the cell that owns them, as `sweep_cell` keeps
/// zero edges: its low edges, and its high ones on the patch's boundary;
/// crossing curves at order 1, tangent curves above. Where h has a root on a
/// zero edge (its ends included), or two zero edges meet, branches meet: a
/// vertex, and the edge's arc ends there.
fn zero_edges(piece: &Piece, cell: &Cell, exact: f64) -> Option<Divided> {
    if cell.divided || cell.depth > ZERO_EDGE_DEPTH {
        return None;
    }
    let original = CLEAR * cell.scale;
    let (du, dv) = (cell.g.du, cell.g.dv);
    // A composition of high degree rounds its coefficients by more than the
    // band read in its scale (a monomial's size, not the sum of the form's
    // terms): a few ulps of g's largest coefficient per degree is less than
    // that rounding, never more (a triangle's side at 1.2e-13 in a
    // degree-39 x 14 field of largest coefficient 3.2, the band 1e-14,
    // ssi-corpus y23_fig1c_boundary_triangle).
    let composed = 16.0 * f64::EPSILON * (du + dv) as f64 * cell.g.max_abs();
    let zero = original.max(exact).max(composed);
    // The k-th row of coefficients from edge e, at its largest.
    // A coefficient past the net counts as large: no row is taken for zero on it.
    let row = |e: usize, k: usize| -> f64 {
        let at = |i: usize, j: usize| {
            cell.g
                .c
                .get(i * (dv + 1) + j)
                .map_or(f64::INFINITY, |x| x.abs())
        };
        match e {
            0 => (0..=dv).map(|j| at(k, j)).fold(0.0, f64::max),
            1 => (0..=dv).map(|j| at(du - k, j)).fold(0.0, f64::max),
            2 => (0..=du).map(|i| at(i, k)).fold(0.0, f64::max),
            _ => (0..=du).map(|i| at(i, dv - k)).fold(0.0, f64::max),
        }
    };
    let mut order = [0usize; 4];
    let mut dropped = [0.0_f64; 4];
    for (e, (order_e, dropped_e)) in order.iter_mut().zip(&mut dropped).enumerate() {
        let degree = if e < 2 { du } else { dv };
        while *order_e < degree && row(e, *order_e) <= zero {
            *dropped_e = dropped_e.max(row(e, *order_e));
            *order_e += 1;
        }
        // A zero edge's rows give way to g's own beyond its order: past the
        // fourth order, or into rows hardly above the band, they fade into
        // rounding, the cell's rather than an edge's.
        if *order_e > 0
            && (*order_e > MAX_ORDER || *order_e >= degree || !(row(e, *order_e) > 4.0 * zero))
        {
            return None;
        }
    }
    if order == [0; 4] || order[0] + order[1] >= du.max(1) || order[2] + order[3] >= dv.max(1) {
        return None;
    }
    let mut g = cell.g.clone();
    let rounding = dropped.iter().fold(original, |r, &d| r.max(d));
    for (e, &order_e) in order.iter().enumerate() {
        for _ in 0..order_e {
            g = g.divide_edge(e);
        }
    }
    if g.max_abs() <= 64.0 * rounding {
        return None;
    }
    let owns = |e: usize| match e {
        1 => !(cell.s1 < 1.0 || piece.above[0]),
        3 => !(cell.t1 < 1.0 || piece.above[1]),
        _ => true,
    };
    let mut out = Divided {
        g: Bern {
            du: 0,
            dv: 0,
            c: Vec::new(),
        },
        scale: rounding / CLEAR,
        crossings: Vec::new(),
        tangents: Vec::new(),
        meets: Vec::new(),
    };
    for (e, &order_e) in order.iter().enumerate().filter(|&(_, &o)| o > 0) {
        let on_edge = |x: f64| match e {
            0 => cell.at(0.0, x),
            1 => cell.at(1.0, x),
            2 => cell.at(x, 0.0),
            _ => cell.at(x, 1.0),
        };
        // The rest of the zero set reaching the edge, at its ends too (a
        // triangle's crossing side meeting a zero side at the cell's corner,
        // ssi-corpus y23_fig1c_boundary_triangle).
        let reached: Vec<f64> = roots(&g.edge(e), rounding)
            .into_iter()
            .flatten()
            .map(|x| x.clamp(0.0, 1.0))
            .collect();
        out.meets.extend(reached.iter().map(|&x| on_edge(x)));
        let mut breaks = vec![0.0, 1.0];
        breaks.extend(reached);
        breaks.sort_by(f64::total_cmp);
        breaks.dedup_by(|x, y| (*x - *y).abs() <= 1e-12);
        if !owns(e) {
            continue;
        }
        for w in breaks.windows(2) {
            let &[x0, x1] = w else {
                continue;
            };
            if !(x1 > x0) {
                continue;
            }
            let sweep = edge_sweep(cell, e, x0, x1);
            if order_e == 1 {
                out.crossings.push(sweep);
            } else {
                out.tangents.push(sweep);
            }
        }
    }
    for (e, f, corner) in [
        (0, 2, (0.0, 0.0)),
        (0, 3, (0.0, 1.0)),
        (1, 2, (1.0, 0.0)),
        (1, 3, (1.0, 1.0)),
    ] {
        let zero_edge = |e: usize| order.get(e).is_some_and(|&o| o > 0);
        if zero_edge(e) && zero_edge(f) {
            out.meets.push(cell.at(corner.0, corner.1));
        }
    }
    out.g = g;
    Some(out)
}

/// The sweep of the cell's edge e from x0 to x1 along it (cell-local): the
/// root of the edge's own factor (s, 1 - s, t or 1 - t, as `Bern::divide_edge`
/// numbers them) on each line across it, the edge itself.
fn edge_sweep(cell: &Cell, e: usize, x0: f64, x1: f64) -> Sweep {
    let factor = if matches!(e, 0 | 2) {
        vec![0.0, 1.0]
    } else {
        vec![-1.0, 0.0]
    };
    // Edges s = 0, 1 are swept along t (dir 1), edges t = 0, 1 along s.
    let (g, dir) = if e < 2 {
        (
            Bern {
                du: 1,
                dv: 0,
                c: factor,
            },
            1,
        )
    } else {
        (
            Bern {
                du: 0,
                dv: 1,
                c: factor,
            },
            0,
        )
    };
    Sweep {
        cell_s: (cell.s0, cell.s1),
        cell_t: (cell.t0, cell.t1),
        g,
        dg: Bern {
            du: 0,
            dv: 0,
            c: vec![1.0],
        },
        clear: 1e-14,
        dir,
        x0,
        x1,
        bracket: Bracket::Whole,
        from_zero_edge: true,
    }
}

/// The arcs of a monotone cell. Along s (dir 0) the zero set crosses each line
/// s = const at most once, between t = 0 and t = 1 where g's values there
/// differ in sign; its intervals end at the roots of the cell's bottom and top
/// edges and at the cell's sides. An edge on which g vanishes throughout is
/// itself the zero set: kept when it is the cell's low edge, left to the cell
/// beyond when it is the high edge and something lies beyond (its low edge).
fn sweep_cell(piece: &Piece, cell: &Cell, dir: usize, clear: f64, out: &mut Vec<Sweep>) {
    let dg = cell.g.derivative(1 - dir);
    let make = |x0: f64, x1: f64, from_zero_edge: bool| Sweep {
        cell_s: (cell.s0, cell.s1),
        cell_t: (cell.t0, cell.t1),
        g: cell.g.clone(),
        dg: dg.clone(),
        clear,
        dir,
        x0,
        x1,
        bracket: Bracket::Whole,
        from_zero_edge,
    };
    // The edges across the sweep: low (t = 0 or s = 0) and high.
    let (low_edge, high_edge) = if dir == 0 {
        (cell.g.edge(2), cell.g.edge(3))
    } else {
        (cell.g.edge(0), cell.g.edge(1))
    };
    let beyond_high = if dir == 0 {
        cell.t1 < 1.0 || piece.above[1]
    } else {
        cell.s1 < 1.0 || piece.above[0]
    };
    let (low_roots, high_roots) = (roots(&low_edge, clear), roots(&high_edge, clear));
    match (&low_roots, &high_roots) {
        (None, _) => {
            out.push(make(0.0, 1.0, true));
            return;
        }
        (_, None) => {
            if !beyond_high {
                out.push(make(0.0, 1.0, true));
            }
            return;
        }
        _ => {}
    }
    let snap_corner = |edge: &[f64], rs: Option<Vec<f64>>| -> Vec<f64> {
        let mut work = Vec::with_capacity(edge.len());
        let mut tmp = Vec::with_capacity(edge.len());
        rs.into_iter()
            .flatten()
            .map(|r| {
                if r > 0.0 && r < 0.5 && edge.first().is_some_and(|v| v.abs() <= clear) {
                    tmp.clear();
                    tmp.extend_from_slice(edge);
                    restrict1_into(&mut tmp, 0.0, r, &mut work);
                    if tmp.iter().all(|v| v.abs() <= clear) {
                        return 0.0;
                    }
                }
                if r < 1.0 && r > 0.5 && edge.last().is_some_and(|v| v.abs() <= clear) {
                    tmp.clear();
                    tmp.extend_from_slice(edge);
                    restrict1_into(&mut tmp, r, 1.0, &mut work);
                    if tmp.iter().all(|v| v.abs() <= clear) {
                        return 1.0;
                    }
                }
                r
            })
            .collect()
    };
    let mut breaks = vec![0.0, 1.0];
    breaks.extend(snap_corner(&low_edge, low_roots));
    breaks.extend(snap_corner(&high_edge, high_roots));
    breaks.sort_by(f64::total_cmp);
    breaks.dedup_by(|x, y| (*x - *y).abs() <= 1e-15);
    let value = |x: f64, y: f64| {
        if dir == 0 {
            cell.g.at(x, y)
        } else {
            cell.g.at(y, x)
        }
    };
    for w in breaks.windows(2) {
        let &[x0, x1] = w else {
            continue;
        };
        if !(x1 > x0) {
            continue;
        }
        let mid = 0.5 * (x0 + x1);
        let (v0, v1) = (value(mid, 0.0), value(mid, 1.0));
        if (v0 > 0.0) != (v1 > 0.0) {
            out.push(make(x0, x1, false));
        }
    }
}

/// Four-valued domain/incidence classification for `Emit::emit`:
/// strictly separates exact real-number incidence (`Inside`) from explicitly
/// tolerance-classified contact (`ToleranceContact`) and never turns an
/// uncertified or zero-containing enclosure into exact `Inside`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MarginClass {
    /// Certified exact 3D incidence AND exact domain membership over `ℝ`:
    /// authorized ONLY by constructive 3×3 SSI solve (`certify_iso_hit_3d`),
    /// opposite-sign 3D IVT crossing on one certified continuous ray branch
    /// (`certify_iso_crossing_ivt`), or exact projective edge identity
    /// (`exact_coincident_edges` via `certify_exact_coincident_edge_in_domain`).
    Inside,
    /// Explicitly tolerance-classified domain-inside contact (NOT an exact
    /// incidence witness over `ℝ`): only returned when the caller explicitly
    /// permits tolerance contact on non-local tolerance-discovered sweeps
    /// (`found.tangents` or `divide_zero_edges` boundary-edge sweeps) and a
    /// probe proves strict containment of the residual within the 1-ULP/strip
    /// tolerance band plus domain membership in `domain ∩ clip`.
    ToleranceContact,
    /// Proved strictly outside `domain ∩ clip` or globally disjoint in `ℝ^3`.
    Outside,
    /// Neither exact inside, tolerance contact, nor outside could be certified.
    Unresolved,
}

/// Resolved gap classification preserved through `emit_single` run assembly into `CurveKind`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GapClass {
    Outside,
    ExactInside,
    ToleranceContact,
}

/// Outcome of solving a sweep against a promoted planar boundary carrier.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PlaneSolve {
    /// Every crossing/bracket on the plane was certified cleanly.
    Resolved,
    /// The sweep (or piece) lies identically or within rounding band in the plane:
    /// the caller must fall back to the plane's exact finite boundary edge segments.
    CoplanarFallback,
    /// Subdivision could not resolve a candidate box on the plane.
    Unresolved,
}

struct EmitEdge {
    curve: Vec<H>,
    bounds: [f64; 6],
    min_stretch: f64,
    side_edge: usize,
    piece_idx: Option<usize>,
    exact_from_patch: bool,
    hom_err_3d: f64,
    hom_err: [f64; 4],
    c_err: Option<Vec<[f64; 4]>>,
}

struct EmitPlane {
    b: Bern,
    clear: f64,
    fallback_edges: Vec<EmitEdge>,
}

/// Turning sweeps into curve points: the other patch's parameters, its domain's
/// clipping, and the orientation along nA × nB.
struct Emit<'e> {
    piece: &'e Piece,
    side: &'e Side,
    p_is_a: bool,
    spacing: &'e Spacing,
    /// A rectangle [u0, u1, v0, v1] of the other patch's parameters points must
    /// lie in, besides its domain: its piece, where a pair of pieces owns
    /// only its own share (`trace_local`).
    clip: Option<[f64; 4]>,
    /// A local field's other piece and direction: its zeros are the
    /// separation's only to its band, so each point is polished onto the
    /// intersection before it is placed (`taylor::polish`).
    local: Option<(&'e Piece, V3)>,
    /// Independently certified first- and second-derivative error bounds
    /// `(local.gradient, local.hessian)` of `local.g` per unit piece parameter over
    /// `[-GROW, 1 + GROW]^2` (from `taylor::local_field`), used by projected Krawczyk
    /// instead of ever turning value error into `2 * deg * val_err`.
    local_derivs: Option<(f64, f64)>,
    /// Implicit field of the other surface (when tracing via `trace_pair`), used
    /// strictly to propagate the independently certified `Field::Algebraic` fit
    /// residual into `cert_sweep_point_err`.
    field_surf: Option<&'e Field<'e>>,
    /// Undivided, underivatived piece-level implicit composition `raw_g` (either
    /// `W_A^d F(P_A)` in `trace_pair` or the Taylor separation `L_T(s, t)` in
    /// `trace_local`), its term scale, and an optional explicit uniform error band
    /// (`Some(local.band)` in `trace_local`), used for non-linearized 1D Bernstein
    /// certification of `||p_true - p||_∞` and owning-branch interval `[y_a, y_b]`.
    piece_g: Option<(&'e Bern, f64, Option<f64>)>,
    /// Planar boundary carriers of the other patch composed onto `piece` that
    /// are not proved strictly one-sign over `piece`, each with its rounding band
    /// and retained exact finite fallback edge segments.
    boundary_planes: Vec<EmitPlane>,
    /// Non-planar / curved boundary Bézier curves of the other patch whose
    /// bounding boxes meet `piece`'s box, each with its bounding box, certified
    /// normalized Jacobian stretch lower bound, and owning side edge index.
    boundary_edges: Vec<EmitEdge>,
    /// Bounding-box padding used for curved boundary edge intersection.
    pad: f64,
}

impl<'e> Emit<'e> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        piece: &'e Piece,
        side: &'e Side,
        p_is_a: bool,
        spacing: &'e Spacing,
        clip: Option<[f64; 4]>,
        local: Option<(&'e Piece, V3)>,
        local_derivs: Option<(f64, f64)>,
        field_surf: Option<&'e Field<'e>>,
        piece_g: Option<(&'e Bern, f64, Option<f64>)>,
        carriers: &BoundaryCarriers,
        pad: f64,
    ) -> Self {
        let expand_bounds = |mut b: [f64; 6], err: f64| -> [f64; 6] {
            if err > 0.0 && err.is_finite() {
                for slot in b.iter_mut().take(3) {
                    *slot = sub_dn(*slot, err);
                }
                for slot in b.iter_mut().skip(3) {
                    *slot = add_up(*slot, err);
                }
            } else if !err.is_finite() {
                b = [
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::INFINITY,
                ];
            }
            b
        };
        let mut boundary_planes = Vec::new();
        for plane in &carriers.planes {
            let (b, scale) = compose_plane(piece, plane.origin, plane.normal);
            let plane_hom_err = if piece.is_exact_from_patch() {
                0.0
            } else {
                let eh = piece.hom_err;
                let n = plane.normal;
                let o = plane.origin;
                let dot_o = add_up(
                    add_up(
                        mul_up(n[0].abs(), o[0].abs()),
                        mul_up(n[1].abs(), o[1].abs()),
                    ),
                    mul_up(n[2].abs(), o[2].abs()),
                );
                add_up(
                    add_up(
                        add_up(mul_up(n[0].abs(), eh[0]), mul_up(n[1].abs(), eh[1])),
                        mul_up(n[2].abs(), eh[2]),
                    ),
                    mul_up(dot_o, eh[3]),
                )
            };
            let clear = add_up(mul_up(64.0 * f64::EPSILON, scale), plane_hom_err);
            if !clear.is_finite() || !b.one_sign(clear) {
                let mut fallback_edges = Vec::new();
                for edge in &plane.fallback_edges {
                    let bounds = expand_bounds(curve_hull(&edge.curve).bounds, edge.hom_err_3d);
                    if local.is_some() || !boxes_apart(&bounds, piece.bounds(), pad) {
                        fallback_edges.push(EmitEdge {
                            curve: edge.curve.clone(),
                            bounds,
                            min_stretch: edge.min_stretch,
                            side_edge: edge.side_edge,
                            piece_idx: edge.piece_idx,
                            exact_from_patch: edge.exact_from_patch,
                            hom_err_3d: edge.hom_err_3d,
                            hom_err: edge.hom_err,
                            c_err: edge.c_err.clone(),
                        });
                    }
                }
                boundary_planes.push(EmitPlane {
                    b,
                    clear,
                    fallback_edges,
                });
            }
        }
        let mut boundary_edges = Vec::new();
        for edge in &carriers.edges {
            let bounds = expand_bounds(curve_hull(&edge.curve).bounds, edge.hom_err_3d);
            if local.is_some() || !boxes_apart(&bounds, piece.bounds(), pad) {
                boundary_edges.push(EmitEdge {
                    curve: edge.curve.clone(),
                    bounds,
                    min_stretch: edge.min_stretch,
                    side_edge: edge.side_edge,
                    piece_idx: edge.piece_idx,
                    exact_from_patch: edge.exact_from_patch,
                    hom_err_3d: edge.hom_err_3d,
                    hom_err: edge.hom_err,
                    c_err: edge.c_err.clone(),
                });
            }
        }
        Emit {
            piece,
            side,
            p_is_a,
            spacing,
            clip,
            local,
            local_derivs,
            field_surf,
            piece_g,
            boundary_planes,
            boundary_edges,
            pad,
        }
    }

    /// (s, t) polished onto the intersection for a local field, as it is otherwise.
    fn placed(&self, at: (f64, f64)) -> (f64, f64) {
        match self.local {
            Some((b, dir)) => crate::patches::taylor::polish(self.piece, b, dir, at),
            None => at,
        }
    }

    /// Per-side normalized domain margins `[u - u0, u1 - u, v - v0, v1 - v]`
    /// (respecting closed periodic seams and `self.clip` when present).
    fn side_axis_margins(&self, quv: (f64, f64)) -> [Option<f64>; 4] {
        let d = self.side.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        let mut out = [
            (!self.side.closed[0]).then(|| (quv.0 - d[0]) / su),
            (!self.side.closed[0]).then(|| (d[1] - quv.0) / su),
            (!self.side.closed[1]).then(|| (quv.1 - d[2]) / sv),
            (!self.side.closed[1]).then(|| (d[3] - quv.1) / sv),
        ];
        if let Some([u0, u1, v0, v1]) = self.clip {
            let clip_m = [
                (quv.0 - u0) / su,
                (u1 - quv.0) / su,
                (quv.1 - v0) / sv,
                (v1 - quv.1) / sv,
            ];
            for (slot, cm) in out.iter_mut().zip(clip_m) {
                *slot = Some(slot.map_or(cm, |m| m.min(cm)));
            }
        }
        out
    }

    /// Effective domain bounds `[u_lo, u_hi, v_lo, v_hi]` combining `self.side.domain`
    /// and `self.clip`.
    fn effective_bounds(&self) -> [f64; 4] {
        let d = self.side.domain;
        if let Some([u0, u1, v0, v1]) = self.clip {
            [
                if self.side.closed[0] {
                    u0
                } else {
                    d[0].max(u0)
                },
                if self.side.closed[0] {
                    u1
                } else {
                    d[1].min(u1)
                },
                if self.side.closed[1] {
                    v0
                } else {
                    d[2].max(v0)
                },
                if self.side.closed[1] {
                    v1
                } else {
                    d[3].min(v1)
                },
            ]
        } else {
            d
        }
    }

    /// Computes a non-linearized, singularity-immune upper bound on the `L∞`
    /// 3D position error `||p_true - p||_∞` of `p = P_A(sweep.at(x))` AND the
    /// owning branch's certified piece-local interval `[y_a, y_b] ⊆ [0, 1]` along
    /// the fixed iso-line `x` directly from the undivided, underivatived piece-level
    /// field `raw_g` (either `W_A^d F(P_A)` in `trace_pair` or the Taylor separation
    /// `L_T` with proved uniform band `local.band` in `trace_local`):
    /// 1. Bounds `|raw_g(x_piece, y_true)| <= g_bound` for every `y_true` with
    ///    `P_A(x_piece, y_true) ∈ P_B`.
    /// 2. Certifies `[y_a, y_b] ⊆ [0, 1]` around `y0` whose exterior borders are
    ///    proved `|raw_g| > g_bound` by outward-rounded 1D Bernstein subdivision.
    /// 3. Encloses the 1D iso-slice `P_A(x_piece, [y_a, y_b])` in its outward-rounded
    ///    3D rational Bézier convex hull around `p`.
    #[allow(clippy::type_complexity)]
    fn cert_sweep_point_err(
        &self,
        sweep: &Sweep,
        x: f64,
        s: f64,
        t: f64,
        p: V3,
    ) -> Option<(f64, (f64, f64), Vec<V3>, f64)> {
        let (pg, pg_scale, explicit_err) = self.piece_g?;
        let (x_piece, y0, cell_y) = if sweep.dir == 0 {
            (s, t, sweep.cell_t)
        } else {
            (t, s, sweep.cell_s)
        };
        if !(x_piece.is_finite() && y0.is_finite() && cell_y.1 > cell_y.0) {
            return None;
        }
        let fg_line = pg.line(sweep.dir, x_piece);
        if fg_line.is_empty() || !fg_line.iter().all(|v| v.is_finite()) {
            return None;
        }
        let fg_max = pg.max_abs().max(pg_scale);
        if !(fg_max > 0.0 && fg_max.is_finite()) {
            return None;
        }
        let g_field_err = if let Some(fe) = explicit_err {
            if !(fe >= 0.0 && fe.is_finite()) {
                return None;
            }
            fe
        } else {
            let w_a_max = self.piece.c.iter().fold(0.0_f64, |m, h| m.max(h[3]));
            let w_a_max_true = add_up(w_a_max, self.piece.hom_err[3]);
            if !(w_a_max_true > 0.0 && w_a_max_true.is_finite()) {
                return None;
            }
            let hom_err_g = self.field_surf?.hom_compose_err(self.piece)?;
            match self.field_surf {
                Some(Field::Algebraic(form)) => {
                    let mut w_pow = 1.0_f64;
                    for _ in 0..form.degree {
                        w_pow = mul_up(w_pow, w_a_max_true);
                    }
                    let fe = add_up(mul_up(w_pow, form.max_f_on_patch), hom_err_g);
                    if !fe.is_finite() {
                        return None;
                    }
                    fe
                }
                Some(Field::Analytic(_)) => hom_err_g,
                _ => return None,
            }
        };
        let g_round = mul_up(512.0 * ((pg.du + pg.dv + 2) as f64) * f64::EPSILON, fg_max);
        let g_bound = add_up(g_field_err, g_round);
        if !g_bound.is_finite() {
            return None;
        }
        let g_edge_eff = add_up(
            g_bound,
            mul_up(64.0 * (fg_line.len() as f64) * f64::EPSILON, fg_max),
        );
        let valley_piece = |v: &Sweep| {
            let (vs, vt) = v.at(x);
            if sweep.dir == 0 {
                vt
            } else {
                vs
            }
        };
        let (win_lo, win_hi) = match &sweep.bracket {
            Bracket::Whole => (cell_y.0.clamp(0.0, 1.0), cell_y.1.clamp(0.0, 1.0)),
            Bracket::Below(v) => (
                cell_y.0.clamp(0.0, 1.0),
                valley_piece(v).clamp(cell_y.0.clamp(0.0, 1.0), cell_y.1.clamp(0.0, 1.0)),
            ),
            Bracket::Above(v) => (
                valley_piece(v).clamp(cell_y.0.clamp(0.0, 1.0), cell_y.1.clamp(0.0, 1.0)),
                cell_y.1.clamp(0.0, 1.0),
            ),
        };
        let y0 = y0.clamp(win_lo, win_hi);

        let win_lo_zero = casteljau(&fg_line, win_lo).abs() <= g_edge_eff;
        let win_hi_zero = casteljau(&fg_line, win_hi).abs() <= g_edge_eff;

        let mut y_a = win_lo;
        let mut left_ok = false;
        if y0 > win_lo {
            let mut step = 1e-12_f64;
            for _ in 0..50 {
                let cand = (y0 - step).max(win_lo);
                if cand <= win_lo {
                    break;
                }
                if cert_1d_abs_gt(&fg_line, win_lo, cand, g_bound, fg_max) {
                    y_a = cand;
                    left_ok = true;
                    break;
                }
                // If `cand` has already exited `y0`'s `{|raw_g| <= g_bound}` component
                // while another zero lies closer to `win_lo`, certify a strictly positive
                // separating barrier `[bar, cand]` isolating `y0`'s component.
                if casteljau(&fg_line, cand).abs() > g_edge_eff {
                    let mut bar = win_lo;
                    for _ in 0..16 {
                        bar = 0.5 * (bar + cand);
                        if cand - bar < step {
                            break;
                        }
                        if cert_1d_abs_gt(&fg_line, bar, cand, g_bound, fg_max) {
                            y_a = cand;
                            left_ok = true;
                            break;
                        }
                    }
                    if left_ok {
                        break;
                    }
                }
                step *= 2.0;
            }
        }
        if !left_ok {
            if win_lo == 0.0 || !win_lo_zero {
                y_a = win_lo;
                left_ok = true;
            } else {
                // Zero band straddles interior cell boundary `win_lo > 0`: expand leftward
                // until a strictly positive exterior barrier proves the connected component
                // of `{ |raw_g| <= g_bound }` terminates above `y_a`.
                let mut step = (y0 - win_lo).max(1e-12);
                for _ in 0..50 {
                    let cand = (win_lo - step).max(0.0);
                    if cand == 0.0 {
                        y_a = 0.0;
                        left_ok = true;
                        break;
                    }
                    let bar = (cand - step.max(1e-9)).max(0.0);
                    if cand > bar && cert_1d_abs_gt(&fg_line, bar, cand, g_bound, fg_max) {
                        y_a = cand;
                        left_ok = true;
                        break;
                    }
                    step *= 2.0;
                }
            }
        }
        if !left_ok {
            return None;
        }

        let mut y_b = win_hi;
        let mut right_ok = false;
        if y0 < win_hi {
            let mut step = 1e-12_f64;
            for _ in 0..50 {
                let cand = (y0 + step).min(win_hi);
                if cand >= win_hi {
                    break;
                }
                if cert_1d_abs_gt(&fg_line, cand, win_hi, g_bound, fg_max) {
                    y_b = cand;
                    right_ok = true;
                    break;
                }
                if casteljau(&fg_line, cand).abs() > g_edge_eff {
                    let mut bar = win_hi;
                    for _ in 0..16 {
                        bar = 0.5 * (cand + bar);
                        if bar - cand < step {
                            break;
                        }
                        if cert_1d_abs_gt(&fg_line, cand, bar, g_bound, fg_max) {
                            y_b = cand;
                            right_ok = true;
                            break;
                        }
                    }
                    if right_ok {
                        break;
                    }
                }
                step *= 2.0;
            }
        }
        if !right_ok {
            if win_hi == 1.0 || !win_hi_zero {
                y_b = win_hi;
                right_ok = true;
            } else {
                let mut step = (win_hi - y0).max(1e-12);
                for _ in 0..50 {
                    let cand = (win_hi + step).min(1.0);
                    if cand == 1.0 {
                        y_b = 1.0;
                        right_ok = true;
                        break;
                    }
                    let bar = (cand + step.max(1e-9)).min(1.0);
                    if bar > cand && cert_1d_abs_gt(&fg_line, cand, bar, g_bound, fg_max) {
                        y_b = cand;
                        right_ok = true;
                        break;
                    }
                    step *= 2.0;
                }
            }
        }
        if !right_ok {
            return None;
        }

        let sub_p = if sweep.dir == 0 {
            self.piece.restrict(s, s, y_a, y_b)
        } else {
            self.piece.restrict(y_a, y_b, t, t)
        };
        let mut w_min = f64::INFINITY;
        let mut w_max = 0.0_f64;
        for h in &sub_p.c {
            w_min = w_min.min(h[3]);
            w_max = w_max.max(h[3]);
        }
        if !(w_min > 0.0 && w_max.is_finite()) {
            return None;
        }
        let w_cond = div_up(w_max, w_min);
        if !w_cond.is_finite() {
            return None;
        }
        let b = sub_p.bounds();
        if !b.iter().all(|v| v.is_finite()) {
            return None;
        }
        let pos_scale = b
            .iter()
            .chain(p.iter())
            .fold(self.side.size, |acc, &v| acc.max(v.abs()))
            .max(f64::MIN_POSITIVE);
        let (b_lo, b_hi) = b.split_at(3);
        let mut rad = 0.0_f64;
        for ((&pk, &lo), &hi) in p.iter().zip(b_lo).zip(b_hi) {
            rad = rad.max(sub_up(pk, lo)).max(sub_up(hi, pk));
        }
        let piece_hom_err = self.piece.hom_cartesian_err()?;
        let hull_pad = add_up(
            mul_up(
                mul_up(
                    128.0 * ((self.piece.du + self.piece.dv + 2) as f64) * f64::EPSILON,
                    w_cond,
                ),
                pos_scale,
            ),
            piece_hom_err,
        );
        let nurbs_err = mul_up(256.0 * f64::EPSILON, self.side.size);
        let curve_pad = hull_pad.max(nurbs_err);
        let pe = add_up(rad, hull_pad).max(nurbs_err);
        (pe.is_finite() && curve_pad.is_finite())
            .then(|| (pe, (y_a, y_b), sub_p.points().to_vec(), curve_pad))
    }

    /// Classifies a strictly open gap midpoint `x` under the exact zero-margin policy:
    /// 1. Encloses the owning sweep branch's entire 1D iso-curve convex hull
    ///    `(pe, y_band, sub_pts, curve_pad)` along A's fixed iso-line `x` via
    ///    non-linearized 1D Bernstein bounds (unified across both `trace_pair` and
    ///    `trace_local` / Taylor).
    /// 2. Evaluates `Side::conditional_axis_margin_err_on_hull(&sub_pts, quv, curve_pad, ...)`
    ///    preserving per-axis `(err_u, err_v)` anisotropy:
    ///    - `m_e < -err_e` (or `hull_strictly_outside(&sub_pts, curve_pad, self.clip)`) => `Outside`.
    /// 3. Exact `MarginClass::Inside` requires a constructive real-number incidence proof
    ///    (NEVER a zero-containing enclosure or tolerance-band overlap):
    ///    - Primary: 3×3 Brouwer/Krawczyk `Side::certify_iso_hit_3d` proving
    ///      `P_A(x_piece, y*) == P_B(u*, v*)` inside `y_band ⊆ [0, 1]` and `domain ∩ clip`,
    ///    - Secondary: 3D IVT proof `Side::certify_iso_crossing_ivt` via opposite-sign
    ///      enclosed endpoints `λ(ya) · λ(yb) < 0` on one certified continuous ray branch,
    ///    - Shared exact boundary edges: strictly gated on `exact_coincident_edges`
    ///      (`curves_coincide_exact`) via `Side::certify_exact_coincident_edge_in_domain`.
    /// 4. Explicitly tolerance-classified `MarginClass::ToleranceContact` (NEVER promoted
    ///    to `Inside`) is ONLY attempted when `allow_tol_contact && self.local.is_none()`
    ///    (tolerance-discovered `found.tangents` or `divide_zero_edges` boundary-edge sweeps),
    ///    via `probe_strip_edge_within_tol`, `probe_ray_within_1ulp`, or
    ///    `probe_closed_seam_within_1ulp` (all requiring strict containment, never mere overlap).
    /// 5. Otherwise checks global 3D disjointness `Side::certify_iso_band_disjoint_3d`
    ///    (`Outside`), or refuses (`Unresolved`).
    #[allow(clippy::too_many_arguments)]
    fn classify_gap_point(
        &self,
        sweep: &Sweep,
        x: f64,
        exact_coincident_edges: [bool; 4],
        exact_coincident_spans: &[(usize, usize)],
        strip_coincident_edges: [bool; 4],
        allow_tol_contact: bool,
    ) -> MarginClass {
        let tol_allowed = allow_tol_contact && self.local.is_none();
        let mut coincident_edges = exact_coincident_edges;
        if tol_allowed {
            for (slot, &st) in coincident_edges.iter_mut().zip(&strip_coincident_edges) {
                *slot = *slot || st;
            }
        }
        // Evaluate strictly on the sweep's fixed iso-line `x` so `cert_sweep_point_err`,
        // `certify_iso_hit_3d`, and `certify_iso_crossing_ivt` certify the exact owning
        // branch along `x_piece`.
        let (s, t) = sweep.at(x);
        let p = self.piece.evaluate(s, t).point;
        let (x_piece, y0_piece) = if sweep.dir == 0 { (s, t) } else { (t, s) };
        let Some((pe, y_band, sub_pts, curve_pad)) = self.cert_sweep_point_err(sweep, x, s, t, p)
        else {
            return MarginClass::Unresolved;
        };
        let quv = if let Some((b, dir)) = self.local {
            if let Some((u, v, _)) = crate::patches::taylor::ray(b, dir, p, (0.5, 0.5, 0.0)) {
                (b.u0 + u * (b.u1 - b.u0), b.v0 + v * (b.v1 - b.v0))
            } else if self
                .side
                .hull_strictly_outside(&sub_pts, curve_pad, self.clip)
            {
                return MarginClass::Outside;
            } else {
                return MarginClass::Unresolved;
            }
        } else if let Some(quv) = self.side.place(p, None) {
            quv
        } else {
            if self
                .side
                .hull_strictly_outside(&sub_pts, curve_pad, self.clip)
            {
                return MarginClass::Outside;
            }
            let Some((_, quv)) = self
                .side
                .closest_uv(p)
                .and_then(|uv| self.side.polish_iso_hit(self.piece, sweep.dir, s, t, uv))
            else {
                return MarginClass::Unresolved;
            };
            quv
        };

        let axes = self.side_axis_margins(quv);
        let bounds = self.effective_bounds();
        let d = self.side.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        let err_opt = self.side.conditional_axis_margin_err_on_hull(
            &sub_pts,
            quv,
            curve_pad,
            self.clip.is_some(),
        );
        if let Some((err_u, err_v)) = err_opt {
            let mut all_inside = true;
            for (e, opt_m) in axes.into_iter().enumerate() {
                let Some(m) = opt_m else {
                    continue;
                };
                // Add exact directed evaluation width of `(quv - bound) / span` so
                // `self.clip` bounds inherit full directed subtraction/division error.
                let (base_e, eval_w) = match e {
                    0 => (
                        err_u,
                        sub_up(
                            div_up(sub_up(quv.0, bounds[0]), su),
                            div_dn(sub_dn(quv.0, bounds[0]), su),
                        ),
                    ),
                    1 => (
                        err_u,
                        sub_up(
                            div_up(sub_up(bounds[1], quv.0), su),
                            div_dn(sub_dn(bounds[1], quv.0), su),
                        ),
                    ),
                    2 => (
                        err_v,
                        sub_up(
                            div_up(sub_up(quv.1, bounds[2]), sv),
                            div_dn(sub_dn(quv.1, bounds[2]), sv),
                        ),
                    ),
                    _ => (
                        err_v,
                        sub_up(
                            div_up(sub_up(bounds[3], quv.1), sv),
                            div_dn(sub_dn(bounds[3], quv.1), sv),
                        ),
                    ),
                };
                let err = add_up(base_e, eval_w);
                if !err.is_finite() {
                    all_inside = false;
                    continue;
                }
                if coincident_edges.get(e).copied().unwrap_or(false) {
                    let strip_tol = add_up(err, mul_up(2.0 * MARGIN_STRIP_ULPS, f64::EPSILON));
                    if m < -strip_tol {
                        return MarginClass::Outside;
                    }
                    if !exact_coincident_edges.get(e).copied().unwrap_or(false) {
                        all_inside = false;
                    }
                } else {
                    if m < -err {
                        return MarginClass::Outside;
                    }
                    if !(m > err) {
                        all_inside = false;
                    }
                }
            }
            if !all_inside {
                if axes.iter().any(|opt| opt.is_some_and(|m| m < 0.0))
                    && self
                        .side
                        .hull_strictly_outside(&sub_pts, curve_pad, self.clip)
                {
                    return MarginClass::Outside;
                }
                if !exact_coincident_spans.is_empty()
                    && self.side.certify_exact_coincident_edge_in_domain(
                        self.piece,
                        (s, t),
                        self.clip,
                        exact_coincident_edges,
                        exact_coincident_spans,
                    )
                {
                    return MarginClass::Inside;
                }
                if tol_allowed
                    && strip_coincident_edges.iter().any(|&c| c)
                    && self.side.probe_strip_edge_within_tol(
                        self.piece,
                        (s, t),
                        quv,
                        self.clip,
                        exact_coincident_edges,
                        strip_coincident_edges,
                    )
                {
                    return MarginClass::ToleranceContact;
                }
                if self.side.certify_iso_band_disjoint_3d(
                    self.piece, sweep.dir, x_piece, y_band, quv, self.clip,
                ) {
                    return MarginClass::Outside;
                }
                return MarginClass::Unresolved;
            }
        } else {
            if (axes.iter().any(|opt| opt.is_some_and(|m| m < 0.0))
                || norm(sub(self.side.at(quv.0, quv.1).0, p)) > pe)
                && self
                    .side
                    .hull_strictly_outside(&sub_pts, curve_pad, self.clip)
            {
                return MarginClass::Outside;
            }
            if !exact_coincident_spans.is_empty()
                && self.side.certify_exact_coincident_edge_in_domain(
                    self.piece,
                    (s, t),
                    self.clip,
                    exact_coincident_edges,
                    exact_coincident_spans,
                )
            {
                return MarginClass::Inside;
            }
            if tol_allowed {
                if strip_coincident_edges.iter().any(|&c| c)
                    && self.side.probe_strip_edge_within_tol(
                        self.piece,
                        (s, t),
                        quv,
                        self.clip,
                        exact_coincident_edges,
                        strip_coincident_edges,
                    )
                {
                    return MarginClass::ToleranceContact;
                }
                if self.side.probe_closed_seam_within_1ulp(
                    self.piece,
                    (s, t),
                    quv,
                    self.clip,
                    coincident_edges,
                ) {
                    return MarginClass::ToleranceContact;
                }
            }
            if !axes.iter().all(Option::is_none) {
                if self.side.certify_iso_band_disjoint_3d(
                    self.piece, sweep.dir, x_piece, y_band, quv, self.clip,
                ) {
                    return MarginClass::Outside;
                }
                return MarginClass::Unresolved;
            }
        }

        // Exact surface-surface incidence witnesses ONLY (strictly authorize `Inside`):
        // 1. Constructive 3×3 Clarke/Brouwer SSI solve (`certify_iso_hit_3d`),
        // 2. Opposite-sign 3D IVT crossing on one certified continuous ray branch
        //    (`certify_iso_crossing_ivt`), OR
        // 3. Exact projective edge identity (`exact_coincident_edges` ONLY).
        let has_exact_witness = self
            .side
            .certify_iso_hit_3d(
                self.piece,
                sweep.dir,
                x_piece,
                y0_piece,
                quv,
                y_band,
                self.clip,
                exact_coincident_edges,
            )
            .is_some()
            || self.side.certify_iso_crossing_ivt(
                self.piece,
                sweep.dir,
                x_piece,
                y0_piece,
                quv,
                y_band,
                self.clip,
                exact_coincident_edges,
            );
        if has_exact_witness {
            return MarginClass::Inside;
        }
        if !exact_coincident_spans.is_empty()
            && self.side.certify_exact_coincident_edge_in_domain(
                self.piece,
                (s, t),
                self.clip,
                exact_coincident_edges,
                exact_coincident_spans,
            )
        {
            return MarginClass::Inside;
        }
        // Explicitly tolerance-classified contacts (NEVER promoted to exact `Inside`):
        // only permitted on non-local tolerance-discovered sweeps (`found.tangents` or
        // `divide_zero_edges` boundary-edge sweeps).
        if tol_allowed {
            if strip_coincident_edges.iter().any(|&c| c)
                && self.side.probe_strip_edge_within_tol(
                    self.piece,
                    (s, t),
                    quv,
                    self.clip,
                    exact_coincident_edges,
                    strip_coincident_edges,
                )
            {
                return MarginClass::ToleranceContact;
            }
            let has_open_axes = !axes.iter().all(Option::is_none);
            if self.side.probe_ray_within_1ulp(
                self.piece,
                sweep.dir,
                x_piece,
                y0_piece,
                y_band,
                quv,
                &sub_pts,
                curve_pad,
                self.clip,
                coincident_edges,
                has_open_axes,
            ) {
                return MarginClass::ToleranceContact;
            }
            if self.side.probe_closed_seam_within_1ulp(
                self.piece,
                (s, t),
                quv,
                self.clip,
                coincident_edges,
            ) {
                return MarginClass::ToleranceContact;
            }
        }
        if self
            .side
            .certify_iso_band_disjoint_3d(self.piece, sweep.dir, x_piece, y_band, quv, self.clip)
        {
            return MarginClass::Outside;
        }
        MarginClass::Unresolved
    }

    /// Places piece-local `(s, t)` with 3D point `p` under the exact zero-margin
    /// policy (`m_e >= 0.0` for all non-coincident open axes; proved collapsed poles
    /// clamp via `Side::clamped`, and proved coincident boundary-edge axes clamp only
    /// within the certified margin-strip band).
    fn place_inside_at(
        &self,
        s: f64,
        t: f64,
        p: V3,
        hint: Option<(f64, f64)>,
        coincident_edges: [bool; 4],
    ) -> Option<(CurvePoint, (f64, f64))> {
        let (mut q, mut quv) = if let Some((b, dir)) = self.local {
            let (q, _, quv) = self.ray_point(s, t, p, b, dir)?;
            (q, quv)
        } else {
            let quv = self.side.place(p, hint)?;
            let piece = self.piece;
            let mine = Param {
                patch: piece.patch,
                u: piece.u0 + s * (piece.u1 - piece.u0),
                v: piece.v0 + t * (piece.v1 - piece.v0),
            };
            let theirs = Param {
                patch: self.side.index,
                u: quv.0,
                v: quv.1,
            };
            let (a, b) = if self.p_is_a {
                (mine, theirs)
            } else {
                (theirs, mine)
            };
            (CurvePoint { p, a, b }, quv)
        };
        let bounds = self.effective_bounds();
        let mut axes = self.side_axis_margins(quv);
        // Collapsed pole/apex edge clamping when `clip` is absent.
        if self.local.is_none()
            && self.clip.is_none()
            && axes.iter().any(|opt| opt.is_some_and(|m| m < 0.0))
        {
            if let Some(c) = self.side.clamped(p, quv) {
                quv = c;
                axes = self.side_axis_margins(quv);
            }
        }
        let strip_tol = 2.0 * MARGIN_STRIP_ULPS * f64::EPSILON;
        for (e, opt_m) in axes.into_iter().enumerate() {
            let Some(m) = opt_m else {
                continue;
            };
            if m < 0.0 {
                if coincident_edges.get(e).copied().unwrap_or(false) && m >= -strip_tol {
                    match e {
                        0 => quv.0 = bounds[0],
                        1 => quv.0 = bounds[1],
                        2 => quv.1 = bounds[2],
                        _ => quv.1 = bounds[3],
                    }
                } else {
                    return None;
                }
            }
        }
        if self.p_is_a {
            q.b.u = quv.0;
            q.b.v = quv.1;
        } else {
            q.a.u = quv.0;
            q.a.v = quv.1;
        }
        Some((q, quv))
    }

    fn place_inside_polished(
        &self,
        sweep: &Sweep,
        s: f64,
        t: f64,
        p: V3,
        hint: Option<(f64, f64)>,
        coincident_edges: [bool; 4],
    ) -> Option<(CurvePoint, (f64, f64))> {
        if self.local.is_some() {
            return None;
        }
        let uv0 = hint.or_else(|| self.side.closest_uv(p))?;
        let ((ps, pt), quv) = self.side.polish_iso_hit(self.piece, sweep.dir, s, t, uv0)?;
        let cell_slack = 1e-12;
        if ps >= sweep.cell_s.0 - cell_slack
            && ps <= sweep.cell_s.1 + cell_slack
            && pt >= sweep.cell_t.0 - cell_slack
            && pt <= sweep.cell_t.1 + cell_slack
        {
            self.check_inside_quv(
                ps,
                pt,
                self.piece.evaluate(ps, pt).point,
                quv,
                coincident_edges,
            )
        } else {
            None
        }
    }

    fn place_inside(
        &self,
        sweep: &Sweep,
        x: f64,
        hint: Option<(f64, f64)>,
        coincident_edges: [bool; 4],
    ) -> Option<(CurvePoint, (f64, f64))> {
        let (s, t) = self.placed(sweep.at(x));
        let p = self.piece.evaluate(s, t).point;
        self.place_inside_at(s, t, p, hint, coincident_edges)
            .or_else(|| self.place_inside_polished(sweep, s, t, p, hint, coincident_edges))
    }

    /// Validates an already-placed `(s, t, p, quv)` pair under the exact
    /// zero-margin open-axis policy (matching `place_inside_at` verbatim).
    fn check_inside_quv(
        &self,
        s: f64,
        t: f64,
        p: V3,
        mut quv: (f64, f64),
        coincident_edges: [bool; 4],
    ) -> Option<(CurvePoint, (f64, f64))> {
        let piece = self.piece;
        let mine = Param {
            patch: piece.patch,
            u: piece.u0 + s * (piece.u1 - piece.u0),
            v: piece.v0 + t * (piece.v1 - piece.v0),
        };
        let bounds = self.effective_bounds();
        let mut axes = self.side_axis_margins(quv);
        if self.local.is_none()
            && self.clip.is_none()
            && axes.iter().any(|opt| opt.is_some_and(|m| m < 0.0))
        {
            if let Some(c) = self.side.clamped(p, quv) {
                quv = c;
                axes = self.side_axis_margins(quv);
            }
        }
        let strip_tol = 2.0 * MARGIN_STRIP_ULPS * f64::EPSILON;
        for (e, opt_m) in axes.into_iter().enumerate() {
            let Some(m) = opt_m else {
                continue;
            };
            if m < 0.0 {
                if coincident_edges.get(e).copied().unwrap_or(false) && m >= -strip_tol {
                    match e {
                        0 => quv.0 = bounds[0],
                        1 => quv.0 = bounds[1],
                        2 => quv.1 = bounds[2],
                        _ => quv.1 = bounds[3],
                    }
                } else {
                    return None;
                }
            }
        }
        let theirs = Param {
            patch: self.side.index,
            u: quv.0,
            v: quv.1,
        };
        let (a, b) = if self.p_is_a {
            (mine, theirs)
        } else {
            (theirs, mine)
        };
        Some((CurvePoint { p, a, b }, quv))
    }

    /// The curve point at piece-local (s, t), whose 3D point is p: the other
    /// patch's parameters and the margin they have inside its domain (used only
    /// by isolated single-point contacts `contact_at`).
    fn point_at(
        &self,
        s: f64,
        t: f64,
        p: V3,
        hint: Option<(f64, f64)>,
    ) -> Option<(CurvePoint, f64, (f64, f64))> {
        let piece = self.piece;
        if let Some((b, dir)) = self.local {
            return self.ray_point(s, t, p, b, dir);
        }
        let mut quv = self.side.place(p, hint)?;
        let mine = Param {
            patch: piece.patch,
            u: piece.u0 + s * (piece.u1 - piece.u0),
            v: piece.v0 + t * (piece.v1 - piece.v0),
        };
        let mut margin = self.side.margin(quv, 0.0);
        if self.clip.is_none() && margin < -1e-12 {
            if let Some(c) = self.side.clamped(p, quv) {
                quv = c;
                margin = 0.0;
            }
        }
        if let Some([u0, u1, v0, v1]) = self.clip {
            let d = self.side.domain;
            let (su, sv) = (d[1] - d[0], d[3] - d[2]);
            margin = margin
                .min((quv.0 - u0) / su)
                .min((u1 - quv.0) / su)
                .min((quv.1 - v0) / sv)
                .min((v1 - quv.1) / sv);
        }
        let theirs = Param {
            patch: self.side.index,
            u: quv.0,
            v: quv.1,
        };
        let (a, b) = if self.p_is_a {
            (mine, theirs)
        } else {
            (theirs, mine)
        };
        Some((CurvePoint { p, a, b }, margin, quv))
    }

    /// `point_at` for a local field: B's parameters where the line through p
    /// along the field's direction meets B's piece (inside that piece's square
    /// its polynomial is the patch), the point halfway to it, and the margin
    /// inside the piece's square and the patch's domain.
    fn ray_point(
        &self,
        s: f64,
        t: f64,
        p: V3,
        b: &Piece,
        dir: V3,
    ) -> Option<(CurvePoint, f64, (f64, f64))> {
        let (u, v, l) = crate::patches::taylor::ray(b, dir, p, (0.5, 0.5, 0.0))?;
        let quv = (b.u0 + u * (b.u1 - b.u0), b.v0 + v * (b.v1 - b.v0));
        let d = self.side.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        let margin = self
            .side
            .margin(quv, 0.0)
            .min((u.min(1.0 - u) * (b.u1 - b.u0) / su).min(v.min(1.0 - v) * (b.v1 - b.v0) / sv));
        let piece = self.piece;
        let mine = Param {
            patch: piece.patch,
            u: piece.u0 + s * (piece.u1 - piece.u0),
            v: piece.v0 + t * (piece.v1 - piece.v0),
        };
        let theirs = Param {
            patch: self.side.index,
            u: quv.0,
            v: quv.1,
        };
        let (a, bp) = if self.p_is_a {
            (mine, theirs)
        } else {
            (theirs, mine)
        };
        let half = 0.5 * l;
        let at = [
            p[0] + half * dir[0],
            p[1] + half * dir[1],
            p[2] + half * dir[2],
        ];
        Some((CurvePoint { p: at, a, b: bp }, margin, quv))
    }

    /// Exact boundary crossing point between an inside parameter `inside_l` and
    /// an outside parameter `outside_l`, keeping the inside end under the unified
    /// zero-margin policy (`place_inside`).
    fn bisect_boundary(
        &self,
        sweep: &Sweep,
        x_of: &dyn Fn(f64) -> f64,
        mut inside_l: f64,
        mut outside_l: f64,
        hint: Option<(f64, f64)>,
        coincident_edges: [bool; 4],
    ) -> Option<CurvePoint> {
        let probe = |l: f64| {
            self.place_inside(sweep, x_of(l), hint, coincident_edges)
                .or_else(|| self.place_inside(sweep, x_of(l), None, coincident_edges))
        };
        for _ in 0..60 {
            let mid = 0.5 * (inside_l + outside_l);
            if probe(mid).is_some() {
                inside_l = mid;
            } else {
                outside_l = mid;
            }
        }
        probe(inside_l).map(|(q, _)| q)
    }

    /// All sweep parameters `l` in `[0, 1]` where a non-planar / curved (or
    /// plane-fallback) boundary edge meets `self.piece` on `sweep`'s branch.
    /// Sets `*coincident` if the sweep is proved to lie on `edge`.
    /// Returns `None` if any candidate box cannot be certified excluded or isolated.
    #[allow(clippy::too_many_arguments)]
    fn edge_piece_events(
        &self,
        sweep: &Sweep,
        orient: bool,
        edge: &EmitEdge,
        carrier: usize,
        events: &mut Vec<SweepEvent>,
        coincident: &mut EdgeCoinc,
    ) -> Option<()> {
        let local_dir = self.local.map(|(_, d)| d);
        if local_dir.is_none() && boxes_apart(&edge.bounds, self.piece.bounds(), self.pad) {
            return Some(());
        }
        let bern_matches = |a: &Bern, b: &Bern| -> bool {
            if a.du != b.du || a.dv != b.dv || a.c.len() != b.c.len() {
                return false;
            }
            let sc = a.max_abs().max(b.max_abs()).max(f64::MIN_POSITIVE);
            let tol = mul_up(128.0 * ((a.du + a.dv + 2) as f64) * f64::EPSILON, sc);
            a.c.iter().zip(&b.c).all(|(&x, &y)| (x - y).abs() <= tol)
        };
        let field_err = if self.local.is_some() {
            if let (Some((raw_g, _, Some(local_band))), Some((local_grad, local_hess))) =
                (self.piece_g, self.local_derivs)
            {
                let cell_raw = raw_g.restrict(
                    sweep.cell_s.0,
                    sweep.cell_s.1,
                    sweep.cell_t.0,
                    sweep.cell_t.1,
                );
                let proved_dom = [-GROW, 1.0 + GROW, -GROW, 1.0 + GROW];
                if bern_matches(&sweep.g, &cell_raw) {
                    FieldError::FunctionBounds {
                        val_err: local_band,
                        grad_err_piece: Some(local_grad),
                        proved_dom,
                    }
                } else if !orient && bern_matches(&sweep.g, &cell_raw.derivative(1 - sweep.dir)) {
                    let w_cell = if sweep.dir == 0 {
                        sweep.cell_t.1 - sweep.cell_t.0
                    } else {
                        sweep.cell_s.1 - sweep.cell_s.0
                    };
                    FieldError::FunctionBounds {
                        val_err: mul_up(local_grad, w_cell),
                        grad_err_piece: Some(mul_up(local_hess, w_cell)),
                        proved_dom,
                    }
                } else {
                    FieldError::FunctionBounds {
                        val_err: sweep.clear,
                        grad_err_piece: None,
                        proved_dom: [0.0, 1.0, 0.0, 1.0],
                    }
                }
            } else {
                FieldError::FunctionBounds {
                    val_err: sweep.clear,
                    grad_err_piece: None,
                    proved_dom: [0.0, 1.0, 0.0, 1.0],
                }
            }
        } else if let Some(Field::Algebraic(form)) = self.field_surf {
            let is_raw = self.piece_g.is_some_and(|(raw_g, _, _)| {
                let cell_raw = raw_g.restrict(
                    sweep.cell_s.0,
                    sweep.cell_s.1,
                    sweep.cell_t.0,
                    sweep.cell_t.1,
                );
                bern_matches(&sweep.g, &cell_raw)
            });
            if is_raw {
                let d = form.degree;
                let w_a_max = add_up(
                    self.piece.c.iter().fold(0.0_f64, |m, h| m.max(h[3])),
                    self.piece.hom_err[3],
                );
                let mut w_a_pow_dm1 = 1.0_f64;
                for _ in 0..d.saturating_sub(1) {
                    w_a_pow_dm1 = mul_up(w_a_pow_dm1, w_a_max);
                }
                let w_a_pow_d = if d == 0 {
                    1.0
                } else {
                    mul_up(w_a_pow_dm1, w_a_max)
                };
                let f_max = add_up(
                    form.max_f_on_patch,
                    mul_up(64.0 * f64::EPSILON, form.max_f_on_patch),
                );
                let hom_err_g = form.hom_compose_err(self.piece).unwrap_or(f64::INFINITY);
                let val_err = add_up(mul_up(w_a_pow_d, f_max), hom_err_g);
                let deg_e = edge.curve.len().saturating_sub(1);
                let w_e_min = sub_dn(
                    edge.curve.iter().fold(f64::INFINITY, |m, h| m.min(h[3])),
                    edge.hom_err[3],
                );
                let mut dw_e_max = 0.0_f64;
                let two_ew = mul_up(2.0, edge.hom_err[3]);
                for w in edge.curve.windows(2) {
                    if let [a, b] = w {
                        let diff = add_up(sub_up(a[3], b[3]).max(sub_up(b[3], a[3])), two_ew);
                        dw_e_max = dw_e_max.max(diff);
                    }
                }
                dw_e_max = mul_up(deg_e as f64, dw_e_max);
                let n_deg = (d.saturating_mul(deg_e)) as f64;
                let df_du_rate = if w_e_min > 0.0 && w_e_min.is_finite() {
                    mul_up(
                        add_up(
                            mul_up(2.0, n_deg),
                            mul_up(d as f64, div_up(dw_e_max, w_e_min)),
                        ),
                        f_max,
                    )
                } else {
                    f64::INFINITY
                };
                let gu_rate = mul_up(w_a_pow_d, df_du_rate);
                let nv = self.piece.dv + 1;
                let two_pwa = mul_up(2.0, self.piece.hom_err[3]);
                let mut dwa_ds = 0.0_f64;
                for i in 0..self.piece.du {
                    for j in 0..nv {
                        if let (Some(a), Some(b)) = (
                            self.piece.c.get(i * nv + j),
                            self.piece.c.get((i + 1) * nv + j),
                        ) {
                            let diff = add_up(sub_up(a[3], b[3]).max(sub_up(b[3], a[3])), two_pwa);
                            dwa_ds = dwa_ds.max(diff);
                        }
                    }
                }
                dwa_ds = mul_up(self.piece.du as f64, dwa_ds);
                let mut dwa_dt = 0.0_f64;
                for i in 0..=self.piece.du {
                    for j in 0..self.piece.dv {
                        if let (Some(a), Some(b)) = (
                            self.piece.c.get(i * nv + j),
                            self.piece.c.get(i * nv + j + 1),
                        ) {
                            let diff = add_up(sub_up(a[3], b[3]).max(sub_up(b[3], a[3])), two_pwa);
                            dwa_dt = dwa_dt.max(diff);
                        }
                    }
                }
                dwa_dt = mul_up(self.piece.dv as f64, dwa_dt);
                let (raw_du, raw_dv) = self
                    .piece_g
                    .map_or((sweep.g.du, sweep.g.dv), |(rg, _, _)| (rg.du, rg.dv));
                let gv_rate_fit = if d == 0 || dwa_ds == 0.0 {
                    0.0
                } else {
                    mul_up(mul_up(d as f64, w_a_pow_dm1), mul_up(dwa_ds, f_max))
                };
                let gw_rate_fit = if d == 0 || dwa_dt == 0.0 {
                    0.0
                } else {
                    mul_up(mul_up(d as f64, w_a_pow_dm1), mul_up(dwa_dt, f_max))
                };
                let gv_rate = add_up(gv_rate_fit, mul_up(2.0 * (raw_du as f64), hom_err_g));
                let gw_rate = add_up(gw_rate_fit, mul_up(2.0 * (raw_dv as f64), hom_err_g));
                FieldError::AlgebraicExact {
                    val_err,
                    gu_rate,
                    gv_rate,
                    gw_rate,
                }
            } else if !orient {
                // For `found.tangents` (`Valley::Tangent` / `contact_curve`), `clip_sweep`
                // emits and clips the concrete polynomial zero-set `Γ_sweep = {sweep.g == 0}`:
                // `sweep.g(s, t) == 0` is the exact defining equation of `sweep.at(x)` (only
                // float roundoff, never an approximate surrogate for a crossing branch).
                FieldError::BernsteinCoef(round_up(16.0 * f64::EPSILON * sweep.g.max_abs()))
            } else {
                FieldError::FunctionBounds {
                    val_err: f64::INFINITY,
                    grad_err_piece: None,
                    proved_dom: [0.0, 1.0, 0.0, 1.0],
                }
            }
        } else if self.piece.is_exact_from_patch() {
            FieldError::BernsteinCoef(round_up(16.0 * f64::EPSILON * sweep.g.max_abs()))
        } else {
            let is_raw = self.piece_g.is_some_and(|(raw_g, _, _)| {
                let cell_raw = raw_g.restrict(
                    sweep.cell_s.0,
                    sweep.cell_s.1,
                    sweep.cell_t.0,
                    sweep.cell_t.1,
                );
                bern_matches(&sweep.g, &cell_raw)
            });
            let hom_err_g = self
                .field_surf
                .and_then(|f| f.hom_compose_err(self.piece))
                .unwrap_or(f64::INFINITY);
            if is_raw && hom_err_g.is_finite() {
                FieldError::BernsteinCoef(add_up(
                    round_up(16.0 * f64::EPSILON * sweep.g.max_abs()),
                    hom_err_g,
                ))
            } else if !orient {
                FieldError::BernsteinCoef(round_up(16.0 * f64::EPSILON * sweep.g.max_abs()))
            } else {
                FieldError::FunctionBounds {
                    val_err: f64::INFINITY,
                    grad_err_piece: None,
                    proved_dom: [0.0, 1.0, 0.0, 1.0],
                }
            }
        };
        let raw_barrier = if let (Some(Field::Algebraic(form)), Some((raw_g, _, _))) =
            (self.field_surf, self.piece_g)
        {
            let w_a_max = self.piece.c.iter().fold(0.0_f64, |m, h| m.max(h[3]));
            let w_a_max_true = add_up(w_a_max, self.piece.hom_err[3]);
            let mut w_pow = 1.0_f64;
            for _ in 0..form.degree {
                w_pow = mul_up(w_pow, w_a_max_true);
            }
            let hom_err_g = form.hom_compose_err(self.piece).unwrap_or(f64::INFINITY);
            let raw_err = add_up(mul_up(w_pow, form.max_f_on_patch), hom_err_g);
            raw_err.is_finite().then_some((raw_g, raw_err))
        } else {
            None
        };
        let pad_eff = add_up(
            add_up(self.pad, edge.hom_err_3d),
            self.piece.hom_cartesian_err().unwrap_or(f64::INFINITY),
        );
        solve_edge_sweep(
            self.piece,
            sweep,
            &edge.curve,
            edge.c_err.as_deref(),
            edge.hom_err,
            &edge.bounds,
            edge.min_stretch,
            edge.exact_from_patch,
            local_dir,
            orient,
            pad_eff,
            field_err,
            raw_barrier,
            carrier,
            events,
            coincident,
        )
    }

    /// Detects a folded degree-2 straight coordinate-edge sweep whose 3D derivative
    /// vanishes at an interior stationary point `r ∈ (1e-6, 1 - 1e-6)` (e.g. `y23_t6_ex6`),
    /// returning `r` so `emit` can split the sweep into two strictly monotone halves before
    /// clipping (eliminating interior fold ambiguity completely).
    fn folded_edge_split(&self, sweep: &Sweep) -> Option<f64> {
        let e_idx = sweep_edge_idx(&sweep.g, sweep.dir)?;
        let (u0, u1, v0, v1) = if sweep.dir == 0 {
            (sweep.x0, sweep.x1, 0.0, 1.0)
        } else {
            (0.0, 1.0, sweep.x0, sweep.x1)
        };
        let ps0 = sweep.cell_s.0 + u0 * (sweep.cell_s.1 - sweep.cell_s.0);
        let ps1 = sweep.cell_s.0 + u1 * (sweep.cell_s.1 - sweep.cell_s.0);
        let pt0 = sweep.cell_t.0 + v0 * (sweep.cell_t.1 - sweep.cell_t.0);
        let pt1 = sweep.cell_t.0 + v1 * (sweep.cell_t.1 - sweep.cell_t.0);
        let c_edge = self.piece.restrict(ps0, ps1, pt0, pt1).edge(e_idx);
        if c_edge.len() != 3 {
            return None;
        }
        let (&h0, &h1, &h2) = (c_edge.first()?, c_edge.get(1)?, c_edge.get(2)?);
        if !(h0[3] > 0.0 && h0[3] == h1[3] && h1[3] == h2[3] && h0[3].is_finite()) {
            return None;
        }
        let p0 = [h0[0] / h0[3], h0[1] / h0[3], h0[2] / h0[3]];
        let p1 = [h1[0] / h1[3], h1[1] / h1[3], h1[2] / h1[3]];
        let p2 = [h2[0] / h2[3], h2[1] / h2[3], h2[2] / h2[3]];
        let d0 = sub(p1, p0);
        let d1 = sub(p2, p1);
        let span = norm(d0) + norm(d1);
        if !(span > f64::MIN_POSITIVE && dot(d0, d1) < 0.0) {
            return None;
        }
        let diff = sub(d0, d1);
        let denom = dot(diff, diff);
        if !(denom > f64::MIN_POSITIVE) {
            return None;
        }
        let r = dot(d0, diff) / denom;
        if !(1e-6..=(1.0 - 1e-6)).contains(&r) {
            return None;
        }
        let deriv_at_r = [
            2.0 * ((1.0 - r) * d0[0] + r * d1[0]),
            2.0 * ((1.0 - r) * d0[1] + r * d1[1]),
            2.0 * ((1.0 - r) * d0[2] + r * d1[2]),
        ];
        (norm(deriv_at_r) <= 1e-12 * span).then_some(r)
    }

    /// The sweep's arcs inside the other patch's domain, partitioned at every
    /// certified boundary crossing or tangency uncertainty bracket under one
    /// unified exact zero-margin policy (`open_margin >= 0.0` with certified
    /// Krawczyk inverse boxes); oriented along nA × nB when `orient`, else along
    /// the sweep. Returns `None` (`Unresolved`) if any boundary event is
    /// unresolved, brackets overlap ambiguously, any midpoint cannot be
    /// certified inside/outside, or any inside-run sample or endpoint fails
    /// placement.
    #[allow(clippy::type_complexity)]
    fn emit(
        &self,
        sweep: &Sweep,
        orient: bool,
        allow_tol_contact: bool,
    ) -> Option<Vec<(Vec<CurvePoint>, bool)>> {
        let span = sweep.x1 - sweep.x0;
        if !(span > 0.0) {
            return Some(Vec::new());
        }
        if let Some(r_fold) = self.folded_edge_split(sweep) {
            let x_fold = sweep.x0 + r_fold * span;
            let mut s1 = sweep.clone();
            s1.x1 = x_fold;
            let mut s2 = sweep.clone();
            s2.x0 = x_fold;
            let mut runs = self.emit_single(&s1, orient, allow_tol_contact)?;
            runs.extend(self.emit_single(&s2, orient, allow_tol_contact)?);
            return Some(runs);
        }
        self.emit_single(sweep, orient, allow_tol_contact)
    }

    #[allow(clippy::type_complexity)]
    fn emit_single(
        &self,
        sweep: &Sweep,
        orient: bool,
        allow_tol_contact: bool,
    ) -> Option<Vec<(Vec<CurvePoint>, bool)>> {
        let tol_allowed = allow_tol_contact && self.local.is_none();
        let span = sweep.x1 - sweep.x0;
        if !(span > 0.0) {
            return Some(Vec::new());
        }
        let x_of = |l: f64| sweep.x0 + l * span;
        let mut events: Vec<SweepEvent> = Vec::new();
        let mut exact_coincident_edges = [false; 4];
        let mut exact_coincident_spans: Vec<(usize, usize)> = Vec::new();
        let mut strip_coincident_edges = [false; 4];
        let mut coincident_edges = [false; 4];
        let mut carrier_id = 0usize;
        let plane_extra_g_err: Option<f64> = if self.piece.is_exact_from_patch() {
            Some(0.0)
        } else if matches!(self.field_surf, Some(Field::Analytic(_))) {
            let matches_raw = self.piece_g.is_some_and(|(raw_g, _, _)| {
                let cell_raw = raw_g.restrict(
                    sweep.cell_s.0,
                    sweep.cell_s.1,
                    sweep.cell_t.0,
                    sweep.cell_t.1,
                );
                if sweep.g.du != cell_raw.du
                    || sweep.g.dv != cell_raw.dv
                    || sweep.g.c.len() != cell_raw.c.len()
                {
                    return false;
                }
                let sc = sweep
                    .g
                    .max_abs()
                    .max(cell_raw.max_abs())
                    .max(f64::MIN_POSITIVE);
                let tol = mul_up(
                    128.0 * ((sweep.g.du + sweep.g.dv + 2) as f64) * f64::EPSILON,
                    sc,
                );
                sweep
                    .g
                    .c
                    .iter()
                    .zip(&cell_raw.c)
                    .all(|(&x, &y)| (x - y).abs() <= tol)
            });
            if matches_raw {
                self.field_surf
                    .and_then(|f| f.hom_compose_err(self.piece))
                    .filter(|e| e.is_finite())
            } else {
                None
            }
        } else {
            None
        };
        for plane in &self.boundary_planes {
            let cid = carrier_id;
            carrier_id += 1;
            let mut plane_events = Vec::new();
            let p_res = if let Some(extra_g) = plane_extra_g_err {
                solve_gb_with_err(
                    sweep,
                    &plane.b,
                    plane.clear,
                    extra_g,
                    cid,
                    &mut plane_events,
                )
            } else {
                PlaneSolve::CoplanarFallback
            };
            match p_res {
                PlaneSolve::Resolved => events.extend(plane_events),
                PlaneSolve::CoplanarFallback | PlaneSolve::Unresolved => {
                    if plane.fallback_edges.is_empty() {
                        return None;
                    }
                    for edge in &plane.fallback_edges {
                        let cid_e = carrier_id;
                        carrier_id += 1;
                        let mut on_edge = EdgeCoinc::None;
                        self.edge_piece_events(
                            sweep,
                            orient,
                            edge,
                            cid_e,
                            &mut events,
                            &mut on_edge,
                        )?;
                        match on_edge {
                            EdgeCoinc::Exact => {
                                if let Some(slot) = exact_coincident_edges.get_mut(edge.side_edge) {
                                    *slot = true;
                                }
                                if let Some(p_idx) = edge.piece_idx {
                                    exact_coincident_spans.push((edge.side_edge, p_idx));
                                }
                                if let Some(slot) = coincident_edges.get_mut(edge.side_edge) {
                                    *slot = true;
                                }
                            }
                            EdgeCoinc::Strip => {
                                if let Some(slot) = strip_coincident_edges.get_mut(edge.side_edge) {
                                    *slot = true;
                                }
                                if let Some(slot) = coincident_edges.get_mut(edge.side_edge) {
                                    *slot = true;
                                }
                            }
                            EdgeCoinc::None => {}
                        }
                    }
                }
            }
        }
        for edge in &self.boundary_edges {
            let cid = carrier_id;
            carrier_id += 1;
            let mut on_edge = EdgeCoinc::None;
            self.edge_piece_events(sweep, orient, edge, cid, &mut events, &mut on_edge)?;
            match on_edge {
                EdgeCoinc::Exact => {
                    if let Some(slot) = exact_coincident_edges.get_mut(edge.side_edge) {
                        *slot = true;
                    }
                    if let Some(p_idx) = edge.piece_idx {
                        exact_coincident_spans.push((edge.side_edge, p_idx));
                    }
                    if let Some(slot) = coincident_edges.get_mut(edge.side_edge) {
                        *slot = true;
                    }
                }
                EdgeCoinc::Strip => {
                    if let Some(slot) = strip_coincident_edges.get_mut(edge.side_edge) {
                        *slot = true;
                    }
                    if let Some(slot) = coincident_edges.get_mut(edge.side_edge) {
                        *slot = true;
                    }
                }
                EdgeCoinc::None => {}
            }
        }
        let clusters = cluster_sweep_events(events)?;

        // Classify every strictly open interval `(c_k.hi, c_{k+1}.lo)` outside
        // all uncertainty brackets at strictly interior probes under the exact
        // zero-margin policy: `Unresolved` refuses (`None`) rather than guessing.
        // Preserve exact (`Inside`) vs tolerance (`ToleranceContact`) provenance
        // all the way through run assembly into the public `CurveKind`.
        let mut gap_classes: Vec<GapClass> = Vec::with_capacity(clusters.len().saturating_sub(1));
        for w in clusters.windows(2) {
            let [c0, c1] = w else {
                continue;
            };
            if !(c1.lo > c0.hi) {
                return None;
            }
            let mut class = MarginClass::Unresolved;
            for alpha in [0.5_f64, 0.37, 0.63] {
                let probe = c0.hi + alpha * (c1.lo - c0.hi);
                if !(probe > c0.hi && probe < c1.lo) {
                    continue;
                }
                class = self.classify_gap_point(
                    sweep,
                    x_of(probe),
                    exact_coincident_edges,
                    &exact_coincident_spans,
                    strip_coincident_edges,
                    tol_allowed,
                );
                if class != MarginClass::Unresolved {
                    break;
                }
            }
            let gc = match class {
                MarginClass::Inside => GapClass::ExactInside,
                MarginClass::ToleranceContact if tol_allowed => GapClass::ToleranceContact,
                MarginClass::ToleranceContact | MarginClass::Unresolved => return None,
                MarginClass::Outside => GapClass::Outside,
            };
            gap_classes.push(gc);
        }

        // Validate ALL multi-carrier overlap clusters (interior AND both endpoints):
        // - Interior cluster with >= 2 non-exact carriers between two gaps of the SAME
        //   inside/outside parity could conceal a short opposite-sign arc -> refuse (`None`).
        // - Endpoint cluster (0.0 or 1.0) with >= 2 non-boundary-exact events adjacent to
        //   an OUTSIDE gap could conceal a short inside arc touching the endpoint -> refuse.
        let is_inside = |gc: GapClass| gc != GapClass::Outside;
        for (idx, &cl) in clusters.iter().enumerate() {
            if !cl.all_exact {
                if idx == 0 {
                    if !gap_classes.first().copied().is_some_and(is_inside) {
                        if cl.ambig_count >= 2 {
                            return None;
                        }
                        if cl.ambig_count == 1 && cl.hi > 0.0 {
                            let end_cls = self.classify_gap_point(
                                sweep,
                                x_of(0.0),
                                exact_coincident_edges,
                                &exact_coincident_spans,
                                strip_coincident_edges,
                                tol_allowed,
                            );
                            if end_cls != MarginClass::Outside {
                                return None;
                            }
                        }
                    }
                } else if idx + 1 == clusters.len() {
                    if !gap_classes.last().copied().is_some_and(is_inside) {
                        if cl.ambig_count >= 2 {
                            return None;
                        }
                        if cl.ambig_count == 1 && cl.lo < 1.0 {
                            let end_cls = self.classify_gap_point(
                                sweep,
                                x_of(1.0),
                                exact_coincident_edges,
                                &exact_coincident_spans,
                                strip_coincident_edges,
                                tol_allowed,
                            );
                            if end_cls != MarginClass::Outside {
                                return None;
                            }
                        }
                    }
                } else if cl.count >= 2 {
                    let prev_in = gap_classes.get(idx - 1).copied().map(is_inside);
                    let next_in = gap_classes.get(idx).copied().map(is_inside);
                    if prev_in == next_in {
                        return None;
                    }
                }
            }
        }

        let mut inside_runs: Vec<(SweepCluster, SweepCluster, bool)> = Vec::new();
        for (idx, &gc) in gap_classes.iter().enumerate() {
            let is_exact = match gc {
                GapClass::Outside => continue,
                GapClass::ExactInside => true,
                GapClass::ToleranceContact => false,
            };
            let (Some(&c0), Some(&c1)) = (clusters.get(idx), clusters.get(idx + 1)) else {
                return None;
            };
            match inside_runs.last_mut() {
                Some((_, prev_end, prev_exact))
                    if *prev_exact == is_exact
                        && (prev_end.lo - c0.lo).abs() <= 4.0 * f64::EPSILON
                        && (prev_end.hi - c0.hi).abs() <= 4.0 * f64::EPSILON =>
                {
                    *prev_end = c1;
                }
                _ => inside_runs.push((c0, c1, is_exact)),
            }
        }

        let mut runs = Vec::new();
        for (start_cl, end_cl, is_exact) in inside_runs {
            let place_coinc = if is_exact {
                exact_coincident_edges
            } else {
                coincident_edges
            };
            let (start_lo, start_hi) = (start_cl.lo, start_cl.hi);
            let (end_lo, end_hi) = (end_cl.lo, end_cl.hi);
            let inner_span = end_lo - start_hi;
            if !(inner_span > 0.0) {
                return None;
            }
            let curve = |u: f64| {
                let l = start_hi + u * inner_span;
                let (s, t) = sweep.at(x_of(l));
                (self.piece.evaluate(s, t).point, (s, t))
            };
            let samples: Vec<(f64, V3, (f64, f64))> = sample_points(&curve, self.spacing)
                .into_iter()
                .map(|(u, p, at)| {
                    let l = start_hi + u * inner_span;
                    let (s, t) = self.placed(at);
                    if (s, t) == at {
                        (l, p, at)
                    } else {
                        (l, self.piece.evaluate(s, t).point, (s, t))
                    }
                })
                .collect();

            let mut hint = None;
            let mut mid_pts: Vec<(f64, CurvePoint, (f64, f64))> = Vec::with_capacity(samples.len());
            let inner_end = samples.len().saturating_sub(1);
            for &(l, p, (s, t)) in samples.get(1..inner_end).unwrap_or_default() {
                let (q, quv) = self
                    .place_inside_at(s, t, p, hint, place_coinc)
                    .or_else(|| self.place_inside_at(s, t, p, None, place_coinc))
                    .or_else(|| self.place_inside_polished(sweep, s, t, p, hint, place_coinc))?;
                hint = Some(quv);
                mid_pts.push((l, q, quv));
            }
            if mid_pts.is_empty() {
                let l_mid = 0.5 * (start_hi + end_lo);
                let (q, quv) = self.place_inside(sweep, x_of(l_mid), None, place_coinc)?;
                mid_pts.push((l_mid, q, quv));
            }
            let &(first_l, _, first_uv) = mid_pts.first()?;
            let &(last_l, _, last_uv) = mid_pts.last()?;

            let start_pt = if start_cl.count == 0 {
                self.place_inside(sweep, x_of(start_lo), Some(first_uv), place_coinc)
                    .or_else(|| self.place_inside(sweep, x_of(start_lo), None, place_coinc))
                    .map(|(q, _)| q)
            } else {
                self.place_inside(sweep, x_of(start_lo), Some(first_uv), place_coinc)
                    .or_else(|| self.place_inside(sweep, x_of(start_lo), None, place_coinc))
                    .map(|(q, _)| q)
                    .or_else(|| {
                        self.bisect_boundary(
                            sweep,
                            &x_of,
                            first_l,
                            start_lo,
                            Some(first_uv),
                            place_coinc,
                        )
                    })
            }?;
            let end_pt = if end_cl.count == 0 {
                self.place_inside(sweep, x_of(end_hi), Some(last_uv), place_coinc)
                    .or_else(|| self.place_inside(sweep, x_of(end_hi), None, place_coinc))
                    .map(|(q, _)| q)
            } else {
                self.place_inside(sweep, x_of(end_hi), Some(last_uv), place_coinc)
                    .or_else(|| self.place_inside(sweep, x_of(end_hi), None, place_coinc))
                    .map(|(q, _)| q)
                    .or_else(|| {
                        self.bisect_boundary(
                            sweep,
                            &x_of,
                            last_l,
                            end_hi,
                            Some(last_uv),
                            place_coinc,
                        )
                    })
            }?;

            let mut run = Vec::with_capacity(mid_pts.len() + 2);
            run.push(start_pt);
            run.extend(mid_pts.into_iter().map(|(_, q, _)| q));
            run.push(end_pt);
            if run.len() > 1 {
                if orient {
                    self.orient(&mut run);
                }
                runs.push((run, is_exact));
            }
        }
        Some(runs)
    }

    /// The point where the surfaces touch at piece-local (s, t): halfway between
    /// the piece's point and its foot on the other surface, with the parameters
    /// of that foot on the other patch; None outside its domain.
    /// Parameters a little outside the domain that, clamped into it, name the
    /// same point are inside it: on a collapsed edge any u names the pole (a
    /// touch at the other patch's pole inverted to u = -1.4e-5, ssi-corpus
    /// `y23_fig1g_three_points`).
    ///
    /// The field's foot is a step along its gradient, and where an algebraic
    /// form is singular (its patch's sheet crossing another of its sheets,
    /// the gradient vanishing there) it lands far off: 9.4e-3 from a
    /// transversal point on such a double curve, and the crossing was lost
    /// (ssi-corpus `y23_t2_ex5_two_loops`). Where the foot is not on the other
    /// patch, the other patch's own closest point is tried.
    fn contact_point(&self, s: f64, t: f64, surf: &Field) -> Option<CurvePoint> {
        let p = self.piece.evaluate(s, t).point;
        self.contact_at(s, t, p, surf.foot(p)).or_else(|| {
            let uv = self.side.invert(p, None)?;
            self.contact_at(s, t, p, self.side.at(uv.0, uv.1).0)
        })
    }

    /// `contact_point` with the foot f of the piece's point p.
    fn contact_at(&self, s: f64, t: f64, p: V3, f: V3) -> Option<CurvePoint> {
        let (mut q, margin, quv) = self.point_at(s, t, f, None)?;
        q.p = [
            0.5 * (p[0] + f[0]),
            0.5 * (p[1] + f[1]),
            0.5 * (p[2] + f[2]),
        ];
        if margin >= -1e-12 {
            return Some(q);
        }
        let d = self.side.domain;
        let clamped = (quv.0.clamp(d[0], d[1]), quv.1.clamp(d[2], d[3]));
        let size = norm(sub(
            [
                self.piece.bounds()[3],
                self.piece.bounds()[4],
                self.piece.bounds()[5],
            ],
            [
                self.piece.bounds()[0],
                self.piece.bounds()[1],
                self.piece.bounds()[2],
            ],
        ));
        if norm(sub(self.side.at(clamped.0, clamped.1).0, f)) > 1e-9 * size {
            return None;
        }
        let theirs = Param {
            patch: self.side.index,
            u: clamped.0,
            v: clamped.1,
        };
        if self.p_is_a {
            q.b = theirs;
        } else {
            q.a = theirs;
        }
        Some(q)
    }

    /// A crossing's segments: from each point where a branch leaves the box
    /// about it to the crossing itself, oriented along nA × nB at the box's end
    /// (at the crossing nA × nB vanishes).
    fn crossing(&self, center: CurvePoint, ends: &[(f64, f64)]) -> Vec<Vec<CurvePoint>> {
        let mut out = Vec::new();
        for &end in ends {
            let (s, t) = self.placed(end);
            let Some((q, margin, quv)) = self.point_at(s, t, self.piece.evaluate(s, t).point, None)
            else {
                continue;
            };
            if margin < -1e-12 {
                continue;
            }
            let e = self.piece.evaluate(s, t);
            let (n_mine, n_theirs) = (cross(e.ds, e.dt), self.side.at(quv.0, quv.1).1);
            let tangent = if self.p_is_a {
                cross(n_mine, n_theirs)
            } else {
                cross(n_theirs, n_mine)
            };
            out.push(if dot(tangent, sub(center.p, q.p)) >= 0.0 {
                vec![q, center]
            } else {
                vec![center, q]
            });
        }
        out
    }

    /// Reversed when its direction runs against nA × nB.
    fn orient(&self, arc: &mut [CurvePoint]) {
        let i = arc.len() / 2;
        let (j, k) = (
            i.saturating_sub(1),
            (i + 1).min(arc.len().saturating_sub(1)),
        );
        let (Some(&q), Some(qj), Some(qk)) = (arc.get(i), arc.get(j), arc.get(k)) else {
            return;
        };
        let chord = sub(qk.p, qj.p);
        let (mine, theirs) = if self.p_is_a { (q.a, q.b) } else { (q.b, q.a) };
        let piece = self.piece;
        let e = piece.evaluate(
            (mine.u - piece.u0) / (piece.u1 - piece.u0),
            (mine.v - piece.v0) / (piece.v1 - piece.v0),
        );
        let n_mine = cross(e.ds, e.dt);
        let n_theirs = self.side.at(theirs.u, theirs.v).1;
        let tangent: V3 = if self.p_is_a {
            cross(n_mine, n_theirs)
        } else {
            cross(n_theirs, n_mine)
        };
        if dot(tangent, chord) < 0.0 {
            arc.reverse();
        }
    }
}

/// Rigorous outward rounding down for a single IEEE-754 operation.
fn round_dn(x: f64) -> f64 {
    next_dn_1ulp(next_dn_1ulp(x))
}

/// Splits a 1D Bernstein polynomial `c` at `x ∈ [0, 1]`, returning the left
/// (`[0, x]`) or right (`[x, 1]`) sub-polynomial via de Casteljau.
fn split1_poly_at(c: &[f64], x: f64, take_left: bool) -> Vec<f64> {
    let n = c.len();
    if n == 0 {
        return Vec::new();
    }
    let mut work = c.to_vec();
    let mut out = vec![0.0; n];
    for r in 0..n {
        if take_left {
            if let (Some(dst), Some(&val)) = (out.get_mut(r), work.first()) {
                *dst = val;
            }
        } else if let (Some(dst), Some(&val)) = (out.get_mut(n - 1 - r), work.get(n - 1 - r)) {
            *dst = val;
        }
        let len = n - 1 - r;
        for i in 0..len {
            if let (Some(&a), Some(&b)) = (work.get(i), work.get(i + 1)) {
                if let Some(slot) = work.get_mut(i) {
                    *slot = (1.0 - x) * a + x * b;
                }
            }
        }
    }
    out
}

/// Restricts a 1D Bernstein polynomial `c` to `[a, b] ⊆ [0, 1]` using the
/// well-conditioned de Casteljau split order (no division by zero at `0` or `1`).
fn restrict1_poly(c: &[f64], a: f64, b: f64) -> Vec<f64> {
    let mut cur = c.to_vec();
    if (1.0 - a).abs() >= b.abs() {
        if a != 0.0 {
            cur = split1_poly_at(&cur, a, false);
        }
        if b != 1.0 {
            cur = split1_poly_at(&cur, (b - a) / (1.0 - a), true);
        }
    } else {
        if b != 1.0 {
            cur = split1_poly_at(&cur, b, true);
        }
        if a != 0.0 {
            cur = split1_poly_at(&cur, a / b, false);
        }
    }
    cur
}

/// Proves via outward-rounded 1D Bernstein convex-hull subdivision (restricted
/// directly from `c` so roundoff never compounds with depth) that `|c(y)| > bound`
/// for every `y ∈ [a, b]`.
fn cert_1d_abs_gt(c: &[f64], a: f64, b: f64, bound: f64, base_max: f64) -> bool {
    if !(b > a && a >= 0.0 && b <= 1.0 && bound.is_finite() && base_max.is_finite()) {
        return false;
    }
    let eff = round_up(bound + 64.0 * (c.len() as f64) * f64::EPSILON * base_max);
    if !eff.is_finite() {
        return false;
    }
    let mut stack = vec![(a, b, 0usize)];
    let mut budget = 64usize;
    while let Some((u, v, depth)) = stack.pop() {
        if !(v > u) {
            continue;
        }
        let sub = restrict1_poly(c, u, v);
        if sub.iter().all(|&x| x > eff) || sub.iter().all(|&x| x < -eff) {
            continue;
        }
        let mid = 0.5 * (u + v);
        if casteljau(c, mid).abs() <= eff || depth >= 12 || budget == 0 {
            return false;
        }
        budget -= 1;
        stack.push((mid, v, depth + 1));
        stack.push((u, mid, depth + 1));
    }
    true
}

/// Rigorous bit-exact outward rounding up (never preserves an underflow zero).
fn round_up(x: f64) -> f64 {
    next_up_1ulp(next_up_1ulp(x))
}

/// Outward coefficient interval `[lo, hi]` of a Bernstein polynomial,
/// inflated by at least 64 ulps of its scale to bound evaluation/restriction error.
fn bern_range_outward(b: &Bern, extra_err: f64) -> (f64, f64) {
    let (lo, hi) =
        b.c.iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| {
                (lo.min(x), hi.max(x))
            });
    let pad = extra_err.max(mul_up(64.0 * f64::EPSILON, lo.abs().max(hi.abs())));
    (sub_dn(lo, pad), add_up(hi, pad))
}

fn max_abs_ivl((lo, hi): (f64, f64)) -> f64 {
    lo.abs().max(hi.abs())
}

fn add_ivl((a0, a1): (f64, f64), (b0, b1): (f64, f64)) -> (f64, f64) {
    (add_dn(a0, b0), add_up(a1, b1))
}

fn mul_ivl((a0, a1): (f64, f64), (b0, b1): (f64, f64)) -> (f64, f64) {
    let lo = mul_dn(a0, b0)
        .min(mul_dn(a0, b1))
        .min(mul_dn(a1, b0))
        .min(mul_dn(a1, b1));
    let hi = mul_up(a0, b0)
        .max(mul_up(a0, b1))
        .max(mul_up(a1, b0))
        .max(mul_up(a1, b1));
    (lo, hi)
}

fn sub_ivl((a0, a1): (f64, f64), (b0, b1): (f64, f64)) -> (f64, f64) {
    (sub_dn(a0, b1), sub_up(a1, b0))
}

fn scale_ivl(s: f64, (a0, a1): (f64, f64)) -> (f64, f64) {
    if s >= 0.0 {
        (mul_dn(s, a0), mul_up(s, a1))
    } else {
        (mul_dn(s, a1), mul_up(s, a0))
    }
}

/// Invert a 3×3 matrix given by its three columns `[c0, c1, c2]` (Cramer's rule).
fn invert_3x3_cols(c0: V3, c1: V3, c2: V3) -> Option<[[f64; 3]; 3]> {
    let r0 = cross(c1, c2);
    let r1 = cross(c2, c0);
    let r2 = cross(c0, c1);
    let det = dot(c0, r0);
    let scale = norm(c0) * norm(c1) * norm(c2);
    if !det.is_finite() || !(scale > 0.0) || det.abs() <= 1e-14 * scale {
        return None;
    }
    let inv = 1.0 / det;
    let out = [
        [r0[0] * inv, r0[1] * inv, r0[2] * inv],
        [r1[0] * inv, r1[1] * inv, r1[2] * inv],
        [r2[0] * inv, r2[1] * inv, r2[2] * inv],
    ];
    out.iter().flatten().all(|v| v.is_finite()).then_some(out)
}

/// Certified 3×3 Krawczyk contraction/exclusion/inclusion for `E(u) - P(v, w) = 0`
/// over the local unit cube `[0, 1]³` of `(sub_curve, sub_piece)`.
enum Krawczyk3 {
    /// Proved no root exists in `[0, 1]³`.
    Excluded,
    /// Proved a unique root exists in `[0, 1]³`, at local `(u, v, w)` within `rad`.
    Unique([f64; 3], f64),
    /// Proved at most one root exists in `[0, 1]³` (`alpha < 0.9`), and Newton
    /// converged to a point in `[0, 1]³` near a box face/split boundary.
    BoundaryCandidate([f64; 3]),
    /// Not proved excluded or unique; subdivide further.
    Unknown,
}

struct Krawczyk3Data {
    c_inv: [[f64; 3]; 3],
    m_mat: [[(f64, f64); 3]; 3],
    alpha: f64,
}

/// Computes `C` (approximate inverse Jacobian at midpoint) and outward
/// `M = I - C * [J]` with infinity norm `alpha` over `[0, 1]³`, carrying full
/// interval edge and surface derivative enclosures (including `curve_err` and
/// `sub_piece.hom_err`).
fn krawczyk3_contraction(
    sub_curve: &[H],
    curve_c_err: Option<&[[f64; 4]]>,
    curve_err: [f64; 4],
    sub_piece: &Piece,
) -> Option<Krawczyk3Data> {
    let (_, edm) = curve_at(sub_curve, 0.5);
    let pm = sub_piece.evaluate(0.5, 0.5);
    let neg = |v: V3| [-v[0], -v[1], -v[2]];
    let c_inv = invert_3x3_cols(edm, neg(pm.ds), neg(pm.dt))?;
    let e_bnd = curve_deriv_bounds_with_err(sub_curve, curve_c_err, curve_err)?;
    let (ps_bnd, pt_bnd) = sub_piece.deriv_bounds();
    if !ps_bnd
        .iter()
        .chain(&pt_bnd)
        .all(|&(lo, hi)| lo.is_finite() && hi.is_finite())
    {
        return None;
    }
    let j_cols: [[(f64, f64); 3]; 3] = [
        e_bnd,
        ps_bnd.map(|(lo, hi)| (-hi, -lo)),
        pt_bnd.map(|(lo, hi)| (-hi, -lo)),
    ];
    let mut m_mat = [[(0.0, 0.0); 3]; 3];
    let mut alpha = 0.0_f64;
    for (i, (c_row, m_row)) in c_inv.iter().zip(&mut m_mat).enumerate() {
        let mut row_sum = 0.0_f64;
        for (j, (j_col, m_slot)) in j_cols.iter().zip(m_row.iter_mut()).enumerate() {
            let sum = c_row
                .iter()
                .zip(j_col)
                .fold((0.0, 0.0), |acc, (&cik, &jk)| {
                    add_ivl(acc, scale_ivl(cik, jk))
                });
            let entry = if i == j {
                sub_ivl((1.0, 1.0), sum)
            } else {
                (-sum.1, -sum.0)
            };
            *m_slot = entry;
            row_sum = round_up(row_sum + max_abs_ivl(entry));
        }
        alpha = alpha.max(row_sum);
    }
    alpha.is_finite().then_some(Krawczyk3Data {
        c_inv,
        m_mat,
        alpha,
    })
}

fn krawczyk_edge_piece(
    sub_curve: &[H],
    curve_c_err: Option<&[[f64; 4]]>,
    curve_err: [f64; 4],
    sub_piece: &Piece,
) -> Krawczyk3 {
    let Some(Krawczyk3Data {
        c_inv,
        m_mat,
        alpha,
    }) = krawczyk3_contraction(sub_curve, curve_c_err, curve_err, sub_piece)
    else {
        return Krawczyk3::Unknown;
    };
    if !(alpha < 0.9) {
        return Krawczyk3::Unknown;
    }

    let eval_diff_ivl = |u: f64, v: f64, w: f64| -> Option<[(f64, f64); 3]> {
        let e_ivl = curve_eval_ivl(sub_curve, curve_c_err, curve_err, u)?;
        let p_ivl = sub_piece.eval_ivl(v, w)?;
        let diff = [
            sub_ivl(e_ivl[0], p_ivl[0]),
            sub_ivl(e_ivl[1], p_ivl[1]),
            sub_ivl(e_ivl[2], p_ivl[2]),
        ];
        diff.iter()
            .all(|&(lo, hi)| lo.is_finite() && hi.is_finite())
            .then_some(diff)
    };

    // Krawczyk exclusion on [0, 1]³ about midpoint (0.5, 0.5, 0.5).
    let Some(fm_ivl) = eval_diff_ivl(0.5, 0.5, 0.5) else {
        return Krawczyk3::Unknown;
    };
    for (c_row, m_row) in c_inv.iter().zip(&m_mat) {
        let cf = c_row
            .iter()
            .zip(&fm_ivl)
            .fold((0.0, 0.0), |acc, (&cik, &fk)| {
                add_ivl(acc, scale_ivl(cik, fk))
            });
        let mx = m_row.iter().fold((0.0, 0.0), |acc, &mik| {
            add_ivl(acc, mul_ivl(mik, (-0.5, 0.5)))
        });
        let ki = add_ivl(sub_ivl((0.5, 0.5), cf), mx);
        if ki.1 < 0.0 || ki.0 > 1.0 {
            return Krawczyk3::Excluded;
        }
    }

    // Newton seed inside [0, 1]³ followed by verified Krawczyk inclusion on B_r ⊆ [0, 1]³.
    let mut x = [0.5_f64, 0.5, 0.5];
    let mut converged = false;
    for _ in 0..24 {
        let (ec, ed) = curve_at(sub_curve, x[0]);
        let pe = sub_piece.evaluate(x[1], x[2]);
        let r = sub(pe.point, ec);
        let mut sys = System::new(3, 3);
        for ((row, rk), (((&ck, &sk), &tk), &rv)) in sys
            .j
            .iter_mut()
            .zip(&mut sys.r)
            .zip(ed.iter().zip(&pe.ds).zip(&pe.dt).zip(&r))
        {
            *row = [ck, -sk, -tk, 0.0];
            *rk = rv;
        }
        let Some(step) = solve_damped(&sys) else {
            break;
        };
        x = [x[0] + step[0], x[1] + step[1], x[2] + step[2]];
        if !x.iter().all(|v| v.is_finite() && (-0.5..=1.5).contains(v)) {
            break;
        }
        if step[0].abs().max(step[1].abs()).max(step[2].abs()) <= 1e-14 {
            converged = true;
            break;
        }
    }
    if !converged || !x.iter().all(|v| (-0.25..=1.25).contains(v)) {
        return Krawczyk3::Unknown;
    }
    if !x.iter().all(|v| (0.0..=1.0).contains(v)) {
        return Krawczyk3::BoundaryCandidate(x);
    }
    let Some(f0_ivl) = eval_diff_ivl(x[0], x[1], x[2]) else {
        return Krawczyk3::Unknown;
    };
    let mut r0 = 0.0_f64;
    for c_row in &c_inv {
        let cf = c_row
            .iter()
            .zip(&f0_ivl)
            .fold((0.0, 0.0), |acc, (&cik, &fk)| {
                add_ivl(acc, scale_ivl(cik, fk))
            });
        r0 = r0.max(max_abs_ivl(cf));
    }
    let rad = round_up((4.0 * r0).max(f64::EPSILON));
    let contracts = round_up(r0 + round_up(alpha * rad)) < rad;
    let inside = x
        .iter()
        .all(|&v| round_dn(v - rad) >= 0.0 && round_up(v + rad) <= 1.0);
    if contracts && inside {
        Krawczyk3::Unique(x, rad)
    } else if contracts {
        Krawczyk3::BoundaryCandidate(x)
    } else {
        Krawczyk3::Unknown
    }
}

/// Returns `Some(e)` (`0`: s=0, `1`: s=1, `2`: t=0, `3`: t=1) when `g0` is a
/// coordinate-edge sweep produced by `edge_sweep`.
fn sweep_edge_idx(g0: &Bern, dir: usize) -> Option<usize> {
    if g0.du == 1 && g0.dv == 0 && dir == 1 {
        match g0.c.as_slice() {
            [c0, c1] if *c0 == 0.0 && *c1 != 0.0 => Some(0),
            [c0, c1] if *c1 == 0.0 && *c0 != 0.0 => Some(1),
            _ => None,
        }
    } else if g0.du == 0 && g0.dv == 1 && dir == 0 {
        match g0.c.as_slice() {
            [c0, c1] if *c0 == 0.0 && *c1 != 0.0 => Some(2),
            [c0, c1] if *c1 == 0.0 && *c0 != 0.0 => Some(3),
            _ => None,
        }
    } else {
        None
    }
}

/// Orthonormal basis `(t1, t2)` perpendicular to `dir`.
fn ortho_basis(dir: V3) -> Option<(V3, V3)> {
    let dlen = norm(dir);
    if !(dlen > f64::MIN_POSITIVE && dlen.is_finite()) {
        return None;
    }
    let n = scale(dir, 1.0 / dlen);
    let axis = if n[0].abs() <= n[1].abs() && n[0].abs() <= n[2].abs() {
        [1.0, 0.0, 0.0]
    } else if n[1].abs() <= n[2].abs() {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let raw1 = cross(n, axis);
    let l1 = norm(raw1);
    if !(l1 > f64::MIN_POSITIVE) {
        return None;
    }
    let t1 = scale(raw1, 1.0 / l1);
    let t2 = cross(n, t1);
    Some((t1, t2))
}

fn dot_ivl(t: V3, bnd: [(f64, f64); 3]) -> (f64, f64) {
    add_ivl(
        add_ivl(scale_ivl(t[0], bnd[0]), scale_ivl(t[1], bnd[1])),
        scale_ivl(t[2], bnd[2]),
    )
}

fn neg_ivl((lo, hi): (f64, f64)) -> (f64, f64) {
    (-hi, -lo)
}

/// Provenance of coordinate-edge boundary coincidence discovered by `shared_edge_overlap_events`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgeCoinc {
    None,
    /// Proved within the certified margin-strip (`<= MARGIN_STRIP_ULPS * eps * min_stretch`)
    /// or collinear line overlap.
    Strip,
    /// Proved bit-identically by exact rational curve identity (`curves_coincide_exact`, zero tol).
    Exact,
}

/// Typed field error model for projected Krawczyk (`solve_edge_sweep`):
/// strictly separates Bernstein coefficient error (where `2 * deg * err` and `restrict_amp`
/// hold unconditionally) from non-polynomial / approximate function-value bounds (where
/// value error may ONLY exclude boxes inside `proved_dom`, NEVER extrapolate outside
/// `proved_dom`, and NEVER turn value error into a derivative bound!).
#[derive(Clone, Copy)]
enum FieldError {
    /// Exact Bernstein polynomial whose coefficients carry ONLY float roundoff `coef_err`
    /// (valid for `Field::Analytic` where `F(P_B) == 0` is algebraically exact).
    BernsteinCoef(f64),
    /// Exact fitted `Field::Algebraic` (`raw_g(s, t) = W_A^d F_fit(P_A(s, t))`) on
    /// `E(u) == P_A(s, t)`: `raw_g(s, t) - W_A(s, t)^d F_fit(E(u)) == 0`, with exact
    /// quotient-rule partial derivative bounds on the known rational function
    /// `R(u, s, t) = -W_A(s, t)^d (W_E^d F_fit(E(u)) / W_E^d)` strictly inside `[0, 1]^3`
    /// (since `W_E^d F_fit(E(u))` is an explicit degree `d * deg_E` polynomial whose
    /// Bernstein coefficients are bounded by `form.max_f_on_patch`).
    AlgebraicExact {
        val_err: f64,
        gu_rate: f64,
        gv_rate: f64,
        gw_rate: f64,
    },
    /// Non-polynomial / approximate function-value surrogate (`trace_local` Taylor model
    /// or non-raw `Field::Algebraic`) with uniform value error `val_err` strictly inside
    /// `proved_dom` (piece-local `[s0, s1, t0, t1]`) and optional INDEPENDENTLY certified
    /// first-derivative error `grad_err_piece` per unit piece parameter.
    FunctionBounds {
        val_err: f64,
        grad_err_piece: Option<f64>,
        proved_dom: [f64; 4],
    },
}

impl FieldError {
    /// Outward value error for box exclusion on `pbox` (piece-local `[s0, s1, t0, t1]`):
    /// returns `None` outside `proved_dom` or when value error is non-finite.
    fn excl_val_err(
        self,
        g_du: usize,
        g_dv: usize,
        pbox: [f64; 4],
        bv0: f64,
        bv1: f64,
        bw0: f64,
        bw1: f64,
        round_e: f64,
    ) -> Option<f64> {
        match self {
            FieldError::BernsteinCoef(c0) => {
                let amp = restrict_amp(g_du, g_dv, bv0, bv1, bw0, bw1);
                let e = add_up(mul_up(c0, amp), round_e);
                e.is_finite().then_some(e)
            }
            FieldError::AlgebraicExact { val_err, .. } => {
                if !(val_err.is_finite()
                    && pbox[0] >= 0.0
                    && pbox[1] <= 1.0
                    && pbox[2] >= 0.0
                    && pbox[3] <= 1.0)
                {
                    return None;
                }
                let e = add_up(val_err, round_e);
                e.is_finite().then_some(e)
            }
            FieldError::FunctionBounds {
                val_err,
                proved_dom,
                ..
            } => {
                if !(val_err.is_finite()
                    && pbox[0] >= proved_dom[0]
                    && pbox[1] <= proved_dom[1]
                    && pbox[2] >= proved_dom[2]
                    && pbox[3] <= proved_dom[3])
                {
                    return None;
                }
                let e = add_up(val_err, round_e);
                e.is_finite().then_some(e)
            }
        }
    }

    /// Outward `(val_err, err_gu, err_gv, err_gw)` for 3×3 projected Krawczyk on `sub_g`
    /// covering piece-local `pbox` and edge parameter interval `[tau0, tau1]`: returns
    /// `None` whenever `pbox` leaves `proved_dom` or no independent derivative error bound
    /// is available (NEVER turns `val_err` into `2 * deg * val_err` and NEVER extrapolates
    /// `val_err` via `restrict_amp`).
    #[allow(clippy::too_many_arguments)]
    fn krawczyk_errs(
        self,
        sub_g: &Bern,
        pbox: [f64; 4],
        tau0: f64,
        tau1: f64,
        bv0: f64,
        bv1: f64,
        bw0: f64,
        bw1: f64,
        round_e: f64,
    ) -> Option<(f64, f64, f64, f64)> {
        match self {
            FieldError::BernsteinCoef(c0) => {
                let amp = restrict_amp(sub_g.du, sub_g.dv, bv0, bv1, bw0, bw1);
                let val_e = add_up(mul_up(c0, amp), round_e);
                let err_gv = mul_up(2.0 * (sub_g.du as f64), val_e);
                let err_gw = mul_up(2.0 * (sub_g.dv as f64), val_e);
                (val_e.is_finite() && err_gv.is_finite() && err_gw.is_finite())
                    .then_some((val_e, 0.0, err_gv, err_gw))
            }
            FieldError::AlgebraicExact {
                val_err,
                gu_rate,
                gv_rate,
                gw_rate,
            } => {
                if !(val_err.is_finite()
                    && gu_rate.is_finite()
                    && gv_rate.is_finite()
                    && gw_rate.is_finite()
                    && tau0 >= 0.0
                    && tau1 <= 1.0
                    && tau1 >= tau0
                    && pbox[0] >= 0.0
                    && pbox[1] <= 1.0
                    && pbox[2] >= 0.0
                    && pbox[3] <= 1.0)
                {
                    return None;
                }
                let wt_u = sub_up(tau1, tau0);
                let ws = sub_up(pbox[1], pbox[0]);
                let wt = sub_up(pbox[3], pbox[2]);
                let val_e = add_up(val_err, round_e);
                let err_gu = mul_up(gu_rate, wt_u);
                let err_gv = add_up(
                    mul_up(gv_rate, ws),
                    mul_up(2.0 * (sub_g.du as f64), round_e),
                );
                let err_gw = add_up(
                    mul_up(gw_rate, wt),
                    mul_up(2.0 * (sub_g.dv as f64), round_e),
                );
                (val_e.is_finite()
                    && err_gu.is_finite()
                    && err_gv.is_finite()
                    && err_gw.is_finite())
                .then_some((val_e, err_gu, err_gv, err_gw))
            }
            FieldError::FunctionBounds {
                val_err,
                grad_err_piece,
                proved_dom,
            } => {
                if !(val_err.is_finite()
                    && pbox[0] >= proved_dom[0]
                    && pbox[1] <= proved_dom[1]
                    && pbox[2] >= proved_dom[2]
                    && pbox[3] <= proved_dom[3])
                {
                    return None;
                }
                let grad_err = grad_err_piece?;
                if !(grad_err.is_finite() && grad_err >= 0.0) {
                    return None;
                }
                let ws = sub_up(pbox[1], pbox[0]);
                let wt = sub_up(pbox[3], pbox[2]);
                let val_e = add_up(val_err, round_e);
                let err_gv = add_up(
                    mul_up(grad_err, ws),
                    mul_up(2.0 * (sub_g.du as f64), round_e),
                );
                let err_gw = add_up(
                    mul_up(grad_err, wt),
                    mul_up(2.0 * (sub_g.dv as f64), round_e),
                );
                (val_e.is_finite() && err_gv.is_finite() && err_gw.is_finite())
                    .then_some((val_e, 0.0, err_gv, err_gw))
            }
        }
    }
}

/// Bit-exact outward piece-local rectangle `[s_lo, s_hi, t_lo, t_hi]` corresponding to
/// `p0`-local box `[bv0, bv1] × [bw0, bw1]` where `p0` spans `[ps0, ps1] × [pt0, pt1]`.
#[allow(clippy::too_many_arguments)]
fn piece_subbox(
    ps0: f64,
    ps1: f64,
    pt0: f64,
    pt1: f64,
    bv0: f64,
    bv1: f64,
    bw0: f64,
    bw1: f64,
) -> [f64; 4] {
    let map1 = |a: f64, b: f64, x: f64| -> (f64, f64) {
        if x == 0.0 {
            return (a, a);
        }
        if x == 1.0 {
            return (b, b);
        }
        let w = (sub_dn(b, a), sub_up(b, a));
        let prod = mul_ivl((x, x), w);
        let (mut lo, mut hi) = (add_dn(a, prod.0), add_up(a, prod.1));
        if a <= b && (0.0..=1.0).contains(&x) {
            lo = lo.max(a);
            hi = hi.min(b);
        }
        (lo, hi)
    };
    let s_lo = map1(ps0, ps1, bv0).0;
    let s_hi = map1(ps0, ps1, bv1).1;
    let t_lo = map1(pt0, pt1, bw0).0;
    let t_hi = map1(pt0, pt1, bw1).1;
    [s_lo, s_hi, t_lo, t_hi]
}

struct ProjBox {
    curve: Vec<H>,
    curve_err: [f64; 4],
    curve_c_err: Option<Vec<[f64; 4]>>,
    tau0: f64,
    tau1: f64,
    g: Bern,
    piece: Piece,
    v0: f64,
    v1: f64,
    w0: f64,
    w1: f64,
    /// Accumulated floating-point de Casteljau Bernstein split roundoff of `g`
    /// (pure Bernstein coefficient perturbation; separate from `FieldError`).
    round_g: f64,
    depth: usize,
}

/// Exact Dekker `TwoSum` subtraction `a - b`: returns `Some(a - b)` ONLY when the
/// floating-point difference has zero rounding error over `ℝ`.
fn exact_sub(a: f64, b: f64) -> Option<f64> {
    if !(a.is_finite() && b.is_finite()) {
        return None;
    }
    let s = a - b;
    if !s.is_finite() {
        return None;
    }
    let bb = a - s;
    let err = (a - (s + bb)) - (b - bb);
    (err == 0.0).then_some(s)
}

/// Returns `true` ONLY when every homogeneous control point of `c` represents
/// the exact same projective point in `ℝ³` with ZERO tolerance.
fn curve_is_exact_point(c: &[H]) -> bool {
    c.first()
        .is_some_and(|&h0| c.iter().all(|&h| exact_hom_eq(h, h0)))
}

/// Exact structural rational curve coincidence (forward or reversed): returns `true`
/// ONLY when `c_a` and `c_b` have equal degree and share ONE common positive
/// homogeneous scale `c > 0` across ALL control points and ALL 4 homogeneous
/// coordinates including weights (`a_i = c * b_i` or `a_i = c * b_{n-1-i}` via
/// `edges_exact_equal`, ZERO tolerance). Rejects per-pole weight-ratio mismatches
/// such as `(1, 1, 1)` vs `(1, 2, 1)`.
fn curves_coincide_exact(c_a: &[H], c_b: &[H]) -> bool {
    if edges_exact_equal(c_a, c_b) {
        return true;
    }
    let b_rev: Vec<H> = c_b.iter().rev().copied().collect();
    edges_exact_equal(c_a, &b_rev)
}

/// Exact 3D straight-line witness: `(origin_q0, unit_u_dir, [perp1, perp2], free_axis_opt)`.
/// Proved with ZERO real-number residual (either exact coordinate-axis line via
/// `exact_prod_eq` for arbitrary rational curves, or exact equal-weight line via
/// `exact_sub` + `two_prod_exact` cross product `== 0`). Translation-invariant at
/// any coordinate magnitude (e.g. `T = 2^40`).
struct ExactLine3D {
    q0: V3,
    u_dir: V3,
    perps: [V3; 2],
    /// When `Some((a1, c1, a2, c2))`, the line is the exact coordinate line `x_{a1}=c1, x_{a2}=c2`.
    coord_eqs: Option<(usize, f64, usize, f64)>,
    /// Exact equal-weight witness `(h0, d_far)` when proved via homogeneous cross product.
    hom_line: Option<(H, V3)>,
}

fn exact_line_3d(c: &[H]) -> Option<ExactLine3D> {
    let &h0 = c.first()?;
    if !(h0[3].is_finite() && h0[3] > 0.0) || curve_is_exact_point(c) {
        return None;
    }
    let axis_val = |h: H, axis: usize| -> f64 {
        match axis {
            0 => h[0],
            1 => h[1],
            _ => h[2],
        }
    };
    let axis_vec = |axis: usize| -> V3 {
        match axis {
            0 => [1.0, 0.0, 0.0],
            1 => [0.0, 1.0, 0.0],
            _ => [0.0, 0.0, 1.0],
        }
    };
    // Case 1: Exact coordinate-axis line (two axes identically constant over ℝ).
    for (free, a1, a2) in [(0usize, 1usize, 2usize), (1, 2, 0), (2, 0, 1)] {
        let c1 = axis_val(h0, a1) / h0[3];
        let c2 = axis_val(h0, a2) / h0[3];
        if !(c1.is_finite() && c2.is_finite()) {
            continue;
        }
        let all_on = c.iter().all(|&h| {
            h[3].is_finite()
                && h[3] > 0.0
                && exact_prod_eq(c1, h[3], axis_val(h, a1))
                && exact_prod_eq(c2, h[3], axis_val(h, a2))
        });
        if all_on {
            let cf = axis_val(h0, free) / h0[3];
            let q0 = match free {
                0 => [cf, c1, c2],
                1 => [c2, cf, c1],
                _ => [c1, c2, cf],
            };
            if q0.iter().all(|x| x.is_finite()) {
                return Some(ExactLine3D {
                    q0,
                    u_dir: axis_vec(free),
                    perps: [axis_vec(a1), axis_vec(a2)],
                    coord_eqs: Some((a1, c1, a2, c2)),
                    hom_line: None,
                });
            }
        }
    }
    // Case 2: Exact equal-weight 3D straight line via exact `(h_k - h0) × (h_far - h0) == 0`.
    let w0 = h0[3];
    if !c.iter().all(|h| h[3] == w0) {
        return None;
    }
    let mut best_df: Option<(f64, V3)> = None;
    for &h in c {
        let dx = exact_sub(h[0], h0[0])?;
        let dy = exact_sub(h[1], h0[1])?;
        let dz = exact_sub(h[2], h0[2])?;
        let d = [dx, dy, dz];
        let len = norm(d);
        if best_df.is_none_or(|(bl, _)| len > bl) {
            best_df = Some((len, d));
        }
    }
    let (len, d_far) = best_df?;
    if !(len > f64::MIN_POSITIVE && len.is_finite()) {
        return None;
    }
    let cross_zero = |dk: V3, df: V3| -> bool {
        two_prod_exact(dk[0], df[1])
            .zip(two_prod_exact(dk[1], df[0]))
            .is_some_and(|(p, q)| p == q)
            && two_prod_exact(dk[0], df[2])
                .zip(two_prod_exact(dk[2], df[0]))
                .is_some_and(|(p, q)| p == q)
            && two_prod_exact(dk[1], df[2])
                .zip(two_prod_exact(dk[2], df[1]))
                .is_some_and(|(p, q)| p == q)
    };
    for &h in c {
        let dk = [
            exact_sub(h[0], h0[0])?,
            exact_sub(h[1], h0[1])?,
            exact_sub(h[2], h0[2])?,
        ];
        if !cross_zero(dk, d_far) {
            return None;
        }
    }
    let q0 = [h0[0] / w0, h0[1] / w0, h0[2] / w0];
    let u_dir = scale(d_far, 1.0 / len);
    let (p1, p2) = ortho_basis(u_dir)?;
    if !q0.iter().chain(&u_dir).all(|x| x.is_finite()) {
        return None;
    }
    Some(ExactLine3D {
        q0,
        u_dir,
        perps: [p1, p2],
        coord_eqs: None,
        hom_line: Some((h0, d_far)),
    })
}

fn curve_lies_on_exact_line_3d(c: &[H], line: &ExactLine3D) -> bool {
    let axis_val = |h: H, axis: usize| -> f64 {
        match axis {
            0 => h[0],
            1 => h[1],
            _ => h[2],
        }
    };
    if let Some((a1, c1, a2, c2)) = line.coord_eqs {
        return c.iter().all(|&h| {
            h[3].is_finite()
                && h[3] > 0.0
                && exact_prod_eq(c1, h[3], axis_val(h, a1))
                && exact_prod_eq(c2, h[3], axis_val(h, a2))
        });
    }
    if let Some((h0, d_far)) = line.hom_line {
        let w0 = h0[3];
        if !c.iter().all(|h| h[3] == w0) {
            return false;
        }
        return c.iter().all(|&h| {
            let (Some(dx), Some(dy), Some(dz)) = (
                exact_sub(h[0], h0[0]),
                exact_sub(h[1], h0[1]),
                exact_sub(h[2], h0[2]),
            ) else {
                return false;
            };
            two_prod_exact(dx, d_far[1])
                .zip(two_prod_exact(dy, d_far[0]))
                .is_some_and(|(p, q)| p == q)
                && two_prod_exact(dx, d_far[2])
                    .zip(two_prod_exact(dz, d_far[0]))
                    .is_some_and(|(p, q)| p == q)
                && two_prod_exact(dy, d_far[2])
                    .zip(two_prod_exact(dz, d_far[1]))
                    .is_some_and(|(p, q)| p == q)
        });
    }
    false
}

/// Knuth's exact two-sum `a + b = s + err` (exact over `ℝ`).
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let z = s - a;
    (s, (a - (s - z)) + (b - z))
}

/// Recenters a uniform-weight curve `c` relative to `anchor` using compensated
/// subtraction (`two_sum`), returning `(recentered_points, max_euclidean_err)`
/// with zero translation cancellation (even at `T = 2^40`).
fn recenter_uniform_curve(c: &[H], anchor: V3) -> Option<(Vec<V3>, f64)> {
    let &h0 = c.first()?;
    let w = h0[3];
    if !(w.is_finite() && w > 0.0 && c.iter().all(|h| h[3] == w)) {
        return None;
    }
    let mut pts = Vec::with_capacity(c.len());
    let mut max_err = 0.0_f64;
    for &h in c {
        let p = [h[0] / w, h[1] / w, h[2] / w];
        if !p.iter().all(|x| x.is_finite()) {
            return None;
        }
        let mut d = [0.0_f64; 3];
        let mut err_comp = 0.0_f64;
        for (slot, (&pj, &aj)) in d.iter_mut().zip(p.iter().zip(&anchor)) {
            let e_div = if w == 1.0 {
                0.0
            } else {
                round_up(2.0 * f64::EPSILON * pj.abs())
            };
            let (s, e_sub) = two_sum(pj, -aj);
            if !(s.is_finite() && e_sub.is_finite()) {
                return None;
            }
            *slot = s;
            err_comp = round_up(err_comp + round_up(e_div + e_sub.abs()));
        }
        pts.push(d);
        max_err = max_err.max(err_comp);
    }
    Some((pts, max_err))
}

/// Degree-elevates a recentered 3D Bézier curve to `target_deg`, propagating an
/// outward upper bound on evaluation/elevation roundoff.
fn elevate_recentered_curve(mut pts: Vec<V3>, target_deg: usize, mut err: f64) -> (Vec<V3>, f64) {
    while pts.len().saturating_sub(1) < target_deg {
        let d = pts.len().saturating_sub(1);
        let max_mag = pts.iter().fold(0.0_f64, |m, p| {
            m.max(p[0].abs()).max(p[1].abs()).max(p[2].abs())
        });
        let mut next = Vec::with_capacity(d + 2);
        if let Some(&first) = pts.first() {
            next.push(first);
        }
        let denom = (d + 1) as f64;
        for i in 1..=d {
            if let (Some(&prev), Some(&cur)) = (pts.get(i - 1), pts.get(i)) {
                let a = i as f64 / denom;
                let b = (d + 1 - i) as f64 / denom;
                next.push([
                    a * prev[0] + b * cur[0],
                    a * prev[1] + b * cur[1],
                    a * prev[2] + b * cur[2],
                ]);
            }
        }
        if let Some(&last) = pts.last() {
            next.push(last);
        }
        err = round_up(err + 12.0 * f64::EPSILON * max_mag);
        pts = next;
    }
    (pts, err)
}

/// Certified margin-strip width in units of `f64::EPSILON`: `512 * eps ≈ 1.14e-13`,
/// certifying normalized domain margin `|m| <= 1.14e-13` (nearly 10× tighter than
/// `Emit::emit`'s `1e-12` acceptance boundary and ~1000× inside `certified_edge_min_stretch`'s
/// `cert_hw >= 1e-10` collar).
const MARGIN_STRIP_ULPS: f64 = 512.0;

/// Certified margin-strip curve containment: proves via translation-invariant
/// recentered Bernstein convex-hull distance (after exact degree elevation when
/// degrees differ, e.g. deg-6 vs deg-2 shared edges in `y23_fig1c`) that every
/// point of `c_a` lies within `MARGIN_STRIP_ULPS * eps * min(min_stretch, edge_span)` of `edge`
/// (which by `min_stretch` certifies normalized margin `|m| <= 1.14e-13 << 1e-12`
/// across the entire curve, strictly inside `side`'s accepted domain).
fn curves_within_margin_strip(c_a: &[H], edge: &[H], min_stretch: f64) -> bool {
    if !(min_stretch > 0.0 && min_stretch.is_finite()) || c_a.is_empty() || edge.is_empty() {
        return false;
    }
    let Some(&e0) = edge.first() else {
        return false;
    };
    if !(e0[3].is_finite() && e0[3] > 0.0) {
        return false;
    }
    let anchor = [e0[0] / e0[3], e0[1] / e0[3], e0[2] / e0[3]];
    if !anchor.iter().all(|x| x.is_finite()) {
        return false;
    }
    let Some((da0, err_a0)) = recenter_uniform_curve(c_a, anchor) else {
        return false;
    };
    let Some((db0, err_b0)) = recenter_uniform_curve(edge, anchor) else {
        return false;
    };
    let edge_span = db0.iter().fold(0.0_f64, |m, &p| m.max(norm(p)));
    if !(edge_span > 0.0 && edge_span.is_finite()) {
        return false;
    }
    let tol_3d = MARGIN_STRIP_ULPS * f64::EPSILON * min_stretch.min(edge_span);
    if !(tol_3d > 0.0 && tol_3d.is_finite()) {
        return false;
    }
    let target_deg = da0.len().max(db0.len()).saturating_sub(1);
    let (da, err_a) = elevate_recentered_curve(da0, target_deg, err_a0);
    let (db, err_b) = elevate_recentered_curve(db0, target_deg, err_b0);
    if da.len() != db.len() {
        return false;
    }
    let check_match = |rev: bool| -> bool {
        let mut max_d = 0.0_f64;
        for (k, &pa) in da.iter().enumerate() {
            let idx = if rev { db.len() - 1 - k } else { k };
            let Some(&pb) = db.get(idx) else {
                return false;
            };
            let diff = sub(pa, pb);
            let mag = norm(pa) + norm(pb);
            let d_hi = round_up(norm(diff) + 8.0 * f64::EPSILON * mag);
            max_d = max_d.max(d_hi);
        }
        round_up(max_d + round_up(err_a + err_b)) <= tol_3d
    };
    check_match(false) || check_match(true)
}

/// Returns a 3D straight-line witness `(line, eps_perp, span)` for `c`:
/// first tries zero-tolerance `exact_line_3d`, then (only when `min_stretch > 0`)
/// checks translation-invariant recentered perpendicular deviation against
/// `64 * eps * min(min_stretch, span)` (strictly `< 1.42e-14` normalized margin).
fn certified_line_3d(c: &[H], min_stretch: f64) -> Option<(ExactLine3D, f64, f64)> {
    if let Some(line) = exact_line_3d(c) {
        let mut span = 0.0_f64;
        for &h in c {
            let p = [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
            span = span.max(norm(sub(p, line.q0)));
        }
        if span > 0.0 && span.is_finite() {
            return Some((line, 0.0, span));
        }
    }
    if !(min_stretch > 0.0 && min_stretch.is_finite()) {
        return None;
    }
    let &h0 = c.first()?;
    if !(h0[3].is_finite() && h0[3] > 0.0) {
        return None;
    }
    let q0 = [h0[0] / h0[3], h0[1] / h0[3], h0[2] / h0[3]];
    if !q0.iter().all(|x| x.is_finite()) {
        return None;
    }
    let (ds, err_rec) = recenter_uniform_curve(c, q0)?;
    let mut best: Option<(f64, V3)> = None;
    for &d in &ds {
        let len = norm(d);
        if best.is_none_or(|(bl, _)| len > bl) {
            best = Some((len, d));
        }
    }
    let (span, d_far) = best?;
    if !(span > f64::MIN_POSITIVE && span.is_finite()) {
        return None;
    }
    let tol_3d = MARGIN_STRIP_ULPS * f64::EPSILON * min_stretch.min(span);
    let u_dir = scale(d_far, 1.0 / span);
    let (p1, p2) = ortho_basis(u_dir)?;
    let mut max_perp = 0.0_f64;
    for &d in &ds {
        let c1 = dot(p1, d);
        let c2 = dot(p2, d);
        let p_hi = round_up(
            det::hypot(c1, c2) + round_up(err_rec + 16.0 * f64::EPSILON * norm(d).max(span)),
        );
        max_perp = max_perp.max(p_hi);
    }
    if !(max_perp <= tol_3d) {
        return None;
    }
    Some((
        ExactLine3D {
            q0,
            u_dir,
            perps: [p1, p2],
            coord_eqs: None,
            hom_line: None,
        },
        max_perp,
        span,
    ))
}

/// Certified uncertainty bracket `[lo, hi] ⊆ [0, 1]` for a boundary event along
/// a sweep, tagged with its originating boundary carrier ID so inseparable root
/// pairs from the same carrier (or ambiguous multi-carrier clusters) are never
/// collapsed into bare point events.
#[derive(Clone, Copy, Debug)]
struct SweepEvent {
    lo: f64,
    hi: f64,
    carrier: usize,
    exact: bool,
}

impl SweepEvent {
    fn around(center: f64, rad: f64, carrier: usize, exact: bool) -> Self {
        let r = rad.max(0.0);
        SweepEvent {
            lo: (center - r).clamp(0.0, 1.0),
            hi: (center + r).clamp(0.0, 1.0),
            carrier,
            exact,
        }
    }

    #[cfg(test)]
    fn contains(&self, x: f64, tol: f64) -> bool {
        x >= self.lo - tol && x <= self.hi + tol
    }
}

#[derive(Clone, Copy, Debug)]
struct SweepCluster {
    lo: f64,
    hi: f64,
    count: usize,
    /// Events in this cluster that can cross inside the open sweep `(0, 1)` (i.e. all
    /// events EXCEPT exact point events at the sweep endpoints `0.0` or `1.0`).
    ambig_count: usize,
    same_carrier: bool,
    all_exact: bool,
}

/// Clusters sweep event brackets on `[0, 1]` into ordered disjoint intervals
/// anchored by `[0.0, 0.0]` and `[1.0, 1.0]`. Returns `None` (`Unresolved`) when
/// ANY cluster (including endpoint clusters at `0.0` and `1.0`) merges two
/// non-boundary-exact events from the same carrier or `>= 3` non-boundary-exact
/// events from distinct carriers. Exact point events at `l = 0.0` or `l = 1.0`
/// are proved to have zero crossings in `(0, 1)` and never inflate `ambig_count`.
fn cluster_sweep_events(mut events: Vec<SweepEvent>) -> Option<Vec<SweepCluster>> {
    let is_boundary_exact = |ev: &SweepEvent| -> bool {
        ev.exact && ((ev.lo == 0.0 && ev.hi == 0.0) || (ev.lo == 1.0 && ev.hi == 1.0))
    };
    events.sort_by(|a, b| a.lo.total_cmp(&b.lo));
    let mut raw: Vec<(SweepCluster, Vec<usize>)> = vec![(
        SweepCluster {
            lo: 0.0,
            hi: 0.0,
            count: 0,
            ambig_count: 0,
            same_carrier: false,
            all_exact: true,
        },
        Vec::new(),
    )];
    for ev in events {
        if !(ev.lo.is_finite() && ev.hi.is_finite() && ev.lo <= ev.hi) {
            return None;
        }
        let ambig = !is_boundary_exact(&ev);
        if let Some((last, carriers)) = raw.last_mut() {
            if ev.lo <= last.hi + 4.0 * f64::EPSILON {
                last.hi = last.hi.max(ev.hi);
                last.count += 1;
                if ambig {
                    last.ambig_count += 1;
                    if carriers.contains(&ev.carrier) {
                        last.same_carrier = true;
                    } else {
                        carriers.push(ev.carrier);
                    }
                }
                last.all_exact = last.all_exact && ev.exact;
                continue;
            }
        }
        raw.push((
            SweepCluster {
                lo: ev.lo,
                hi: ev.hi,
                count: 1,
                ambig_count: usize::from(ambig),
                same_carrier: false,
                all_exact: ev.exact,
            },
            if ambig { vec![ev.carrier] } else { Vec::new() },
        ));
    }
    if let Some((last, _)) = raw.last_mut() {
        if 1.0 <= last.hi + 4.0 * f64::EPSILON {
            last.hi = 1.0;
        } else {
            raw.push((
                SweepCluster {
                    lo: 1.0,
                    hi: 1.0,
                    count: 0,
                    ambig_count: 0,
                    same_carrier: false,
                    all_exact: true,
                },
                Vec::new(),
            ));
        }
    }
    let clusters: Vec<SweepCluster> = raw.into_iter().map(|(c, _)| c).collect();
    for &cl in &clusters {
        if (cl.same_carrier || cl.ambig_count >= 3) && !cl.all_exact {
            return None;
        }
    }
    Some(clusters)
}

/// Full multi-coordinate certified root record for a single boundary carrier,
/// storing the full 2D/3D root enclosure box `[lo_k, hi_k]` together with every
/// ORIGINAL un-unioned Krawczyk uniqueness box that certified it.
struct LocalRootRecord {
    ev: SweepEvent,
    root_box: [(f64, f64); 3],
    orig_uniqs: Vec<[(f64, f64); 3]>,
}

/// Inserts a certified root `(ev, root_box, uniq_box)` from a single carrier into
/// `local`, merging ONLY when BOTH full multi-coordinate root enclosures overlap
/// across ALL coordinates AND one full root enclosure lies entirely inside a SINGLE
/// original (never-unioned) Krawczyk uniqueness box of the other.
fn push_certified_local_root(
    local: &mut Vec<LocalRootRecord>,
    ev: SweepEvent,
    root_box: [(f64, f64); 3],
    uniq_box: [(f64, f64); 3],
) {
    push_certified_local_root_with_uniqs(local, ev, root_box, &[uniq_box]);
}

/// Like `push_certified_local_root`, accepting multiple individually certified (never
/// unioned) uniqueness boxes for the same root (e.g. a boundary candidate's grown parent
/// box AND its symmetric straddling Krawczyk box).
fn push_certified_local_root_with_uniqs(
    local: &mut Vec<LocalRootRecord>,
    ev: SweepEvent,
    root_box: [(f64, f64); 3],
    uniqs: &[[(f64, f64); 3]],
) {
    let box_in = |inner: &[(f64, f64); 3], outer: &[(f64, f64); 3]| -> bool {
        inner
            .iter()
            .zip(outer)
            .all(|(&(ilo, ihi), &(olo, ohi))| ilo >= olo && ihi <= ohi)
    };
    let boxes_overlap = |a: &[(f64, f64); 3], b: &[(f64, f64); 3]| -> bool {
        a.iter()
            .zip(b)
            .all(|(&(alo, ahi), &(blo, bhi))| alo <= bhi && blo <= ahi)
    };
    for existing in local.iter_mut() {
        let same_unique_root = existing.orig_uniqs.iter().any(|u| box_in(&root_box, u))
            || uniqs.iter().any(|u| box_in(&existing.root_box, u));
        if same_unique_root && boxes_overlap(&existing.root_box, &root_box) {
            for (slot, &(blo, bhi)) in existing.root_box.iter_mut().zip(&root_box) {
                slot.0 = slot.0.max(blo);
                slot.1 = slot.1.min(bhi);
            }
            let lo = existing.ev.lo.max(ev.lo);
            let hi = existing.ev.hi.min(ev.hi);
            if lo <= hi {
                existing.ev.lo = lo;
                existing.ev.hi = hi;
            }
            // Keep each certified uniqueness box separately; NEVER union/widen uniqueness boxes.
            for &uniq_box in uniqs {
                if !existing.orig_uniqs.contains(&uniq_box) {
                    existing.orig_uniqs.push(uniq_box);
                }
            }
            return;
        }
    }
    local.push(LocalRootRecord {
        ev,
        root_box,
        orig_uniqs: uniqs.to_vec(),
    });
}

struct FoldPartition {
    segs: Vec<(f64, f64)>,
    crits: Vec<(f64, f64)>,
}

/// Splits `[0, 1]` at certified fold/critical points of a recentered straight-line
/// curve `cds` along `u_dir`, returning `(monotone_segments, critical_brackets)`.
/// Does NOT emit uncertified fold events; each critical bracket must be explicitly
/// checked for sign separation or exact one-sidedness by the caller.
fn fold_monotone_segments(cds: &[V3], u_dir: V3, scale_max: f64) -> FoldPartition {
    if cds.len() < 3 {
        return FoldPartition {
            segs: vec![(0.0, 1.0)],
            crits: Vec::new(),
        };
    }
    let deg = cds.len() - 1;
    let c_ts: Vec<f64> = cds.iter().map(|&d| dot(u_dir, d)).collect();
    let deriv: Vec<f64> = c_ts
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(deg as f64 * (b - a)),
            _ => None,
        })
        .collect();
    let mut crits: Vec<(f64, f64)> = Vec::new();
    if deriv.len() == 2 {
        if let (Some(&d0), Some(&d1)) = (deriv.first(), deriv.get(1)) {
            if (d0 > 0.0 && d1 < 0.0) || (d0 < 0.0 && d1 > 0.0) {
                let r = d0 / (d0 - d1);
                if r.is_finite() && r > 1e-12 && r < 1.0 - 1e-12 {
                    let pad = (8.0 * f64::EPSILON * (1.0 + r.abs())).max(1e-15);
                    let r_lo = (r - pad).max(0.0);
                    let r_hi = (r + pad).min(1.0);
                    crits.push((r_lo, r_hi));
                }
            }
        }
    } else {
        let clear_d = round_up(64.0 * f64::EPSILON * (deg as f64) * scale_max);
        if let Some(roots) = certified_1d_roots(&deriv, clear_d) {
            for (r, err_r) in roots {
                let r_lo = (r - err_r).max(0.0);
                let r_hi = (r + err_r).min(1.0);
                if r_lo > 1e-12 && r_hi < 1.0 - 1e-12 {
                    crits.push((r_lo, r_hi));
                }
            }
        }
    }
    crits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut segs: Vec<(f64, f64)> = Vec::with_capacity(crits.len() + 1);
    let mut cur = 0.0_f64;
    for &(r_lo, r_hi) in &crits {
        if r_lo > cur {
            segs.push((cur, r_lo));
        }
        cur = cur.max(r_hi);
    }
    if cur < 1.0 {
        segs.push((cur, 1.0));
    }
    FoldPartition { segs, crits }
}

/// Certifies an endpoint-only touch on a STRICTLY MONOTONE 1D Bernstein polynomial `b`
/// (`y >= x` or `y <= x` with zero slop, proving AT MOST ONE root exists on `[0, 1]`).
/// When one endpoint lies strictly outside `±clear` and the opposite endpoint touches `0`
/// within `±clear` (e.g. a split half of a folded edge meeting a corner with `b'(1) == 0`),
/// computes the tightest bracket `[t_sep, 1.0]` or `[0.0, t_sep]` (`width <= 1e-5`) whose
/// complement is strictly `one_sign(clear)` so the caller emits an honest single-root
/// `SweepEvent` bracket (ZERO fold bypasses!).
fn monotone_endpoint_touch_bracket(b: &[f64], clear: f64) -> Option<(f64, f64)> {
    let (Some(&b0), Some(&b1)) = (b.first(), b.last()) else {
        return None;
    };
    let non_dec = b.windows(2).all(|w| matches!(w, [x, y] if *y >= *x));
    let non_inc = b.windows(2).all(|w| matches!(w, [x, y] if *y <= *x));
    let all_le = b.iter().all(|&x| x <= clear);
    let all_ge = b.iter().all(|&x| x >= -clear);
    let mut work = Vec::with_capacity(b.len());
    let mut tmp = Vec::with_capacity(b.len());
    let strict_sep =
        |sub: &[f64]| sub.iter().all(|&x| x > clear) || sub.iter().all(|&x| x < -clear);
    if b1.abs() <= clear
        && ((b0 < -clear && all_le && non_dec) || (b0 > clear && all_ge && non_inc))
    {
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            tmp.clear();
            tmp.extend_from_slice(b);
            restrict1_into(&mut tmp, 0.0, mid, &mut work);
            if strict_sep(&tmp) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        if lo > 0.0 && 1.0 - lo <= 1e-5 {
            return Some((lo, 1.0));
        }
    } else if b0.abs() <= clear
        && ((b1 < -clear && all_le && non_inc) || (b1 > clear && all_ge && non_dec))
    {
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            tmp.clear();
            tmp.extend_from_slice(b);
            restrict1_into(&mut tmp, mid, 1.0, &mut work);
            if strict_sep(&tmp) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        if hi <= 1e-5 {
            return Some((0.0, hi));
        }
    }
    None
}

/// Checks if both `c_edge` and `edge` lie on the same 3D straight line (either
/// with ZERO real-number tolerance, or certified within the margin strip
/// `64 * eps * min(min_stretch, span)` after translation-invariant recentering).
/// When `edge` is monotone along the line, partitions `c_edge` at its certified
/// 1D fold/critical points and pushes every certified 1D crossing against `edge`'s
/// exact endpoints onto `events`. Returns `Some(true)` ONLY when collinearity and
/// all endpoint splits are proved; returns `Some(false)` to hand off to 2×2 Krawczyk.
#[allow(clippy::too_many_arguments)]
fn collinear_line_overlap_events(
    c_edge: &[H],
    edge: &[H],
    c_hom_err_3d: f64,
    e_hom_err_3d: f64,
    min_stretch: f64,
    use_3d: bool,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
) -> Option<bool> {
    if !use_3d || !c_hom_err_3d.is_finite() || !e_hom_err_3d.is_finite() {
        return Some(false);
    }
    let hom_err_total = add_up(c_hom_err_3d, e_hom_err_3d);
    let perp_hom_pad = mul_up(2.0, hom_err_total);
    if !perp_hom_pad.is_finite() {
        return Some(false);
    }
    let Some((line, eps_e, span_e)) = certified_line_3d(edge, min_stretch) else {
        return Some(false);
    };
    if e_hom_err_3d > 0.0 {
        if !(min_stretch > 0.0 && min_stretch.is_finite()) {
            return Some(false);
        }
        let tol_3d = MARGIN_STRIP_ULPS * f64::EPSILON * min_stretch.min(span_e);
        if !(add_up(eps_e, mul_up(2.0, e_hom_err_3d)) <= tol_3d) {
            return Some(false);
        }
    }
    let c_on_line = if hom_err_total == 0.0 && curve_lies_on_exact_line_3d(c_edge, &line) {
        true
    } else if min_stretch > 0.0 && min_stretch.is_finite() {
        recenter_uniform_curve(c_edge, line.q0).is_some_and(|(ds, err_rec)| {
            let c_span = ds.first().map_or(0.0, |&d0| {
                ds.iter().fold(0.0_f64, |m, &d| m.max(norm(sub(d, d0))))
            });
            if !(c_span > 0.0 && c_span.is_finite()) {
                return false;
            }
            let tol_3d = MARGIN_STRIP_ULPS * f64::EPSILON * min_stretch.min(span_e).min(c_span);
            if !(tol_3d > 0.0 && tol_3d.is_finite()) {
                return false;
            }
            ds.iter().all(|&d| {
                let c1 = dot(line.perps[0], d);
                let c2 = dot(line.perps[1], d);
                let p_hi = add_up(
                    round_up(
                        det::hypot(c1, c2)
                            + round_up(err_rec + 16.0 * f64::EPSILON * norm(d).max(span_e)),
                    ),
                    perp_hom_pad,
                );
                p_hi <= tol_3d
            })
        })
    } else {
        false
    };
    if !c_on_line {
        return Some(false);
    }
    // Extract 1D coordinates along `line.u_dir` relative to `line.q0` (recentered).
    let mut err_e_rec = 0.0_f64;
    let e_ts: Option<Vec<f64>> = if let Some((eds, er)) = recenter_uniform_curve(edge, line.q0) {
        err_e_rec = er;
        eds.into_iter()
            .map(|d| {
                let t = dot(line.u_dir, d);
                t.is_finite().then_some(t)
            })
            .collect()
    } else {
        edge.iter()
            .map(|&h| {
                let p = [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
                let t = dot(line.u_dir, sub(p, line.q0));
                t.is_finite().then_some(t)
            })
            .collect()
    };
    let Some(e_ts) = e_ts else {
        return Some(false);
    };
    let (&t_first, &t_last) = (e_ts.first()?, e_ts.last()?);
    // Require exact control-polygon monotonicity of `edge` along the line so `[t_min, t_max]`
    // is exact with zero critical-point uncertainty; non-monotone collinear edges fall back.
    let inc = e_ts.windows(2).all(|w| matches!(w, [a, b] if *a <= *b));
    let dec = e_ts.windows(2).all(|w| matches!(w, [a, b] if *a >= *b));
    if !(inc || dec) {
        return Some(false);
    }
    let (t_min, t_max) = (t_first.min(t_last), t_first.max(t_last));

    // Recenter `c_edge` along `line.u_dir` cleanly (no `T = 2^40` cancellation).
    let (c_rec, w_c_max, scale_max, err_c_rec): (Option<Vec<V3>>, f64, f64, f64) =
        if let Some((cds, er)) = recenter_uniform_curve(c_edge, line.q0) {
            let mut sm = t_min.abs().max(t_max.abs()).max(f64::MIN_POSITIVE);
            for &d in &cds {
                sm = sm.max(d[0].abs()).max(d[1].abs()).max(d[2].abs());
            }
            (Some(cds), 1.0, sm, er)
        } else {
            let mut sm = t_min.abs().max(t_max.abs()).max(f64::MIN_POSITIVE);
            let mut wm = 0.0_f64;
            for &h in c_edge {
                let p = [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
                let d = sub(p, line.q0);
                sm = sm.max(d[0].abs()).max(d[1].abs()).max(d[2].abs());
                wm = wm.max(h[3]);
            }
            (None, wm, sm, 0.0)
        };

    // Partition `c_edge` at its certified 1D fold/critical points so every monotone
    // sub-segment and every critical bracket is checked rigorously (no fold bypass).
    let mut local_events: Vec<SweepEvent> = Vec::new();
    let FoldPartition { segs, crits } = if let Some(ref cds) = c_rec {
        fold_monotone_segments(cds, line.u_dir, scale_max)
    } else {
        FoldPartition {
            segs: vec![(0.0, 1.0)],
            crits: Vec::new(),
        }
    };

    let clear = if c_rec.is_some() {
        add_up(
            round_up(round_up(err_c_rec + err_e_rec) + 32.0 * f64::EPSILON * scale_max),
            perp_hom_pad,
        )
    } else {
        add_up(
            round_up(256.0 * f64::EPSILON * scale_max * w_c_max),
            mul_up(perp_hom_pad, w_c_max),
        )
    };
    if !clear.is_finite() {
        return Some(false);
    }
    // When `line` is an exact coordinate-axis line (`u_dir = +e_free`), both curves have unit
    // weights, and `hom_err_total == 0.0`, compute each endpoint functional `C_free(l) - e_end`
    // directly with exact `two_sum` so `t_max = 1` never inflates `clear` at `t_min = 0`.
    let exact_axis_ends: Option<(usize, [f64; 2])> = if hom_err_total == 0.0
        && edge.iter().all(|h| h[3] == 1.0)
        && c_edge.iter().all(|h| h[3] == 1.0)
    {
        line.coord_eqs.and_then(|(a1, _, a2, _)| {
            let free = 3usize.saturating_sub(a1 + a2);
            let ax = |h: H| match free {
                0 => h[0],
                1 => h[1],
                _ => h[2],
            };
            let e_vals: Vec<f64> = edge.iter().map(|&h| ax(h)).collect();
            let (&ef, &el) = (e_vals.first()?, e_vals.last()?);
            let e_inc = e_vals.windows(2).all(|w| matches!(w, [a, b] if *a <= *b));
            let e_dec = e_vals.windows(2).all(|w| matches!(w, [a, b] if *a >= *b));
            (e_inc || e_dec).then_some((free, [ef.min(el), ef.max(el)]))
        })
    } else {
        None
    };
    let mut work = Vec::with_capacity(c_edge.len());
    for (end_idx, t_end) in [t_min, t_max].into_iter().enumerate() {
        let mut exact_axis_poly: Option<(Vec<f64>, f64)> = None;
        if let Some((free, ends_abs)) = exact_axis_ends {
            let t_end_abs = if end_idx == 0 {
                ends_abs[0]
            } else {
                ends_abs[1]
            };
            let mut p = Vec::with_capacity(c_edge.len());
            let mut max_sub_err = 0.0_f64;
            let mut ok = t_end_abs.is_finite() && t_end_abs.abs() <= 1e300;
            for &h in c_edge {
                let v = match free {
                    0 => h[0],
                    1 => h[1],
                    _ => h[2],
                };
                if !(v.is_finite() && v.abs() <= 1e300) {
                    ok = false;
                    break;
                }
                let (s, e_sub) = two_sum(v, -t_end_abs);
                if !(s.is_finite() && e_sub.is_finite()) {
                    ok = false;
                    break;
                }
                p.push(s);
                max_sub_err = max_sub_err.max(e_sub.abs());
            }
            if ok {
                let c_end = if max_sub_err == 0.0 {
                    0.0
                } else {
                    next_up_1ulp(max_sub_err)
                };
                if c_end.is_finite() {
                    exact_axis_poly = Some((p, c_end));
                }
            }
        }
        let (poly, clear_end, exact_zero_capable): (Vec<f64>, f64, bool) =
            if let Some((p, c_end)) = exact_axis_poly {
                (p, c_end, c_end == 0.0)
            } else if let Some(ref cds) = c_rec {
                (
                    cds.iter().map(|&d| dot(line.u_dir, d) - t_end).collect(),
                    clear,
                    false,
                )
            } else {
                (
                    c_edge
                        .iter()
                        .map(|&h| {
                            let d = [
                                h[0] - line.q0[0] * h[3],
                                h[1] - line.q0[1] * h[3],
                                h[2] - line.q0[2] * h[3],
                            ];
                            dot(line.u_dir, d) - t_end * h[3]
                        })
                        .collect(),
                    clear,
                    false,
                )
            };
        let p_max = poly.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        if p_max <= clear_end {
            // Only an identically zero endpoint functional (zero real-number error and
            // all coefficients identically `0.0`) has no crossing on `(0, 1)`; band-smallness
            // (`p_max <= clear_end`) can conceal a genuine endpoint crossing and must refuse.
            if exact_zero_capable && p_max == 0.0 {
                continue;
            }
            return Some(false);
        }
        // Every critical bracket must be proved strictly separated from 0 (`> clear_end` or `< -clear_end`);
        // a rounded fold peak touching 0 could conceal two crossings and must fall back.
        for &(r_lo, r_hi) in &crits {
            let mut sub_c = poly.clone();
            restrict1_into(&mut sub_c, r_lo, r_hi, &mut work);
            if !(sub_c.iter().all(|&x| x > clear_end) || sub_c.iter().all(|&x| x < -clear_end)) {
                return Some(false);
            }
        }
        for &(k0, k1) in &segs {
            let mut sub_p = poly.clone();
            if k0 != 0.0 || k1 != 1.0 {
                restrict1_into(&mut sub_p, k0, k1, &mut work);
            }
            if let Some(rs) = certified_1d_roots(&sub_p, clear_end) {
                let seg_span = k1 - k0;
                for (r, err_r) in rs {
                    let l = k0 + r * seg_span;
                    let rad = round_up(err_r * seg_span + 4.0 * f64::EPSILON);
                    local_events.push(SweepEvent::around(l, rad, carrier, false));
                }
            } else if crits.is_empty() && k0 == 0.0 && k1 == 1.0 {
                if let Some((e_lo, e_hi)) = monotone_endpoint_touch_bracket(&sub_p, clear_end) {
                    local_events.push(SweepEvent {
                        lo: e_lo,
                        hi: e_hi,
                        carrier,
                        exact: false,
                    });
                } else {
                    return Some(false);
                }
            } else {
                return Some(false);
            }
        }
    }
    events.extend(local_events);
    Some(true)
}

/// Checks if an edge sweep `c_edge` (or its owning full piece edge `full_edge`)
/// coincides with `edge` (either bit-identically with ZERO tolerance, or within
/// the certified margin strip `MARGIN_STRIP_ULPS * eps * min(min_stretch, edge_span)` proving
/// `|margin| <= 1.14e-13 << 1e-12`), or lies on the same 3D straight line.
/// Sets `*coincident = true` and returns `Some(true)` if proved to lie on `edge`,
/// `Some(false)` otherwise.
#[allow(clippy::too_many_arguments)]
fn shared_edge_overlap_events(
    full_edge: Option<&[H]>,
    c_edge: &[H],
    edge: &[H],
    c_hom_err_3d: f64,
    e_hom_err_3d: f64,
    extra_err: f64,
    min_stretch: f64,
    use_3d: bool,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
    coincident: &mut EdgeCoinc,
) -> Option<bool> {
    // Exact coincidence is STRICTLY restricted to unmodified full piece edges
    // (`full_edge = piece.edge(e_a)` vs unmodified `edge = pb.edge(e_b)` under one
    // common positive scale). NEVER feed float-restricted subedge `c_edge` into
    // `EdgeCoinc::Exact`.
    if full_edge.is_some_and(|fe| curves_coincide_exact(fe, edge)) {
        *coincident = EdgeCoinc::Exact;
        return Some(true);
    }
    if extra_err > 0.0 {
        return Some(false);
    }
    let total_err = add_up(c_hom_err_3d, e_hom_err_3d);
    if (total_err == 0.0 && curves_within_margin_strip(c_edge, edge, min_stretch))
        || (e_hom_err_3d == 0.0
            && full_edge.is_some_and(|fe| curves_within_margin_strip(fe, edge, min_stretch)))
    {
        if *coincident == EdgeCoinc::None {
            *coincident = EdgeCoinc::Strip;
        }
        return Some(true);
    }
    let collinear = collinear_line_overlap_events(
        c_edge,
        edge,
        c_hom_err_3d,
        e_hom_err_3d,
        min_stretch,
        use_3d,
        carrier,
        events,
    )?;
    if collinear && *coincident == EdgeCoinc::None {
        *coincident = EdgeCoinc::Strip;
    }
    Some(collinear)
}

/// Strict 1D Bernstein root isolator: returns `Some(roots_with_err)` ONLY when
/// every subinterval is either proved root-free (`> clear` or `< -clear`), or
/// carries a strictly monotone isolated root (`min|b'| > 0`, MVT perturbation
/// bound `err_tau <= 1e-9`) either strictly interior (`|b(0)| > clear`,
/// `|b(1)| > clear`, opposite signs) or touching a domain endpoint (`lo == 0` or
/// `hi == 1`). NEVER merges a non-monotone cluster/flat band into a single event;
/// returns `None` (`Unresolved`) on any double root, cluster, or budget/depth stop.
pub(crate) fn certified_1d_roots(c: &[f64], clear: f64) -> Option<Vec<(f64, f64)>> {
    if c.is_empty() || !c.iter().all(|x| x.is_finite()) || !(clear.is_finite() && clear >= 0.0) {
        return None;
    }
    if c.iter().all(|x| x.abs() <= clear) {
        return None;
    }
    let deg = c.len().saturating_sub(1);
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut stack = vec![(c.to_vec(), 0.0_f64, 1.0_f64, 0usize)];
    let mut budget = 20_000usize;
    while let Some((b, lo, hi, depth)) = stack.pop() {
        if b.iter().all(|&x| x > clear) || b.iter().all(|&x| x < -clear) {
            continue;
        }
        if deg >= 1 {
            let (mut db_min, mut db_max) = (f64::INFINITY, f64::NEG_INFINITY);
            for w in b.windows(2) {
                if let [x, y] = w {
                    let d = (deg as f64) * (*y - *x);
                    db_min = db_min.min(d);
                    db_max = db_max.max(d);
                }
            }
            let b_max = b.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            let db_err = round_up(8.0 * (deg as f64) * f64::EPSILON * b_max + f64::MIN_POSITIVE);
            let min_abs_db = if db_min > db_err {
                round_dn(db_min - db_err)
            } else if db_max < -db_err {
                round_dn(-db_max - db_err)
            } else {
                0.0
            };
            if min_abs_db > 0.0 {
                let b0 = b.first().copied()?;
                let b1 = b.last().copied()?;
                // Case A: strictly monotone interior root straddling ±clear (existence + uniqueness).
                if (b0 > clear && b1 < -clear) || (b0 < -clear && b1 > clear) {
                    let (mut a, mut z) = (0.0_f64, 1.0_f64);
                    let fa = casteljau(&b, 0.0);
                    for _ in 0..80 {
                        let mid = 0.5 * (a + z);
                        if (casteljau(&b, mid) > 0.0) == (fa > 0.0) {
                            a = mid;
                        } else {
                            z = mid;
                        }
                    }
                    let r = lo + 0.5 * (a + z) * (hi - lo);
                    let err_tau = round_up(
                        round_up(round_up(clear / min_abs_db) * (hi - lo))
                            + 4.0 * f64::EPSILON * (1.0 + r.abs()),
                    );
                    if err_tau.is_finite() && err_tau <= 1e-9 {
                        out.push((r, err_tau));
                        continue;
                    }
                }
                // Case B: strictly monotone root touching domain boundary `lo == 0` or `hi == 1`
                // (at most one root in `[lo, hi]`, localized near the endpoint by MVT).
                if lo == 0.0 && b0.abs() <= clear && b1.abs() > clear {
                    let err_tau = round_up(
                        round_up(round_up(round_up(b0.abs() + clear) / min_abs_db) * (hi - lo))
                            + 4.0 * f64::EPSILON,
                    );
                    if err_tau.is_finite() && err_tau <= 1e-9 {
                        out.push((0.0, err_tau));
                        continue;
                    }
                }
                if hi == 1.0 && b1.abs() <= clear && b0.abs() > clear {
                    let err_tau = round_up(
                        round_up(round_up(round_up(b1.abs() + clear) / min_abs_db) * (hi - lo))
                            + 4.0 * f64::EPSILON * 2.0,
                    );
                    if err_tau.is_finite() && err_tau <= 1e-9 {
                        out.push((1.0, err_tau));
                        continue;
                    }
                }
            }
        }
        if depth >= 52 || budget == 0 {
            return None;
        }
        budget -= 1;
        let mid = 0.5 * (lo + hi);
        let (l, r) = split_poly1(&b);
        stack.push((r, mid, hi, depth + 1));
        stack.push((l, lo, mid, depth + 1));
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    Some(out)
}

/// Halves a 1D Bernstein polynomial at `0.5` by de Casteljau.
fn split_poly1(c: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let n = c.len();
    let mut work = c.to_vec();
    let mut left = Vec::with_capacity(n);
    let mut right = vec![0.0; n];
    for r in 0..n {
        if let Some(&first) = work.first() {
            left.push(first);
        }
        if let (Some(slot), Some(&last)) = (right.get_mut(n - 1 - r), work.get(n - 1 - r)) {
            *slot = last;
        }
        for i in 0..n.saturating_sub(1 + r) {
            if let (Some(&a), Some(&b)) = (work.get(i), work.get(i + 1)) {
                if let Some(dst) = work.get_mut(i) {
                    *dst = 0.5 * (a + b);
                }
            }
        }
    }
    (left, right)
}

/// Certified fast path for a coordinate-edge sweep `c_edge(l)` proved to lie on
/// (or within certified margin-strip deviation `eps_perp` of) a 3D straight line
/// `L = q0 + ℝ u_dir` (including folded quadratic edges where `c_edge'(l_fold) == 0`,
/// as in ssi-corpus `y23_t6_ex6_four_boundary_curves`) meeting a non-collinear
/// boundary curve `edge(tau)`. Propagates `eps_perp` outward into `clear_perp`
/// and `err_t` so no real intersection can ever be missed.
/// Certifies an endpoint-only touch on `c_edge` along a coordinate axis `axis ∈ {0, 1, 2}`
/// where `c_edge` has exact zero error (`c_err[axis] == 0.0 && c_err[3] == 0.0`) and uniform
/// positive weight `w0`, proving exact monotonicity of the true curve `C*_axis(l)` on `[0, 1]`
/// even when other coordinates carry rounding error `c_err[other] > 0.0`.
#[allow(clippy::too_many_arguments)]
fn exact_axis_endpoint_touch_bracket(
    c_edge: &[H],
    c_err: [f64; 4],
    edge: &[H],
    edge_c_err: Option<&[[f64; 4]]>,
    edge_err: [f64; 4],
    tau_r: f64,
    err_tau: f64,
    e_deriv_bnd: [(f64, f64); 3],
    u_dir: V3,
    extra_err: f64,
) -> Option<(f64, f64)> {
    if extra_err > 0.0 || c_err[3] != 0.0 || c_edge.len() < 2 {
        return None;
    }
    let w0 = c_edge.first()?[3];
    if !(w0 > 0.0 && w0.is_finite() && c_edge.iter().all(|h| h[3] == w0)) {
        return None;
    }
    let e_ivl = curve_eval_ivl(edge, edge_c_err, edge_err, tau_r)?;
    let axes = [
        (0usize, u_dir[0], c_err[0], e_ivl[0], e_deriv_bnd[0]),
        (1usize, u_dir[1], c_err[1], e_ivl[1], e_deriv_bnd[1]),
        (2usize, u_dir[2], c_err[2], e_ivl[2], e_deriv_bnd[2]),
    ];
    for (axis, u_comp, c_ax_err, e_ax_ivl, e_ax_deriv) in axes {
        if c_ax_err != 0.0 || !(u_comp.abs() >= 0.5) {
            continue;
        }
        let raw_vals: Vec<f64> = c_edge
            .iter()
            .map(|h| match axis {
                0 => h[0],
                1 => h[1],
                _ => h[2],
            })
            .collect();
        if !raw_vals.iter().all(|v| v.is_finite()) {
            continue;
        }
        let non_dec = raw_vals.windows(2).all(|w| matches!(w, [x, y] if *y >= *x));
        let non_inc = raw_vals.windows(2).all(|w| matches!(w, [x, y] if *y <= *x));
        if !(non_dec || non_inc) {
            continue;
        }
        let e_mid = 0.5 * (e_ax_ivl.0 + e_ax_ivl.1);
        let e_half = mul_up(0.5, sub_up(e_ax_ivl.1, e_ax_ivl.0));
        let e_rad = add_up(e_half, mul_up(err_tau, max_abs_ivl(e_ax_deriv)));
        let shift = e_mid * w0;
        if !(e_mid.is_finite() && e_rad.is_finite() && shift.is_finite()) {
            continue;
        }
        let q_poly: Vec<f64> = raw_vals.iter().map(|&v| v - shift).collect();
        let max_mag = raw_vals
            .iter()
            .fold(shift.abs(), |m, &v| m.max(v.abs()))
            .max(f64::MIN_POSITIVE);
        let clear_q = add_up(
            mul_up(e_rad, w0),
            round_up(16.0 * f64::EPSILON * max_mag + 4.0 * f64::MIN_POSITIVE),
        );
        if !clear_q.is_finite() {
            continue;
        }
        if let Some(bracket) = monotone_endpoint_touch_bracket(&q_poly, clear_q) {
            return Some(bracket);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn straight_line_edge_events(
    c_edge: &[H],
    c_err: [f64; 4],
    c_err_3d: f64,
    edge: &[H],
    edge_c_err: Option<&[[f64; 4]]>,
    edge_err: [f64; 4],
    edge_err_3d: f64,
    extra_err: f64,
    min_stretch: f64,
    local_dir: Option<V3>,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
) -> bool {
    if local_dir.is_some()
        || !c_err_3d.is_finite()
        || !edge_err_3d.is_finite()
        || !extra_err.is_finite()
    {
        return false;
    }
    let Some((line, eps_perp_raw, _span_c)) = certified_line_3d(c_edge, min_stretch) else {
        return false;
    };
    let eps_perp = add_up(
        eps_perp_raw,
        mul_up(2.0, add_up(add_up(c_err_3d, edge_err_3d), extra_err)),
    );
    if !eps_perp.is_finite() {
        return false;
    }
    let mut scale_max = 0.0_f64;
    let mut w_c_max = 0.0_f64;
    for &h in c_edge {
        if !(h[3].is_finite() && h[3] > 0.0) {
            return false;
        }
        let d = sub([h[0] / h[3], h[1] / h[3], h[2] / h[3]], line.q0);
        scale_max = scale_max.max(d[0].abs()).max(d[1].abs()).max(d[2].abs());
        w_c_max = w_c_max.max(h[3]);
    }
    let mut w_e_max = 0.0_f64;
    for &h in edge {
        if !(h[3].is_finite() && h[3] > 0.0) {
            return false;
        }
        let d = sub([h[0] / h[3], h[1] / h[3], h[2] / h[3]], line.q0);
        scale_max = scale_max.max(d[0].abs()).max(d[1].abs()).max(d[2].abs());
        w_e_max = w_e_max.max(h[3]);
    }
    scale_max = scale_max.max(f64::MIN_POSITIVE);

    // Build perpendicular distance polynomials of `edge` from line `L` and pick largest,
    // propagating `eps_perp` outward into `clear_perp` so `|p_ax·(edge(tau*) - q0)| <= eps_perp`
    // is always enclosed.
    let edge_rec = recenter_uniform_curve(edge, line.q0);
    let clear_perp = if let Some((_, err_e_rec)) = edge_rec {
        round_up(round_up(eps_perp + err_e_rec) + 16.0 * f64::EPSILON * scale_max)
    } else {
        round_up(
            round_up(eps_perp * w_e_max) + round_up(256.0 * f64::EPSILON * scale_max * w_e_max),
        )
    };
    let mut best_poly: Option<(f64, Vec<f64>)> = None;
    for &p_ax in &line.perps {
        let poly: Vec<f64> = if let Some((ref eds, _)) = edge_rec {
            eds.iter().map(|&d| dot(p_ax, d)).collect()
        } else {
            edge.iter()
                .map(|&h| {
                    let d = [
                        h[0] - line.q0[0] * h[3],
                        h[1] - line.q0[1] * h[3],
                        h[2] - line.q0[2] * h[3],
                    ];
                    dot(p_ax, d)
                })
                .collect()
        };
        let p_max = poly.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        if best_poly.as_ref().is_none_or(|(bm, _)| p_max > *bm) {
            best_poly = Some((p_max, poly));
        }
    }
    let Some((q_max, q_poly)) = best_poly else {
        return false;
    };
    if !(q_max > clear_perp) {
        return false;
    }
    let Some(taus) = certified_1d_roots(&q_poly, clear_perp) else {
        return false;
    };

    // Find exact 1D fold/critical points of `c_edge` along `u_dir` to partition `[0, 1]`
    // into strictly monotone intervals before solving `poly_l(l) = 0` (no fold bypass).
    let mut local_events: Vec<SweepEvent> = Vec::new();
    let c_rec = recenter_uniform_curve(c_edge, line.q0);
    let FoldPartition { segs, crits } = if let Some((ref cds, _)) = c_rec {
        fold_monotone_segments(cds, line.u_dir, scale_max)
    } else {
        FoldPartition {
            segs: vec![(0.0, 1.0)],
            crits: Vec::new(),
        }
    };

    let Some(e_deriv_bnd) = curve_deriv_bounds_with_err(edge, edge_c_err, edge_err) else {
        return false;
    };
    let max_e_deriv = max_abs_ivl(dot_ivl(line.u_dir, e_deriv_bnd));

    let w_c_eff = if c_rec.is_some() { 1.0 } else { w_c_max };
    let mut work = Vec::with_capacity(c_edge.len());
    for (tau_r, err_tau) in taus {
        let ep = curve_at(edge, tau_r).0;
        let t_val = dot(line.u_dir, sub(ep, line.q0));
        let poly_l: Vec<f64> = if let Some((ref cds, _)) = c_rec {
            cds.iter().map(|&d| dot(line.u_dir, d) - t_val).collect()
        } else {
            c_edge
                .iter()
                .map(|&h| {
                    let d = [
                        h[0] - line.q0[0] * h[3],
                        h[1] - line.q0[1] * h[3],
                        h[2] - line.q0[2] * h[3],
                    ];
                    dot(line.u_dir, d) - t_val * h[3]
                })
                .collect()
        };
        let err_c_rec = c_rec.as_ref().map_or(0.0, |&(_, er)| er);
        let err_t = round_up(
            round_up(err_tau * max_e_deriv)
                + round_up(eps_perp + err_c_rec)
                + 16.0 * f64::EPSILON * scale_max,
        );
        let clear_h = round_up(err_t * w_c_eff);
        for &(r_lo, r_hi) in &crits {
            let mut sub_c = poly_l.clone();
            restrict1_into(&mut sub_c, r_lo, r_hi, &mut work);
            if !(sub_c.iter().all(|&x| x > clear_h) || sub_c.iter().all(|&x| x < -clear_h)) {
                return false;
            }
        }
        for &(k0, k1) in &segs {
            let mut sub_p = poly_l.clone();
            if k0 != 0.0 || k1 != 1.0 {
                restrict1_into(&mut sub_p, k0, k1, &mut work);
            }
            if let Some(ls) = certified_1d_roots(&sub_p, clear_h) {
                let seg_span = k1 - k0;
                for (r, err_r) in ls {
                    let l = k0 + r * seg_span;
                    let rad = round_up(err_r * seg_span + 4.0 * f64::EPSILON);
                    local_events.push(SweepEvent::around(l, rad, carrier, false));
                }
            } else if crits.is_empty() && k0 == 0.0 && k1 == 1.0 && extra_err == 0.0 {
                let bracket = if c_err == [0.0; 4] {
                    monotone_endpoint_touch_bracket(&sub_p, clear_h).or_else(|| {
                        exact_axis_endpoint_touch_bracket(
                            c_edge,
                            c_err,
                            edge,
                            edge_c_err,
                            edge_err,
                            tau_r,
                            err_tau,
                            e_deriv_bnd,
                            line.u_dir,
                            extra_err,
                        )
                    })
                } else {
                    exact_axis_endpoint_touch_bracket(
                        c_edge,
                        c_err,
                        edge,
                        edge_c_err,
                        edge_err,
                        tau_r,
                        err_tau,
                        e_deriv_bnd,
                        line.u_dir,
                        extra_err,
                    )
                };
                if let Some((e_lo, e_hi)) = bracket {
                    local_events.push(SweepEvent {
                        lo: e_lo,
                        hi: e_hi,
                        carrier,
                        exact: false,
                    });
                } else {
                    return false;
                }
            } else {
                return false;
            }
        }
    }

    if extra_err > 0.0 && !local_events.is_empty() {
        return false;
    }
    events.extend(local_events);
    true
}

struct Krawczyk2Data {
    c_inv: [[f64; 2]; 2],
    m_mat: [[(f64, f64); 2]; 2],
    alpha: f64,
}

enum Krawczyk2 {
    Excluded,
    Unique([f64; 2], f64),
    BoundaryCandidate([f64; 2]),
    Unknown,
}

/// Outward 2×2 Krawczyk contraction matrix for `F(u, v) = (t1·(E(u)-C(v)), t2·(E(u)-C(v)))`,
/// carrying full interval derivative enclosures for BOTH `sub_e` and `sub_c`.
#[allow(clippy::too_many_arguments)]
fn krawczyk_cc_contraction(
    sub_e: &[H],
    e_c_err: Option<&[[f64; 4]]>,
    e_err: [f64; 4],
    sub_c: &[H],
    c_c_err: Option<&[[f64; 4]]>,
    c_err: [f64; 4],
    t1: V3,
    t2: V3,
) -> Option<Krawczyk2Data> {
    let (_, ed) = curve_at(sub_e, 0.5);
    let (_, cd) = curve_at(sub_c, 0.5);
    let (a, b, c, d) = (dot(t1, ed), -dot(t1, cd), dot(t2, ed), -dot(t2, cd));
    let det = a * d - b * c;
    let sc = a.abs().max(c.abs()) * b.abs().max(d.abs());
    if !det.is_finite() || !(sc > 0.0) || det.abs() <= 1e-14 * sc {
        return None;
    }
    let inv = 1.0 / det;
    let c_inv = [[d * inv, -b * inv], [-c * inv, a * inv]];
    if !c_inv.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    let e_bnd = curve_deriv_bounds_with_err(sub_e, e_c_err, e_err)?;
    let c_bnd = curve_deriv_bounds_with_err(sub_c, c_c_err, c_err)?;
    let j_cols: [[(f64, f64); 2]; 2] = [
        [dot_ivl(t1, e_bnd), dot_ivl(t2, e_bnd)],
        [neg_ivl(dot_ivl(t1, c_bnd)), neg_ivl(dot_ivl(t2, c_bnd))],
    ];
    let mut m_mat = [[(0.0, 0.0); 2]; 2];
    let mut alpha = 0.0_f64;
    for (i, (c_row, m_row)) in c_inv.iter().zip(&mut m_mat).enumerate() {
        let mut row_sum = 0.0_f64;
        for (j, (j_col, m_slot)) in j_cols.iter().zip(m_row.iter_mut()).enumerate() {
            let sum = add_ivl(scale_ivl(c_row[0], j_col[0]), scale_ivl(c_row[1], j_col[1]));
            let entry = if i == j {
                sub_ivl((1.0, 1.0), sum)
            } else {
                (-sum.1, -sum.0)
            };
            *m_slot = entry;
            row_sum = round_up(row_sum + max_abs_ivl(entry));
        }
        alpha = alpha.max(row_sum);
    }
    alpha.is_finite().then_some(Krawczyk2Data {
        c_inv,
        m_mat,
        alpha,
    })
}

#[allow(clippy::too_many_arguments)]
fn krawczyk_curve_curve(
    sub_e: &[H],
    e_c_err: Option<&[[f64; 4]]>,
    e_err: [f64; 4],
    sub_c: &[H],
    c_c_err: Option<&[[f64; 4]]>,
    c_err: [f64; 4],
    t1: V3,
    t2: V3,
    extra_err: f64,
) -> Krawczyk2 {
    let Some(Krawczyk2Data {
        c_inv,
        m_mat,
        alpha,
    }) = krawczyk_cc_contraction(sub_e, e_c_err, e_err, sub_c, c_c_err, c_err, t1, t2)
    else {
        return Krawczyk2::Unknown;
    };
    if !(alpha < 0.9) {
        return Krawczyk2::Unknown;
    }

    let eval_f_ivl = |u: f64, v: f64| -> Option<[(f64, f64); 2]> {
        let e_ivl = curve_eval_ivl(sub_e, e_c_err, e_err, u)?;
        let c_ivl = curve_eval_ivl(sub_c, c_c_err, c_err, v)?;
        let mut diff_ivl = [
            sub_ivl(e_ivl[0], c_ivl[0]),
            sub_ivl(e_ivl[1], c_ivl[1]),
            sub_ivl(e_ivl[2], c_ivl[2]),
        ];
        if extra_err > 0.0 {
            if !extra_err.is_finite() {
                return None;
            }
            for slot in &mut diff_ivl {
                *slot = (sub_dn(slot.0, extra_err), add_up(slot.1, extra_err));
            }
        }
        let f0 = dot_ivl(t1, diff_ivl);
        let f1 = dot_ivl(t2, diff_ivl);
        (f0.0.is_finite() && f0.1.is_finite() && f1.0.is_finite() && f1.1.is_finite())
            .then_some([f0, f1])
    };

    // Krawczyk exclusion on [0, 1]^2 about (0.5, 0.5).
    let Some(fm_ivl) = eval_f_ivl(0.5, 0.5) else {
        return Krawczyk2::Unknown;
    };
    for (c_row, m_row) in c_inv.iter().zip(&m_mat) {
        let cf = add_ivl(
            scale_ivl(c_row[0], fm_ivl[0]),
            scale_ivl(c_row[1], fm_ivl[1]),
        );
        let mx = add_ivl(
            mul_ivl(m_row[0], (-0.5, 0.5)),
            mul_ivl(m_row[1], (-0.5, 0.5)),
        );
        let ki = add_ivl(sub_ivl((0.5, 0.5), cf), mx);
        if ki.1 < 0.0 || ki.0 > 1.0 {
            return Krawczyk2::Excluded;
        }
    }
    // Nonzero `extra_err` marks `sub_c` as an enclosing surrogate (e.g. a linear
    // surrogate `[h0, h2]` for a near-singular quadratic), not the exact curve
    // whose Jacobian is differentiated above: exclusion is sound, but we must
    // never treat it as a uniqueness proof for the original curve.
    if extra_err > 0.0 {
        return Krawczyk2::Unknown;
    }

    // 2D Newton inside [-0.5, 1.5]^2.
    let mut x = [0.5_f64, 0.5];
    let mut converged = false;
    for _ in 0..24 {
        let (ec, ed) = curve_at(sub_e, x[0]);
        let (cc, cd) = curve_at(sub_c, x[1]);
        let diff = sub(ec, cc);
        let (f0, f1) = (dot(t1, diff), dot(t2, diff));
        let (a, b, c, d) = (dot(t1, ed), -dot(t1, cd), dot(t2, ed), -dot(t2, cd));
        let det = a * d - b * c;
        if !det.is_finite() || det.abs() <= 1e-300 {
            break;
        }
        let du = -(d * f0 - b * f1) / det;
        let dv = -(-c * f0 + a * f1) / det;
        x = [x[0] + du, x[1] + dv];
        if !(x[0].is_finite()
            && x[1].is_finite()
            && (-0.5..=1.5).contains(&x[0])
            && (-0.5..=1.5).contains(&x[1]))
        {
            break;
        }
        if du.abs().max(dv.abs()) <= 1e-14 {
            converged = true;
            break;
        }
    }
    if !converged || !x.iter().all(|v| (-0.25..=1.25).contains(v)) {
        return Krawczyk2::Unknown;
    }
    if !x.iter().all(|v| (0.0..=1.0).contains(v)) {
        return Krawczyk2::BoundaryCandidate(x);
    }
    let Some(f0_ivl) = eval_f_ivl(x[0], x[1]) else {
        return Krawczyk2::Unknown;
    };
    let mut r0 = 0.0_f64;
    for c_row in &c_inv {
        let cf = add_ivl(
            scale_ivl(c_row[0], f0_ivl[0]),
            scale_ivl(c_row[1], f0_ivl[1]),
        );
        r0 = r0.max(max_abs_ivl(cf));
    }
    let rad = round_up((4.0 * r0).max(f64::EPSILON));
    let contracts = round_up(r0 + round_up(alpha * rad)) < rad;
    let inside = x
        .iter()
        .all(|&v| round_dn(v - rad) >= 0.0 && round_up(v + rad) <= 1.0);
    if contracts && inside {
        Krawczyk2::Unique(x, rad)
    } else if contracts {
        Krawczyk2::BoundaryCandidate(x)
    } else {
        Krawczyk2::Unknown
    }
}

struct CCBox {
    e: Vec<H>,
    e_err: [f64; 4],
    e_c_err: Option<Vec<[f64; 4]>>,
    c: Vec<H>,
    c_err: [f64; 4],
    c_c_err: Option<Vec<[f64; 4]>>,
    tau0: f64,
    tau1: f64,
    l0: f64,
    l1: f64,
    depth: usize,
}

/// Certified 2×2 curve-curve solver for a coordinate-edge sweep `c_edge(l)`
/// (`l ∈ [0, 1]`) meeting a boundary curve `edge(tau)` (`tau ∈ [0, 1]`),
/// completely independent of the dead surface-normal parameter (so collapsed
/// adjacent edges like triangular poles in `y23_fig1c_boundary_triangle` never
/// make the system singular).
#[allow(clippy::too_many_arguments)]
fn solve_edge_curve_curve(
    full_edge: Option<&[H]>,
    c_edge: &[H],
    c_c_err: Option<&[[f64; 4]]>,
    c_err: [f64; 4],
    edge: &[H],
    edge_c_err: Option<&[[f64; 4]]>,
    edge_err: [f64; 4],
    edge_min_stretch: f64,
    local_dir: Option<V3>,
    piece_size: f64,
    pad: f64,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
    coincident: &mut EdgeCoinc,
) -> Option<()> {
    solve_edge_curve_curve_with_err(
        full_edge,
        c_edge,
        c_c_err,
        c_err,
        edge,
        edge_c_err,
        edge_err,
        edge_min_stretch,
        local_dir,
        piece_size,
        pad,
        0.0,
        carrier,
        events,
        coincident,
    )
}

#[allow(clippy::too_many_arguments)]
fn solve_edge_curve_curve_with_err(
    full_edge: Option<&[H]>,
    c_edge: &[H],
    c_c_err: Option<&[[f64; 4]]>,
    c_err: [f64; 4],
    edge: &[H],
    edge_c_err: Option<&[[f64; 4]]>,
    edge_err: [f64; 4],
    edge_min_stretch: f64,
    local_dir: Option<V3>,
    piece_size: f64,
    pad: f64,
    extra_err: f64,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
    coincident: &mut EdgeCoinc,
) -> Option<()> {
    let use_3d = local_dir.is_none();
    let ch0 = curve_hull(c_edge);
    let eh0 = curve_hull(edge);
    let c_err_3d = curve_hom_cartesian_err(c_edge, c_err);
    let e_err_3d = curve_hom_cartesian_err(edge, edge_err);
    let pad_box = match (c_err_3d, e_err_3d) {
        (Some(ce), Some(ee)) => Some(add_up(add_up(pad, add_up(ce, ee)), extra_err)),
        _ => None,
    };
    let pad_slab = match (c_err_3d, e_err_3d) {
        (Some(ce), Some(ee)) => Some(add_up(pad, mul_up(2.0, add_up(add_up(ce, ee), extra_err)))),
        _ => None,
    };
    if use_3d && pad_box.is_some_and(|p| p.is_finite() && boxes_apart(&eh0.bounds, &ch0.bounds, p))
    {
        return Some(());
    }
    let fixed_basis = local_dir.and_then(ortho_basis);
    if !use_3d {
        let (t1, t2) = fixed_basis?;
        if let Some(ps) = pad_slab.filter(|p| p.is_finite()) {
            if slab_apart(&eh0.points, &ch0.points, t1, ps)
                || slab_apart(&eh0.points, &ch0.points, t2, ps)
            {
                return Some(());
            }
        }
    }
    // Exact collapsed sweep edge (zero real-number projective difference):
    // a constant curve `C(l) == P_0` cannot cross in and out of `side`'s domain on `(0, 1)`.
    if c_err == [0.0; 4] && extra_err == 0.0 && curve_is_exact_point(c_edge) {
        return Some(());
    }
    // Exact collapsed boundary edge `E(tau) == P_0` meeting regular curve `c_edge(l)`.
    if edge_err == [0.0; 4] && curve_is_exact_point(edge) {
        let c_err_val = c_err_3d?;
        let p_pt = curve_at(edge, 0.5).0;
        let axes: Vec<V3> = if use_3d {
            vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        } else {
            let (t1, t2) = fixed_basis?;
            vec![t1, t2]
        };
        let scale = c_edge.iter().fold(piece_size.max(1.0), |m, h| {
            m.max(h[0].abs())
                .max(h[1].abs())
                .max(h[2].abs())
                .max(h[3].abs())
        });
        let w_c_max = c_edge.iter().fold(0.0_f64, |m, h| m.max(h[3]));
        let c_hom_pad = mul_up(
            add_up(w_c_max, c_err[3]),
            mul_up(2.0, add_up(c_err_val, extra_err)),
        );
        let clear = add_up(256.0 * f64::EPSILON * scale, c_hom_pad);
        if !clear.is_finite() {
            return None;
        }
        let mut best: Option<(f64, Vec<f64>)> = None;
        for ax in axes {
            let poly: Vec<f64> = c_edge
                .iter()
                .map(|&h| {
                    let d = [
                        h[0] - p_pt[0] * h[3],
                        h[1] - p_pt[1] * h[3],
                        h[2] - p_pt[2] * h[3],
                    ];
                    dot(ax, d)
                })
                .collect();
            let pm = poly.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            if best.as_ref().is_none_or(|(bm, _)| pm > *bm) {
                best = Some((pm, poly));
            }
        }
        let (pm, poly) = best?;
        if pm <= clear {
            return None;
        }
        let rs = certified_1d_roots(&poly, clear)?;
        if extra_err > 0.0 && !rs.is_empty() {
            return None;
        }
        events.extend(
            rs.into_iter()
                .map(|(r, err_r)| SweepEvent::around(r, err_r, carrier, false)),
        );
        return Some(());
    }

    // Exact coincidence / certified margin-strip coincidence / collinear straight edges.
    if shared_edge_overlap_events(
        full_edge,
        c_edge,
        edge,
        c_err_3d.unwrap_or(f64::INFINITY),
        e_err_3d.unwrap_or(f64::INFINITY),
        extra_err,
        edge_min_stretch,
        use_3d,
        carrier,
        events,
        coincident,
    )? {
        return Some(());
    }

    // Certified straight-line `c_edge` (including folded quadratic edges where `c_edge' == 0`).
    if straight_line_edge_events(
        c_edge,
        c_err,
        c_err_3d.unwrap_or(f64::INFINITY),
        edge,
        edge_c_err,
        edge_err,
        e_err_3d.unwrap_or(f64::INFINITY),
        extra_err,
        edge_min_stretch,
        local_dir,
        carrier,
        events,
    ) {
        return Some(());
    }

    // Monotone quadratic edge with a vanishing (or near-vanishing) endpoint derivative
    // (`[h0, h1, h2]` with equal positive weight `w0`):
    // Algebraically `C(t) - C_lin(u(t)) = 2 t (1 - t) (h1 - h_end) / w0`, so
    // `||C(t) - C_lin(u(t))||_∞ <= 0.5 * ||h1 - h_end||_∞ / w0`.
    // - When `exact_hom_eq(h1, h_end)` holds, `C(t) ≡ C_lin(u(t))` identically (`delta_c = 0`),
    //   so solving `[h0, h2]` with `extra_err = 0` certifies existence and uniqueness for `C(t)`
    //   and pulls every bracket back rigorously via directed `sqrt`.
    // - Otherwise `delta_c > 0` is computed outward directly from homogeneous differences divided
    //   by `w0` (never from rounded `h / w0`), and `solve_edge_curve_curve_with_err(..., delta_c)`
    //   acts strictly as an enclosing surrogate (exclusion only, never a uniqueness proof for the
    //   original quadratic); if the surrogate does not exclude all boxes, we fall through to the
    //   general 2×2 Krawczyk solver on the original quadratic `c_edge`.
    if extra_err == 0.0 && c_err == [0.0; 4] {
        if let Some((tail_zero, exact_end, delta_c)) = quadratic_end_surrogate_delta(c_edge) {
            if let [h0, _, h2] = *c_edge {
                let c_lin = [h0, h2];
                let mut lin_events: Vec<SweepEvent> = Vec::new();
                if solve_edge_curve_curve_with_err(
                    None,
                    &c_lin,
                    None,
                    [0.0; 4],
                    edge,
                    edge_c_err,
                    edge_err,
                    edge_min_stretch,
                    local_dir,
                    piece_size,
                    add_up(pad, delta_c),
                    delta_c,
                    carrier,
                    &mut lin_events,
                    coincident,
                )
                .is_some()
                {
                    for ev in lin_events {
                        let u_lo = ev.lo.clamp(0.0, 1.0);
                        let u_hi = ev.hi.clamp(0.0, 1.0);
                        let (t_lo, t_hi) = if tail_zero {
                            // u = 1 - (1 - t)^2  =>  t = 1 - sqrt(1 - u)
                            let s_hi = round_up(sub_up(1.0, u_lo).max(0.0).sqrt());
                            let s_lo = round_dn(sub_dn(1.0, u_hi).max(0.0).sqrt());
                            (
                                sub_dn(1.0, s_hi).clamp(0.0, 1.0),
                                sub_up(1.0, s_lo).clamp(0.0, 1.0),
                            )
                        } else {
                            // u = t^2  =>  t = sqrt(u)
                            (
                                round_dn(u_lo.sqrt()).clamp(0.0, 1.0),
                                round_up(u_hi.sqrt()).clamp(0.0, 1.0),
                            )
                        };
                        events.push(SweepEvent {
                            lo: t_lo,
                            hi: t_hi.max(t_lo),
                            carrier: ev.carrier,
                            exact: ev.exact && exact_end,
                        });
                    }
                    return Some(());
                }
                if exact_end {
                    return None;
                }
            }
        }
    }

    // General certified 2×2 Krawczyk curve-curve solver over `(tau, l) ∈ [0, 1]^2`.
    // Recenter both curves by an exact common anchor when weights are uniform and
    // differences are exact (eliminating large-translation cancellation such as `T = 2^40`).
    let (e_work, c_work): (Vec<H>, Vec<H>) = {
        let mut shifted = None;
        if edge_err[3] == 0.0 && c_err[3] == 0.0 {
            if let Some(&h0) = edge.first() {
                let w0 = h0[3];
                if w0.is_finite()
                    && w0 > 0.0
                    && edge.iter().all(|h| h[3] == w0)
                    && c_edge.iter().all(|h| h[3] == w0)
                {
                    let shift_one = |c: &[H]| -> Option<Vec<H>> {
                        c.iter()
                            .map(|&h| {
                                Some([
                                    exact_sub(h[0], h0[0])?,
                                    exact_sub(h[1], h0[1])?,
                                    exact_sub(h[2], h0[2])?,
                                    w0,
                                ])
                            })
                            .collect()
                    };
                    if let (Some(se), Some(sc)) = (shift_one(edge), shift_one(c_edge)) {
                        shifted = Some((se, sc));
                    }
                }
            }
        }
        shifted.unwrap_or_else(|| (edge.to_vec(), c_edge.to_vec()))
    };
    let edge = &e_work;
    let c_edge = &c_work;
    let res = (1e-10 * piece_size).max(1e-13);
    let mut local_roots: Vec<LocalRootRecord> = Vec::new();
    let mut stack = vec![CCBox {
        e: edge.clone(),
        e_err: edge_err,
        e_c_err: edge_c_err.map(<[[f64; 4]]>::to_vec),
        c: c_edge.clone(),
        c_err,
        c_c_err: c_c_err.map(<[[f64; 4]]>::to_vec),
        tau0: 0.0,
        tau1: 1.0,
        l0: 0.0,
        l1: 1.0,
        depth: 0,
    }];
    let mut budget = 4096usize;
    while let Some(bx) = stack.pop() {
        let he = curve_hull(&bx.e);
        let hc = curve_hull(&bx.c);
        let bx_ee = curve_hom_cartesian_err(&bx.e, bx.e_err);
        let bx_ce = curve_hom_cartesian_err(&bx.c, bx.c_err);
        let bx_pad_box = match (bx_ee, bx_ce) {
            (Some(ee), Some(ce)) => Some(add_up(add_up(pad, add_up(ee, ce)), extra_err)),
            _ => None,
        };
        let bx_pad_slab = match (bx_ee, bx_ce) {
            (Some(ee), Some(ce)) => {
                Some(add_up(pad, mul_up(2.0, add_up(add_up(ee, ce), extra_err))))
            }
            _ => None,
        };
        if use_3d {
            if bx_pad_box.is_some_and(|p| p.is_finite() && boxes_apart(&he.bounds, &hc.bounds, p)) {
                continue;
            }
        } else if let Some((t1, t2)) = fixed_basis {
            if let Some(ps) = bx_pad_slab.filter(|p| p.is_finite()) {
                if slab_apart(&he.points, &hc.points, t1, ps)
                    || slab_apart(&he.points, &hc.points, t2, ps)
                {
                    continue;
                }
            }
        }

        let box_basis = if use_3d {
            let (_, ed) = curve_at(&bx.e, 0.5);
            let (_, cd) = curve_at(&bx.c, 0.5);
            let n = cross(ed, cd);
            let n_len = norm(n);
            if n_len > f64::MIN_POSITIVE {
                let n_unit = scale(n, 1.0 / n_len);
                if bx_pad_slab.is_some_and(|ps| {
                    ps.is_finite() && slab_apart(&he.points, &hc.points, n_unit, ps)
                }) {
                    continue;
                }
                ortho_basis(n_unit)
            } else {
                None
            }
        } else {
            fixed_basis
        };

        if let Some((t1, t2)) = box_basis {
            match krawczyk_curve_curve(
                &bx.e,
                bx.e_c_err.as_deref(),
                bx.e_err,
                &bx.c,
                bx.c_c_err.as_deref(),
                bx.c_err,
                t1,
                t2,
                extra_err,
            ) {
                Krawczyk2::Excluded => continue,
                Krawczyk2::Unique([lu, ll], rad) => {
                    let ru = bx.tau0 + lu * (bx.tau1 - bx.tau0);
                    let rl = bx.l0 + ll * (bx.l1 - bx.l0);
                    let rad_u = round_up(rad * (bx.tau1 - bx.tau0) + 4.0 * f64::EPSILON);
                    let rad_l = round_up(rad * (bx.l1 - bx.l0) + 4.0 * f64::EPSILON);
                    push_certified_local_root(
                        &mut local_roots,
                        SweepEvent::around(rl, rad_l, carrier, false),
                        [
                            (round_dn(ru - rad_u), round_up(ru + rad_u)),
                            (round_dn(rl - rad_l), round_up(rl + rad_l)),
                            (0.0, 0.0),
                        ],
                        [(bx.tau0, bx.tau1), (bx.l0, bx.l1), (0.0, 0.0)],
                    );
                    continue;
                }
                Krawczyk2::BoundaryCandidate([lu, ll]) => {
                    let ru = bx.tau0 + lu * (bx.tau1 - bx.tau0);
                    let rl = bx.l0 + ll * (bx.l1 - bx.l0);
                    if (-0.25..=1.25).contains(&ru) && (-0.25..=1.25).contains(&rl) {
                        let hw_u = (0.25 * (bx.tau1 - bx.tau0)).clamp(1e-9, 0.05);
                        let hw_l = (0.25 * (bx.l1 - bx.l0)).clamp(1e-9, 0.05);
                        let (se, se_err, se_cerr) = restrict_curve_with_err(
                            edge,
                            edge_c_err,
                            edge_err,
                            ru - hw_u,
                            ru + hw_u,
                        );
                        let (sc, sc_err, sc_cerr) =
                            restrict_curve_with_err(c_edge, c_c_err, c_err, rl - hw_l, rl + hw_l);
                        if let Krawczyk2::Unique([su, sl], rad_s) = krawczyk_curve_curve(
                            &se,
                            se_cerr.as_deref(),
                            se_err,
                            &sc,
                            sc_cerr.as_deref(),
                            sc_err,
                            t1,
                            t2,
                            extra_err,
                        ) {
                            let cu = (ru - hw_u) + su * (2.0 * hw_u);
                            let cl = (rl - hw_l) + sl * (2.0 * hw_l);
                            let r_u = round_up(
                                round_up(rad_s * 2.0 * hw_u)
                                    + 4.0 * f64::EPSILON * (1.0 + cu.abs()),
                            );
                            let r_l = round_up(
                                round_up(rad_s * 2.0 * hw_l)
                                    + 4.0 * f64::EPSILON * (1.0 + cl.abs()),
                            );
                            let gu0 = bx.tau0.min(cu - r_u);
                            let gu1 = bx.tau1.max(cu + r_u);
                            let gl0 = bx.l0.min(cl - r_l);
                            let gl1 = bx.l1.max(cl + r_l);
                            let (ge, ge_err, ge_cerr) =
                                restrict_curve_with_err(edge, edge_c_err, edge_err, gu0, gu1);
                            let (gc, gc_err, gc_cerr) =
                                restrict_curve_with_err(c_edge, c_c_err, c_err, gl0, gl1);
                            if krawczyk_cc_contraction(
                                &ge,
                                ge_cerr.as_deref(),
                                ge_err,
                                &gc,
                                gc_cerr.as_deref(),
                                gc_err,
                                t1,
                                t2,
                            )
                            .is_some_and(|d| d.alpha < 1.0)
                            {
                                let disjoint_outer = round_up(cu + r_u) < 0.0
                                    || round_dn(cu - r_u) > 1.0
                                    || round_up(cl + r_l) < 0.0
                                    || round_dn(cl - r_l) > 1.0;
                                if !disjoint_outer {
                                    push_certified_local_root_with_uniqs(
                                        &mut local_roots,
                                        SweepEvent::around(cl, r_l, carrier, false),
                                        [
                                            (round_dn(cu - r_u), round_up(cu + r_u)),
                                            (round_dn(cl - r_l), round_up(cl + r_l)),
                                            (0.0, 0.0),
                                        ],
                                        &[
                                            [(gu0, gu1), (gl0, gl1), (0.0, 0.0)],
                                            [
                                                (ru - hw_u, ru + hw_u),
                                                (rl - hw_l, rl + hw_l),
                                                (0.0, 0.0),
                                            ],
                                        ],
                                    );
                                }
                                continue;
                            }
                        }
                    }
                }
                Krawczyk2::Unknown => {}
            }
        }

        let small = he.size <= res && hc.size <= res;
        if small || bx.depth >= 40 || budget == 0 {
            return None;
        }
        budget -= 1;
        if he.size >= hc.size {
            let ((l, l_err, l_cerr), (r, r_err, r_cerr)) =
                split_curve_with_err(&bx.e, bx.e_c_err.as_deref(), bx.e_err);
            let tm = 0.5 * (bx.tau0 + bx.tau1);
            stack.push(CCBox {
                e: r,
                e_err: r_err,
                e_c_err: r_cerr,
                c: bx.c.clone(),
                c_err: bx.c_err,
                c_c_err: bx.c_c_err.clone(),
                tau0: tm,
                tau1: bx.tau1,
                l0: bx.l0,
                l1: bx.l1,
                depth: bx.depth + 1,
            });
            stack.push(CCBox {
                e: l,
                e_err: l_err,
                e_c_err: l_cerr,
                c: bx.c,
                c_err: bx.c_err,
                c_c_err: bx.c_c_err,
                tau0: bx.tau0,
                tau1: tm,
                l0: bx.l0,
                l1: bx.l1,
                depth: bx.depth + 1,
            });
        } else {
            let ((l, l_err, l_cerr), (r, r_err, r_cerr)) =
                split_curve_with_err(&bx.c, bx.c_c_err.as_deref(), bx.c_err);
            let lm = 0.5 * (bx.l0 + bx.l1);
            stack.push(CCBox {
                e: bx.e.clone(),
                e_err: bx.e_err,
                e_c_err: bx.e_c_err.clone(),
                c: r,
                c_err: r_err,
                c_c_err: r_cerr,
                tau0: bx.tau0,
                tau1: bx.tau1,
                l0: lm,
                l1: bx.l1,
                depth: bx.depth + 1,
            });
            stack.push(CCBox {
                e: bx.e,
                e_err: bx.e_err,
                e_c_err: bx.e_c_err,
                c: l,
                c_err: l_err,
                c_c_err: l_cerr,
                tau0: bx.tau0,
                tau1: bx.tau1,
                l0: bx.l0,
                l1: lm,
                depth: bx.depth + 1,
            });
        }
    }
    events.extend(local_roots.into_iter().map(|rec| rec.ev));
    Some(())
}

fn hom_abs_diff_up(a: f64, b: f64) -> f64 {
    if a >= b {
        sub_up(a, b)
    } else {
        sub_up(b, a)
    }
}

fn hom_linf_up(a: H, b: H) -> f64 {
    hom_abs_diff_up(a[0], b[0])
        .max(hom_abs_diff_up(a[1], b[1]))
        .max(hom_abs_diff_up(a[2], b[2]))
}

/// Checks whether a uniform-weight quadratic Bézier `[h0, h1, h2]` has a
/// vanishing (exact projective equality -> `delta_c = 0.0`) or near-vanishing
/// endpoint derivative, returning `(tail_zero, exact_end, delta_c)` where
/// `delta_c >= 0.5 * ||h1 - h_end||_∞ / w0` is computed outward directly from
/// homogeneous differences without dehomogenization rounding.
fn quadratic_end_surrogate_delta(c_edge: &[H]) -> Option<(bool, bool, f64)> {
    let [h0, h1, h2] = *c_edge else {
        return None;
    };
    if !h0.iter().chain(&h1).chain(&h2).all(|v| v.is_finite()) {
        return None;
    }
    let w0 = h0[3];
    if !(w0 > 0.0 && h1[3] == w0 && h2[3] == w0) || exact_hom_eq(h0, h2) {
        return None;
    }
    let span_02_hom = hom_linf_up(h2, h0);
    if !(span_02_hom > 0.0 && span_02_hom.is_finite()) {
        return None;
    }
    let tail_exact = exact_hom_eq(h1, h2);
    let head_exact = !tail_exact && exact_hom_eq(h1, h0);
    let d_tail_hom = if tail_exact { 0.0 } else { hom_linf_up(h1, h2) };
    let d_head_hom = if head_exact { 0.0 } else { hom_linf_up(h1, h0) };
    let tail_zero = tail_exact || (d_tail_hom.is_finite() && d_tail_hom <= 1e-12 * span_02_hom);
    let head_zero =
        !tail_zero && (head_exact || (d_head_hom.is_finite() && d_head_hom <= 1e-12 * span_02_hom));
    if !(tail_zero || head_zero) {
        return None;
    }
    let exact_end = if tail_zero { tail_exact } else { head_exact };
    let delta_c = if exact_end {
        0.0
    } else {
        let d_hom = if tail_zero { d_tail_hom } else { d_head_hom };
        div_up(mul_up(0.5, d_hom), w0)
    };
    (delta_c.is_finite() && (exact_end || delta_c > 0.0)).then_some((tail_zero, exact_end, delta_c))
}

struct CertifiedRoot2 {
    u: f64,
    v: f64,
    rad_u: f64,
    rad_v: f64,
    uniq_u: (f64, f64),
    uniq_v: (f64, f64),
}

/// Certified 2×2 Krawczyk solver for `(f1(u, v) = 0, f2(u, v) = 0)` on `[0, 1]^2`,
/// used for collapsed boundary edges `E(u) == P_0` projected along `(t1, t2)`.
fn solve_2d_zeros(f1: &Bern, clear1: f64, f2: &Bern, clear2: f64) -> Option<Vec<CertifiedRoot2>> {
    let eta1 = clear1.max(64.0 * f64::EPSILON * f1.max_abs());
    let eta2 = clear2.max(64.0 * f64::EPSILON * f2.max_abs());
    let mut stack = vec![(
        f1.clone(),
        f2.clone(),
        0.0_f64,
        1.0_f64,
        0.0_f64,
        1.0_f64,
        0usize,
    )];
    let mut budget = 2048usize;
    let mut out = Vec::new();
    while let Some((g, b, u_lo, u_hi, v_lo, v_hi, depth)) = stack.pop() {
        let err_g = round_up(eta1 + 64.0 * f64::EPSILON * g.max_abs());
        let err_b = round_up(eta2 + 64.0 * f64::EPSILON * b.max_abs());
        if g.one_sign(err_g) || b.one_sign(err_b) {
            continue;
        }
        let jac = jacobian_2d(&g, &b, err_g, err_b);
        if jac.unique {
            let (am, cm, dm, em) = (
                jac.gs.at(0.5, 0.5),
                jac.gt.at(0.5, 0.5),
                jac.bs.at(0.5, 0.5),
                jac.bt.at(0.5, 0.5),
            );
            let det_m = am * em - cm * dm;
            if det_m.is_finite() && det_m.abs() > 1e-300 {
                let (c00, c01, c10, c11) = (em / det_m, -cm / det_m, -dm / det_m, am / det_m);
                let m00 = sub_ivl(
                    (1.0, 1.0),
                    add_ivl(scale_ivl(c00, jac.r_gs), scale_ivl(c01, jac.r_bs)),
                );
                let m01 = {
                    let s = add_ivl(scale_ivl(c00, jac.r_gt), scale_ivl(c01, jac.r_bt));
                    (-s.1, -s.0)
                };
                let m10 = {
                    let s = add_ivl(scale_ivl(c10, jac.r_gs), scale_ivl(c11, jac.r_bs));
                    (-s.1, -s.0)
                };
                let m11 = sub_ivl(
                    (1.0, 1.0),
                    add_ivl(scale_ivl(c10, jac.r_gt), scale_ivl(c11, jac.r_bt)),
                );
                let gm = g.at(0.5, 0.5);
                let bm = b.at(0.5, 0.5);
                let gm_i = (round_dn(gm - err_g), round_up(gm + err_g));
                let bm_i = (round_dn(bm - err_b), round_up(bm + err_b));
                let ku = add_ivl(
                    sub_ivl(
                        (0.5, 0.5),
                        add_ivl(scale_ivl(c00, gm_i), scale_ivl(c01, bm_i)),
                    ),
                    add_ivl(mul_ivl(m00, (-0.5, 0.5)), mul_ivl(m01, (-0.5, 0.5))),
                );
                let kv = add_ivl(
                    sub_ivl(
                        (0.5, 0.5),
                        add_ivl(scale_ivl(c10, gm_i), scale_ivl(c11, bm_i)),
                    ),
                    add_ivl(mul_ivl(m10, (-0.5, 0.5)), mul_ivl(m11, (-0.5, 0.5))),
                );
                if ku.1 < 0.0 || ku.0 > 1.0 || kv.1 < 0.0 || kv.0 > 1.0 {
                    continue;
                }
            }
            let (mut su, mut sv) = (0.5_f64, 0.5_f64);
            let mut converged = false;
            for _ in 0..24 {
                let fv = g.at(su, sv);
                let bv = b.at(su, sv);
                let (a, c, d, e) = (
                    jac.gs.at(su, sv),
                    jac.gt.at(su, sv),
                    jac.bs.at(su, sv),
                    jac.bt.at(su, sv),
                );
                let det = a * e - c * d;
                if !det.is_finite() || det.abs() <= 1e-300 {
                    break;
                }
                let dsu = -(e * fv - c * bv) / det;
                let dsv = -(-d * fv + a * bv) / det;
                su += dsu;
                sv += dsv;
                if !(su.is_finite()
                    && sv.is_finite()
                    && (-0.5..=1.5).contains(&su)
                    && (-0.5..=1.5).contains(&sv))
                {
                    break;
                }
                if dsu.abs().max(dsv.abs()) <= 1e-14 {
                    converged = true;
                    break;
                }
            }
            if converged && (-0.25..=1.25).contains(&su) && (-0.25..=1.25).contains(&sv) {
                let root_u = u_lo + su * (u_hi - u_lo);
                let root_v = v_lo + sv * (v_hi - v_lo);
                if (0.0..=1.0).contains(&su) && (0.0..=1.0).contains(&sv) {
                    if let Some((rad, true)) =
                        krawczyk_2d_contract(&g, &b, &jac, su, sv, err_g, err_b)
                    {
                        out.push(CertifiedRoot2 {
                            u: root_u,
                            v: root_v,
                            rad_u: round_up(rad * (u_hi - u_lo)),
                            rad_v: round_up(rad * (v_hi - v_lo)),
                            uniq_u: (u_lo, u_hi),
                            uniq_v: (v_lo, v_hi),
                        });
                        continue;
                    }
                }
                if (-0.25..=1.25).contains(&root_u) && (-0.25..=1.25).contains(&root_v) {
                    let hw_u = (0.25 * (u_hi - u_lo)).clamp(1e-9, 0.05);
                    let hw_v = (0.25 * (v_hi - v_lo)).clamp(1e-9, 0.05);
                    let (tu0, tu1) = (root_u - hw_u, root_u + hw_u);
                    let (tv0, tv1) = (root_v - hw_v, root_v + hw_v);
                    let gt_box = f1.restrict(tu0, tu1, tv0, tv1);
                    let bt_box = f2.restrict(tu0, tu1, tv0, tv1);
                    let amp_gt = restrict_amp(f1.du, f1.dv, tu0, tu1, tv0, tv1);
                    let amp_bt = restrict_amp(f2.du, f2.dv, tu0, tu1, tv0, tv1);
                    let err_gt = round_up(eta1 * amp_gt + 64.0 * f64::EPSILON * gt_box.max_abs());
                    let err_bt = round_up(eta2 * amp_bt + 64.0 * f64::EPSILON * bt_box.max_abs());
                    let jac_t = jacobian_2d(&gt_box, &bt_box, err_gt, err_bt);
                    if jac_t.unique {
                        if let Some((rad_t, true)) =
                            krawczyk_2d_contract(&gt_box, &bt_box, &jac_t, 0.5, 0.5, err_gt, err_bt)
                        {
                            let r_u = round_up(
                                round_up(rad_t * 2.0 * hw_u)
                                    + 4.0 * f64::EPSILON * (1.0 + root_u.abs()),
                            );
                            let r_v = round_up(
                                round_up(rad_t * 2.0 * hw_v)
                                    + 4.0 * f64::EPSILON * (1.0 + root_v.abs()),
                            );
                            let (gu0, gu1) = (u_lo.min(root_u - r_u), u_hi.max(root_u + r_u));
                            let (gv0, gv1) = (v_lo.min(root_v - r_v), v_hi.max(root_v + r_v));
                            let gg_box = f1.restrict(gu0, gu1, gv0, gv1);
                            let bg_box = f2.restrict(gu0, gu1, gv0, gv1);
                            let amp_gg = restrict_amp(f1.du, f1.dv, gu0, gu1, gv0, gv1);
                            let amp_bg = restrict_amp(f2.du, f2.dv, gu0, gu1, gv0, gv1);
                            let err_gg =
                                round_up(eta1 * amp_gg + 64.0 * f64::EPSILON * gg_box.max_abs());
                            let err_bg =
                                round_up(eta2 * amp_bg + 64.0 * f64::EPSILON * bg_box.max_abs());
                            if jacobian_2d(&gg_box, &bg_box, err_gg, err_bg).unique {
                                let disjoint_outer = round_up(root_u + r_u) < 0.0
                                    || round_dn(root_u - r_u) > 1.0
                                    || round_up(root_v + r_v) < 0.0
                                    || round_dn(root_v - r_v) > 1.0;
                                if !disjoint_outer {
                                    out.push(CertifiedRoot2 {
                                        u: root_u.clamp(0.0, 1.0),
                                        v: root_v.clamp(0.0, 1.0),
                                        rad_u: r_u,
                                        rad_v: r_v,
                                        uniq_u: (gu0, gu1),
                                        uniq_v: (gv0, gv1),
                                    });
                                }
                                continue;
                            }
                        }
                    }
                }
            }
        }
        let (du_box, dv_box) = (u_hi - u_lo, v_hi - v_lo);
        if depth >= 36 || du_box.max(dv_box) <= 1e-12 || budget == 0 {
            return None;
        }
        budget -= 1;
        let split_dir = usize::from(dv_box > du_box);
        let (gl, gr) = g.split(split_dir, 0.5);
        let (bl, br) = b.split(split_dir, 0.5);
        if split_dir == 0 {
            let um = 0.5 * (u_lo + u_hi);
            stack.push((gr, br, um, u_hi, v_lo, v_hi, depth + 1));
            stack.push((gl, bl, u_lo, um, v_lo, v_hi, depth + 1));
        } else {
            let vm = 0.5 * (v_lo + v_hi);
            stack.push((gr, br, u_lo, u_hi, vm, v_hi, depth + 1));
            stack.push((gl, bl, u_lo, u_hi, v_lo, vm, depth + 1));
        }
    }
    Some(out)
}

/// Outward Krawczyk contraction for the 3×3 projected-sweep system
/// `F(u, v, w) = (t1·(E(u) - P(v, w)), t2·(E(u) - P(v, w)), s_g * g(v, w)) = 0`
/// over `[0, 1]³`, carrying full interval edge & surface derivative enclosures
/// (including `curve_err` and `sub_piece.hom_err`) plus explicitly certified
/// field derivative errors `(err_gu, err_gv, err_gw)`.
#[allow(clippy::too_many_arguments)]
fn krawczyk_proj_contraction(
    sub_curve: &[H],
    curve_c_err: Option<&[[f64; 4]]>,
    curve_err: [f64; 4],
    sub_piece: &Piece,
    sub_g: &Bern,
    err_gu: f64,
    err_gv: f64,
    err_gw: f64,
    t1: V3,
    t2: V3,
    s_g: f64,
) -> Option<Krawczyk3Data> {
    let (_, edm) = curve_at(sub_curve, 0.5);
    let pm = sub_piece.evaluate(0.5, 0.5);
    let gv = sub_g.derivative(0);
    let gw = sub_g.derivative(1);
    let c0 = [dot(t1, edm), dot(t2, edm), 0.0];
    let c1 = [-dot(t1, pm.ds), -dot(t2, pm.ds), s_g * gv.at(0.5, 0.5)];
    let c2 = [-dot(t1, pm.dt), -dot(t2, pm.dt), s_g * gw.at(0.5, 0.5)];
    let c_inv = invert_3x3_cols(c0, c1, c2)?;

    let e_bnd = curve_deriv_bounds_with_err(sub_curve, curve_c_err, curve_err)?;
    let (pv_bnd, pw_bnd) = sub_piece.deriv_bounds();
    if !pv_bnd
        .iter()
        .chain(&pw_bnd)
        .all(|&(lo, hi)| lo.is_finite() && hi.is_finite())
    {
        return None;
    }
    let r_gu = if err_gu == 0.0 {
        (0.0, 0.0)
    } else {
        scale_ivl(s_g, (-err_gu, err_gu))
    };
    let r_gv = bern_range_outward(&gv, err_gv);
    let r_gw = bern_range_outward(&gw, err_gw);
    let j_cols: [[(f64, f64); 3]; 3] = [
        [dot_ivl(t1, e_bnd), dot_ivl(t2, e_bnd), r_gu],
        [
            neg_ivl(dot_ivl(t1, pv_bnd)),
            neg_ivl(dot_ivl(t2, pv_bnd)),
            scale_ivl(s_g, r_gv),
        ],
        [
            neg_ivl(dot_ivl(t1, pw_bnd)),
            neg_ivl(dot_ivl(t2, pw_bnd)),
            scale_ivl(s_g, r_gw),
        ],
    ];
    let mut m_mat = [[(0.0, 0.0); 3]; 3];
    let mut alpha = 0.0_f64;
    for (i, (c_row, m_row)) in c_inv.iter().zip(&mut m_mat).enumerate() {
        let mut row_sum = 0.0_f64;
        for (j, (j_col, m_slot)) in j_cols.iter().zip(m_row.iter_mut()).enumerate() {
            let sum = c_row
                .iter()
                .zip(j_col)
                .fold((0.0, 0.0), |acc, (&cik, &jk)| {
                    add_ivl(acc, scale_ivl(cik, jk))
                });
            let entry = if i == j {
                sub_ivl((1.0, 1.0), sum)
            } else {
                (-sum.1, -sum.0)
            };
            *m_slot = entry;
            row_sum = round_up(row_sum + max_abs_ivl(entry));
        }
        alpha = alpha.max(row_sum);
    }
    alpha.is_finite().then_some(Krawczyk3Data {
        c_inv,
        m_mat,
        alpha,
    })
}

#[allow(clippy::too_many_arguments)]
fn krawczyk_edge_sweep(
    sub_curve: &[H],
    curve_c_err: Option<&[[f64; 4]]>,
    curve_err: [f64; 4],
    sub_piece: &Piece,
    sub_g: &Bern,
    err_g_val: f64,
    err_gu: f64,
    err_gv: f64,
    err_gw: f64,
    t1: V3,
    t2: V3,
    s_g: f64,
) -> Krawczyk3 {
    let Some(Krawczyk3Data {
        c_inv,
        m_mat,
        alpha,
    }) = krawczyk_proj_contraction(
        sub_curve,
        curve_c_err,
        curve_err,
        sub_piece,
        sub_g,
        err_gu,
        err_gv,
        err_gw,
        t1,
        t2,
        s_g,
    )
    else {
        return Krawczyk3::Unknown;
    };
    if !(alpha < 0.9) {
        return Krawczyk3::Unknown;
    }

    let g_max = sub_g.max_abs();
    let g_err =
        round_up(s_g * round_up(err_g_val + 64.0 * f64::EPSILON * g_max.max(f64::MIN_POSITIVE)));
    if !g_err.is_finite() {
        return Krawczyk3::Unknown;
    }
    let eval_f_ivl = |u: f64, v: f64, w: f64| -> Option<[(f64, f64); 3]> {
        let e_ivl = curve_eval_ivl(sub_curve, curve_c_err, curve_err, u)?;
        let p_ivl = sub_piece.eval_ivl(v, w)?;
        let diff_ivl = [
            sub_ivl(e_ivl[0], p_ivl[0]),
            sub_ivl(e_ivl[1], p_ivl[1]),
            sub_ivl(e_ivl[2], p_ivl[2]),
        ];
        let f0 = dot_ivl(t1, diff_ivl);
        let f1 = dot_ivl(t2, diff_ivl);
        let f2 = s_g * sub_g.at(v, w);
        let f2_ivl = (sub_dn(f2, g_err), add_up(f2, g_err));
        (f0.0.is_finite()
            && f0.1.is_finite()
            && f1.0.is_finite()
            && f1.1.is_finite()
            && f2_ivl.0.is_finite()
            && f2_ivl.1.is_finite())
        .then_some([f0, f1, f2_ivl])
    };

    // Krawczyk exclusion on [0, 1]³ about (0.5, 0.5, 0.5).
    let Some(fm_ivl) = eval_f_ivl(0.5, 0.5, 0.5) else {
        return Krawczyk3::Unknown;
    };
    for (c_row, m_row) in c_inv.iter().zip(&m_mat) {
        let cf = c_row
            .iter()
            .zip(&fm_ivl)
            .fold((0.0, 0.0), |acc, (&cik, &fk)| {
                add_ivl(acc, scale_ivl(cik, fk))
            });
        let mx = m_row.iter().fold((0.0, 0.0), |acc, &mik| {
            add_ivl(acc, mul_ivl(mik, (-0.5, 0.5)))
        });
        let ki = add_ivl(sub_ivl((0.5, 0.5), cf), mx);
        if ki.1 < 0.0 || ki.0 > 1.0 {
            return Krawczyk3::Excluded;
        }
    }

    // Damped Newton on F(u, v, w) = 0 inside [0, 1]³.
    let gv = sub_g.derivative(0);
    let gw = sub_g.derivative(1);
    let mut x = [0.5_f64, 0.5, 0.5];
    let mut converged = false;
    for _ in 0..24 {
        let (ec, ed) = curve_at(sub_curve, x[0]);
        let pe = sub_piece.evaluate(x[1], x[2]);
        let diff = sub(ec, pe.point);
        let mut sys = System::new(3, 3);
        let rows: [[f64; 4]; 3] = [
            [dot(t1, ed), -dot(t1, pe.ds), -dot(t1, pe.dt), 0.0],
            [dot(t2, ed), -dot(t2, pe.ds), -dot(t2, pe.dt), 0.0],
            [0.0, s_g * gv.at(x[1], x[2]), s_g * gw.at(x[1], x[2]), 0.0],
        ];
        let rhs: [f64; 3] = [-dot(t1, diff), -dot(t2, diff), -s_g * sub_g.at(x[1], x[2])];
        for ((j_dst, r_dst), (j_src, r_src)) in sys
            .j
            .iter_mut()
            .zip(&mut sys.r)
            .zip(rows.into_iter().zip(rhs))
        {
            *j_dst = j_src;
            *r_dst = r_src;
        }
        let Some(step) = solve_damped(&sys) else {
            break;
        };
        x = [x[0] + step[0], x[1] + step[1], x[2] + step[2]];
        if !x.iter().all(|v| v.is_finite() && (-0.5..=1.5).contains(v)) {
            break;
        }
        if step[0].abs().max(step[1].abs()).max(step[2].abs()) <= 1e-14 {
            converged = true;
            break;
        }
    }
    if !converged || !x.iter().all(|v| (-0.25..=1.25).contains(v)) {
        return Krawczyk3::Unknown;
    }
    if !x.iter().all(|v| (0.0..=1.0).contains(v)) {
        return Krawczyk3::BoundaryCandidate(x);
    }
    let Some(f0_ivl) = eval_f_ivl(x[0], x[1], x[2]) else {
        return Krawczyk3::Unknown;
    };
    let mut r0 = 0.0_f64;
    for c_row in &c_inv {
        let cf = c_row
            .iter()
            .zip(&f0_ivl)
            .fold((0.0, 0.0), |acc, (&cik, &fk)| {
                add_ivl(acc, scale_ivl(cik, fk))
            });
        r0 = r0.max(max_abs_ivl(cf));
    }
    let rad = round_up((4.0 * r0).max(f64::EPSILON));
    let contracts = round_up(r0 + round_up(alpha * rad)) < rad;
    let inside = x
        .iter()
        .all(|&v| round_dn(v - rad) >= 0.0 && round_up(v + rad) <= 1.0);
    if contracts && inside {
        Krawczyk3::Unique(x, rad)
    } else if contracts {
        Krawczyk3::BoundaryCandidate(x)
    } else {
        Krawczyk3::Unknown
    }
}

/// Pure-3D FTC cone-separation proof for a corner box where boundary curve `edge`
/// (`u_end ∈ {0, 1}`) touches a piece boundary/collapsed pole (`x_end ∈ {0, 1}` along
/// `sweep.dir`): certifies a unit direction `w` with `sig_u * w · E'(u) >= c_e > 0`
/// and `sig_x * w · ∂P/∂x(s, t) >= c_p > 0` across `bx`, proving by exact FTC that
/// EVERY solution `E(u) == P(s, t)` in `bx` satisfies `|x - x_end| <= g_0 / c_p`,
/// where `g_0 = max_y |w · (E(u_end) - P(x_end, y))|` is bounded directly on the
/// un-restricted boundary control points. Returns `Some((is_hi_end, r_l, is_exact))`.
#[allow(clippy::too_many_arguments)]
fn cone_separated_corner_event(
    piece: &Piece,
    edge: &[H],
    edge_c_err: Option<&[[f64; 4]]>,
    edge_hom_err: [f64; 4],
    edge_exact_from_patch: bool,
    sweep: &Sweep,
    bx_curve: &[H],
    bx_curve_c_err: Option<&[[f64; 4]]>,
    bx_curve_err: [f64; 4],
    bx_pbox: [f64; 4],
    u_is_hi: bool,
    x_is_hi: bool,
    depth: usize,
    c_w_cond: f64,
    c_scale: f64,
) -> Option<(bool, f64, bool)> {
    let (cell_x0, cell_x1) = if sweep.dir == 0 {
        sweep.cell_s
    } else {
        sweep.cell_t
    };
    let touches_sweep_end = if x_is_hi {
        cell_x1 == 1.0 && sweep.x1 == 1.0
    } else {
        cell_x0 == 0.0 && sweep.x0 == 0.0
    };
    if !touches_sweep_end {
        return None;
    }
    let span_piece = mul_dn(sub_dn(sweep.x1, sweep.x0), sub_dn(cell_x1, cell_x0));
    if !(span_piece > 0.0 && span_piece.is_finite()) {
        return None;
    }
    let s0 = bx_pbox[0].clamp(0.0, 1.0);
    let s1 = bx_pbox[1].clamp(0.0, 1.0);
    let t0 = bx_pbox[2].clamp(0.0, 1.0);
    let t1 = bx_pbox[3].clamp(0.0, 1.0);
    if !(s1 > s0 && t1 > t0) {
        return None;
    }
    let (ds_bnd, dt_bnd) = piece.deriv_bounds_on(s0, s1, t0, t1)?;
    let dx_bnd = if sweep.dir == 0 { ds_bnd } else { dt_bnd };
    let e_bnd = curve_deriv_bounds_with_err(bx_curve, bx_curve_c_err, bx_curve_err)?;
    let sig_u = if u_is_hi { -1.0_f64 } else { 1.0_f64 };
    let sig_x = if x_is_hi { 1.0_f64 } else { -1.0_f64 };
    let u_loc = if u_is_hi { 1.0 } else { 0.0 };
    let de0 = scale(curve_at(bx_curve, u_loc).1, sig_u);
    let (dp_lo, dp_hi) = if sweep.dir == 0 {
        let x_val = if x_is_hi { 1.0 } else { 0.0 };
        (
            scale(piece.evaluate(x_val, t0).ds, sig_x),
            scale(piece.evaluate(x_val, t1).ds, sig_x),
        )
    } else {
        let x_val = if x_is_hi { 1.0 } else { 0.0 };
        (
            scale(piece.evaluate(s0, x_val).dt, sig_x),
            scale(piece.evaluate(s1, x_val).dt, sig_x),
        )
    };
    let normalize = |v: V3| -> Option<V3> {
        let l = norm(v);
        (l > f64::MIN_POSITIVE && l.is_finite()).then(|| scale(v, 1.0 / l))
    };
    let mut dirs: Vec<V3> = Vec::with_capacity(8);
    if let Some(u_de) = normalize(de0) {
        dirs.push(u_de);
    }
    if let Some(u_sum) = normalize([
        dp_lo[0] + dp_hi[0],
        dp_lo[1] + dp_hi[1],
        dp_lo[2] + dp_hi[2],
    ]) {
        dirs.push(u_sum);
    }
    if let Some(n_c) = normalize(cross(dp_lo, dp_hi)) {
        for (base_ray, other_ray) in [(dp_lo, dp_hi), (dp_hi, dp_lo)] {
            if let Some(mut w0) = normalize(cross(n_c, base_ray)) {
                if dot(w0, de0) < 0.0 {
                    w0 = scale(w0, -1.0);
                }
                dirs.push(w0);
                if let Some(ub) = normalize(base_ray) {
                    if let Some(wt) = normalize([
                        w0[0] + 0.15 * ub[0],
                        w0[1] + 0.15 * ub[1],
                        w0[2] + 0.15 * ub[2],
                    ]) {
                        dirs.push(wt);
                    }
                }
                if let Some(uo) = normalize(other_ray) {
                    if let Some(wt) = normalize([
                        w0[0] + 0.15 * uo[0],
                        w0[1] + 0.15 * uo[1],
                        w0[2] + 0.15 * uo[2],
                    ]) {
                        dirs.push(wt);
                    }
                }
            }
        }
    }

    let deg_e = edge.len().saturating_sub(1);
    let c_deriv_pad = mul_up(
        mul_up(
            256.0 * (((depth + 2) * (deg_e + 1) * (deg_e + 1)) as f64) * f64::EPSILON,
            mul_up(c_w_cond, c_w_cond),
        ),
        c_scale,
    );
    if !c_deriv_pad.is_finite() {
        return None;
    }
    let e_pt = curve_eval_ivl(
        edge,
        edge_c_err,
        edge_hom_err,
        if u_is_hi { 1.0 } else { 0.0 },
    )?;
    let e_piece_idx = match (sweep.dir, x_is_hi) {
        (0, false) => 0,
        (0, true) => 1,
        (_, false) => 2,
        (_, true) => 3,
    };
    let p_edge = piece.edge(e_piece_idx);
    let p_edge_cerr = piece.edge_c_err(e_piece_idx);
    let p_edge_err = piece.edge_hom_err(e_piece_idx);
    let mut p_pts: Vec<[(f64, f64); 3]> = Vec::with_capacity(p_edge.len());
    for (k, &hp) in p_edge.iter().enumerate() {
        let pe = p_edge_cerr
            .as_ref()
            .and_then(|v| v.get(k).copied())
            .unwrap_or(p_edge_err);
        p_pts.push(hom_proj_ivl(hp, pe)?);
    }

    for w in dirs {
        let w_l1 = add_up(add_up(w[0].abs(), w[1].abs()), w[2].abs());
        let c_e_raw = dot_ivl(scale(w, sig_u), e_bnd).0;
        let c_e = sub_dn(c_e_raw, mul_up(w_l1, c_deriv_pad));
        let c_p = dot_ivl(scale(w, sig_x), dx_bnd).0;
        if !(c_e > 0.0 && c_p > 0.0 && c_e.is_finite() && c_p.is_finite()) {
            continue;
        }
        let mut g0 = 0.0_f64;
        let mut exact_zero = piece.is_exact_from_patch() && edge_exact_from_patch;
        for pt in &p_pts {
            let diff: [(f64, f64); 3] = [
                sub_ivl(e_pt[0], pt[0]),
                sub_ivl(e_pt[1], pt[1]),
                sub_ivl(e_pt[2], pt[2]),
            ];
            if diff.iter().any(|&(lo, hi)| lo != 0.0 || hi != 0.0) {
                exact_zero = false;
            }
            let d_w = dot_ivl(w, diff);
            g0 = g0.max(max_abs_ivl(d_w));
        }
        if !g0.is_finite() {
            continue;
        }
        let r_x = if exact_zero { 0.0 } else { div_up(g0, c_p) };
        let r_l = if exact_zero {
            0.0
        } else {
            div_up(r_x, span_piece)
        };
        if r_l.is_finite() && r_l <= 1e-11 {
            return Some((x_is_hi, r_l, exact_zero));
        }
    }
    None
}

enum VertexCorner {
    Excluded,
    AtEnd {
        is_hi: bool,
        r_l: f64,
        is_exact: bool,
    },
}

/// Pure-3D FTC vertex cone-separation proof at a shared boundary corner
/// `(u_end, s_end, t_end) ∈ {0, 1}³` (independent of any implicit field; handles
/// tangent corners where the 3×3 Jacobian `[E', -P_s, -P_t]` is singular).
///
/// Finds a unit direction `w ∈ ℝ³` strictly separating the inward edge ray
/// `sig_u · E'` from both inward piece rays `sig_s · ∂P/∂s` and `sig_t · ∂P/∂t`:
///   `w · (sig_u · E') >= c_e > 0`,
///   `w · (-sig_s · ∂P/∂s) >= c_s > 0`,
///   `w · (-sig_t · ∂P/∂t) >= c_t > 0`
/// over the entire box `bx`. By exact FTC along `(u_end, s_end, t_end) -> (u, s, t)`:
///   `w · (E(u) - P(s, t)) >= w · (E(u_end) - P(s_end, t_end))`
///     `+ (c_e / Δτ) |u - u_end| + c_s |s - s_end| + c_t |t - t_end|`.
/// Thus:
/// - if `w · (E(u_end) - P(s_end, t_end)) > 0`, `bx` contains zero intersections;
/// - if `E(u_end) == P(s_end, t_end)` bit-exact, `(u_end, s_end, t_end)` is the unique
///   possible intersection in `bx` (either exact endpoint event `r_l = 0` or excluded
///   if strictly outside `[sweep.x0, sweep.x1]`);
/// - otherwise every solution satisfies `|x - x_end| <= (-diff_w.0) / c_x`.
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn cone_separated_vertex_event(
    piece: &Piece,
    edge: &[H],
    edge_c_err: Option<&[[f64; 4]]>,
    edge_hom_err: [f64; 4],
    edge_exact_from_patch: bool,
    sweep: &Sweep,
    bx_curve: &[H],
    bx_curve_c_err: Option<&[[f64; 4]]>,
    bx_curve_err: [f64; 4],
    bx_pbox: [f64; 4],
    u_is_hi: bool,
    s_is_hi: bool,
    t_is_hi: bool,
    depth: usize,
    c_w_cond: f64,
    c_scale: f64,
) -> Option<VertexCorner> {
    let s0 = bx_pbox[0].clamp(0.0, 1.0);
    let s1 = bx_pbox[1].clamp(0.0, 1.0);
    let t0 = bx_pbox[2].clamp(0.0, 1.0);
    let t1 = bx_pbox[3].clamp(0.0, 1.0);
    if !(s1 > s0 && t1 > t0) {
        return None;
    }
    if (!s_is_hi && s0 != 0.0)
        || (s_is_hi && s1 != 1.0)
        || (!t_is_hi && t0 != 0.0)
        || (t_is_hi && t1 != 1.0)
    {
        return None;
    }
    let (ds_bnd, dt_bnd) = piece.deriv_bounds_on(s0, s1, t0, t1)?;
    let e_bnd = curve_deriv_bounds_with_err(bx_curve, bx_curve_c_err, bx_curve_err)?;
    let sig_u = if u_is_hi { -1.0_f64 } else { 1.0_f64 };
    let sig_s = if s_is_hi { -1.0_f64 } else { 1.0_f64 };
    let sig_t = if t_is_hi { -1.0_f64 } else { 1.0_f64 };
    let u_loc = if u_is_hi { 1.0 } else { 0.0 };
    let s_end = if s_is_hi { 1.0 } else { 0.0 };
    let t_end = if t_is_hi { 1.0 } else { 0.0 };
    let e_in = scale(curve_at(bx_curve, u_loc).1, sig_u);
    let ev_p = piece.evaluate(s_end, t_end);
    let ps_in = scale(ev_p.ds, sig_s);
    let pt_in = scale(ev_p.dt, sig_t);

    let normalize = |v: V3| -> Option<V3> {
        let l = norm(v);
        (l > f64::MIN_POSITIVE && l.is_finite()).then(|| scale(v, 1.0 / l))
    };
    let mut dirs: Vec<V3> = Vec::with_capacity(12);
    if let (Some(ue), Some(us), Some(ut)) = (normalize(e_in), normalize(ps_in), normalize(pt_in)) {
        // Exact closed-form projection of `ue` onto the 2-ray convex cone `{a*us + b*ut : a,b >= 0}`.
        let ds = dot(ue, us);
        let dt = dot(ue, ut);
        let g = dot(us, ut);
        let mut best_q = [0.0_f64; 3];
        let mut best_d2 = dot(ue, ue);
        let mut try_cone = |a: f64, b: f64| {
            if !(a >= 0.0 && b >= 0.0 && a.is_finite() && b.is_finite()) {
                return;
            }
            let q = [
                a * us[0] + b * ut[0],
                a * us[1] + b * ut[1],
                a * us[2] + b * ut[2],
            ];
            let r = sub(ue, q);
            let d2 = dot(r, r);
            if d2 < best_d2 {
                best_d2 = d2;
                best_q = q;
            }
        };
        if ds > 0.0 {
            try_cone(ds, 0.0);
        }
        if dt > 0.0 {
            try_cone(0.0, dt);
        }
        let det_g = 1.0 - g * g;
        if det_g > 1e-12 {
            try_cone((ds - g * dt) / det_g, (dt - g * ds) / det_g);
        }
        let bis = normalize([us[0] + ut[0], us[1] + ut[1], us[2] + ut[2]]);
        if let Some(w0) = normalize(sub(ue, best_q)) {
            dirs.push(w0);
            if let Some(ub) = bis {
                for alpha in [0.05_f64, 0.15, 0.3, 0.5] {
                    if let Some(wt) = normalize([
                        w0[0] - alpha * ub[0],
                        w0[1] - alpha * ub[1],
                        w0[2] - alpha * ub[2],
                    ]) {
                        dirs.push(wt);
                    }
                }
            }
        }
        dirs.push(ue);
        if let Some(ub) = bis {
            dirs.push(scale(ub, -1.0));
        }
        if let Some(np) = normalize(cross(us, ut)) {
            dirs.push(np);
            dirs.push(scale(np, -1.0));
        }
    } else if let Some(ue) = normalize(e_in) {
        dirs.push(ue);
    }

    let deg_e = edge.len().saturating_sub(1);
    let c_deriv_pad = mul_up(
        mul_up(
            256.0 * (((depth + 2) * (deg_e + 1) * (deg_e + 1)) as f64) * f64::EPSILON,
            mul_up(c_w_cond, c_w_cond),
        ),
        c_scale,
    );
    if !c_deriv_pad.is_finite() {
        return None;
    }
    let e_pt = curve_eval_ivl(
        edge,
        edge_c_err,
        edge_hom_err,
        if u_is_hi { 1.0 } else { 0.0 },
    )?;
    let p_pt = piece.eval_ivl(s_end, t_end)?;
    let diff: [(f64, f64); 3] = [
        sub_ivl(e_pt[0], p_pt[0]),
        sub_ivl(e_pt[1], p_pt[1]),
        sub_ivl(e_pt[2], p_pt[2]),
    ];
    let exact_zero = piece.is_exact_from_patch()
        && edge_exact_from_patch
        && diff.iter().all(|&(lo, hi)| lo == 0.0 && hi == 0.0);

    let (cell_x0, cell_x1) = if sweep.dir == 0 {
        sweep.cell_s
    } else {
        sweep.cell_t
    };
    let x_is_hi = if sweep.dir == 0 { s_is_hi } else { t_is_hi };
    let touches_sweep_end = if x_is_hi {
        cell_x1 == 1.0 && sweep.x1 == 1.0
    } else {
        cell_x0 == 0.0 && sweep.x0 == 0.0
    };
    let outside_sweep_end = if x_is_hi {
        cell_x1 < 1.0 || sweep.x1 < 1.0
    } else {
        cell_x0 > 0.0 || sweep.x0 > 0.0
    };
    let span_piece = mul_dn(sub_dn(sweep.x1, sweep.x0), sub_dn(cell_x1, cell_x0));

    for w in dirs {
        let w_l1 = add_up(add_up(w[0].abs(), w[1].abs()), w[2].abs());
        let c_e = sub_dn(dot_ivl(scale(w, sig_u), e_bnd).0, mul_up(w_l1, c_deriv_pad));
        let c_s = dot_ivl(scale(w, -sig_s), ds_bnd).0;
        let c_t = dot_ivl(scale(w, -sig_t), dt_bnd).0;
        if !(c_e > 0.0
            && c_s > 0.0
            && c_t > 0.0
            && c_e.is_finite()
            && c_s.is_finite()
            && c_t.is_finite())
        {
            continue;
        }
        let diff_w = dot_ivl(w, diff);
        if !(diff_w.0.is_finite() && diff_w.1.is_finite()) {
            continue;
        }
        if diff_w.0 > 0.0 {
            return Some(VertexCorner::Excluded);
        }
        if exact_zero || diff_w.0 == 0.0 {
            if outside_sweep_end {
                return Some(VertexCorner::Excluded);
            }
            if touches_sweep_end {
                return Some(VertexCorner::AtEnd {
                    is_hi: x_is_hi,
                    r_l: 0.0,
                    is_exact: true,
                });
            }
            continue;
        }
        if touches_sweep_end && span_piece > 0.0 && span_piece.is_finite() {
            let c_x = if sweep.dir == 0 { c_s } else { c_t };
            let r_x = div_up(-diff_w.0, c_x);
            let r_l = div_up(r_x, span_piece);
            if r_l.is_finite() && r_l <= 1e-11 {
                return Some(VertexCorner::AtEnd {
                    is_hi: x_is_hi,
                    r_l,
                    is_exact: false,
                });
            }
        }
    }
    None
}

/// Certified 2×2 interval linear solver `J x = rhs` via midpoint preconditioning
/// `A ≈ mid(J)^{-1}` and Hansen–Neumaier Neumann-series bound `q = ||I - A J||_∞ < 1`.
/// Returns `Some(x_ivl)` ONLY when every matrix `M ∈ J` is strictly nonsingular and
/// `x_ivl` encloses `{M^{-1} b : M ∈ J, b ∈ rhs}`.
fn solve_2x2_ivl(j: [[(f64, f64); 2]; 2], rhs: [(f64, f64); 2]) -> Option<[(f64, f64); 2]> {
    let m00 = 0.5 * (j[0][0].0 + j[0][0].1);
    let m01 = 0.5 * (j[0][1].0 + j[0][1].1);
    let m10 = 0.5 * (j[1][0].0 + j[1][0].1);
    let m11 = 0.5 * (j[1][1].0 + j[1][1].1);
    let det = m00 * m11 - m01 * m10;
    if !(det.abs() > 1e-30 && det.is_finite()) {
        return None;
    }
    let a00 = m11 / det;
    let a01 = -m01 / det;
    let a10 = -m10 / det;
    let a11 = m00 / det;
    if ![a00, a01, a10, a11].iter().all(|x| x.is_finite()) {
        return None;
    }
    let r00 = sub_ivl(
        (1.0, 1.0),
        add_ivl(scale_ivl(a00, j[0][0]), scale_ivl(a01, j[1][0])),
    );
    let r01 = sub_ivl(
        (0.0, 0.0),
        add_ivl(scale_ivl(a00, j[0][1]), scale_ivl(a01, j[1][1])),
    );
    let r10 = sub_ivl(
        (0.0, 0.0),
        add_ivl(scale_ivl(a10, j[0][0]), scale_ivl(a11, j[1][0])),
    );
    let r11 = sub_ivl(
        (1.0, 1.0),
        add_ivl(scale_ivl(a10, j[0][1]), scale_ivl(a11, j[1][1])),
    );
    let q =
        add_up(max_abs_ivl(r00), max_abs_ivl(r01)).max(add_up(max_abs_ivl(r10), max_abs_ivl(r11)));
    if !(q < 0.99 && q.is_finite()) {
        return None;
    }
    let y0 = add_ivl(scale_ivl(a00, rhs[0]), scale_ivl(a01, rhs[1]));
    let y1 = add_ivl(scale_ivl(a10, rhs[0]), scale_ivl(a11, rhs[1]));
    let y_inf = max_abs_ivl(y0).max(max_abs_ivl(y1));
    let rad = div_up(mul_up(q, y_inf), sub_dn(1.0, q));
    if !rad.is_finite() {
        return None;
    }
    let out = [
        (sub_dn(y0.0, rad), add_up(y0.1, rad)),
        (sub_dn(y1.0, rad), add_up(y1.1, rad)),
    ];
    (out[0].0.is_finite() && out[0].1.is_finite() && out[1].0.is_finite() && out[1].1.is_finite())
        .then_some(out)
}

/// Pure-3D 2nd-order normal-curvature separation proof at an exact tangent boundary
/// vertex `(u_end, s_end, t_end) ∈ {0, 1}³` where `E(u_end) == P(s_end, t_end)` bit-exact
/// and `E` enters the interior of `cone(sig_s P_s, sig_t P_t)` (the exact geometric
/// complement of 1st-order `cone_separated_vertex_event`; zero implicit-field dependency).
///
/// On a convex rectangle `bx_eval ⊇ bx` in `[0, 1]²`:
/// 1. Proves the tangent-plane projection `Π(P(s, t))` has a strictly invertible 2×2
///    Jacobian `J_Π(bx_eval)` (via `solve_2x2_ivl`), hence is globally injective on `bx_eval`.
/// 2. Encloses the implicit pull-back derivatives `(s'(u), t'(u)) = J_Π^{-1} Π(E'(u))`
///    and verifies the exact IFT continuation barrier: `(s(u), t(u))` enters and remains
///    strictly inside `bx_eval` for all `u ∈ [tau0, tau1]`. By global injectivity of
///    `Π ∘ P`, every solution `(u, s, t) ∈ bx` of `E(u) == P(s, t)` MUST satisfy
///    `(s, t) == (s(u), t(u))` and hence `f(u) := n0 · (E(u) - P(s(u), t(u))) == 0`.
/// 3. Differentiates twice to bound `(s'', t'') = J_Π^{-1} Π(E'' - Q)` and
///    `f''(u) = n0 · (E'' - Q - P_s s'' - P_t t'')` on `bx_eval`; whenever `f''` is
///    strictly one-sign, exact 2nd-order Taylor's theorem bounds every solution to
///    `|u - u_end| <= du_max` (with `du_max == 0` when `sig_u f'(u_end)` agrees in sign
///    with `f''`), giving an exact or tight certified endpoint event.
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn curvature_separated_vertex_event(
    piece: &Piece,
    edge: &[H],
    edge_exact_from_patch: bool,
    sweep: &Sweep,
    tau0: f64,
    tau1: f64,
    bx_pbox: [f64; 4],
    u_is_hi: bool,
    s_is_hi: bool,
    t_is_hi: bool,
) -> Option<VertexCorner> {
    if !piece.is_exact_from_patch() || !edge_exact_from_patch {
        return None;
    }
    if !(tau0 >= 0.0 && tau1 <= 1.0 && tau1 > tau0) {
        return None;
    }
    if (!u_is_hi && tau0 != 0.0) || (u_is_hi && tau1 != 1.0) {
        return None;
    }
    let s0 = bx_pbox[0].clamp(0.0, 1.0);
    let s1 = bx_pbox[1].clamp(0.0, 1.0);
    let t0 = bx_pbox[2].clamp(0.0, 1.0);
    let t1 = bx_pbox[3].clamp(0.0, 1.0);
    if !(s1 > s0 && t1 > t0) {
        return None;
    }
    if (!s_is_hi && s0 != 0.0)
        || (s_is_hi && s1 != 1.0)
        || (!t_is_hi && t0 != 0.0)
        || (t_is_hi && t1 != 1.0)
    {
        return None;
    }
    // Constant positive homogeneous weights on both `edge` and `piece` so 1st and 2nd
    // derivatives are exact polynomial Bernstein nets with zero `1 / Δτ²` amplification.
    let w_e = edge.first()?[3];
    let w_p = piece.c.first()?[3];
    if !(w_e > 0.0
        && w_p > 0.0
        && edge.len() >= 2
        && piece.du >= 1
        && piece.dv >= 1
        && edge
            .iter()
            .all(|h| h[3] == w_e && h.iter().all(|x| x.is_finite()))
        && piece
            .c
            .iter()
            .all(|h| h[3] == w_p && h.iter().all(|x| x.is_finite())))
    {
        return None;
    }
    let proj_const = |h: H, w: f64| -> [(f64, f64); 3] {
        if w == 1.0 {
            [(h[0], h[0]), (h[1], h[1]), (h[2], h[2])]
        } else {
            [
                (div_dn(h[0], w), div_up(h[0], w)),
                (div_dn(h[1], w), div_up(h[1], w)),
                (div_dn(h[2], w), div_up(h[2], w)),
            ]
        }
    };
    let he = if u_is_hi {
        *edge.last()?
    } else {
        *edge.first()?
    };
    let nv = piece.dv + 1;
    let ci = if s_is_hi { piece.du } else { 0 };
    let cj = if t_is_hi { piece.dv } else { 0 };
    let hp = *piece.c.get(ci * nv + cj)?;
    let e_end_pt = proj_const(he, w_e);
    let p_end_pt = proj_const(hp, w_p);
    // Require exact corner match `E(u_end) == P(s_end, t_end)` so the IFT curve starts
    // bit-exact at `(s_end, t_end)`.
    for (&ek, &pk) in e_end_pt.iter().zip(&p_end_pt) {
        let d = sub_ivl(ek, pk);
        if d.0 != 0.0 || d.1 != 0.0 {
            return None;
        }
    }

    // Exact corner 1st derivatives (zero de Casteljau restriction roundoff).
    let n_e = edge.len() - 1;
    let (he0, he1) = if u_is_hi {
        (*edge.get(n_e - 1)?, *edge.get(n_e)?)
    } else {
        (*edge.first()?, *edge.get(1)?)
    };
    let e1_lo_pt = proj_const(he0, w_e);
    let e1_hi_pt = proj_const(he1, w_e);
    let mut e1_corner = [(0.0_f64, 0.0_f64); 3];
    for ((slot, &hi), &lo) in e1_corner.iter_mut().zip(&e1_hi_pt).zip(&e1_lo_pt) {
        *slot = scale_ivl(n_e as f64, sub_ivl(hi, lo));
    }
    let (ps0_h, ps1_h) = if s_is_hi {
        (
            *piece.c.get((piece.du - 1) * nv + cj)?,
            *piece.c.get(piece.du * nv + cj)?,
        )
    } else {
        (*piece.c.get(cj)?, *piece.c.get(nv + cj)?)
    };
    let (pt0_h, pt1_h) = if t_is_hi {
        (
            *piece.c.get(ci * nv + (piece.dv - 1))?,
            *piece.c.get(ci * nv + piece.dv)?,
        )
    } else {
        (*piece.c.get(ci * nv)?, *piece.c.get(ci * nv + 1)?)
    };
    let ps0_pt = proj_const(ps0_h, w_p);
    let ps1_pt = proj_const(ps1_h, w_p);
    let pt0_pt = proj_const(pt0_h, w_p);
    let pt1_pt = proj_const(pt1_h, w_p);
    let mut ps_corner = [(0.0_f64, 0.0_f64); 3];
    let mut pt_corner = [(0.0_f64, 0.0_f64); 3];
    for ((slot, &hi), &lo) in ps_corner.iter_mut().zip(&ps1_pt).zip(&ps0_pt) {
        *slot = scale_ivl(piece.du as f64, sub_ivl(hi, lo));
    }
    for ((slot, &hi), &lo) in pt_corner.iter_mut().zip(&pt1_pt).zip(&pt0_pt) {
        *slot = scale_ivl(piece.dv as f64, sub_ivl(hi, lo));
    }

    let ps_mid = [
        0.5 * (ps_corner[0].0 + ps_corner[0].1),
        0.5 * (ps_corner[1].0 + ps_corner[1].1),
        0.5 * (ps_corner[2].0 + ps_corner[2].1),
    ];
    let pt_mid = [
        0.5 * (pt_corner[0].0 + pt_corner[0].1),
        0.5 * (pt_corner[1].0 + pt_corner[1].1),
        0.5 * (pt_corner[2].0 + pt_corner[2].1),
    ];
    let n_raw = cross(ps_mid, pt_mid);
    let n_len = norm(n_raw);
    if !(n_len > 1e-14 && n_len.is_finite()) {
        return None;
    }
    let n0 = scale(n_raw, 1.0 / n_len);
    let (t1_dir, t2_dir) = ortho_basis(n0)?;

    // Fast corner solve `(s'_0, t'_0)` before any Bernstein restriction.
    let j_corner = [
        [dot_ivl(t1_dir, ps_corner), dot_ivl(t1_dir, pt_corner)],
        [dot_ivl(t2_dir, ps_corner), dot_ivl(t2_dir, pt_corner)],
    ];
    let rhs_corner = [dot_ivl(t1_dir, e1_corner), dot_ivl(t2_dir, e1_corner)];
    let [sp0, tp0] = solve_2x2_ivl(j_corner, rhs_corner)?;

    let sig_u = if u_is_hi { -1.0_f64 } else { 1.0_f64 };
    let sig_s = if s_is_hi { -1.0_f64 } else { 1.0_f64 };
    let sig_t = if t_is_hi { -1.0_f64 } else { 1.0_f64 };
    let s_dir = sig_u * sig_s;
    let t_dir = sig_u * sig_t;
    if !(scale_ivl(s_dir, sp0).0 > 0.0 && scale_ivl(t_dir, tp0).0 > 0.0) {
        return None;
    }

    // Choose convex evaluation rectangle `bx_eval ⊇ bx` inside `[0, 1]²` large enough to
    // trap the IFT curve `(s(u), t(u))` across the entire interval `[tau0, tau1]`.
    let du_up = sub_up(tau1, tau0);
    let s_need = mul_up(2.0, mul_up(max_abs_ivl(sp0).max(1.0), du_up)).max(sub_up(s1, s0));
    let t_need = mul_up(2.0, mul_up(max_abs_ivl(tp0).max(1.0), du_up)).max(sub_up(t1, t0));
    let (se0, se1) = if s_is_hi {
        (sub_dn(1.0, s_need).max(0.0), 1.0)
    } else {
        (0.0, s_need.min(1.0))
    };
    let (te0, te1) = if t_is_hi {
        (sub_dn(1.0, t_need).max(0.0), 1.0)
    } else {
        (0.0, t_need.min(1.0))
    };
    if !(se0 <= s0 && se1 >= s1 && te0 <= t0 && te1 >= t1 && se1 > se0 && te1 > te0) {
        return None;
    }

    // Certified outward 1st-derivative bounds on `bx_eval` and `[tau0, tau1]`.
    let (ds_bnd, dt_bnd) = piece.deriv_bounds_on(se0, se1, te0, te1)?;
    let e_pts: Vec<[(f64, f64); 3]> = edge.iter().map(|&h| proj_const(h, w_e)).collect();
    let mut e1_bnd = [(0.0_f64, 0.0_f64); 3];
    let mut e2_bnd = [(0.0_f64, 0.0_f64); 3];
    let mut work = Vec::with_capacity(n_e + 1);
    for (k, (e1_slot, e2_slot)) in e1_bnd.iter_mut().zip(&mut e2_bnd).enumerate() {
        let mut c1 = Vec::with_capacity(n_e);
        let mut init_err1 = 0.0_f64;
        let mut init_max1 = 0.0_f64;
        for w in e_pts.windows(2) {
            let [a, b] = w else {
                continue;
            };
            let (ak, bk) = (*a.get(k)?, *b.get(k)?);
            let iv = scale_ivl(n_e as f64, sub_ivl(bk, ak));
            let mid = 0.5 * (iv.0 + iv.1);
            init_err1 = init_err1.max(sub_up(mid, iv.0).max(sub_up(iv.1, mid)));
            init_max1 = init_max1.max(mid.abs());
            c1.push(mid);
        }
        restrict1_into(&mut c1, tau0, tau1, &mut work);
        let err1 = add_up(
            init_err1,
            mul_up(32.0 * (n_e as f64) * f64::EPSILON, init_max1),
        );
        let (mut lo1, mut hi1) = (f64::INFINITY, f64::NEG_INFINITY);
        for &v in &c1 {
            lo1 = lo1.min(v);
            hi1 = hi1.max(v);
        }
        *e1_slot = (sub_dn(lo1, err1), add_up(hi1, err1));

        if n_e >= 2 {
            let fac2 = (n_e * (n_e - 1)) as f64;
            let mut c2 = Vec::with_capacity(n_e - 1);
            let mut init_err2 = 0.0_f64;
            let mut init_max2 = 0.0_f64;
            for w in e_pts.windows(3) {
                let [a, b, c] = w else {
                    continue;
                };
                let (ak, bk, ck) = (*a.get(k)?, *b.get(k)?, *c.get(k)?);
                let d = sub_ivl(sub_ivl(ck, bk), sub_ivl(bk, ak));
                let iv = scale_ivl(fac2, d);
                let mid = 0.5 * (iv.0 + iv.1);
                init_err2 = init_err2.max(sub_up(mid, iv.0).max(sub_up(iv.1, mid)));
                init_max2 = init_max2.max(mid.abs());
                c2.push(mid);
            }
            restrict1_into(&mut c2, tau0, tau1, &mut work);
            let err2 = add_up(
                init_err2,
                mul_up(32.0 * (n_e as f64) * f64::EPSILON, init_max2),
            );
            let (mut lo2, mut hi2) = (f64::INFINITY, f64::NEG_INFINITY);
            for &v in &c2 {
                lo2 = lo2.min(v);
                hi2 = hi2.max(v);
            }
            *e2_slot = (sub_dn(lo2, err2), add_up(hi2, err2));
        }
    }

    // 1. Global injectivity of `Π ∘ P` on `bx_eval` + enclosure of `(s'(u), t'(u))`.
    let j_eval = [
        [dot_ivl(t1_dir, ds_bnd), dot_ivl(t1_dir, dt_bnd)],
        [dot_ivl(t2_dir, ds_bnd), dot_ivl(t2_dir, dt_bnd)],
    ];
    let rhs1 = [dot_ivl(t1_dir, e1_bnd), dot_ivl(t2_dir, e1_bnd)];
    let [sp_bnd, tp_bnd] = solve_2x2_ivl(j_eval, rhs1)?;

    // 2. Certified IFT continuation barrier: `(s(u), t(u))` stays strictly inside `bx_eval`
    // for every `u ∈ (tau0, tau1]`.
    let ds_in = scale_ivl(s_dir, sp_bnd);
    let dt_in = scale_ivl(t_dir, tp_bnd);
    if !(ds_in.0 > 0.0
        && mul_up(ds_in.1, du_up) < sub_dn(se1, se0)
        && dt_in.0 > 0.0
        && mul_up(dt_in.1, du_up) < sub_dn(te1, te0))
    {
        return None;
    }

    // 3. Certified 2nd-derivative bounds `P_ss, P_st, P_tt` on `bx_eval`.
    let p_pts: Vec<[(f64, f64); 3]> = piece.c.iter().map(|&h| proj_const(h, w_p)).collect();
    let mut pss_bnd = [(0.0_f64, 0.0_f64); 3];
    let mut pst_bnd = [(0.0_f64, 0.0_f64); 3];
    let mut ptt_bnd = [(0.0_f64, 0.0_f64); 3];
    let bound_net2 =
        |du: usize, dv: usize, c: Vec<f64>, init_err: f64, init_max: f64| -> (f64, f64) {
            let b = Bern { du, dv, c }.restrict(se0, se1, te0, te1);
            let err = add_up(
                init_err,
                mul_up(32.0 * ((du + dv + 1) as f64) * f64::EPSILON, init_max),
            );
            bern_range_outward(&b, err)
        };
    for (k, ((pss_slot, pst_slot), ptt_slot)) in pss_bnd
        .iter_mut()
        .zip(&mut pst_bnd)
        .zip(&mut ptt_bnd)
        .enumerate()
    {
        if piece.du >= 2 {
            let du2 = piece.du - 2;
            let fac = (piece.du * (piece.du - 1)) as f64;
            let mut c = Vec::with_capacity((du2 + 1) * nv);
            let mut init_err = 0.0_f64;
            let mut init_max = 0.0_f64;
            for i in 0..=du2 {
                for j in 0..nv {
                    let a = *p_pts.get(i * nv + j)?.get(k)?;
                    let b = *p_pts.get((i + 1) * nv + j)?.get(k)?;
                    let d = *p_pts.get((i + 2) * nv + j)?.get(k)?;
                    let iv = scale_ivl(fac, sub_ivl(sub_ivl(d, b), sub_ivl(b, a)));
                    let mid = 0.5 * (iv.0 + iv.1);
                    init_err = init_err.max(sub_up(mid, iv.0).max(sub_up(iv.1, mid)));
                    init_max = init_max.max(mid.abs());
                    c.push(mid);
                }
            }
            *pss_slot = bound_net2(du2, piece.dv, c, init_err, init_max);
        }
        {
            let du1 = piece.du - 1;
            let dv1 = piece.dv - 1;
            let fac = (piece.du * piece.dv) as f64;
            let mut c = Vec::with_capacity((du1 + 1) * (dv1 + 1));
            let mut init_err = 0.0_f64;
            let mut init_max = 0.0_f64;
            for i in 0..=du1 {
                for j in 0..=dv1 {
                    let p00 = *p_pts.get(i * nv + j)?.get(k)?;
                    let p10 = *p_pts.get((i + 1) * nv + j)?.get(k)?;
                    let p01 = *p_pts.get(i * nv + j + 1)?.get(k)?;
                    let p11 = *p_pts.get((i + 1) * nv + j + 1)?.get(k)?;
                    let iv = scale_ivl(fac, sub_ivl(sub_ivl(p11, p10), sub_ivl(p01, p00)));
                    let mid = 0.5 * (iv.0 + iv.1);
                    init_err = init_err.max(sub_up(mid, iv.0).max(sub_up(iv.1, mid)));
                    init_max = init_max.max(mid.abs());
                    c.push(mid);
                }
            }
            *pst_slot = bound_net2(du1, dv1, c, init_err, init_max);
        }
        if piece.dv >= 2 {
            let dv2 = piece.dv - 2;
            let fac = (piece.dv * (piece.dv - 1)) as f64;
            let mut c = Vec::with_capacity((piece.du + 1) * (dv2 + 1));
            let mut init_err = 0.0_f64;
            let mut init_max = 0.0_f64;
            for i in 0..=piece.du {
                for j in 0..=dv2 {
                    let a = *p_pts.get(i * nv + j)?.get(k)?;
                    let b = *p_pts.get(i * nv + j + 1)?.get(k)?;
                    let d = *p_pts.get(i * nv + j + 2)?.get(k)?;
                    let iv = scale_ivl(fac, sub_ivl(sub_ivl(d, b), sub_ivl(b, a)));
                    let mid = 0.5 * (iv.0 + iv.1);
                    init_err = init_err.max(sub_up(mid, iv.0).max(sub_up(iv.1, mid)));
                    init_max = init_max.max(mid.abs());
                    c.push(mid);
                }
            }
            *ptt_slot = bound_net2(piece.du, dv2, c, init_err, init_max);
        }
    }

    // 4. Enclose `(s'', t'') = J_Π^{-1} Π(E'' - Q)` and `f''(u) = n0 · (E'' - Q - P_s s'' - P_t t'')`.
    let sp2 = mul_ivl(sp_bnd, sp_bnd);
    let stp = scale_ivl(2.0, mul_ivl(sp_bnd, tp_bnd));
    let tp2 = mul_ivl(tp_bnd, tp_bnd);
    let mut diff2 = [(0.0_f64, 0.0_f64); 3];
    for (((slot, &e2k), (&pssk, &pstk)), &pttk) in diff2
        .iter_mut()
        .zip(&e2_bnd)
        .zip(pss_bnd.iter().zip(&pst_bnd))
        .zip(&ptt_bnd)
    {
        let qk = add_ivl(
            add_ivl(mul_ivl(pssk, sp2), mul_ivl(pstk, stp)),
            mul_ivl(pttk, tp2),
        );
        *slot = sub_ivl(e2k, qk);
    }
    let rhs2 = [dot_ivl(t1_dir, diff2), dot_ivl(t2_dir, diff2)];
    let [spp_bnd, tpp_bnd] = solve_2x2_ivl(j_eval, rhs2)?;
    let mut f2_vec = [(0.0_f64, 0.0_f64); 3];
    for (((slot, &d2k), &dsk), &dtk) in f2_vec.iter_mut().zip(&diff2).zip(&ds_bnd).zip(&dt_bnd) {
        let lin = add_ivl(mul_ivl(dsk, spp_bnd), mul_ivl(dtk, tpp_bnd));
        *slot = sub_ivl(d2k, lin);
    }
    let f2 = dot_ivl(n0, f2_vec);
    if !(f2.0.is_finite() && f2.1.is_finite()) {
        return None;
    }

    // Exact corner 1st derivative `g'(0) = sig_u * n0 · (E'(u_end) - P_s s'_0 - P_t t'_0)`.
    let mut f1_vec = [(0.0_f64, 0.0_f64); 3];
    for (((slot, &e1k), &psk), &ptk) in f1_vec
        .iter_mut()
        .zip(&e1_corner)
        .zip(&ps_corner)
        .zip(&pt_corner)
    {
        let lin = add_ivl(mul_ivl(psk, sp0), mul_ivl(ptk, tp0));
        *slot = sub_ivl(e1k, lin);
    }
    let f1 = scale_ivl(sig_u, dot_ivl(n0, f1_vec));
    if !(f1.0.is_finite() && f1.1.is_finite()) {
        return None;
    }

    // 5. Exact 2nd-order Taylor separation: `g(r) = r * (g'(0) + 0.5 * r * g''(ξ))`.
    let (du_max, is_exact) = if f2.0 > 0.0 {
        if f1.0 >= 0.0 {
            (0.0, true)
        } else {
            (div_up(mul_up(2.0, -f1.0), f2.0), false)
        }
    } else if f2.1 < 0.0 {
        if f1.1 <= 0.0 {
            (0.0, true)
        } else {
            (div_up(mul_up(2.0, f1.1), -f2.1), false)
        }
    } else {
        return None;
    };
    if !du_max.is_finite() {
        return None;
    }

    let (cell_x0, cell_x1) = if sweep.dir == 0 {
        sweep.cell_s
    } else {
        sweep.cell_t
    };
    let x_is_hi = if sweep.dir == 0 { s_is_hi } else { t_is_hi };
    let touches_sweep_end = if x_is_hi {
        cell_x1 == 1.0 && sweep.x1 == 1.0
    } else {
        cell_x0 == 0.0 && sweep.x0 == 0.0
    };
    let outside_sweep_end = if x_is_hi {
        cell_x1 < 1.0 || sweep.x1 < 1.0
    } else {
        cell_x0 > 0.0 || sweep.x0 > 0.0
    };
    if is_exact {
        if outside_sweep_end {
            return Some(VertexCorner::Excluded);
        }
        if touches_sweep_end {
            return Some(VertexCorner::AtEnd {
                is_hi: x_is_hi,
                r_l: 0.0,
                is_exact: true,
            });
        }
        return None;
    }
    let span_piece = mul_dn(sub_dn(sweep.x1, sweep.x0), sub_dn(cell_x1, cell_x0));
    if touches_sweep_end && span_piece > 0.0 && span_piece.is_finite() {
        let x_prime = if sweep.dir == 0 { sp_bnd } else { tp_bnd };
        let r_x = mul_up(max_abs_ivl(x_prime), du_max);
        let r_l = div_up(r_x, span_piece);
        if r_l.is_finite() && r_l <= 1e-11 {
            return Some(VertexCorner::AtEnd {
                is_hi: x_is_hi,
                r_l,
                is_exact: false,
            });
        }
    }
    None
}

/// Pure-geometry shared-edge reduction (independent of any implicit field):
/// proves `edge` coincides identically with `piece`'s boundary edge `e_a` AND
/// no point of `piece` outside `e_a` can meet `edge`:
/// 1. `curves_coincide_exact(&piece.edge(e_a), edge)` proves `E([0, 1]) == P(e_a)` exactly.
/// 2. On a collar strip `S` of width `h ∈ {1.0, 0.5, 0.25, 0.1, 0.02}` bordering `e_a`,
///    proves global injectivity of `piece` via a fixed orthonormal projected Krawczyk chart
///    (`proj_krawczyk_alpha < 0.9`) using outward `piece.deriv_bounds_on`.
/// 3. Proves the complement `piece \ S` is strictly separated from `edge` via adaptive
///    Bernstein `boxes_apart` / frame `slab_apart` (including rational restriction hull pad).
///
/// Together (1)+(2)+(3) prove: `∀ (u, s, t) ∈ [0, 1]^3, P(s, t) == E(u) ⟺ (s, t) ∈ e_a`.
fn piece_only_meets_own_edge(piece: &Piece, edge: &[H], e_a: usize) -> bool {
    if !curves_coincide_exact(&piece.edge(e_a), edge) {
        return false;
    }
    let e_hull = curve_hull(edge);
    let deg_max = edge.len().saturating_sub(1).max(piece.du).max(piece.dv);
    let mut e_w_min = f64::INFINITY;
    let mut e_w_max = 0.0_f64;
    for h in edge {
        e_w_min = e_w_min.min(h[3]);
        e_w_max = e_w_max.max(h[3]);
    }
    if !(e_w_min > 0.0 && e_w_max.is_finite()) {
        return false;
    }
    let e_w_cond = div_up(e_w_max, e_w_min);
    if !e_w_cond.is_finite() {
        return false;
    }
    for h in [1.0_f64, 0.5, 0.25, 0.1, 0.02] {
        let (s0, s1, t0, t1, comp) = match e_a {
            0 => (0.0, h, 0.0, 1.0, (h, 1.0, 0.0, 1.0)),
            1 => (1.0 - h, 1.0, 0.0, 1.0, (0.0, 1.0 - h, 0.0, 1.0)),
            2 => (0.0, 1.0, 0.0, h, (0.0, 1.0, h, 1.0)),
            _ => (0.0, 1.0, 1.0 - h, 1.0, (0.0, 1.0, 0.0, 1.0 - h)),
        };
        let em = piece.evaluate(0.5 * (s0 + s1), 0.5 * (t0 + t1));
        let Some((q1, q2, c_inv)) = proj_chart_inverse(em.ds, em.dt) else {
            continue;
        };
        let Some((ds_b, dt_b)) = piece.deriv_bounds_on(s0, s1, t0, t1) else {
            continue;
        };
        if !proj_krawczyk_alpha(q1, q2, c_inv, ds_b, dt_b).is_some_and(|a| a < 0.9) {
            continue;
        }
        if h >= 1.0 {
            return true;
        }
        let n_raw = cross(q1, q2);
        let n_len = norm(n_raw);
        let n_opt = (n_len > 0.5 && n_len.is_finite()).then(|| scale(n_raw, 1.0 / n_len));
        let mut stack = vec![(comp.0, comp.1, comp.2, comp.3, 0usize)];
        let mut budget = 64usize;
        let mut all_apart = true;
        while let Some((qs0, qs1, qt0, qt1, depth)) = stack.pop() {
            if !(qs1 > qs0 && qt1 > qt0) {
                continue;
            }
            let sub_p = piece.restrict(qs0, qs1, qt0, qt1);
            let mut p_w_min = f64::INFINITY;
            let mut p_w_max = 0.0_f64;
            for hc in &sub_p.c {
                p_w_min = p_w_min.min(hc[3]);
                p_w_max = p_w_max.max(hc[3]);
            }
            if !(p_w_min > 0.0 && p_w_max.is_finite()) {
                all_apart = false;
                break;
            }
            let w_cond = e_w_cond.max(div_up(p_w_max, p_w_min));
            let pos_sc = sub_p
                .bounds()
                .iter()
                .chain(&e_hull.bounds)
                .fold(piece.size(), |acc, &x| acc.max(x.abs()))
                .max(f64::MIN_POSITIVE);
            let hull_pad = mul_up(
                mul_up(
                    128.0 * (((depth + 2) * (deg_max + 1)) as f64) * f64::EPSILON,
                    w_cond,
                ),
                pos_sc,
            );
            if !hull_pad.is_finite() {
                all_apart = false;
                break;
            }
            let separated = boxes_apart(sub_p.bounds(), &e_hull.bounds, hull_pad)
                || slab_apart(sub_p.points(), &e_hull.points, q1, hull_pad)
                || slab_apart(sub_p.points(), &e_hull.points, q2, hull_pad)
                || n_opt
                    .is_some_and(|n_ax| slab_apart(sub_p.points(), &e_hull.points, n_ax, hull_pad));
            if separated {
                continue;
            }
            if depth >= 12 || budget == 0 {
                all_apart = false;
                break;
            }
            budget -= 1;
            if (qs1 - qs0) >= (qt1 - qt0) {
                let sm = 0.5 * (qs0 + qs1);
                stack.push((sm, qs1, qt0, qt1, depth + 1));
                stack.push((qs0, sm, qt0, qt1, depth + 1));
            } else {
                let tm = 0.5 * (qt0 + qt1);
                stack.push((qs0, qs1, tm, qt1, depth + 1));
                stack.push((qs0, qs1, qt0, tm, depth + 1));
            }
        }
        if all_apart {
            return true;
        }
    }
    false
}

/// Unified certified solver for all sweep parameters `l` in `[0, 1]` where a
/// rational Bézier boundary edge meets `piece` on `sweep`'s branch (`sweep.g = 0`).
/// Prunes every box against `sweep.g`'s outward Bernstein range as well as 3D
/// (for exact fields) or projected 2D (for `trace_local`) hulls, and certifies
/// roots via either the 3D system `E - P = 0` or the projected-sweep system
/// `(t1·(E - P), t2·(E - P), s_g * g) = 0`. Returns `None` if any box remains
/// unresolved (never guesses).
#[allow(clippy::too_many_arguments)]
fn solve_edge_sweep(
    piece: &Piece,
    sweep: &Sweep,
    edge: &[H],
    edge_c_err: Option<&[[f64; 4]]>,
    edge_hom_err: [f64; 4],
    edge_box: &[f64; 6],
    edge_min_stretch: f64,
    edge_exact_from_patch: bool,
    local_dir: Option<V3>,
    orient: bool,
    pad: f64,
    field_err: FieldError,
    raw_barrier: Option<(&Bern, f64)>,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
    coincident: &mut EdgeCoinc,
) -> Option<()> {
    let span = sweep.x1 - sweep.x0;
    if !(span > 0.0) {
        return Some(());
    }
    let use_3d = local_dir.is_none();
    let is_edge = sweep_edge_idx(&sweep.g, sweep.dir).is_some();
    let pad_span = |a: f64, b: f64| -> (f64, f64) {
        if is_edge || b - a >= 0.05 {
            (a, b)
        } else {
            let need = 0.05 - (b - a);
            let lo = (a - 0.5 * need).max(0.0);
            let hi = (lo + 0.05).min(1.0);
            let lo = (hi - 0.05).max(0.0);
            (lo, hi)
        }
    };
    let (u0, u1, v0, v1) = if sweep.dir == 0 {
        let (a, b) = pad_span(sweep.x0, sweep.x1);
        (a, b, 0.0, 1.0)
    } else {
        let (a, b) = pad_span(sweep.x0, sweep.x1);
        (0.0, 1.0, a, b)
    };
    let ps0 = sweep.cell_s.0 + u0 * (sweep.cell_s.1 - sweep.cell_s.0);
    let ps1 = sweep.cell_s.0 + u1 * (sweep.cell_s.1 - sweep.cell_s.0);
    let pt0 = sweep.cell_t.0 + v0 * (sweep.cell_t.1 - sweep.cell_t.0);
    let pt1 = sweep.cell_t.0 + v1 * (sweep.cell_t.1 - sweep.cell_t.0);
    let p0 = piece.restrict(ps0, ps1, pt0, pt1);

    // Fast geometric culling before touching `sweep.g` restriction.
    if use_3d && pad.is_finite() && boxes_apart(edge_box, p0.bounds(), pad) {
        return Some(());
    }
    let proj_dir = local_dir.or_else(|| {
        let e_mid = p0.evaluate(0.5, 0.5);
        let n = cross(e_mid.ds, e_mid.dt);
        (norm(n) > f64::MIN_POSITIVE).then_some(n)
    });
    let proj_basis = proj_dir.and_then(ortho_basis);
    if !use_3d {
        let (t1, t2) = proj_basis?;
        let eh = curve_hull(edge);
        if let (Some(ee), Some(pe)) = (
            curve_hom_cartesian_err(edge, edge_hom_err),
            p0.hom_cartesian_err(),
        ) {
            let slab_pad = add_up(pad, mul_up(2.0, add_up(ee, pe)));
            if slab_pad.is_finite()
                && (slab_apart(&eh.points, p0.points(), t1, slab_pad)
                    || slab_apart(&eh.points, p0.points(), t2, slab_pad))
            {
                return Some(());
            }
        }
    }

    let piece_size = p0.size().max(piece.size()).max(f64::MIN_POSITIVE);
    let mut local_roots: Vec<LocalRootRecord> = Vec::new();
    let push_root = |ru: f64,
                     rv: f64,
                     rw: f64,
                     rad_u: f64,
                     rad_v: f64,
                     rad_w: f64,
                     uniqs: &[[(f64, f64); 3]],
                     local: &mut Vec<LocalRootRecord>| {
        let cs = u0 + rv * (u1 - u0);
        let ct = v0 + rw * (v1 - v0);
        let (rx, ry, rad_x, rad_y) = if sweep.dir == 0 {
            (
                cs,
                ct,
                round_up(rad_v * (u1 - u0)),
                round_up(rad_w * (v1 - v0)),
            )
        } else {
            (
                ct,
                cs,
                round_up(rad_w * (v1 - v0)),
                round_up(rad_v * (u1 - u0)),
            )
        };
        let tol_x = rad_x.max(1e-12);
        if rx + tol_x >= sweep.x0
            && rx - tol_x <= sweep.x1
            && sweep.owns_branch_box(
                rx.clamp(sweep.x0, sweep.x1),
                rad_x,
                ry.clamp(0.0, 1.0),
                rad_y,
            )
        {
            let l_lo = div_dn(sub_dn(sub_dn(rx, rad_x), sweep.x0), span).clamp(0.0, 1.0);
            let l_hi = div_up(sub_up(add_up(rx, rad_x), sweep.x0), span).clamp(0.0, 1.0);
            let ev = SweepEvent {
                lo: l_lo,
                hi: l_hi.max(l_lo),
                carrier,
                exact: false,
            };
            let root_box = [
                (round_dn(ru - rad_u), round_up(ru + rad_u)),
                (round_dn(rv - rad_v), round_up(rv + rad_v)),
                (round_dn(rw - rad_w), round_up(rw + rad_w)),
            ];
            push_certified_local_root_with_uniqs(local, ev, root_box, uniqs);
        }
    };

    let g0 = sweep.g.restrict(u0, u1, v0, v1);

    // Coordinate-edge sweep (`s = 0/1` or `t = 0/1`): solve directly on the 1D
    // rational Bézier edge curve `c_edge = p0.edge(e_idx)` without keeping the
    // dead transverse surface parameter (eliminating singularities at adjacent
    // collapsed triangular poles and folded quadratic edges). Also pass the
    // unrestricted `piece.edge(e_idx)` when `sweep` lies on `piece`'s own outer edge
    // so sub-interval trimming never obscures exact full-edge coincidence.
    if let Some(e_idx) = sweep_edge_idx(&g0, sweep.dir) {
        let c_edge = p0.edge(e_idx);
        let c_edge_cerr = p0.edge_c_err(e_idx);
        let c_edge_err = p0.edge_hom_err(e_idx);
        let on_outer_edge = match e_idx {
            0 => sweep.cell_s.0 == 0.0 && u0 == 0.0,
            1 => sweep.cell_s.1 == 1.0 && u1 == 1.0,
            2 => sweep.cell_t.0 == 0.0 && v0 == 0.0,
            _ => sweep.cell_t.1 == 1.0 && v1 == 1.0,
        };
        let full_edge = (on_outer_edge && piece.is_exact_from_patch() && edge_exact_from_patch)
            .then(|| piece.edge(e_idx));
        return solve_edge_curve_curve(
            full_edge.as_deref(),
            &c_edge,
            c_edge_cerr.as_deref(),
            c_edge_err,
            edge,
            edge_c_err,
            edge_hom_err,
            edge_min_stretch,
            local_dir,
            piece_size,
            pad,
            carrier,
            events,
            coincident,
        );
    }

    // Pure-geometry shared-edge reduction: when `edge` coincides identically with
    // one of `piece`'s own boundary edges `e_a` (BOTH proved lossless from the
    // authoritative input patches) AND `piece` is proved not to fold back onto
    // `e_a`, every hit `P(s, t) == E(u)` lies strictly on `e_a`.
    if use_3d && piece.is_exact_from_patch() && edge_exact_from_patch {
        for e_a in 0..4 {
            if !piece_only_meets_own_edge(piece, edge, e_a) {
                continue;
            }
            let edge_on_sweep_axis = (e_a < 2) == (sweep.dir == 0);
            if edge_on_sweep_axis {
                let (c0, c1) = if sweep.dir == 0 {
                    sweep.cell_s
                } else {
                    sweep.cell_t
                };
                if e_a % 2 == 0 {
                    if c0 == 0.0 && sweep.x0 == 0.0 {
                        events.push(SweepEvent::around(0.0, 0.0, carrier, true));
                    }
                } else if c1 == 1.0 && sweep.x1 == 1.0 {
                    events.push(SweepEvent::around(1.0, 0.0, carrier, true));
                }
                return Some(());
            }
            let (yc0, yc1) = if sweep.dir == 0 {
                sweep.cell_t
            } else {
                sweep.cell_s
            };
            if (e_a % 2 == 0 && yc0 > 0.0) || (e_a % 2 == 1 && yc1 < 1.0) {
                return Some(());
            }
        }
    }

    // Exact collapsed boundary edge `E(u) == P_0` (e.g. a triangular corner / pole):
    // `E'(u) == 0` makes every 3×3 edge system singular; solve the regular 2×2 projected
    // point-in-piece system `(t1·(P - P_0), t2·(P - P_0)) = 0` directly.
    if edge_exact_from_patch && edge_hom_err == [0.0; 4] && curve_is_exact_point(edge) {
        if let Some((t1, t2)) = proj_basis {
            let p_pt = curve_at(edge, 0.5).0;
            let (b1, sc1) = compose_plane(&p0, p_pt, t1);
            let (b2, sc2) = compose_plane(&p0, p_pt, t2);
            let plane_err = |n: V3| -> f64 {
                if p0.is_exact_from_patch() {
                    return 0.0;
                }
                let eh = p0.hom_err;
                let dot_o = add_up(
                    add_up(
                        mul_up(n[0].abs(), p_pt[0].abs()),
                        mul_up(n[1].abs(), p_pt[1].abs()),
                    ),
                    mul_up(n[2].abs(), p_pt[2].abs()),
                );
                add_up(
                    add_up(
                        add_up(mul_up(n[0].abs(), eh[0]), mul_up(n[1].abs(), eh[1])),
                        mul_up(n[2].abs(), eh[2]),
                    ),
                    mul_up(dot_o, eh[3]),
                )
            };
            let c1 = add_up(64.0 * f64::EPSILON * sc1.max(piece_size), plane_err(t1));
            let c2 = add_up(64.0 * f64::EPSILON * sc2.max(piece_size), plane_err(t2));
            if !(c1.is_finite() && c2.is_finite()) {
                return None;
            }
            for r in solve_2d_zeros(&b1, c1, &b2, c2)? {
                push_root(
                    0.0,
                    r.u,
                    r.v,
                    0.0,
                    r.rad_u,
                    r.rad_v,
                    &[[(0.0, 0.0), r.uniq_u, r.uniq_v]],
                    &mut local_roots,
                );
            }
            events.extend(local_roots.into_iter().map(|rec| rec.ev));
            return Some(());
        }
        return None;
    }

    let g_ref = g0.max_abs().max(f64::MIN_POSITIVE);
    let s_g = piece_size / g_ref;
    // Initial pure floating-point Bernstein restriction roundoff of `g0 = sweep.g.restrict(u0, u1, v0, v1)`.
    let init_round_g = mul_up(16.0 * ((g0.du + g0.dv) as f64) * f64::EPSILON, g_ref);
    let deg_max = edge.len().saturating_sub(1).max(piece.du).max(piece.dv);
    let curve_w_cond = |c: &[H]| -> f64 {
        let mut w_min = f64::INFINITY;
        let mut w_max = 0.0_f64;
        for h in c {
            w_min = w_min.min(h[3]);
            w_max = w_max.max(h[3]);
        }
        if w_min > 0.0 && w_max.is_finite() {
            (w_max / w_min).min(1e12)
        } else {
            1e12
        }
    };
    let piece_w_cond = |p: &Piece| -> f64 {
        let mut w_min = f64::INFINITY;
        let mut w_max = 0.0_f64;
        for h in &p.c {
            w_min = w_min.min(h[3]);
            w_max = w_max.max(h[3]);
        }
        if w_min > 0.0 && w_max.is_finite() {
            (w_max / w_min).min(1e12)
        } else {
            1e12
        }
    };
    let res = (1e-10 * piece_size).max(1e-13);

    let mut stack = vec![ProjBox {
        curve: edge.to_vec(),
        curve_err: edge_hom_err,
        curve_c_err: edge_c_err.map(<[[f64; 4]]>::to_vec),
        tau0: 0.0,
        tau1: 1.0,
        g: g0.clone(),
        piece: p0.clone_shallow(),
        v0: 0.0,
        v1: 1.0,
        w0: 0.0,
        w1: 1.0,
        round_g: init_round_g,
        depth: 0,
    }];
    let mut corner_ev_lo: Option<(f64, bool)> = None;
    let mut corner_ev_hi: Option<(f64, bool)> = None;
    let mut budget = 4096usize;

    while let Some(bx) = stack.pop() {
        let (cx0, cx1) = if sweep.dir == 0 {
            (
                if bx.v0 == 0.0 {
                    u0
                } else {
                    u0 + bx.v0 * (u1 - u0)
                },
                if bx.v1 == 1.0 {
                    u1
                } else {
                    u0 + bx.v1 * (u1 - u0)
                },
            )
        } else {
            (
                if bx.w0 == 0.0 {
                    v0
                } else {
                    v0 + bx.w0 * (v1 - v0)
                },
                if bx.w1 == 1.0 {
                    v1
                } else {
                    v0 + bx.w1 * (v1 - v0)
                },
            )
        };
        if cx1 < sweep.x0 - 1e-12 || cx0 > sweep.x1 + 1e-12 {
            continue;
        }
        let bx_pbox = piece_subbox(ps0, ps1, pt0, pt1, bx.v0, bx.v1, bx.w0, bx.w1);
        if let Some(excl_e) = field_err.excl_val_err(
            bx.g.du, bx.g.dv, bx_pbox, bx.v0, bx.v1, bx.w0, bx.w1, bx.round_g,
        ) {
            let rg = bern_range_outward(&bx.g, excl_e);
            if rg.0 > 0.0 || rg.1 < 0.0 {
                continue;
            }
        } else if let Some((raw_g, raw_val_err)) = raw_barrier {
            // Pure value-only topological raw-field branch-barrier exclusion:
            // when `sweep.g` was divided by `zero_edges`, prove `bx` lies on the opposite
            // side of a strictly non-zero `|raw_g| > raw_val_err` barrier separating `bx`
            // from `sweep`'s monotone branch across the entire strip `[cx0, cx1]`.
            let (cy0, cy1) = if sweep.dir == 0 {
                (
                    if bx.w0 == 0.0 {
                        v0
                    } else {
                        v0 + bx.w0 * (v1 - v0)
                    },
                    if bx.w1 == 1.0 {
                        v1
                    } else {
                        v0 + bx.w1 * (v1 - v0)
                    },
                )
            } else {
                (
                    if bx.v0 == 0.0 {
                        u0
                    } else {
                        u0 + bx.v0 * (u1 - u0)
                    },
                    if bx.v1 == 1.0 {
                        u1
                    } else {
                        u0 + bx.v1 * (u1 - u0)
                    },
                )
            };
            if matches!(sweep.bracket, Bracket::Whole)
                && cx0 >= 0.0
                && cx1 <= 1.0
                && cy0 >= 0.0
                && cy1 <= 1.0
                && cx1 > cx0
                && cy1 > cy0
            {
                let (ms, mt) = sweep.at(0.5 * (cx0 + cx1));
                let y_sw = if sweep.dir == 0 {
                    (mt - sweep.cell_t.0) / (sweep.cell_t.1 - sweep.cell_t.0)
                } else {
                    (ms - sweep.cell_s.0) / (sweep.cell_s.1 - sweep.cell_s.0)
                };
                let sw_max = sweep.g.max_abs();
                let raw_max = raw_g.max_abs();
                let sw_round = mul_up(
                    32.0 * ((sweep.g.du + sweep.g.dv + 1) as f64) * f64::EPSILON,
                    sw_max,
                );
                let raw_round = mul_up(
                    32.0 * ((raw_g.du + raw_g.dv + 1) as f64) * f64::EPSILON,
                    raw_max,
                );
                let mut pruned_by_barrier = false;
                for frac in [0.5_f64, 0.2, 0.05, 0.01] {
                    let bar_opt = if cy1 < y_sw {
                        let y_bar = cy1 + frac * (y_sw - cy1);
                        (y_bar > cy1 && y_bar < y_sw).then_some((y_bar, 0.0_f64, y_bar))
                    } else if cy0 > y_sw {
                        let y_bar = cy0 - frac * (cy0 - y_sw);
                        (y_bar > y_sw && y_bar < cy0).then_some((y_bar, y_bar, 1.0_f64))
                    } else {
                        None
                    };
                    let Some((y_bar, sw_y0, sw_y1)) = bar_opt else {
                        break;
                    };
                    let sw_sub = if sweep.dir == 0 {
                        sweep.g.restrict(cx0, cx1, sw_y0, sw_y1)
                    } else {
                        sweep.g.restrict(sw_y0, sw_y1, cx0, cx1)
                    };
                    let sw_rng = bern_range_outward(&sw_sub, sw_round);
                    if !(sw_rng.0 > 0.0 || sw_rng.1 < 0.0) {
                        continue;
                    }
                    let bar_pbox = if sweep.dir == 0 {
                        piece_subbox(
                            sweep.cell_s.0,
                            sweep.cell_s.1,
                            sweep.cell_t.0,
                            sweep.cell_t.1,
                            cx0,
                            cx1,
                            y_bar,
                            y_bar,
                        )
                    } else {
                        piece_subbox(
                            sweep.cell_s.0,
                            sweep.cell_s.1,
                            sweep.cell_t.0,
                            sweep.cell_t.1,
                            y_bar,
                            y_bar,
                            cx0,
                            cx1,
                        )
                    };
                    if !(bar_pbox[0] >= 0.0
                        && bar_pbox[1] <= 1.0
                        && bar_pbox[2] >= 0.0
                        && bar_pbox[3] <= 1.0)
                    {
                        continue;
                    }
                    let raw_bar =
                        raw_g.restrict(bar_pbox[0], bar_pbox[1], bar_pbox[2], bar_pbox[3]);
                    let raw_rng = bern_range_outward(&raw_bar, add_up(raw_val_err, raw_round));
                    if raw_rng.0 > 0.0 || raw_rng.1 < 0.0 {
                        pruned_by_barrier = true;
                        break;
                    }
                }
                if pruned_by_barrier {
                    continue;
                }
            }
        }
        let hull = curve_hull(&bx.curve);
        let bx_ce = curve_hom_cartesian_err(&bx.curve, bx.curve_err);
        let bx_pe = bx.piece.hom_cartesian_err();
        if use_3d {
            if let Some(ce) = bx_ce.filter(|e| e.is_finite()) {
                let pb = bx.piece.bounds();
                let hb = &hull.bounds;
                let w_cond = curve_w_cond(&bx.curve).max(piece_w_cond(&bx.piece));
                let depth_fac = 16.0 * (((bx.depth + 2) * (deg_max + 1)) as f64) * f64::EPSILON;
                let mut apart = false;
                for k in 0..3 {
                    let (h_lo, h_hi) = (
                        hb.get(k).copied().unwrap_or(f64::NEG_INFINITY),
                        hb.get(k + 3).copied().unwrap_or(f64::INFINITY),
                    );
                    let (p_lo, p_hi) = (
                        pb.get(k).copied().unwrap_or(f64::NEG_INFINITY),
                        pb.get(k + 3).copied().unwrap_or(f64::INFINITY),
                    );
                    let span_k = (h_hi - h_lo).max(p_hi - p_lo).max(0.0);
                    let mag_k = h_lo.abs().max(h_hi.abs()).max(p_lo.abs()).max(p_hi.abs());
                    let err_k = add_up(
                        round_up(depth_fac * w_cond * span_k + 8.0 * f64::EPSILON * mag_k),
                        ce,
                    );
                    if err_k.is_finite()
                        && (add_up(h_hi, err_k) < p_lo || add_up(p_hi, err_k) < h_lo)
                    {
                        apart = true;
                        break;
                    }
                }
                if apart {
                    continue;
                }
            }
            if let (Some(ce), Some(pe)) = (bx_ce, bx_pe) {
                let slab_pad = add_up(pad, mul_up(2.0, add_up(ce, pe)));
                if slab_pad.is_finite() {
                    if let Some(cone) = bx.piece.cone() {
                        if slab_apart(&hull.points, bx.piece.points(), cone.axis, slab_pad) {
                            continue;
                        }
                    }
                }
            }
        } else if let (Some((t1, t2)), Some(ce), Some(pe)) = (proj_basis, bx_ce, bx_pe) {
            let slab_pad = add_up(pad, mul_up(2.0, add_up(ce, pe)));
            if slab_pad.is_finite()
                && (slab_apart(&hull.points, bx.piece.points(), t1, slab_pad)
                    || slab_apart(&hull.points, bx.piece.points(), t2, slab_pad))
            {
                continue;
            }
        }

        // Try the nonsingular 3×3 Krawczyk subsystem(s): 3D `E - P = 0` first for exact
        // transversal fields, projected `(t1·(E - P), t2·(E - P), s_g * g) = 0` ONLY when
        // `field_err.krawczyk_errs(...)` provides certified derivative error bounds inside
        // `proved_dom` (never turning function-value error into `2 * deg * val_err`).
        let run_proj = |t1: V3, t2: V3| -> Krawczyk3 {
            let Some((val_e, err_gu, err_gv, err_gw)) = field_err.krawczyk_errs(
                &bx.g, bx_pbox, bx.tau0, bx.tau1, bx.v0, bx.v1, bx.w0, bx.w1, bx.round_g,
            ) else {
                return Krawczyk3::Unknown;
            };
            krawczyk_edge_sweep(
                &bx.curve,
                bx.curve_c_err.as_deref(),
                bx.curve_err,
                &bx.piece,
                &bx.g,
                val_e,
                err_gu,
                err_gv,
                err_gw,
                t1,
                t2,
                s_g,
            )
        };
        let (kres, used_3d) = if use_3d && orient {
            match krawczyk_edge_piece(
                &bx.curve,
                bx.curve_c_err.as_deref(),
                bx.curve_err,
                &bx.piece,
            ) {
                Krawczyk3::Unknown => match proj_basis {
                    Some((t1, t2)) => (run_proj(t1, t2), false),
                    None => (Krawczyk3::Unknown, true),
                },
                other => (other, true),
            }
        } else {
            let primary = match proj_basis {
                Some((t1, t2)) => run_proj(t1, t2),
                None => Krawczyk3::Unknown,
            };
            match primary {
                Krawczyk3::Unknown if use_3d => (
                    krawczyk_edge_piece(
                        &bx.curve,
                        bx.curve_c_err.as_deref(),
                        bx.curve_err,
                        &bx.piece,
                    ),
                    true,
                ),
                other => (other, false),
            }
        };

        match kres {
            Krawczyk3::Excluded => continue,
            Krawczyk3::Unique([lu, lv, lw], rad) => {
                let ru = bx.tau0 + lu * (bx.tau1 - bx.tau0);
                let rv = bx.v0 + lv * (bx.v1 - bx.v0);
                let rw = bx.w0 + lw * (bx.w1 - bx.w0);
                push_root(
                    ru,
                    rv,
                    rw,
                    round_up(rad * (bx.tau1 - bx.tau0)),
                    round_up(rad * (bx.v1 - bx.v0)),
                    round_up(rad * (bx.w1 - bx.w0)),
                    &[[(bx.tau0, bx.tau1), (bx.v0, bx.v1), (bx.w0, bx.w1)]],
                    &mut local_roots,
                );
                continue;
            }
            Krawczyk3::BoundaryCandidate([lu, lv, lw]) => {
                let ru = bx.tau0 + lu * (bx.tau1 - bx.tau0);
                let rv = bx.v0 + lv * (bx.v1 - bx.v0);
                let rw = bx.w0 + lw * (bx.w1 - bx.w0);
                if (-0.25..=1.25).contains(&ru)
                    && (-0.25..=1.25).contains(&rv)
                    && (-0.25..=1.25).contains(&rw)
                {
                    // Uniform aspect-preserving straddling box about `(ru, rv, rw)`:
                    // never clamp one axis independently to `margin`, which destroys Jacobian
                    // conditioning when a root sits `~1e-7` from an adjacent edge.
                    let hw_cap = match field_err {
                        FieldError::BernsteinCoef(_) => 0.05,
                        FieldError::FunctionBounds { .. } | FieldError::AlgebraicExact { .. } => {
                            0.5 * GROW
                        }
                    };
                    let hw_u = (0.25 * (bx.tau1 - bx.tau0)).clamp(1e-9, hw_cap);
                    let hw_v = (0.25 * (bx.v1 - bx.v0)).clamp(1e-9, hw_cap);
                    let hw_w = (0.25 * (bx.w1 - bx.w0)).clamp(1e-9, hw_cap);
                    let (sc, sc_err, sc_cerr) = restrict_curve_with_err(
                        edge,
                        edge_c_err,
                        edge_hom_err,
                        ru - hw_u,
                        ru + hw_u,
                    );
                    let sp = p0.restrict(rv - hw_v, rv + hw_v, rw - hw_w, rw + hw_w);
                    let straddle_pbox = piece_subbox(
                        ps0,
                        ps1,
                        pt0,
                        pt1,
                        rv - hw_v,
                        rv + hw_v,
                        rw - hw_w,
                        rw + hw_w,
                    );
                    let mut certified = false;
                    for try_3d in [used_3d, false] {
                        if !try_3d && used_3d && proj_basis.is_none() {
                            continue;
                        }
                        if try_3d && !used_3d {
                            continue;
                        }
                        let straddle_res = if try_3d {
                            krawczyk_edge_piece(&sc, sc_cerr.as_deref(), sc_err, &sp)
                        } else if let Some((t1, t2)) = proj_basis {
                            let sg = g0.restrict(rv - hw_v, rv + hw_v, rw - hw_w, rw + hw_w);
                            let amp_s = restrict_amp(
                                g0.du,
                                g0.dv,
                                rv - hw_v,
                                rv + hw_v,
                                rw - hw_w,
                                rw + hw_w,
                            );
                            let s_round = add_up(
                                mul_up(init_round_g, amp_s),
                                mul_up(
                                    16.0 * ((g0.du + g0.dv) as f64) * f64::EPSILON,
                                    sg.max_abs(),
                                ),
                            );
                            if let Some((val_e, err_gu, err_gv, err_gw)) = field_err.krawczyk_errs(
                                &sg,
                                straddle_pbox,
                                ru - hw_u,
                                ru + hw_u,
                                rv - hw_v,
                                rv + hw_v,
                                rw - hw_w,
                                rw + hw_w,
                                s_round,
                            ) {
                                krawczyk_edge_sweep(
                                    &sc,
                                    sc_cerr.as_deref(),
                                    sc_err,
                                    &sp,
                                    &sg,
                                    val_e,
                                    err_gu,
                                    err_gv,
                                    err_gw,
                                    t1,
                                    t2,
                                    s_g,
                                )
                            } else {
                                Krawczyk3::Unknown
                            }
                        } else {
                            Krawczyk3::Unknown
                        };
                        if let Krawczyk3::Unique([su, sv, sw], rad_s) = straddle_res {
                            let cu = (ru - hw_u) + su * (2.0 * hw_u);
                            let cv = (rv - hw_v) + sv * (2.0 * hw_v);
                            let cw = (rw - hw_w) + sw * (2.0 * hw_w);
                            let r_u = round_up(
                                round_up(rad_s * 2.0 * hw_u)
                                    + 4.0 * f64::EPSILON * (1.0 + cu.abs()),
                            );
                            let r_v = round_up(
                                round_up(rad_s * 2.0 * hw_v)
                                    + 4.0 * f64::EPSILON * (1.0 + cv.abs()),
                            );
                            let r_w = round_up(
                                round_up(rad_s * 2.0 * hw_w)
                                    + 4.0 * f64::EPSILON * (1.0 + cw.abs()),
                            );
                            let gu0 = bx.tau0.min(cu - r_u);
                            let gu1 = bx.tau1.max(cu + r_u);
                            let (grown_c, grown_c_err, grown_c_cerr) =
                                restrict_curve_with_err(edge, edge_c_err, edge_hom_err, gu0, gu1);
                            let gv0 = bx.v0.min(cv - r_v);
                            let gv1 = bx.v1.max(cv + r_v);
                            let gw0 = bx.w0.min(cw - r_w);
                            let gw1 = bx.w1.max(cw + r_w);
                            let grown_p = p0.restrict(gv0, gv1, gw0, gw1);
                            let grown_pbox = piece_subbox(ps0, ps1, pt0, pt1, gv0, gv1, gw0, gw1);
                            let grown_ok = if try_3d {
                                krawczyk3_contraction(
                                    &grown_c,
                                    grown_c_cerr.as_deref(),
                                    grown_c_err,
                                    &grown_p,
                                )
                                .is_some_and(|d| d.alpha < 1.0)
                            } else if let Some((t1, t2)) = proj_basis {
                                let grown_g = g0.restrict(gv0, gv1, gw0, gw1);
                                let amp_grown = restrict_amp(g0.du, g0.dv, gv0, gv1, gw0, gw1);
                                let g_round = add_up(
                                    mul_up(init_round_g, amp_grown),
                                    mul_up(
                                        16.0 * ((g0.du + g0.dv) as f64) * f64::EPSILON,
                                        grown_g.max_abs(),
                                    ),
                                );
                                field_err
                                    .krawczyk_errs(
                                        &grown_g, grown_pbox, gu0, gu1, gv0, gv1, gw0, gw1, g_round,
                                    )
                                    .and_then(|(_, err_gu, err_gv, err_gw)| {
                                        krawczyk_proj_contraction(
                                            &grown_c,
                                            grown_c_cerr.as_deref(),
                                            grown_c_err,
                                            &grown_p,
                                            &grown_g,
                                            err_gu,
                                            err_gv,
                                            err_gw,
                                            t1,
                                            t2,
                                            s_g,
                                        )
                                    })
                                    .is_some_and(|d| d.alpha < 1.0)
                            } else {
                                false
                            };
                            if grown_ok {
                                let disjoint_outer = round_up(cu + r_u) < 0.0
                                    || round_dn(cu - r_u) > 1.0
                                    || round_up(cv + r_v) < 0.0
                                    || round_dn(cv - r_v) > 1.0
                                    || round_up(cw + r_w) < 0.0
                                    || round_dn(cw - r_w) > 1.0;
                                if !disjoint_outer {
                                    push_root(
                                        cu,
                                        cv,
                                        cw,
                                        r_u,
                                        r_v,
                                        r_w,
                                        &[
                                            [(gu0, gu1), (gv0, gv1), (gw0, gw1)],
                                            [
                                                (ru - hw_u, ru + hw_u),
                                                (rv - hw_v, rv + hw_v),
                                                (rw - hw_w, rw + hw_w),
                                            ],
                                        ],
                                        &mut local_roots,
                                    );
                                }
                                certified = true;
                                break;
                            }
                        }
                        if !used_3d {
                            break;
                        }
                    }
                    if certified {
                        continue;
                    }
                }
            }
            Krawczyk3::Unknown => {
                if use_3d {
                    let u_ends = [bx.tau0 == 0.0, bx.tau1 == 1.0];
                    let x_ends = if sweep.dir == 0 {
                        [ps0 == 0.0 && bx.v0 == 0.0, ps1 == 1.0 && bx.v1 == 1.0]
                    } else {
                        [pt0 == 0.0 && bx.w0 == 0.0, pt1 == 1.0 && bx.w1 == 1.0]
                    };
                    let mut corner_done = false;
                    let c_sc = hull
                        .bounds
                        .iter()
                        .fold(piece_size, |acc, &x| acc.max(x.abs()))
                        .max(f64::MIN_POSITIVE);
                    let c_wc = curve_w_cond(&bx.curve);
                    let s_ends = [ps0 == 0.0 && bx.v0 == 0.0, ps1 == 1.0 && bx.v1 == 1.0];
                    let t_ends = [pt0 == 0.0 && bx.w0 == 0.0, pt1 == 1.0 && bx.w1 == 1.0];
                    for (ui, &u_hit) in u_ends.iter().enumerate() {
                        if !u_hit {
                            continue;
                        }
                        for (xi, &x_hit) in x_ends.iter().enumerate() {
                            if !x_hit {
                                continue;
                            }
                            if let Some((is_hi, r_l, is_ex)) = cone_separated_corner_event(
                                piece,
                                edge,
                                edge_c_err,
                                edge_hom_err,
                                edge_exact_from_patch,
                                sweep,
                                &bx.curve,
                                bx.curve_c_err.as_deref(),
                                bx.curve_err,
                                bx_pbox,
                                ui == 1,
                                xi == 1,
                                bx.depth,
                                c_wc,
                                c_sc,
                            ) {
                                let slot = if is_hi {
                                    &mut corner_ev_hi
                                } else {
                                    &mut corner_ev_lo
                                };
                                *slot = Some(match *slot {
                                    Some((prev_r, prev_ex)) => (prev_r.max(r_l), prev_ex && is_ex),
                                    None => (r_l, is_ex),
                                });
                                corner_done = true;
                                break;
                            }
                        }
                        if corner_done {
                            break;
                        }
                        for (si, &s_hit) in s_ends.iter().enumerate() {
                            if !s_hit {
                                continue;
                            }
                            for (ti, &t_hit) in t_ends.iter().enumerate() {
                                if !t_hit {
                                    continue;
                                }
                                if let Some(vc) = cone_separated_vertex_event(
                                    piece,
                                    edge,
                                    edge_c_err,
                                    edge_hom_err,
                                    edge_exact_from_patch,
                                    sweep,
                                    &bx.curve,
                                    bx.curve_c_err.as_deref(),
                                    bx.curve_err,
                                    bx_pbox,
                                    ui == 1,
                                    si == 1,
                                    ti == 1,
                                    bx.depth,
                                    c_wc,
                                    c_sc,
                                )
                                .or_else(|| {
                                    curvature_separated_vertex_event(
                                        piece,
                                        edge,
                                        edge_exact_from_patch,
                                        sweep,
                                        bx.tau0,
                                        bx.tau1,
                                        bx_pbox,
                                        ui == 1,
                                        si == 1,
                                        ti == 1,
                                    )
                                }) {
                                    if let VertexCorner::AtEnd {
                                        is_hi,
                                        r_l,
                                        is_exact,
                                    } = vc
                                    {
                                        let slot = if is_hi {
                                            &mut corner_ev_hi
                                        } else {
                                            &mut corner_ev_lo
                                        };
                                        *slot = Some(match *slot {
                                            Some((prev_r, prev_ex)) => {
                                                (prev_r.max(r_l), prev_ex && is_exact)
                                            }
                                            None => (r_l, is_exact),
                                        });
                                    }
                                    corner_done = true;
                                    break;
                                }
                            }
                            if corner_done {
                                break;
                            }
                        }
                        if corner_done {
                            break;
                        }
                    }
                    if corner_done {
                        continue;
                    }
                }
                // Endpoint-factor k-th order Taylor-Lagrange raw-barrier fallback
                // (`k = 1..=4`, value-only on unknown residuals): runs ONLY after
                // exact 3D separation, Krawczyk, and exact vertex/corner proofs fail
                // (at `depth >= 8`), tracking accumulated derivative roundoff across `k`.
                if bx.depth >= 8 {
                    if let Some((raw_g, raw_val_err)) = raw_barrier {
                        let (cy0, cy1) = if sweep.dir == 0 {
                            (
                                if bx.w0 == 0.0 {
                                    v0
                                } else {
                                    v0 + bx.w0 * (v1 - v0)
                                },
                                if bx.w1 == 1.0 {
                                    v1
                                } else {
                                    v0 + bx.w1 * (v1 - v0)
                                },
                            )
                        } else {
                            (
                                if bx.v0 == 0.0 {
                                    u0
                                } else {
                                    u0 + bx.v0 * (u1 - u0)
                                },
                                if bx.v1 == 1.0 {
                                    u1
                                } else {
                                    u0 + bx.v1 * (u1 - u0)
                                },
                            )
                        };
                        let (cell_x0, cell_x1) = if sweep.dir == 0 {
                            sweep.cell_s
                        } else {
                            sweep.cell_t
                        };
                        let end_hi = cx1 == 1.0 && cell_x1 == 1.0 && sweep.x1 == 1.0;
                        let end_lo = cx0 == 0.0 && cell_x0 == 0.0 && sweep.x0 == 0.0;
                        if (end_hi ^ end_lo)
                            && matches!(sweep.bracket, Bracket::Whole)
                            && cx0 >= 0.0
                            && cx1 <= 1.0
                            && cy0 >= 0.0
                            && cy1 <= 1.0
                            && cx1 > cx0
                            && cy1 > cy0
                        {
                            let (ms, mt) = sweep.at(0.5 * (cx0 + cx1));
                            let y_sw = if sweep.dir == 0 {
                                (mt - sweep.cell_t.0) / (sweep.cell_t.1 - sweep.cell_t.0)
                            } else {
                                (ms - sweep.cell_s.0) / (sweep.cell_s.1 - sweep.cell_s.0)
                            };
                            let sw_round = mul_up(
                                32.0 * ((sweep.g.du + sweep.g.dv + 1) as f64) * f64::EPSILON,
                                sweep.g.max_abs(),
                            );
                            let raw_round = mul_up(
                                32.0 * ((raw_g.du + raw_g.dv + 1) as f64) * f64::EPSILON,
                                raw_g.max_abs(),
                            );
                            let span_piece =
                                mul_dn(sub_dn(sweep.x1, sweep.x0), sub_dn(cell_x1, cell_x0));
                            let mut barrier_done = false;
                            if span_piece > 0.0 {
                                for frac in [0.5_f64, 0.2, 0.05, 0.01] {
                                    let bar_opt = if cy1 < y_sw {
                                        let y_bar = cy1 + frac * (y_sw - cy1);
                                        (y_bar > cy1 && y_bar < y_sw)
                                            .then_some((y_bar, 0.0_f64, y_bar))
                                    } else if cy0 > y_sw {
                                        let y_bar = cy0 - frac * (cy0 - y_sw);
                                        (y_bar > y_sw && y_bar < cy0)
                                            .then_some((y_bar, y_bar, 1.0_f64))
                                    } else {
                                        None
                                    };
                                    let Some((y_bar, sw_y0, sw_y1)) = bar_opt else {
                                        break;
                                    };
                                    let sw_sub = if sweep.dir == 0 {
                                        sweep.g.restrict(cx0, cx1, sw_y0, sw_y1)
                                    } else {
                                        sweep.g.restrict(sw_y0, sw_y1, cx0, cx1)
                                    };
                                    let sw_rng = bern_range_outward(&sw_sub, sw_round);
                                    if !(sw_rng.0 > 0.0 || sw_rng.1 < 0.0) {
                                        continue;
                                    }
                                    let bar_pbox = if sweep.dir == 0 {
                                        piece_subbox(
                                            sweep.cell_s.0,
                                            sweep.cell_s.1,
                                            sweep.cell_t.0,
                                            sweep.cell_t.1,
                                            cx0,
                                            cx1,
                                            y_bar,
                                            y_bar,
                                        )
                                    } else {
                                        piece_subbox(
                                            sweep.cell_s.0,
                                            sweep.cell_s.1,
                                            sweep.cell_t.0,
                                            sweep.cell_t.1,
                                            y_bar,
                                            y_bar,
                                            cx0,
                                            cx1,
                                        )
                                    };
                                    if !(bar_pbox[0] >= 0.0
                                        && bar_pbox[1] <= 1.0
                                        && bar_pbox[2] >= 0.0
                                        && bar_pbox[3] <= 1.0)
                                    {
                                        continue;
                                    }
                                    let px_span_up = if sweep.dir == 0 {
                                        sub_up(bar_pbox[1], bar_pbox[0])
                                    } else {
                                        sub_up(bar_pbox[3], bar_pbox[2])
                                    };
                                    if !px_span_up.is_finite() {
                                        continue;
                                    }
                                    let raw_bar = raw_g.restrict(
                                        bar_pbox[0],
                                        bar_pbox[1],
                                        bar_pbox[2],
                                        bar_pbox[3],
                                    );
                                    let e_end = match (sweep.dir, end_hi) {
                                        (0, false) => 0,
                                        (0, true) => 1,
                                        (_, false) => 2,
                                        (_, true) => 3,
                                    };
                                    let mut end_m = [0.0_f64; 4];
                                    let mut cur_d = raw_bar;
                                    let mut cur_round = raw_round;
                                    let mut found_rl: Option<f64> = None;
                                    let fact = [1.0_f64, 1.0, 2.0, 6.0, 24.0];
                                    for k in 1..=4usize {
                                        let m_raw = cur_d
                                            .edge(e_end)
                                            .iter()
                                            .fold(0.0_f64, |m, &v| m.max(v.abs()));
                                        let m_prev = add_up(m_raw, cur_round);
                                        if let Some(slot) = end_m.get_mut(k - 1) {
                                            *slot = m_prev;
                                        }
                                        let prev_deg =
                                            if sweep.dir == 0 { cur_d.du } else { cur_d.dv };
                                        cur_d = cur_d.derivative(sweep.dir);
                                        cur_round = add_up(
                                            mul_up(2.0 * (prev_deg as f64), cur_round),
                                            mul_up(
                                                4.0 * ((prev_deg + 1) as f64) * f64::EPSILON,
                                                cur_d.max_abs(),
                                            ),
                                        );
                                        let d_rng = bern_range_outward(&cur_d, cur_round);
                                        let c_k = if d_rng.0 > 0.0 {
                                            d_rng.0
                                        } else if d_rng.1 < 0.0 {
                                            -d_rng.1
                                        } else {
                                            continue;
                                        };
                                        if !(c_k > 0.0 && c_k.is_finite()) {
                                            continue;
                                        }
                                        let fk = fact.get(k).copied().unwrap_or(24.0);
                                        let clears_at = |d_xi: f64| -> bool {
                                            let mut p_dn = 1.0_f64;
                                            let mut p_up = 1.0_f64;
                                            let mut rhs = add_up(raw_val_err, raw_round);
                                            for (j, &mj) in end_m.iter().take(k).enumerate() {
                                                let fj = fact.get(j).copied().unwrap_or(1.0);
                                                rhs = add_up(rhs, div_up(mul_up(mj, p_up), fj));
                                                p_dn = mul_dn(p_dn, d_xi);
                                                p_up = mul_up(p_up, d_xi);
                                            }
                                            let lhs = div_dn(mul_dn(c_k, p_dn), fk);
                                            lhs.is_finite() && rhs.is_finite() && lhs > rhs
                                        };
                                        if !clears_at(1.0) {
                                            continue;
                                        }
                                        let (mut lo_xi, mut hi_xi) = (0.0_f64, 1.0_f64);
                                        for _ in 0..48 {
                                            let mid = 0.5 * (lo_xi + hi_xi);
                                            if clears_at(mid) {
                                                hi_xi = mid;
                                            } else {
                                                lo_xi = mid;
                                            }
                                        }
                                        let r_l = div_up(mul_up(px_span_up, hi_xi), span_piece);
                                        if r_l.is_finite() && r_l <= 1e-4 {
                                            found_rl = Some(r_l);
                                            break;
                                        }
                                    }
                                    if let Some(r_l) = found_rl {
                                        let slot = if end_hi {
                                            &mut corner_ev_hi
                                        } else {
                                            &mut corner_ev_lo
                                        };
                                        *slot = Some(match *slot {
                                            Some((prev_r, _)) => (prev_r.max(r_l), false),
                                            None => (r_l, false),
                                        });
                                        barrier_done = true;
                                        break;
                                    }
                                }
                            }
                            if barrier_done {
                                continue;
                            }
                        }
                    }
                }
            }
        }
        let d_tau = bx.tau1 - bx.tau0;
        let d_v = bx.v1 - bx.v0;
        let d_w = bx.w1 - bx.w0;
        let d_max = d_tau.max(d_v).max(d_w);
        let d_min = d_tau.min(d_v).min(d_w);
        let small = hull.size <= res && bx.piece.size() <= res && d_max <= 1e-10;
        if small || bx.depth >= 40 || budget == 0 {
            return None;
        }
        budget -= 1;
        // Keep all three parameter intervals shrinking together (e.g. at a
        // collapsed pole where `piece.extent(1) -> 0` while `g` varies in `w`).
        let split_axis = if d_max > 4.0 * d_min {
            if d_tau == d_max {
                0
            } else if d_v == d_max {
                1
            } else {
                2
            }
        } else if hull.size >= bx.piece.size() {
            0
        } else if bx.piece.extent(0) >= bx.piece.extent(1) {
            1
        } else {
            2
        };
        if split_axis == 0 {
            let ((l, l_err, l_cerr), (r, r_err, r_cerr)) =
                split_curve_with_err(&bx.curve, bx.curve_c_err.as_deref(), bx.curve_err);
            let tm = 0.5 * (bx.tau0 + bx.tau1);
            stack.push(ProjBox {
                curve: r,
                curve_err: r_err,
                curve_c_err: r_cerr,
                tau0: tm,
                tau1: bx.tau1,
                g: bx.g.clone(),
                piece: bx.piece.clone_shallow(),
                v0: bx.v0,
                v1: bx.v1,
                w0: bx.w0,
                w1: bx.w1,
                round_g: bx.round_g,
                depth: bx.depth + 1,
            });
            stack.push(ProjBox {
                curve: l,
                curve_err: l_err,
                curve_c_err: l_cerr,
                tau0: bx.tau0,
                tau1: tm,
                g: bx.g,
                piece: bx.piece,
                v0: bx.v0,
                v1: bx.v1,
                w0: bx.w0,
                w1: bx.w1,
                round_g: bx.round_g,
                depth: bx.depth + 1,
            });
        } else if split_axis == 1 {
            let (gl, gr) = bx.g.split(0, 0.5);
            let next_round = add_up(
                bx.round_g,
                mul_up(4.0 * (bx.g.du as f64) * f64::EPSILON, bx.g.max_abs()),
            );
            let vm = 0.5 * (bx.v0 + bx.v1);
            let pl = bx.piece.restrict(0.0, 0.5, 0.0, 1.0);
            let pr = bx.piece.restrict(0.5, 1.0, 0.0, 1.0);
            stack.push(ProjBox {
                curve: bx.curve.clone(),
                curve_err: bx.curve_err,
                curve_c_err: bx.curve_c_err.clone(),
                tau0: bx.tau0,
                tau1: bx.tau1,
                g: gr,
                piece: pr,
                v0: vm,
                v1: bx.v1,
                w0: bx.w0,
                w1: bx.w1,
                round_g: next_round,
                depth: bx.depth + 1,
            });
            stack.push(ProjBox {
                curve: bx.curve,
                curve_err: bx.curve_err,
                curve_c_err: bx.curve_c_err,
                tau0: bx.tau0,
                tau1: bx.tau1,
                g: gl,
                piece: pl,
                v0: bx.v0,
                v1: vm,
                w0: bx.w0,
                w1: bx.w1,
                round_g: next_round,
                depth: bx.depth + 1,
            });
        } else {
            let (gl, gr) = bx.g.split(1, 0.5);
            let next_round = add_up(
                bx.round_g,
                mul_up(4.0 * (bx.g.dv as f64) * f64::EPSILON, bx.g.max_abs()),
            );
            let wm = 0.5 * (bx.w0 + bx.w1);
            let pl = bx.piece.restrict(0.0, 1.0, 0.0, 0.5);
            let pr = bx.piece.restrict(0.0, 1.0, 0.5, 1.0);
            stack.push(ProjBox {
                curve: bx.curve.clone(),
                curve_err: bx.curve_err,
                curve_c_err: bx.curve_c_err.clone(),
                tau0: bx.tau0,
                tau1: bx.tau1,
                g: gr,
                piece: pr,
                v0: bx.v0,
                v1: bx.v1,
                w0: wm,
                w1: bx.w1,
                round_g: next_round,
                depth: bx.depth + 1,
            });
            stack.push(ProjBox {
                curve: bx.curve,
                curve_err: bx.curve_err,
                curve_c_err: bx.curve_c_err,
                tau0: bx.tau0,
                tau1: bx.tau1,
                g: gl,
                piece: pl,
                v0: bx.v0,
                v1: bx.v1,
                w0: bx.w0,
                w1: wm,
                round_g: next_round,
                depth: bx.depth + 1,
            });
        }
    }
    if let Some((r_l, is_ex)) = corner_ev_lo {
        events.push(SweepEvent::around(0.0, r_l, carrier, is_ex));
    }
    if let Some((r_l, is_ex)) = corner_ev_hi {
        events.push(SweepEvent::around(1.0, r_l, carrier, is_ex));
    }
    events.extend(local_roots.into_iter().map(|rec| rec.ev));
    Some(())
}

/// Outward 2D interval Jacobian of `(g, b)` over `[0, 1]^2`, propagating
/// coefficient errors `err_g`, `err_b` by `2 * deg * err` into each local
/// Bernstein derivative.
struct Jacobian2D {
    gs: Bern,
    gt: Bern,
    bs: Bern,
    bt: Bern,
    r_gs: (f64, f64),
    r_gt: (f64, f64),
    r_bs: (f64, f64),
    r_bt: (f64, f64),
    unique: bool,
}

fn jacobian_2d(g: &Bern, b: &Bern, err_g: f64, err_b: f64) -> Jacobian2D {
    let gs = g.derivative(0);
    let gt = g.derivative(1);
    let bs = b.derivative(0);
    let bt = b.derivative(1);
    let r_gs = bern_range_outward(&gs, round_up(2.0 * g.du as f64 * err_g));
    let r_gt = bern_range_outward(&gt, round_up(2.0 * g.dv as f64 * err_g));
    let r_bs = bern_range_outward(&bs, round_up(2.0 * b.du as f64 * err_b));
    let r_bt = bern_range_outward(&bt, round_up(2.0 * b.dv as f64 * err_b));
    let det_ivl = sub_ivl(mul_ivl(r_gs, r_bt), mul_ivl(r_gt, r_bs));
    let unique = det_ivl.0 > 0.0 || det_ivl.1 < 0.0;
    Jacobian2D {
        gs,
        gt,
        bs,
        bt,
        r_gs,
        r_gt,
        r_bs,
        r_bt,
        unique,
    }
}

/// Outward 2D Krawczyk contraction/inclusion test at `(su, sv) ∈ [0, 1]^2`.
/// Returns `Some((rad, inside))` when the Krawczyk operator strictly contracts
/// the closed ball `B_rad(su, sv)` into itself (`r0 + alpha * rad < rad`
/// rounded outward); `inside` is `true` iff `B_rad(su, sv) ⊆ [0, 1]^2`.
fn krawczyk_2d_contract(
    g: &Bern,
    b: &Bern,
    jac: &Jacobian2D,
    su: f64,
    sv: f64,
    err_g: f64,
    err_b: f64,
) -> Option<(f64, bool)> {
    let (a, c, d, e) = (
        jac.gs.at(su, sv),
        jac.gt.at(su, sv),
        jac.bs.at(su, sv),
        jac.bt.at(su, sv),
    );
    let det = a * e - c * d;
    if !det.is_finite() || det.abs() <= 1e-300 {
        return None;
    }
    let (c00, c01, c10, c11) = (e / det, -c / det, -d / det, a / det);
    if !(c00.is_finite() && c01.is_finite() && c10.is_finite() && c11.is_finite()) {
        return None;
    }
    let m00 = sub_ivl(
        (1.0, 1.0),
        add_ivl(scale_ivl(c00, jac.r_gs), scale_ivl(c01, jac.r_bs)),
    );
    let m01 = {
        let s = add_ivl(scale_ivl(c00, jac.r_gt), scale_ivl(c01, jac.r_bt));
        (-s.1, -s.0)
    };
    let m10 = {
        let s = add_ivl(scale_ivl(c10, jac.r_gs), scale_ivl(c11, jac.r_bs));
        (-s.1, -s.0)
    };
    let m11 = sub_ivl(
        (1.0, 1.0),
        add_ivl(scale_ivl(c10, jac.r_gt), scale_ivl(c11, jac.r_bt)),
    );
    let alpha = round_up(max_abs_ivl(m00) + max_abs_ivl(m01))
        .max(round_up(max_abs_ivl(m10) + max_abs_ivl(m11)));
    if !(alpha < 1.0) {
        return None;
    }
    let f0 = g.at(su, sv);
    let b0v = b.at(su, sv);
    let f0_i = (round_dn(f0 - err_g), round_up(f0 + err_g));
    let b0_i = (round_dn(b0v - err_b), round_up(b0v + err_b));
    let cf_u = add_ivl(scale_ivl(c00, f0_i), scale_ivl(c01, b0_i));
    let cf_v = add_ivl(scale_ivl(c10, f0_i), scale_ivl(c11, b0_i));
    let r0 = max_abs_ivl(cf_u).max(max_abs_ivl(cf_v));
    let rad = round_up((4.0 * r0).max(f64::EPSILON));
    if !(round_up(r0 + round_up(alpha * rad)) < rad) {
        return None;
    }
    let inside = round_dn(su - rad) >= 0.0
        && round_up(su + rad) <= 1.0
        && round_dn(sv - rad) >= 0.0
        && round_up(sv + rad) <= 1.0;
    Some((rad, inside))
}

/// Extrapolation amplification bound when restricting a degree-`(du, dv)`
/// Bernstein polynomial to `[u0, u1] × [v0, v1]` extending slightly past `[0, 1]^2`.
fn restrict_amp(du: usize, dv: usize, u0: f64, u1: f64, v0: f64, v1: f64) -> f64 {
    let ext = (-u0).max(u1 - 1.0).max(-v0).max(v1 - 1.0).max(0.0);
    if ext == 0.0 {
        1.0
    } else {
        round_up(det::powi(1.0 + 2.0 * ext, (du + dv) as i32))
    }
}

/// Exact 1-step degree elevation of a 1D Bernstein slice `src` (degree `n -> n + 1`).
fn elevate_1d(src: &[f64]) -> Vec<f64> {
    let n = src.len().saturating_sub(1);
    let mut dst = Vec::with_capacity(n + 2);
    if let Some(&first) = src.first() {
        dst.push(first);
    }
    let nf = (n + 1) as f64;
    for k in 1..=n {
        let a = src.get(k - 1).copied().unwrap_or(0.0);
        let b = src.get(k).copied().unwrap_or(0.0);
        let alpha = (k as f64) / nf;
        dst.push(alpha * a + (1.0 - alpha) * b);
    }
    if let Some(&last) = src.last() {
        dst.push(last);
    }
    dst
}

/// Degree-elevates a bivariate Bernstein polynomial `src` from `(src.du, src.dv)` to `(du, dv)`.
fn elevate_bern(src: &Bern, du: usize, dv: usize) -> Option<Bern> {
    if du < src.du || dv < src.dv {
        return None;
    }
    let mut cur_du = src.du;
    let mut cur_dv = src.dv;
    let mut c = src.c.clone();
    while cur_dv < dv {
        let stride = cur_dv + 1;
        let next_stride = cur_dv + 2;
        let mut next = Vec::with_capacity((cur_du + 1) * next_stride);
        for i in 0..=cur_du {
            let row = c.get(i * stride..(i + 1) * stride)?;
            next.extend_from_slice(&elevate_1d(row));
        }
        c = next;
        cur_dv += 1;
    }
    while cur_du < du {
        let stride = cur_dv + 1;
        let mut next = vec![0.0_f64; (cur_du + 2) * stride];
        let mut col = vec![0.0_f64; cur_du + 1];
        for j in 0..=cur_dv {
            for (i, slot) in col.iter_mut().enumerate() {
                *slot = *c.get(i * stride + j)?;
            }
            let up = elevate_1d(&col);
            for (i, &val) in up.iter().enumerate() {
                if let Some(dst) = next.get_mut(i * stride + j) {
                    *dst = val;
                }
            }
        }
        c = next;
        cur_du += 1;
    }
    Some(Bern { du, dv, c })
}

/// Exact linear-combination exclusion for `(g = 0, b = 0)` on `[0, 1]^2`:
/// computes `λ = (∇b · ∇g) / ||∇g||^2` at `(0.5, 0.5)` and tests whether the elevated
/// combination `h = b - λ g` is strictly one-sign outside the rigorous outward error band
/// `err_h >= err_b + |λ| err_g + elevation/subtraction roundoff`. Returns `true` ONLY when
/// no common zero `(g_exact = 0, b_exact = 0)` can exist anywhere in `[0, 1]^2`.
fn linear_combo_excludes(g: &Bern, err_g: f64, b: &Bern, err_b: f64) -> bool {
    let gs = g.derivative(0).at(0.5, 0.5);
    let gt = g.derivative(1).at(0.5, 0.5);
    let bs = b.derivative(0).at(0.5, 0.5);
    let bt = b.derivative(1).at(0.5, 0.5);
    let denom = gs * gs + gt * gt;
    if !(denom.is_finite() && denom > 1e-300) {
        return false;
    }
    let lambda = (bs * gs + bt * gt) / denom;
    if !(lambda.is_finite() && lambda.abs() > 1e-12 && lambda.abs() < 1e12) {
        return false;
    }
    let du = g.du.max(b.du);
    let dv = g.dv.max(b.dv);
    let (Some(ge), Some(be)) = (elevate_bern(g, du, dv), elevate_bern(b, du, dv)) else {
        return false;
    };
    let h_c: Vec<f64> =
        be.c.iter()
            .zip(&ge.c)
            .map(|(&bc, &gc)| bc - lambda * gc)
            .collect();
    if !h_c.iter().all(|x| x.is_finite()) {
        return false;
    }
    let h = Bern { du, dv, c: h_c };
    let deg_pad = ((du + dv + 2) as f64) * 32.0 * f64::EPSILON;
    let mag = round_up(b.max_abs() + round_up(lambda.abs() * g.max_abs()));
    let err_h =
        round_up(round_up(err_b + round_up(lambda.abs() * err_g)) + round_up(deg_pad * mag));
    err_h.is_finite() && h.one_sign(err_h)
}

/// All sweep parameters `l` in `[0, 1]` where the sweep's zero curve `g = 0`
/// meets a boundary plane `b = 0`. Returns `PlaneSolve::CoplanarFallback` when
/// the plane composition is identically or uncertainly zero on the sweep/cell
/// (so the caller falls back to the plane's exact finite Bézier boundary edges),
/// and `PlaneSolve::Unresolved` whenever any box exhausts depth/width/budget.
#[cfg(test)]
fn solve_gb(
    sweep: &Sweep,
    b_piece: &Bern,
    clear_b: f64,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
) -> PlaneSolve {
    solve_gb_with_err(sweep, b_piece, clear_b, 0.0, carrier, events)
}

fn solve_gb_with_err(
    sweep: &Sweep,
    b_piece: &Bern,
    clear_b: f64,
    extra_g_err: f64,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
) -> PlaneSolve {
    solve_gb_inner(sweep, b_piece, clear_b, extra_g_err, carrier, events, 4096)
}

/// `solve_gb` with an explicit subdivision budget (exposed for forced-budget
/// regression testing).
#[cfg(test)]
fn solve_gb_with_budget(
    sweep: &Sweep,
    b_piece: &Bern,
    clear_b: f64,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
    max_budget: usize,
) -> PlaneSolve {
    solve_gb_inner(sweep, b_piece, clear_b, 0.0, carrier, events, max_budget)
}

fn solve_gb_inner(
    sweep: &Sweep,
    b_piece: &Bern,
    clear_b: f64,
    extra_g_err: f64,
    carrier: usize,
    events: &mut Vec<SweepEvent>,
    max_budget: usize,
) -> PlaneSolve {
    let span = sweep.x1 - sweep.x0;
    if !(span > 0.0) {
        return PlaneSolve::Resolved;
    }
    let is_edge = sweep_edge_idx(&sweep.g, sweep.dir).is_some();
    let pad_span = |a: f64, b: f64| -> (f64, f64) {
        if is_edge || b - a >= 0.05 {
            (a, b)
        } else {
            let need = 0.05 - (b - a);
            let lo = (a - 0.5 * need).max(0.0);
            let hi = (lo + 0.05).min(1.0);
            let lo = (hi - 0.05).max(0.0);
            (lo, hi)
        }
    };
    let (u0, u1, v0, v1) = if sweep.dir == 0 {
        let (a, b) = pad_span(sweep.x0, sweep.x1);
        (a, b, 0.0, 1.0)
    } else {
        let (a, b) = pad_span(sweep.x0, sweep.x1);
        (0.0, 1.0, a, b)
    };
    let ps0 = sweep.cell_s.0 + u0 * (sweep.cell_s.1 - sweep.cell_s.0);
    let ps1 = sweep.cell_s.0 + u1 * (sweep.cell_s.1 - sweep.cell_s.0);
    let pt0 = sweep.cell_t.0 + v0 * (sweep.cell_t.1 - sweep.cell_t.0);
    let pt1 = sweep.cell_t.0 + v1 * (sweep.cell_t.1 - sweep.cell_t.0);
    let b0 = b_piece.restrict(ps0, ps1, pt0, pt1);
    if b0.one_sign(clear_b) {
        return PlaneSolve::Resolved;
    }
    if b0.c.iter().all(|&x| x == 0.0) || b0.max_abs() <= clear_b {
        return PlaneSolve::CoplanarFallback;
    }
    let g0 = if u0 == 0.0 && u1 == 1.0 && v0 == 0.0 && v1 == 1.0 {
        sweep.g.clone()
    } else {
        sweep.g.restrict(u0, u1, v0, v1)
    };
    // Coordinate-edge sweeps (`edge_sweep`) lie identically on s = 0/1 or t = 0/1:
    // solve the 1D restricted boundary polynomial directly.
    if let Some(e) = sweep_edge_idx(&g0, sweep.dir) {
        let edge_b = b0.edge(e);
        let edge_max = edge_b.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        let edge_clear = clear_b.max(64.0 * f64::EPSILON * edge_max);
        if edge_b.iter().all(|&x| x == 0.0) || edge_max <= edge_clear {
            return PlaneSolve::CoplanarFallback;
        }
        let Some(rs) = certified_1d_roots(&edge_b, edge_clear) else {
            return PlaneSolve::Unresolved;
        };
        events.extend(
            rs.into_iter()
                .map(|(r, err_r)| SweepEvent::around(r, err_r, carrier, false)),
        );
        return PlaneSolve::Resolved;
    }

    let eta_g = add_up(
        sweep.clear.max(64.0 * f64::EPSILON * g0.max_abs()),
        extra_g_err,
    );
    let eta_b = clear_b.max(64.0 * f64::EPSILON * b0.max_abs());
    if !(eta_g.is_finite() && eta_b.is_finite()) {
        return PlaneSolve::Unresolved;
    }
    let mut local_roots: Vec<LocalRootRecord> = Vec::new();
    let mut stack = vec![(
        g0.clone(),
        b0.clone(),
        0.0_f64,
        1.0_f64,
        0.0_f64,
        1.0_f64,
        0usize,
    )];
    let mut budget = max_budget;
    while let Some((g, b, u_lo, u_hi, v_lo, v_hi, depth)) = stack.pop() {
        let (cx0, cx1) = if sweep.dir == 0 {
            (u0 + u_lo * (u1 - u0), u0 + u_hi * (u1 - u0))
        } else {
            (v0 + v_lo * (v1 - v0), v0 + v_hi * (v1 - v0))
        };
        if cx1 < sweep.x0 - 1e-12 || cx0 > sweep.x1 + 1e-12 {
            continue;
        }
        let err_g = round_up(eta_g + 64.0 * f64::EPSILON * g.max_abs());
        let err_b = round_up(eta_b + 64.0 * f64::EPSILON * b.max_abs());
        if g.one_sign(err_g) || b.one_sign(err_b) {
            continue;
        }
        // Exact linear-combination exclusion: if `g = 0` and `b = 0` share a common
        // zero in `[0, 1]^2`, then `h = b - λ g` MUST also vanish there. Projecting
        // `∇b` onto `∇g` at the midpoint immediately proves near-tangent separated
        // pairs (e.g. `b = g - 2^-41 - 2^-35(t - 1/4)^2`) root-free at depth 0.
        if linear_combo_excludes(&g, err_g, &b, err_b) {
            continue;
        }
        let jac = jacobian_2d(&g, &b, err_g, err_b);
        if jac.unique {
            // 2D Krawczyk exclusion on [0, 1]² about midpoint (0.5, 0.5).
            let (am, cm, dm, em) = (
                jac.gs.at(0.5, 0.5),
                jac.gt.at(0.5, 0.5),
                jac.bs.at(0.5, 0.5),
                jac.bt.at(0.5, 0.5),
            );
            let det_m = am * em - cm * dm;
            if det_m.is_finite() && det_m.abs() > 1e-300 {
                let (c00, c01, c10, c11) = (em / det_m, -cm / det_m, -dm / det_m, am / det_m);
                let m00 = sub_ivl(
                    (1.0, 1.0),
                    add_ivl(scale_ivl(c00, jac.r_gs), scale_ivl(c01, jac.r_bs)),
                );
                let m01 = {
                    let s = add_ivl(scale_ivl(c00, jac.r_gt), scale_ivl(c01, jac.r_bt));
                    (-s.1, -s.0)
                };
                let m10 = {
                    let s = add_ivl(scale_ivl(c10, jac.r_gs), scale_ivl(c11, jac.r_bs));
                    (-s.1, -s.0)
                };
                let m11 = sub_ivl(
                    (1.0, 1.0),
                    add_ivl(scale_ivl(c10, jac.r_gt), scale_ivl(c11, jac.r_bt)),
                );
                let gm = g.at(0.5, 0.5);
                let bm = b.at(0.5, 0.5);
                let gm_i = (round_dn(gm - err_g), round_up(gm + err_g));
                let bm_i = (round_dn(bm - err_b), round_up(bm + err_b));
                let ku = add_ivl(
                    sub_ivl(
                        (0.5, 0.5),
                        add_ivl(scale_ivl(c00, gm_i), scale_ivl(c01, bm_i)),
                    ),
                    add_ivl(mul_ivl(m00, (-0.5, 0.5)), mul_ivl(m01, (-0.5, 0.5))),
                );
                let kv = add_ivl(
                    sub_ivl(
                        (0.5, 0.5),
                        add_ivl(scale_ivl(c10, gm_i), scale_ivl(c11, bm_i)),
                    ),
                    add_ivl(mul_ivl(m10, (-0.5, 0.5)), mul_ivl(m11, (-0.5, 0.5))),
                );
                if ku.1 < 0.0 || ku.0 > 1.0 || kv.1 < 0.0 || kv.0 > 1.0 {
                    continue;
                }
            }

            // Newton seed + verified 2D Krawczyk inclusion inside [0, 1]² (no clamping).
            let (mut su, mut sv) = (0.5_f64, 0.5_f64);
            let mut converged = false;
            for _ in 0..24 {
                let fv = g.at(su, sv);
                let bv = b.at(su, sv);
                let (a, c, d, e) = (
                    jac.gs.at(su, sv),
                    jac.gt.at(su, sv),
                    jac.bs.at(su, sv),
                    jac.bt.at(su, sv),
                );
                let det = a * e - c * d;
                if !det.is_finite() || det.abs() <= 1e-300 {
                    break;
                }
                let dsu = -(e * fv - c * bv) / det;
                let dsv = -(-d * fv + a * bv) / det;
                su += dsu;
                sv += dsv;
                if !(su.is_finite()
                    && sv.is_finite()
                    && (-0.5..=1.5).contains(&su)
                    && (-0.5..=1.5).contains(&sv))
                {
                    break;
                }
                if dsu.abs().max(dsv.abs()) <= 1e-14 {
                    converged = true;
                    break;
                }
            }
            if converged && (-0.25..=1.25).contains(&su) && (-0.25..=1.25).contains(&sv) {
                let emit_root = |root_u: f64,
                                 root_v: f64,
                                 rad_u: f64,
                                 rad_v: f64,
                                 uniqs: &[[(f64, f64); 3]],
                                 local: &mut Vec<LocalRootRecord>| {
                    let cs = u0 + root_u.clamp(0.0, 1.0) * (u1 - u0);
                    let ct = v0 + root_v.clamp(0.0, 1.0) * (v1 - v0);
                    let (rx, ry, rad_x, rad_y) = if sweep.dir == 0 {
                        (
                            cs,
                            ct,
                            round_up(rad_u * (u1 - u0)),
                            round_up(rad_v * (v1 - v0)),
                        )
                    } else {
                        (
                            ct,
                            cs,
                            round_up(rad_v * (v1 - v0)),
                            round_up(rad_u * (u1 - u0)),
                        )
                    };
                    let tol_x = rad_x.max(1e-12);
                    if rx + tol_x >= sweep.x0
                        && rx - tol_x <= sweep.x1
                        && sweep.owns_branch_box(rx, rad_x, ry, rad_y)
                    {
                        let l = (rx - sweep.x0) / span;
                        let rad_l = round_up(rad_x / span + 4.0 * f64::EPSILON);
                        let root_box = [
                            (round_dn(root_u - rad_u), round_up(root_u + rad_u)),
                            (round_dn(root_v - rad_v), round_up(root_v + rad_v)),
                            (0.0, 0.0),
                        ];
                        push_certified_local_root_with_uniqs(
                            local,
                            SweepEvent::around(l, rad_l, carrier, false),
                            root_box,
                            uniqs,
                        );
                    }
                };
                let root_u = u_lo + su * (u_hi - u_lo);
                let root_v = v_lo + sv * (v_hi - v_lo);
                let in_child = (0.0..=1.0).contains(&su) && (0.0..=1.0).contains(&sv);
                if in_child {
                    if let Some((rad, true)) =
                        krawczyk_2d_contract(&g, &b, &jac, su, sv, err_g, err_b)
                    {
                        emit_root(
                            root_u,
                            root_v,
                            round_up(rad * (u_hi - u_lo)),
                            round_up(rad * (v_hi - v_lo)),
                            &[[(u_lo, u_hi), (v_lo, v_hi), (0.0, 0.0)]],
                            &mut local_roots,
                        );
                        continue;
                    }
                }
                // Candidate lies near/across an internal dyadic split line or outer edge of
                // [0, 1]^2 (including exact boundary roots rounded 1 ulp outside [0, 1]):
                // certify via a centered straddling box in parent (g0, b0) plus Jacobian
                // uniqueness on the grown hull containing both this box and the certified root
                // ball. Never accepts roots proved disjoint from parent [0, 1]^2.
                if (-0.25..=1.25).contains(&root_u) && (-0.25..=1.25).contains(&root_v) {
                    let hw_u = (0.25 * (u_hi - u_lo)).clamp(1e-9, 0.05);
                    let hw_v = (0.25 * (v_hi - v_lo)).clamp(1e-9, 0.05);
                    let (tu0, tu1) = (root_u - hw_u, root_u + hw_u);
                    let (tv0, tv1) = (root_v - hw_v, root_v + hw_v);
                    let gt_box = g0.restrict(tu0, tu1, tv0, tv1);
                    let bt_box = b0.restrict(tu0, tu1, tv0, tv1);
                    let amp_gt = restrict_amp(g0.du, g0.dv, tu0, tu1, tv0, tv1);
                    let amp_bt = restrict_amp(b0.du, b0.dv, tu0, tu1, tv0, tv1);
                    let err_gt = round_up(eta_g * amp_gt + 64.0 * f64::EPSILON * gt_box.max_abs());
                    let err_bt = round_up(eta_b * amp_bt + 64.0 * f64::EPSILON * bt_box.max_abs());
                    let jac_t = jacobian_2d(&gt_box, &bt_box, err_gt, err_bt);
                    if jac_t.unique {
                        if let Some((rad_t, true)) =
                            krawczyk_2d_contract(&gt_box, &bt_box, &jac_t, 0.5, 0.5, err_gt, err_bt)
                        {
                            let r_u = round_up(
                                round_up(rad_t * 2.0 * hw_u)
                                    + 4.0 * f64::EPSILON * (1.0 + root_u.abs()),
                            );
                            let r_v = round_up(
                                round_up(rad_t * 2.0 * hw_v)
                                    + 4.0 * f64::EPSILON * (1.0 + root_v.abs()),
                            );
                            let (gu0, gu1) = (u_lo.min(root_u - r_u), u_hi.max(root_u + r_u));
                            let (gv0, gv1) = (v_lo.min(root_v - r_v), v_hi.max(root_v + r_v));
                            let gg_box = g0.restrict(gu0, gu1, gv0, gv1);
                            let bg_box = b0.restrict(gu0, gu1, gv0, gv1);
                            let amp_gg = restrict_amp(g0.du, g0.dv, gu0, gu1, gv0, gv1);
                            let amp_bg = restrict_amp(b0.du, b0.dv, gu0, gu1, gv0, gv1);
                            let err_gg =
                                round_up(eta_g * amp_gg + 64.0 * f64::EPSILON * gg_box.max_abs());
                            let err_bg =
                                round_up(eta_b * amp_bg + 64.0 * f64::EPSILON * bg_box.max_abs());
                            if jacobian_2d(&gg_box, &bg_box, err_gg, err_bg).unique {
                                let disjoint_outer = round_up(root_u + r_u) < 0.0
                                    || round_dn(root_u - r_u) > 1.0
                                    || round_up(root_v + r_v) < 0.0
                                    || round_dn(root_v - r_v) > 1.0;
                                if !disjoint_outer {
                                    emit_root(
                                        root_u,
                                        root_v,
                                        r_u,
                                        r_v,
                                        &[
                                            [(gu0, gu1), (gv0, gv1), (0.0, 0.0)],
                                            [(tu0, tu1), (tv0, tv1), (0.0, 0.0)],
                                        ],
                                        &mut local_roots,
                                    );
                                }
                                continue;
                            }
                        }
                    }
                }
            }
        }
        let (du_box, dv_box) = (u_hi - u_lo, v_hi - v_lo);
        if depth >= 96 || du_box.max(dv_box) <= 1e-15 || budget == 0 {
            return PlaneSolve::Unresolved;
        }
        budget -= 1;
        let split_dir = usize::from(dv_box > du_box);
        let (gl, gr) = g.split(split_dir, 0.5);
        let (bl, br) = b.split(split_dir, 0.5);
        if split_dir == 0 {
            let um = 0.5 * (u_lo + u_hi);
            stack.push((gr, br, um, u_hi, v_lo, v_hi, depth + 1));
            stack.push((gl, bl, u_lo, um, v_lo, v_hi, depth + 1));
        } else {
            let vm = 0.5 * (v_lo + v_hi);
            stack.push((gr, br, u_lo, u_hi, vm, v_hi, depth + 1));
            stack.push((gl, bl, u_lo, u_hi, v_lo, vm, depth + 1));
        }
    }
    events.extend(local_roots.into_iter().map(|rec| rec.ev));
    PlaneSolve::Resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    /// g = s^2 + t^2 - 1/2 on the unit square, in Bernstein form of degree (2, 2).
    fn quarter_circle() -> Bern {
        let mut c = vec![0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                c[i * 3 + j] = [0.0, 0.0, 1.0][i] + [0.0, 0.0, 1.0][j] - 0.5;
            }
        }
        Bern { du: 2, dv: 2, c }
    }

    /// Σ p[i][j] s^i t^j, i, j up to 2, in Bernstein form of degree (2, 2).
    fn power(p: [[f64; 3]; 3]) -> Bern {
        // Bernstein coefficients of 1, x and x^2 in degree 2.
        let basis = [[1.0, 1.0, 1.0], [0.0, 0.5, 1.0], [0.0, 0.0, 1.0]];
        let mut c = vec![0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                for a in 0..3 {
                    for b in 0..3 {
                        c[a * 3 + b] += p[i][j] * basis[i][a] * basis[j][b];
                    }
                }
            }
        }
        Bern { du: 2, dv: 2, c }
    }

    /// k1 (s - s0)^2 + k2 (t - t0)^2 + k12 (s - s0)(t - t0) + value.
    fn quadric(s0: f64, t0: f64, k1: f64, k2: f64, k12: f64, value: f64) -> Bern {
        power([
            [
                k1 * s0 * s0 + k2 * t0 * t0 + k12 * s0 * t0 + value,
                -2.0 * k2 * t0 - k12 * s0,
                k2,
            ],
            [-2.0 * k1 * s0 - k12 * t0, k12, 0.0],
            [k1, 0.0, 0.0],
        ])
    }

    fn one(inside: Inside) -> Critical {
        match inside {
            Inside::One(c) => c,
            Inside::Free => panic!("free"),
            Inside::Unknown => panic!("unknown"),
        }
    }

    #[test]
    fn a_minimum_and_a_saddle_are_found_with_their_index() {
        let c = one(critical(&quadric(0.3, 0.65, 1.0, 2.0, 0.5, 0.0), 1.0));
        assert_eq!(c.index, 1);
        assert!(
            (c.s - 0.3).abs() < 1e-14 && (c.t - 0.65).abs() < 1e-14,
            "{} {}",
            c.s,
            c.t
        );
        let c = one(critical(&quadric(0.4, 0.55, 1.0, -1.5, 0.3, 0.0), 1.0));
        assert_eq!(c.index, -1);
        assert!(
            (c.s - 0.4).abs() < 1e-14 && (c.t - 0.55).abs() < 1e-14,
            "{} {}",
            c.s,
            c.t
        );
    }

    #[test]
    fn g_along_a_segment_and_raised_keeps_its_values() {
        let g = quadric(0.3, 0.65, 1.0, -2.0, 0.7, 0.25);
        for (p, q) in [
            ((0.2, 0.9), (0.7, 0.1)),
            ((0.9, 0.3), (0.1, 0.35)),
            ((0.5, 0.0), (0.5, 1.0)),
        ] {
            let line = g.along(p, q);
            let raised = elevate1(&line, line.len() + 3);
            for k in 0..=16 {
                let x = f64::from(k) / 16.0;
                let want = g.at(p.0 + x * (q.0 - p.0), p.1 + x * (q.1 - p.1));
                assert!(
                    (casteljau(&line, x) - want).abs() < 1e-14,
                    "{p:?} {q:?} {x}"
                );
                assert!(
                    (casteljau(&raised, x) - want).abs() < 1e-14,
                    "{p:?} {q:?} {x}"
                );
            }
        }
    }

    #[test]
    fn an_edge_factor_divides_out_exactly() {
        let h = quadric(0.3, 0.65, 1.0, -2.0, 0.7, 0.25);
        let factor = |du: usize, dv: usize, c: [f64; 2]| Bern {
            du,
            dv,
            c: c.to_vec(),
        };
        for (e, x) in [
            (0, factor(1, 0, [0.0, 1.0])),
            (1, factor(1, 0, [1.0, 0.0])),
            (2, factor(0, 1, [0.0, 1.0])),
            (3, factor(0, 1, [1.0, 0.0])),
        ] {
            let g = h.mul(&x);
            assert!(g.edge(e).iter().all(|&c| c == 0.0));
            let back = g.divide_edge(e);
            assert_eq!((back.du, back.dv), (h.du, h.dv));
            assert!(
                back.c.iter().zip(&h.c).all(|(a, b)| (a - b).abs() < 1e-15),
                "edge {e}"
            );
        }
    }

    /// A flat piece over the unit square, for the cell tests' edge rules.
    fn flat_piece() -> Piece {
        let c = vec![
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
        ];
        Piece::new(0, 0.0, 1.0, 0.0, 1.0, 1, 1, c, [false, false])
    }

    fn whole(g: Bern) -> Cell {
        Cell {
            s0: 0.0,
            s1: 1.0,
            t0: 0.0,
            t1: 1.0,
            g,
            depth: 0,
            free: false,
            open: None,
            scale: 1.0,
            dscale: 1.0,
            divided: false,
        }
    }

    /// g = s^2 h, h = t - 0.4 + s/2: the edge s = 0 is a tangent curve, split
    /// where h's own zero set reaches it, and h is what is left.
    #[test]
    fn a_zero_edge_is_divided_out_and_traced() {
        let h = Bern {
            du: 1,
            dv: 1,
            c: vec![-0.4, 0.6, 0.1, 1.1],
        };
        let s2 = Bern {
            du: 2,
            dv: 0,
            c: vec![0.0, 0.0, 1.0],
        };
        let divided = zero_edges(&flat_piece(), &whole(h.mul(&s2)), 0.0).expect("a zero edge");
        assert!(divided.crossings.is_empty());
        assert_eq!(divided.tangents.len(), 2);
        assert_eq!((divided.g.du, divided.g.dv), (1, 1));
        assert!(divided
            .g
            .c
            .iter()
            .zip(&h.c)
            .all(|(a, b)| (a - b).abs() < 1e-15));
        assert_eq!(divided.meets.len(), 1);
        let (ms, mt) = divided.meets[0];
        assert!(ms == 0.0 && (mt - 0.4).abs() < 1e-12, "{ms} {mt}");
        for sweep in &divided.tangents {
            let (s, t) = sweep.at(0.5 * (sweep.x0 + sweep.x1));
            assert!(s == 0.0 && t > 0.0 && t < 1.0, "{s} {t}");
        }
    }

    /// Coefficients of rounding throughout are no zero edge, only rounding.
    #[test]
    fn a_cell_of_rounding_has_no_zero_edges() {
        let g = Bern {
            du: 1,
            dv: 1,
            c: vec![1e-17, -2e-17, 3e-17, -1e-17],
        };
        assert!(zero_edges(&flat_piece(), &whole(g), 0.0).is_none());
    }

    #[test]
    fn a_cell_without_a_critical_point_is_free() {
        assert!(matches!(
            critical(&quadric(1.4, 0.5, 1.0, 1.0, 0.0, -0.1), 1.0),
            Inside::Free
        ));
    }

    /// On the cell's corner, ∇g vanishes on its boundary: the grown square finds it.
    #[test]
    fn a_critical_point_on_a_corner_is_the_cells() {
        let c = one(critical(&quadric(0.0, 1.0, 1.0, 3.0, -0.5, 0.0), 1.0));
        assert_eq!(c.index, 1);
        assert!(
            c.s.abs() < 1e-12 && (c.t - 1.0).abs() < 1e-12,
            "{} {}",
            c.s,
            c.t
        );
    }

    #[test]
    fn a_sweep_solves_every_point_to_a_root_of_g() {
        let g = quarter_circle();
        let dg = g.derivative(1);
        let sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g,
            dg,
            clear: 1e-14,
            dir: 0,
            x0: 0.0,
            x1: 0.5f64.sqrt(),
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        for k in 0..=64 {
            let (s, t) = sweep.at(sweep.x1 * f64::from(k) / 64.0);
            assert!((s * s + t * t - 0.5).abs() < 1e-15, "s {s} t {t}");
        }
    }

    /// Doot Round 7a #1a + Round 7a-verify #2: a small polynomial
    /// `b = eps*(x - 1/8)*(x - 3/16)` must NEVER be dropped as coincident.
    /// With its exact rounding band `64 * EPS * max(|b|)` both roots `1/8` and
    /// `3/16` are certified; when `clear_b > max(|b|)` (noise dominates signal),
    /// `solve_gb` honestly returns `None` (`Unresolved`) instead of dropping them.
    #[test]
    fn doot_r7_tiny_two_root_b_is_not_dropped_as_coincident() {
        let g = Bern {
            du: 0,
            dv: 1,
            c: vec![-0.5, 0.5],
        };
        let dg = g.derivative(1);
        let sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g,
            dg,
            clear: 1e-14,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let eps = 1e-15;
        let b = Bern {
            du: 2,
            dv: 0,
            c: vec![3.0 / 128.0 * eps, -17.0 / 128.0 * eps, 91.0 / 128.0 * eps],
        };
        let mut events = Vec::new();
        assert_eq!(
            solve_gb(
                &sweep,
                &b,
                64.0 * f64::EPSILON * b.max_abs(),
                0,
                &mut events
            ),
            PlaneSolve::Resolved
        );
        assert!(
            events.iter().any(|ev| ev.contains(0.125, 1e-11)),
            "missing root 1/8 in {events:?}"
        );
        assert!(
            events.iter().any(|ev| ev.contains(0.1875, 1e-11)),
            "missing root 3/16 in {events:?}"
        );

        let mut noisy = Vec::new();
        assert_ne!(
            solve_gb(&sweep, &b, 1e-14, 0, &mut noisy),
            PlaneSolve::Resolved,
            "noise-dominated b must NOT return Resolved and drop roots: {noisy:?}"
        );
    }

    /// Doot Round 7a-verify #1: `g = t - 1/2` (internal dyadic split line) and
    /// `g = t` (outer boundary edge) with `b = (s - 1/8)^2 - (1/32)^2` must
    /// certify BOTH roots `3/32` and `5/32` under normal budget, and MUST return
    /// `None` (`Unresolved`) when subdivision budget is exhausted — never 3
    /// fallback probes.
    #[test]
    fn doot_r7v_split_line_and_forced_budget_stop() {
        // b(s) = (s - 1/8)^2 - (1/32)^2 = s^2 - s/4 + 15/1024; Bernstein on [0, 1]:
        // c0 = 15/1024, c1 = 15/1024 - 1/8 = -113/1024, c2 = 15/1024 - 1/4 + 1 = 783/1024.
        let b = Bern {
            du: 2,
            dv: 0,
            c: vec![15.0 / 1024.0, -113.0 / 1024.0, 783.0 / 1024.0],
        };
        let clear_b = 64.0 * f64::EPSILON * b.max_abs();
        for g in [
            // Internal dyadic split line v = 0.5, degree (1, 1) so 2D solver runs.
            Bern {
                du: 1,
                dv: 1,
                c: vec![-0.5, 0.5, -0.5, 0.5],
            },
            // Outer boundary edge v = 0.0, degree (1, 1) so 2D solver runs.
            Bern {
                du: 1,
                dv: 1,
                c: vec![0.0, 1.0, 0.0, 1.0],
            },
        ] {
            let dg = g.derivative(1);
            let sweep = Sweep {
                cell_s: (0.0, 1.0),
                cell_t: (0.0, 1.0),
                g,
                dg,
                clear: 1e-14,
                dir: 0,
                x0: 0.0,
                x1: 1.0,
                bracket: Bracket::Whole,
                from_zero_edge: false,
            };
            let mut events = Vec::new();
            assert_eq!(
                solve_gb(&sweep, &b, clear_b, 0, &mut events),
                PlaneSolve::Resolved,
                "expected certified resolution"
            );
            assert!(
                events.iter().any(|ev| ev.contains(3.0 / 32.0, 1e-11)),
                "missing root 3/32 in {events:?}"
            );
            assert!(
                events.iter().any(|ev| ev.contains(5.0 / 32.0, 1e-11)),
                "missing root 5/32 in {events:?}"
            );

            let mut forced = Vec::new();
            assert_eq!(
                solve_gb_with_budget(&sweep, &b, clear_b, 0, &mut forced, 1),
                PlaneSolve::Unresolved,
                "forced budget exhaustion must return Unresolved, got {forced:?}"
            );
        }
    }

    /// Doot Round 7a #1b: `g = y - 1/2`, `b = x + 2^-45` has its root strictly
    /// outside `[0, 1]^2`; Newton + Krawczyk must exclude it without clamping
    /// a fake in-box event at `x = 0`.
    #[test]
    fn doot_r7_out_of_box_root_is_excluded_without_clamping() {
        let g = Bern {
            du: 0,
            dv: 1,
            c: vec![-0.5, 0.5],
        };
        let dg = g.derivative(1);
        let sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g,
            dg,
            clear: 1e-14,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let off = det::powi(2.0, -45);
        let b = Bern {
            du: 1,
            dv: 0,
            c: vec![off, 1.0 + off],
        };
        let mut events = Vec::new();
        assert_eq!(
            solve_gb(&sweep, &b, 64.0 * f64::EPSILON, 0, &mut events),
            PlaneSolve::Resolved
        );
        assert!(
            events.is_empty(),
            "out-of-box root x = -2^-45 invented in-box event(s): {events:?}"
        );
    }

    /// Doot Round 7a #2: a flat piece `P(s, t) = (s, t, 0)` pierced twice by a
    /// shallow parabolic edge `E(u) = (u, 1/2, eps*((2u - 1)^2 - 1/4))` in one
    /// box must recover BOTH hits `u = 1/4` and `u = 3/4`.
    #[test]
    fn doot_r7_two_hit_curved_edge_in_one_box_finds_both_roots() {
        let piece = flat_piece();
        let g = Bern {
            du: 0,
            dv: 1,
            c: vec![-0.5, 0.5],
        };
        let dg = g.derivative(1);
        let sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g,
            dg,
            clear: 1e-14,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let eps = 1e-3;
        let edge: Vec<H> = vec![
            [0.0, 0.5, 0.75 * eps, 1.0],
            [0.5, 0.5, -1.25 * eps, 1.0],
            [1.0, 0.5, 0.75 * eps, 1.0],
        ];
        let edge_box = curve_hull(&edge).bounds;
        let mut events = Vec::new();
        let mut coinc = EdgeCoinc::None;
        assert!(solve_edge_sweep(
            &piece,
            &sweep,
            &edge,
            None,
            [0.0; 4],
            &edge_box,
            1.0,
            true,
            None,
            true,
            1e-12,
            FieldError::BernsteinCoef(sweep.clear),
            None,
            0,
            &mut events,
            &mut coinc,
        )
        .is_some());
        assert!(
            events.iter().any(|ev| ev.contains(0.25, 1e-11)),
            "missing first hit u = 0.25 in {events:?}"
        );
        assert!(
            events.iter().any(|ev| ev.contains(0.75, 1e-11)),
            "missing second hit u = 0.75 in {events:?}"
        );
    }

    /// Regression: a midline linear sweep `g(s, t) = t - 0.5` (`du = 0, dv = 1`)
    /// is NOT an edge sweep (`t = 0` or `t = 1`); solving against `b(s, t) = s - t`
    /// must find `s = 0.5`, never `b(s, 1.0) = 0 -> s = 1.0`.
    #[test]
    fn midline_linear_sweep_is_not_misread_as_edge_sweep() {
        let g = Bern {
            du: 0,
            dv: 1,
            c: vec![-0.5, 0.5],
        };
        let dg = g.derivative(1);
        let sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g,
            dg,
            clear: 1e-14,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        // b(s, t) = s - t: c(0,0)=0, c(0,1)=-1, c(1,0)=1, c(1,1)=0.
        let b = Bern {
            du: 1,
            dv: 1,
            c: vec![0.0, -1.0, 1.0, 0.0],
        };
        let mut events = Vec::new();
        assert_eq!(
            solve_gb(&sweep, &b, 64.0 * f64::EPSILON, 0, &mut events),
            PlaneSolve::Resolved
        );
        assert!(
            events.iter().any(|ev| ev.contains(0.5, 1e-11)),
            "expected root s = 0.5 for g = t - 0.5, b = s - t, got {events:?}"
        );
        assert!(
            events.iter().all(|ev| ev.contains(0.5, 1e-9)),
            "unexpected spurious root(s) in {events:?}"
        );
    }

    /// Regression: `certified_1d_roots` must account for `clear / min|b'|`
    /// perturbation error on shallow crossings rather than returning 4*eps, and
    /// must refuse (`None`) when that uncertainty exceeds `1e-9`.
    #[test]
    fn certified_1d_roots_accounts_for_shallow_slope_perturbation() {
        // q(x) = 1e-4 * (x - 0.5) on [0, 1] -> Bernstein [-5e-5, 5e-5], slope 1e-4.
        // With clear = 1e-14, perturbation error is clear / 1e-4 = 1e-10 (accepted with bound >= 1e-10).
        let ok = certified_1d_roots(&[-5e-5, 5e-5], 1e-14).expect("should certify at err 1e-10");
        assert_eq!(ok.len(), 1);
        assert!((ok[0].0 - 0.5).abs() < 1e-14);
        assert!(
            ok[0].1 >= 9.9e-11,
            "MVT error bound must cover clear / |b'| >= 1e-10, got {}",
            ok[0].1
        );

        // q(x) = 1e-6 * (x - 0.5) with clear = 1e-14 -> uncertainty 1e-8 > 1e-9 -> must refuse!
        assert!(
            certified_1d_roots(&[-5e-7, 5e-7], 1e-14).is_none(),
            "shallow crossing with clear/|b'| = 1e-8 > 1e-9 must fall back (`None`)"
        );
    }

    /// Doot Round 7c #1: `p(t) = (t - 5/16)^2 - 2^-40` with `clear = 2^-33` has
    /// TWO real crossings at `5/16 ± 2^-20`; `certified_1d_roots` MUST return
    /// `None` (`Unresolved`), NEVER collapsing the cluster into 1 merged event.
    #[test]
    fn doot_r7c_1d_double_crossing_not_collapsed() {
        // p(t) = t^2 - (5/8) t + (25/256 - 2^-40) in degree-2 Bernstein on [0, 1]:
        // c0 = p(0) = 25/256 - 2^-40
        // c1 = c0 - 5/16 = -55/256 - 2^-40
        // c2 = p(1) = 121/256 - 2^-40
        let d = det::powi(2.0, -40);
        let c = [25.0 / 256.0 - d, -55.0 / 256.0 - d, 121.0 / 256.0 - d];
        let clear = det::powi(2.0, -33);
        assert!(
            certified_1d_roots(&c, clear).is_none(),
            "two unresolved crossings within clear must return None, not 1 merged event"
        );
    }

    /// Doot Round 7c #2: translating by `T = 2^40` must NEVER retire two genuine
    /// crossings of `C(l) = (T + l, (l - 1/4)(l - 3/8)/8, 0)` against
    /// `E(t) = (T - 1 + 3t, 0, 0)` as "collinear, handled".
    #[test]
    fn doot_r7c_translated_near_collinear_finds_both_crossings() {
        let t_off = det::powi(2.0, 40);
        // y(l) = (l^2 - 5/8 l + 3/32)/8 -> Bernstein on [0, 1]:
        // y0 = 3/256, y1 = (3/32 - 5/16)/8 = -7/256, y2 = (1 - 5/8 + 3/32)/8 = 15/256.
        let c_edge: Vec<H> = vec![
            [t_off, 3.0 / 256.0, 0.0, 1.0],
            [t_off + 0.5, -7.0 / 256.0, 0.0, 1.0],
            [t_off + 1.0, 15.0 / 256.0, 0.0, 1.0],
        ];
        let edge: Vec<H> = vec![[t_off - 1.0, 0.0, 0.0, 1.0], [t_off + 2.0, 0.0, 0.0, 1.0]];
        let mut events = Vec::new();
        let mut coinc = EdgeCoinc::None;
        assert!(
            solve_edge_curve_curve(
                None,
                &c_edge,
                None,
                [0.0; 4],
                &edge,
                None,
                [0.0; 4],
                1.0,
                None,
                3.0,
                1e-12,
                0,
                &mut events,
                &mut coinc,
            )
            .is_some(),
            "translated curve-curve solve should certify both crossings even with min_stretch = 1.0"
        );
        assert!(
            events.iter().any(|ev| ev.contains(0.25, 1e-9)),
            "missing crossing l = 0.25 at T = 2^40 in {events:?}"
        );
        assert!(
            events.iter().any(|ev| ev.contains(0.375, 1e-9)),
            "missing crossing l = 0.375 at T = 2^40 in {events:?}"
        );

        // Sliver guard: a `1e-14`-wide partner (`min_stretch = 1e-14`) with a `1e-14`
        // bump across `edge` must NEVER be swallowed into `curves_within_margin_strip`
        // or `collinear_line_overlap_events`.
        let bump = 1e-14;
        let sliver_c: Vec<H> = vec![
            [0.0, -0.5 * bump, 0.0, 1.0],
            [0.5, 1.5 * bump, 0.0, 1.0],
            [1.0, -0.5 * bump, 0.0, 1.0],
        ];
        let sliver_e: Vec<H> = vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]];
        assert!(
            !curves_within_margin_strip(&sliver_c, &sliver_e, 1e-14),
            "1e-14 bump on a 1e-14 sliver must NOT be accepted as inside the margin strip"
        );
        let mut s_ev = Vec::new();
        assert_eq!(
            collinear_line_overlap_events(
                &sliver_c, &sliver_e, 0.0, 0.0, 1e-14, true, 0, &mut s_ev
            ),
            Some(false),
            "1e-14 bump on a 1e-14 sliver must NOT be classified as collinear"
        );
    }

    /// Doot Round 7d #3 + Round 7e #4: non-monotone `[-2, 1, 1, 0, -0.1] * clear` MUST be
    /// rejected by `monotone_endpoint_touch_bracket`, and overlapping brackets from the same
    /// carrier (interior or endpoint) MUST be refused (`None`) by `cluster_sweep_events`.
    #[test]
    fn doot_r7d_nonmonotone_fold_rejected_and_overlapping_sweep_brackets_refused() {
        let clear = 1e-13;
        let non_mono = [-2.0 * clear, 1.0 * clear, 1.0 * clear, 0.0, -0.1 * clear];
        assert!(
            monotone_endpoint_touch_bracket(&non_mono, clear).is_none(),
            "non-monotone polynomial must NEVER pass monotone_endpoint_touch_bracket"
        );

        let overlap = vec![
            SweepEvent::around(0.5, 1e-7, 0, false),
            SweepEvent::around(0.5 + 5e-8, 1e-7, 0, false),
        ];
        assert!(
            cluster_sweep_events(overlap).is_none(),
            "overlapping brackets from the same carrier must be refused as unresolved"
        );

        let end_overlap = vec![
            SweepEvent::around(0.0, 1e-7, 0, false),
            SweepEvent::around(5e-8, 1e-7, 0, false),
        ];
        assert!(
            cluster_sweep_events(end_overlap).is_none(),
            "overlapping same-carrier brackets at endpoint 0.0 must be refused as unresolved"
        );
    }

    /// Doot Round 7e #2: on flat target `[0, 1]^2` with open boundary `x = 0`, a sweep with
    /// normalized margin `m(l) = -2^-41 - 2^-35 (l - 1/4)^2` never hits `0`, is outside at
    /// `l = 0.5`, and is strictly negative (`-2^-41 < 0`) at `l = 1/4`. Under the unified
    /// zero-margin policy (`m >= 0`), `Emit::emit` classifies `m(l) < 0` consistently as
    /// outside (`Some(vec![])`), and refuses (`None`) when `m(l) == 0` is unresolved!
    #[test]
    fn doot_r7e_negative_margin_sweep_consistent_with_zero_boundary() {
        let target_patch = Patch {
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
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let target_pieces = target_patch.bezier_pieces(1).unwrap();
        let side = Side::with_pieces(&target_patch, 1, target_pieces).unwrap();
        let carriers = side.boundary_carriers();
        let spacing = Spacing {
            max_step: 0.25,
            max_sag: 0.01,
        };

        // Construct quadratic strip A(s, t) = (x(t) + (s - 0.5), t, 0) whose midline s = 0.5
        // has x(t) = -2^-41 - 2^-35 (t - 1/4)^2 on t ∈ [0, 1].
        // Power basis of x(t) = (-2^-41 - 2^-35/16) + (2^-35/2) t - 2^-35 t^2.
        // Degree-2 Bernstein coeffs: b0 = c0, b1 = c0 + c1/2, b2 = c0 + c1 + c2.
        let a0 = -det::powi(2.0, -41);
        let a2 = -det::powi(2.0, -35);
        let c0 = a0 + a2 / 16.0;
        let c1 = -0.5 * a2;
        let c2 = a2;
        let bx = [c0, c0 + 0.5 * c1, c0 + c1 + c2];
        let by = [0.0, 0.5, 1.0];
        let mut poles_a = Vec::with_capacity(6);
        for s_off in [-0.5_f64, 0.5_f64] {
            for j in 0..3 {
                poles_a.push([bx[j] + s_off, by[j], 0.0, 1.0]);
            }
        }
        let piece_a = Piece::new(0, 0.0, 1.0, 0.0, 1.0, 1, 2, poles_a, [false, false]);
        // Sweep along t (dir = 1) at s = 0.5: g(s, t) = s - 0.5.
        let g = Bern {
            du: 1,
            dv: 0,
            c: vec![-0.5, 0.5],
        };
        let dg = g.derivative(0);
        let sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g,
            dg,
            clear: 1e-15,
            dir: 1,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let emit = Emit::new(
            &piece_a,
            &side,
            true,
            &spacing,
            None,
            None,
            None,
            None,
            Some((&sweep.g, 1.0, Some(0.0))),
            &carriers,
            1e-12,
        );
        // Under the exact zero-margin policy, the entire sweep has m(l) <= -2^-41 < 0:
        // both peak (l = 1/4) and midpoint (l = 1/2) are outside -> empty arcs cleanly.
        let runs = emit
            .emit(&sweep, false, false)
            .expect("strictly negative sweep resolves as outside");
        assert!(
            runs.is_empty(),
            "sweep strictly outside x=0 (m <= -2^-41) must emit 0 runs, got {}",
            runs.len()
        );
        // Verify placement at l = 1/4 itself is ALSO strictly outside under zero-margin policy.
        assert!(
            emit.place_inside(&sweep, 0.25, None, [false; 4]).is_none(),
            "l = 1/4 (m = -2^-41 < 0) must NOT be accepted inside under exact zero-margin policy"
        );
    }

    /// Doot Round 7e #3: regular injective patch `B(u, v) = (u, v(v - 4u + 5/4), u^2 + v)`
    /// on `[0, 1]^2` has its `v = 0` edge in `y = 0` (promoted to a `PlaneCarrier` with
    /// retained `fallback_edges`). The other branch `v = 4u - 5/4` lies inside `y = 0` the
    /// whole way and enters `B` at `u = 5/16` (exiting `v = 1` at `u = 9/16`). `Emit::emit`
    /// MUST fall back from the coplanar plane carrier to `fallback_edges`, isolate `u = 5/16`,
    /// and emit only the in-domain arc `[5/16, 9/16]`!
    #[test]
    fn doot_r7e_coplanar_branch_hits_finite_edge_in_carrier_plane() {
        // Degree (1, 2) Bézier poles of B(u, v) = (u, v^2 + (5/4 - 4u) v, u^2 + v) — wait:
        // u^2 is degree 2 in u, so use degree (2, 2) on [0, 1]^2:
        // x(u, v) = u        -> B_u = [0, 1/2, 1]
        // y(u, v) = v^2 + (5/4 - 4u) v:
        //   At v-basis [1, v, v^2] -> B_v = [0, 0, 1] for v^2, [0, 1/2, 1] for v.
        //   At u-basis: 5/4 - 4u -> B_u = [5/4, -3/4, -11/4].
        // z(u, v) = u^2 + v  -> u^2: B_u = [0, 0, 1]; v: B_v = [0, 1/2, 1].
        let bu_u = [0.0_f64, 0.5, 1.0];
        let bu_u2 = [0.0_f64, 0.0, 1.0];
        let bu_lin = [1.25_f64, -0.75, -2.75];
        let bv_v = [0.0_f64, 0.5, 1.0];
        let bv_v2 = [0.0_f64, 0.0, 1.0];
        let mut poles_b = Vec::with_capacity(9);
        for i in 0..3 {
            for j in 0..3 {
                poles_b.push([bu_u[i], bv_v2[j] + bu_lin[i] * bv_v[j], bu_u2[i] + bv_v[j]]);
            }
        }
        let patch_b = Patch {
            u_degree: 2,
            v_degree: 2,
            u_count: 3,
            v_count: 3,
            poles: poles_b,
            weights: None,
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces_b = patch_b.bezier_pieces(1).unwrap();
        let side_b = Side::with_pieces(&patch_b, 1, pieces_b).unwrap();
        let carriers = side_b.boundary_carriers();
        // Verify `v = 0` (`y = 0`) was promoted to a PlaneCarrier WITH fallback_edges retained!
        assert!(
            carriers
                .planes
                .iter()
                .any(|pc| pc.normal == [0.0, 1.0, 0.0] && !pc.fallback_edges.is_empty()),
            "v = 0 edge in y = 0 should become a PlaneCarrier retaining its finite fallback edge"
        );

        // Piece A lies in the plane y = 0, parameterized so t = 0.5 traces the exact branch
        // `(u, 0, u^2 + 4u - 5/4)` for `u = s ∈ [0, 1]`, with `z(s, t) = s^2 + 4s - 5/4 + (t - 0.5)`.
        // Degree (2, 1) Bernstein in (s, t):
        //   s^2 + 4s - 5/4 -> c0 = -5/4, c1 = -5/4 + 2 = 3/4, c2 = -5/4 + 4 + 1 = 15/4.
        let bz_branch = [-1.25_f64, 0.75, 3.75];
        let mut poles_a = Vec::with_capacity(6);
        for i in 0..3 {
            poles_a.push([bu_u[i], 0.0, bz_branch[i] - 0.5, 1.0]);
            poles_a.push([bu_u[i], 0.0, bz_branch[i] + 0.5, 1.0]);
        }
        let piece_a = Piece::new(0, 0.0, 1.0, 0.0, 1.0, 2, 1, poles_a, [false, false]);
        let g = Bern {
            du: 0,
            dv: 1,
            c: vec![-0.5, 0.5],
        };
        let dg = g.derivative(1);
        let sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g,
            dg,
            clear: 1e-15,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let spacing = Spacing {
            max_step: 0.1,
            max_sag: 0.01,
        };
        let emit = Emit::new(
            &piece_a,
            &side_b,
            true,
            &spacing,
            None,
            None,
            None,
            None,
            Some((&sweep.g, 1.0, Some(0.0))),
            &carriers,
            1e-12,
        );
        let runs = emit.emit(&sweep, false, false).expect(
            "coplanar branch hitting finite edge v=0 must resolve via PlaneCarrier fallback",
        );
        assert_eq!(runs.len(), 1, "expected exactly 1 inside arc [5/16, 9/16]");
        let (arc, is_exact) = &runs[0];
        assert!(*is_exact, "coplanar branch must certify exact Inside");
        let u_first = arc.first().unwrap().a.u;
        let u_last = arc.last().unwrap().a.u;
        assert!(
            (u_first - 5.0 / 16.0).abs() < 1e-8 && (u_last - 9.0 / 16.0).abs() < 1e-8,
            "coplanar branch must enter at u = 5/16 (0.3125) and exit at u = 9/16 (0.5625), got [{u_first}, {u_last}]"
        );
    }

    /// Doot Round 7e #4: rigorous Bernstein valley enclosure in `Sweep::owns_branch_box`
    /// MUST NOT miss an interior peak `V(l) = 0.6 - 20(l - 0.55)^2` on `[0.4, 0.6]` where
    /// three probes at `0.4, 0.5, 0.6` stay below `y = 0.58`.
    #[test]
    fn doot_r7e_valley_enclosure_does_not_miss_interior_peak() {
        // valley.g(s, t) = t - (0.6 - 20(s - 0.55)^2) = t + 20 s^2 - 22 s + 5.45.
        // Degree (2, 1) Bernstein:
        //   f(s) = 20 s^2 - 22 s + 5.45 -> c0 = 5.45, c1 = 5.45 - 11 = -5.55, c2 = 5.45 - 22 + 20 = 3.45.
        //   At t = 0: [5.45, -5.55, 3.45]; at t = 1: [6.45, -4.55, 4.45].
        let vg = Bern {
            du: 2,
            dv: 1,
            c: vec![5.45, 6.45, -5.55, -4.55, 3.45, 4.45],
        };
        let vdg = vg.derivative(1);
        let valley = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g: vg.clone(),
            dg: vdg,
            clear: 1e-14,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let below_sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g: vg.clone(),
            dg: vg,
            clear: 1e-14,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Below(Box::new(valley)),
            from_zero_edge: false,
        };
        assert!(
            below_sweep.owns_branch_box(0.5, 0.1, 0.58, 1e-12),
            "valid below-valley root at y = 0.58 under peak V(0.55) = 0.60 must NOT be dropped"
        );
        assert!(
            !below_sweep.owns_branch_box(0.5, 0.1, 0.65, 1e-12),
            "root strictly above valley peak max V = 0.60 at y = 0.65 should be excluded"
        );
    }

    /// Doot Round 7e #4: `push_certified_local_root` MUST compare full multi-coordinate root
    /// boxes (never just the 1D sweep-axis projection) and MUST NEVER union uniqueness boxes.
    #[test]
    fn doot_r7e_full_box_root_identity_never_merges_disjoint_roots_or_unions_uniqueness() {
        let mut local: Vec<LocalRootRecord> = Vec::new();
        // Two roots with IDENTICAL sweep projection [0.5, 0.501], but disjoint first coordinate!
        push_certified_local_root(
            &mut local,
            SweepEvent::around(0.5005, 0.0005, 0, false),
            [(0.1, 0.101), (0.5, 0.501), (0.0, 0.0)],
            [(0.0, 0.2), (0.4, 0.6), (0.0, 0.0)],
        );
        push_certified_local_root(
            &mut local,
            SweepEvent::around(0.5005, 0.0005, 0, false),
            [(0.8, 0.801), (0.5, 0.501), (0.0, 0.0)],
            [(0.7, 0.9), (0.4, 0.6), (0.0, 0.0)],
        );
        assert_eq!(
            local.len(),
            2,
            "disjoint full root boxes with identical sweep projection MUST NOT be merged"
        );
        let events: Vec<SweepEvent> = local.into_iter().map(|r| r.ev).collect();
        assert!(
            cluster_sweep_events(events).is_none(),
            "two distinct same-carrier roots with overlapping sweep brackets must be refused"
        );

        // Two overlapping detections of the same root at (0.5, 0.5) must NOT union their
        // uniqueness boxes into [0.0, 1.0] to swallow a third root at (0.9, 0.9).
        let mut local2: Vec<LocalRootRecord> = Vec::new();
        push_certified_local_root(
            &mut local2,
            SweepEvent::around(0.5, 0.001, 0, false),
            [(0.499, 0.501), (0.499, 0.501), (0.0, 0.0)],
            [(0.0, 0.6), (0.0, 0.6), (0.0, 0.0)],
        );
        push_certified_local_root(
            &mut local2,
            SweepEvent::around(0.5, 0.001, 0, false),
            [(0.4995, 0.5005), (0.4995, 0.5005), (0.0, 0.0)],
            [(0.4, 0.8), (0.4, 0.8), (0.0, 0.0)],
        );
        assert_eq!(
            local2.len(),
            1,
            "same root certified inside one uniqueness box should merge"
        );
        assert_eq!(
            local2[0].orig_uniqs.len(),
            2,
            "uniqueness boxes must be stored separately, never unioned into a wider box"
        );
    }

    /// Doot Round 7f #2: `A(x, y) = (x, y, 0)` on `[0, 1] × [-1, 1]` and
    /// `B(u, v) = (u, v, k(v + δ))` on `[0, 1]^2` (`v >= 0`, `k = δ = 2^-20`).
    /// A surrogate Taylor separation `raw_g(x, y) = k(y - δ)` with uniform error band
    /// `band = 2 k δ` puts its surrogate zero at `y = +δ` (inside `B`, ray gap `2kδ`),
    /// whereas the true intersection is at `y = -δ` (outside `B`). `classify_gap_point`
    /// MUST carry the full iso-line shift enclosure from `raw_g` + `band` (and 3×3
    /// existence check) and NEVER certify `Inside`.
    #[test]
    fn doot_r7f_taylor_surrogate_shift_never_certifies_outside_as_inside() {
        let k = det::powi(2.0, -20);
        let delta = det::powi(2.0, -20);
        // Piece A: (s, 2*t - 1, 0) for (s, t) ∈ [0, 1]^2 (so y = 2*t - 1 ∈ [-1, 1]).
        let piece_a = Piece::new(
            0,
            0.0,
            1.0,
            -1.0,
            1.0,
            1,
            1,
            vec![
                [0.0, -1.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [1.0, -1.0, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
            ],
            [false, false],
        );
        // Patch B: (u, v, k*(v + delta)) on [0, 1]^2.
        let patch_b = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.0, 0.0, k * delta],
                [0.0, 1.0, k * (1.0 + delta)],
                [1.0, 0.0, k * delta],
                [1.0, 1.0, k * (1.0 + delta)],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces_b = patch_b.bezier_pieces(1).unwrap();
        let piece_b = pieces_b[0].clone_shallow();
        let side_b = Side::with_pieces(&patch_b, 1, pieces_b).unwrap();
        // Surrogate Taylor separation on piece A: raw_g(s, t) = k * ((2t - 1) - delta).
        // Surrogate zero is at y = +delta (t = 0.5 * (1 + delta)).
        let raw_g = Bern {
            du: 0,
            dv: 1,
            c: vec![k * (-1.0 - delta), k * (1.0 - delta)],
        };
        let band = 2.0 * k * delta;
        let dg = raw_g.derivative(1);
        let sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g: raw_g.clone(),
            dg,
            clear: band,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let spacing = Spacing {
            max_step: 0.1,
            max_sag: 0.01,
        };
        let carriers = side_b.boundary_carriers();
        let emit = Emit::new(
            &piece_a,
            &side_b,
            true,
            &spacing,
            Some([0.0, 1.0, 0.0, 1.0]),
            Some((&piece_b, [0.0, 0.0, 1.0])),
            None,
            None,
            Some((&raw_g, raw_g.max_abs(), Some(band))),
            &carriers,
            1e-12,
        );
        let cls = emit.classify_gap_point(&sweep, 0.5, [false; 4], &[], [false; 4], false);
        assert!(
            cls != MarginClass::Inside,
            "surrogate at y=+δ with band=2kδ (true hit at y=-δ outside B) MUST NEVER classify Inside"
        );
    }

    /// Doot Round 7g #1 + Round 7h #1b: exact contract fixture `A = (x, y, 0)`,
    /// `B = (u, v, (v - 1/2)^2 + δ)`, tested for BOTH `δ = 2^-20` AND `δ = 2^-54`
    /// (all three Bernstein z controls remain exact in f64), surrogate `raw_g = (v - 1/2)^2`
    /// with valid value error `band = δ`, queried at `p = (1/2, 1/2, 0)`.
    /// A and B are disjoint (`z_B >= δ > 0`): `classify_gap_point` MUST NEVER classify
    /// `Inside` (nor `ToleranceContact` on local fields)!
    #[test]
    fn doot_r7g_off_surface_parabola_ball_witness_never_certifies_inside() {
        for exp in [-20_i32, -54_i32] {
            let delta = det::powi(2.0, exp);
            let piece_a = Piece::new(
                0,
                0.0,
                1.0,
                0.0,
                1.0,
                1,
                1,
                vec![
                    [0.0, 0.0, 0.0, 1.0],
                    [0.0, 1.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0, 1.0],
                    [1.0, 1.0, 0.0, 1.0],
                ],
                [false, false],
            );
            // `(v - 1/2)^2 + delta` in degree-2 Bernstein on [0, 1]: controls `[1/4 + d, -1/4 + d, 1/4 + d]`.
            let bz = [0.25 + delta, -0.25 + delta, 0.25 + delta];
            let mut poles_b = Vec::with_capacity(6);
            for &u in &[0.0_f64, 1.0] {
                for (&v, &z) in [0.0_f64, 0.5, 1.0].iter().zip(&bz) {
                    poles_b.push([u, v, z]);
                }
            }
            let patch_b = Patch {
                u_degree: 1,
                v_degree: 2,
                u_count: 2,
                v_count: 3,
                poles: poles_b,
                weights: None,
                u_knots: vec![0.0, 0.0, 1.0, 1.0],
                v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                analytic: None,
            };
            let pieces_b = patch_b.bezier_pieces(1).unwrap();
            let piece_b = pieces_b[0].clone_shallow();
            let side_b = Side::with_pieces(&patch_b, 1, pieces_b).unwrap();
            let raw_g = Bern {
                du: 0,
                dv: 2,
                c: vec![0.25, -0.25, 0.25],
            };
            let dg = raw_g.derivative(1);
            let ddg = dg.derivative(1);
            let sweep = Sweep {
                cell_s: (0.0, 1.0),
                cell_t: (0.0, 1.0),
                g: dg,
                dg: ddg,
                clear: delta,
                dir: 0,
                x0: 0.0,
                x1: 1.0,
                bracket: Bracket::Whole,
                from_zero_edge: false,
            };
            let spacing = Spacing {
                max_step: 0.1,
                max_sag: 0.01,
            };
            let carriers = side_b.boundary_carriers();
            let emit = Emit::new(
                &piece_a,
                &side_b,
                true,
                &spacing,
                Some([0.0, 1.0, 0.0, 1.0]),
                Some((&piece_b, [0.0, 0.0, 1.0])),
                None,
                None,
                Some((&raw_g, raw_g.max_abs(), Some(delta))),
                &carriers,
                1e-12,
            );
            for allow_tol in [false, true] {
                let cls =
                    emit.classify_gap_point(&sweep, 0.5, [false; 4], &[], [false; 4], allow_tol);
                assert!(
                    cls != MarginClass::Inside && cls != MarginClass::ToleranceContact,
                    "disjoint parabola δ=2^{exp} (allow_tol={allow_tol}) MUST NEVER classify Inside or ToleranceContact, got {cls:?}"
                );
            }
        }
    }

    /// Doot Round 7h #1 & #2: zero-containing ray, strip-edge, and closed-seam enclosures
    /// MUST NEVER authorize exact `MarginClass::Inside`:
    /// 1. Unit-weight bilinear patches `A(s, t) = (s, t, 0)` and `B(u, v) = (u, v, 2^-60)`:
    ///    `certify_ray_at_point_domain` returns strictly positive `λ_ivl.0 > 0` (`0 ∉ λ_ivl`),
    ///    and exact `classify_gap_point(..., false)` rejects `Inside` (proving `Outside`).
    /// 2. Two straight rims separated normally by `2^-60` with `strip_coincident_edges`:
    ///    `certify_exact_coincident_edge_in_domain` returns `false`, exact
    ///    `classify_gap_point(..., false)` proves `Outside`, and even in explicit tolerance
    ///    mode `classify_gap_point(..., true)` NEVER returns exact `MarginClass::Inside`.
    /// 3. Closed periodic seam separated normally by `2^-60`: exact
    ///    `classify_gap_point(..., false)` NEVER returns `Inside`.
    #[test]
    fn doot_r7h_ray_strip_and_seam_enclosures_never_certify_exact_inside() {
        let off = det::powi(2.0, -60);
        let piece_a = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
            ],
            [false, false],
        );
        let patch_b = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.0, 0.0, off],
                [0.0, 1.0, off],
                [1.0, 0.0, off],
                [1.0, 1.0, off],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces_b = patch_b.bezier_pieces(1).unwrap();
        let side_b = Side::with_pieces(&patch_b, 1, pieces_b).unwrap();

        // 1. Direct ray-Krawczyk helper check on exact A=(1/2, 1/2, 0), B=(u, v, 2^-60).
        let pa_ivl = piece_a.eval_ivl(0.5, 0.5).unwrap();
        let (_, _, lam_ivl) = side_b
            .certify_ray_at_point_domain((0.5, 0.5), [0.0, 0.0, 1.0], pa_ivl)
            .expect("exact bilinear ray solve should contract");
        assert!(
            lam_ivl.0 > 0.0,
            "A=(s,t,0) vs B=(u,v,2^-60) ray λ interval must exclude 0, got {lam_ivl:?}"
        );

        let g_mid = Bern {
            du: 0,
            dv: 1,
            c: vec![-0.5, 0.5],
        };
        let dg_mid = g_mid.derivative(1);
        let sweep_mid = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g: g_mid.clone(),
            dg: dg_mid,
            clear: 1e-15,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let spacing = Spacing {
            max_step: 0.1,
            max_sag: 0.01,
        };
        let carriers = side_b.boundary_carriers();
        let emit = Emit::new(
            &piece_a,
            &side_b,
            true,
            &spacing,
            None,
            None,
            None,
            None,
            Some((&g_mid, 1.0, Some(0.0))),
            &carriers,
            1e-12,
        );
        let cls_ray = emit.classify_gap_point(&sweep_mid, 0.5, [false; 4], &[], [false; 4], false);
        assert_eq!(
            cls_ray,
            MarginClass::Outside,
            "disjoint planes offset by 2^-60 must be proved Outside (never Inside), got {cls_ray:?}"
        );

        // 2. Straight rims separated normally by 2^-60 with strip flag set (not exact).
        let g_edge = Bern {
            du: 1,
            dv: 0,
            c: vec![0.0, 1.0],
        };
        let sweep_edge = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g: g_edge.clone(),
            dg: Bern {
                du: 0,
                dv: 0,
                c: vec![1.0],
            },
            clear: 1e-15,
            dir: 1,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: true,
        };
        assert!(
            !side_b.certify_exact_coincident_edge_in_domain(
                &piece_a,
                (0.0, 0.5),
                None,
                [false; 4],
                &[],
            ),
            "non-exact strip edge must NEVER pass certify_exact_coincident_edge_in_domain"
        );
        // Even if an attacker passed a non-coincident span index, exact common-scale identity rejects it.
        assert!(
            !side_b.certify_exact_coincident_edge_in_domain(
                &piece_a,
                (0.0, 0.5),
                None,
                [true, false, false, false],
                &[(0, 0)],
            ),
            "2^-60 offset span must NEVER pass certify_exact_coincident_edge_in_domain"
        );
        let emit_edge = Emit::new(
            &piece_a,
            &side_b,
            true,
            &spacing,
            None,
            None,
            None,
            None,
            Some((&g_edge, 1.0, Some(0.0))),
            &carriers,
            1e-12,
        );
        let cls_strip = emit_edge.classify_gap_point(
            &sweep_edge,
            0.5,
            [false; 4],
            &[],
            [true, false, false, false],
            false,
        );
        assert_eq!(
            cls_strip,
            MarginClass::Outside,
            "2^-60 offset rims under exact mode must be Outside (never Inside), got {cls_strip:?}"
        );
        let cls_strip_tol = emit_edge.classify_gap_point(
            &sweep_edge,
            0.5,
            [false; 4],
            &[],
            [true, false, false, false],
            true,
        );
        assert_ne!(
            cls_strip_tol,
            MarginClass::Inside,
            "strip-tolerance probe must NEVER return exact MarginClass::Inside"
        );

        // 3. Closed periodic seam separated normally by 2^-60: exact mode MUST NOT return Inside.
        let cyl = crate::patches::shapes::cylinder(
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
            [0.0, 360.0],
            [0.0, 1.0],
        );
        let cyl_pieces = cyl.bezier_pieces(1).unwrap();
        let side_cyl = Side::with_pieces(&cyl, 1, cyl_pieces).unwrap();
        let plane_seam = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [1.0 + off, -0.5, 0.0, 1.0],
                [1.0 + off, -0.5, 1.0, 1.0],
                [1.0 + off, 0.5, 0.0, 1.0],
                [1.0 + off, 0.5, 1.0, 1.0],
            ],
            [false, false],
        );
        let g_seam = Bern {
            du: 1,
            dv: 0,
            c: vec![-0.5, 0.5],
        };
        let sweep_seam = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g: g_seam.clone(),
            dg: g_seam.derivative(0),
            clear: 1e-15,
            dir: 1,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let cyl_carriers = side_cyl.boundary_carriers();
        let emit_seam = Emit::new(
            &plane_seam,
            &side_cyl,
            true,
            &spacing,
            None,
            None,
            None,
            None,
            Some((&g_seam, 1.0, Some(0.0))),
            &cyl_carriers,
            1e-12,
        );
        let cls_seam =
            emit_seam.classify_gap_point(&sweep_seam, 0.5, [false; 4], &[], [false; 4], false);
        assert_ne!(
            cls_seam,
            MarginClass::Inside,
            "closed-seam 2^-60 offset must NEVER certify exact MarginClass::Inside, got {cls_seam:?}"
        );

        // 4. Two-span surface B along u=0: span 0 (v ∈ [0, 0.5]) coincides identically with
        //    piece_a_span0's s=0 edge, span 1 (v ∈ [0.5, 1.0]) is lifted by z = 1.0.
        //    Owning-span tracking + exact algebraic transfer certifies span 0 and rejects span 1.
        let piece_a_span0 = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            0.5,
            1,
            1,
            vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 0.5, 0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [1.0, 0.5, 0.0, 1.0],
            ],
            [false, false],
        );
        let patch_2span = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 3,
            poles: vec![
                [0.0, 0.0, 0.0],
                [0.0, 0.5, 0.0],
                [0.0, 1.0, 1.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.5, 0.0],
                [1.0, 1.0, 1.0],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            analytic: None,
        };
        let pieces_2span = patch_2span.bezier_pieces(1).unwrap();
        assert_eq!(pieces_2span.len(), 2);
        let side_2span = Side::with_pieces(&patch_2span, 1, pieces_2span).unwrap();
        assert!(
            side_2span.certify_exact_coincident_edge_in_domain(
                &piece_a_span0,
                (0.0, 0.5),
                None,
                [true, false, false, false],
                &[(0, 0)],
            ),
            "owning coincident span 0 must certify exact Inside with exact transfer"
        );
        assert!(
            !side_2span.certify_exact_coincident_edge_in_domain(
                &piece_a,
                (0.0, 0.75),
                None,
                [true, false, false, false],
                &[(0, 0)],
            ),
            "non-matching edge / span 1 must NEVER pass exact coincident edge witness"
        );
    }

    /// Doot Round 7i #1, #2 & output contract:
    /// 1. Same Cartesian poles `((0,0,0), (1/2,1,0), (1,0,0))` with weights `(1,1,1)` vs `(1,2,1)`:
    ///    `edges_exact_equal`, `curves_coincide_exact`, `piece_only_meets_own_edge`, and
    ///    `certify_exact_coincident_edge_in_domain` ALL reject per-pole weight-ratio mismatches.
    /// 2. Float-restricted subedge counterexample `A(s,t)=(s, 1 + 2^-52 s + t, -t)` vs
    ///    `B(u,v)=(1/4 + u/4, 1, v)` on `t=0, s ∈ [1/4, 1/2]`: float restriction rounds both
    ///    y-poles to `1.0`, yet `shared_edge_overlap_events` NEVER marks `EdgeCoinc::Exact`
    ///    and `certify_exact_coincident_edge_in_domain` returns `false`.
    /// 3. Output contract: a tolerance-classified contact sweep MUST emit
    ///    `CurveKind::ToleranceContact`, NEVER `CurveKind::Crossing` or `CurveKind::Tangent`.
    #[test]
    fn doot_r7i_exact_edge_common_scale_restriction_and_output_contract() {
        // 1. Different per-pole weights `(1,1,1)` vs `(1,2,1)` on identical Cartesian poles.
        let edge_w111: [H; 3] = [
            [0.0, 0.0, 0.0, 1.0],
            [0.5, 1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
        ];
        let edge_w121: [H; 3] = [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 2.0, 0.0, 2.0],
            [1.0, 0.0, 0.0, 1.0],
        ];
        let edge_scaled3: [H; 3] = [
            [0.0, 0.0, 0.0, 3.0],
            [1.5, 3.0, 0.0, 3.0],
            [3.0, 0.0, 0.0, 3.0],
        ];
        assert!(
            !edges_exact_equal(&edge_w111, &edge_w121),
            "weights (1,1,1) vs (1,2,1) must fail edges_exact_equal"
        );
        assert!(
            !curves_coincide_exact(&edge_w111, &edge_w121),
            "weights (1,1,1) vs (1,2,1) must fail curves_coincide_exact"
        );
        assert!(
            curves_coincide_exact(&edge_w111, &edge_scaled3),
            "uniform scale 3*(1,1,1) must pass curves_coincide_exact"
        );
        let piece_w111 = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            2,
            1,
            vec![
                edge_w111[0],
                [0.0, 0.0, 1.0, 1.0],
                edge_w111[1],
                [0.5, 1.0, 1.0, 1.0],
                edge_w111[2],
                [1.0, 0.0, 1.0, 1.0],
            ],
            [false, false],
        );
        assert!(
            !piece_only_meets_own_edge(&piece_w111, &edge_w121, 2),
            "piece_only_meets_own_edge must reject (1,1,1) vs (1,2,1) edge"
        );

        // 2. Float-restriction counterexample: A(s,t)=(s, 1 + 2^-52*s + t, -t) vs B(u,v)=(1/4+u/4, 1, v).
        let e = det::powi(2.0, -52);
        let piece_a = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [0.0, 1.0, 0.0, 1.0],
                [0.0, 2.0, -1.0, 1.0],
                [1.0, 1.0 + e, 0.0, 1.0],
                [1.0, 2.0 + e, -1.0, 1.0],
            ],
            [false, false],
        );
        let patch_b = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.25, 1.0, 0.0],
                [0.25, 1.0, 1.0],
                [0.5, 1.0, 0.0],
                [0.5, 1.0, 1.0],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces_b = patch_b.bezier_pieces(1).unwrap();
        let b_edge_v0 = pieces_b[0].edge(2);
        let side_b = Side::with_pieces(&patch_b, 1, pieces_b).unwrap();
        // Float restriction of A on s ∈ [1/4, 1/2], t=0 rounds both y-poles to 1.0:
        let c_sub = piece_a.restrict(0.25, 0.5, 0.0, 1.0).edge(2);
        assert_eq!(c_sub[0][1], 1.0);
        assert_eq!(c_sub[1][1], 1.0);
        let full_a_t0 = piece_a.edge(2);
        let mut evs = Vec::new();
        let mut coinc = EdgeCoinc::None;
        let _ = shared_edge_overlap_events(
            Some(&full_a_t0),
            &c_sub,
            &b_edge_v0,
            0.0,
            0.0,
            0.0,
            0.25,
            true,
            0,
            &mut evs,
            &mut coinc,
        );
        assert!(
            coinc != EdgeCoinc::Exact,
            "rounded float subedge c_sub must NEVER be promoted to EdgeCoinc::Exact"
        );
        assert!(
            !side_b.certify_exact_coincident_edge_in_domain(
                &piece_a,
                (0.375, 0.0),
                None,
                [false, false, true, false],
                &[(2, 0)],
            ),
            "disjoint A vs B must NEVER pass certify_exact_coincident_edge_in_domain"
        );

        // 3. Output contract: tolerance-classified contact sweep MUST emit CurveKind::ToleranceContact,
        //    NEVER CurveKind::Crossing.
        let off = det::powi(2.0, -60);
        let plane_a = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
            ],
            [false, false],
        );
        let plane_b = crate::patches::shapes::plane(
            [0.0, 0.0, off],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 1.0],
            [0.0, 1.0],
        );
        let pieces_pb = plane_b.bezier_pieces(1).unwrap();
        let side_pb = Side::with_pieces(&plane_b, 1, pieces_pb).unwrap();
        let g_line = Bern {
            du: 0,
            dv: 1,
            c: vec![-0.5, 0.5],
        };
        let sweep_tol = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g: g_line.clone(),
            dg: g_line.derivative(1),
            clear: 1e-15,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: true,
        };
        let spacing = Spacing {
            max_step: 0.25,
            max_sag: 0.01,
        };
        let carriers_pb = side_pb.boundary_carriers();
        let emit_pb = Emit::new(
            &plane_a,
            &side_pb,
            true,
            &spacing,
            None,
            None,
            None,
            None,
            Some((&g_line, 1.0, Some(0.0))),
            &carriers_pb,
            1e-12,
        );
        let found = Found {
            sweeps: vec![sweep_tol],
            tangents: Vec::new(),
            touches: Vec::new(),
            crossings: Vec::new(),
            meets: Vec::new(),
        };
        let dummy_surf = Field::Analytic(plane_b.analytic.as_ref().unwrap());
        let (arcs, _, _) =
            emit_found(&emit_pb, &found, &dummy_surf, Vec::new()).expect("tolerance contact emits");
        assert!(!arcs.is_empty(), "expected tolerance-contact arc");
        assert!(
            arcs.iter().all(|a| a.kind == CurveKind::ToleranceContact),
            "tolerance-classified run MUST emit CurveKind::ToleranceContact (NEVER Crossing), got {:?}",
            arcs.iter().map(|a| a.kind).collect::<Vec<_>>()
        );
    }

    /// Doot Round 7j #1: homogenization rounding (`w = 3/2`, `y_A = 3/2 + 2e`,
    /// `y_B = 3/2 + 3e` with `e = 2^-52`) collides both working homogeneous y-poles
    /// at `9/4 + 4e`, making the working `t=v=0` edges bit-identical even though the
    /// authoritative input `Patch` surfaces are strictly disjoint.
    /// `Patch::bezier_pieces` MUST detect non-exact homogenization (`hom_err[1] > 0`,
    /// `is_exact_from_patch() == false`), `certify_exact_coincident_edge_in_domain`
    /// MUST reject it, and `Piece::eval_ivl` MUST enclose each authoritative surface's
    /// true Cartesian coordinate.
    #[test]
    fn doot_r7j_rounded_homogenization_never_certifies_exact_edge_witness() {
        let e = det::powi(2.0, -52);
        let y_a = 1.5 + 2.0 * e;
        let y_b = 1.5 + 3.0 * e;
        let patch_a = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.0, y_a, 0.0],
                [0.0, y_a, -1.0],
                [1.0, y_a, 0.0],
                [1.0, y_a, -1.0],
            ],
            weights: Some(vec![1.5; 4]),
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let patch_b = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.0, y_b, 0.0],
                [0.0, y_b, 1.0],
                [1.0, y_b, 0.0],
                [1.0, y_b, 1.0],
            ],
            weights: Some(vec![1.5; 4]),
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces_a = patch_a.bezier_pieces(0).unwrap();
        let pieces_b = patch_b.bezier_pieces(1).unwrap();
        let piece_a = &pieces_a[0];
        let piece_b = &pieces_b[0];
        // Confirm the float homogenization collision occurred on working edges:
        assert_eq!(piece_a.edge(2), piece_b.edge(2));
        // Yet BOTH pieces are rigorously flagged as non-exact (`hom_err[1] > 0`):
        assert!(
            !piece_a.is_exact_from_patch() && piece_a.hom_err[1] > 0.0,
            "patch A homogenization rounding must set hom_err[1] > 0, got {:?}",
            piece_a.hom_err
        );
        assert!(
            !piece_b.is_exact_from_patch() && piece_b.hom_err[1] > 0.0,
            "patch B homogenization rounding must set hom_err[1] > 0, got {:?}",
            piece_b.hom_err
        );
        // Numerical `eval_ivl` enclosures MUST contain each authoritative surface's true y:
        let ivl_a = piece_a.eval_ivl(0.5, 0.0).unwrap();
        let ivl_b = piece_b.eval_ivl(0.5, 0.0).unwrap();
        assert!(
            ivl_a[1].0 <= y_a && ivl_a[1].1 >= y_a,
            "piece_a.eval_ivl must enclose authoritative y_a={y_a}, got {:?}",
            ivl_a[1]
        );
        assert!(
            ivl_b[1].0 <= y_b && ivl_b[1].1 >= y_b,
            "piece_b.eval_ivl must enclose authoritative y_b={y_b}, got {:?}",
            ivl_b[1]
        );
        // Exact edge witness MUST decline because extraction was lossy:
        let side_b = Side::with_pieces(&patch_b, 1, pieces_b).unwrap();
        assert!(
            !side_b.certify_exact_coincident_edge_in_domain(
                piece_a,
                (0.5, 0.0),
                None,
                [false, false, true, false],
                &[(2, 0)],
            ),
            "lossy homogenized pieces MUST NEVER pass certify_exact_coincident_edge_in_domain"
        );
        // EdgeCarriers from Side::boundary_carriers must propagate exact_from_patch == false:
        let carriers = side_b.boundary_carriers();
        assert!(
            carriers
                .edges
                .iter()
                .chain(carriers.planes.iter().flat_map(|p| &p.fallback_edges))
                .all(|ec| !ec.exact_from_patch),
            "lossy patch B boundary carriers must have exact_from_patch == false"
        );
    }

    /// Doot Round 7g #2: function-value error `|G - g| <= ε` (e.g. `g(v) = v - 1/2`,
    /// `G(v) = g(v) - ε T_2049(2v - 1)` with `ε = 2^-10`) MUST NOT be converted into a
    /// derivative bound `2 * deg * ε`, nor extrapolated outside `proved_dom` by `restrict_amp`.
    #[test]
    fn doot_r7g_chebyshev_oscillation_function_err_refuses_proj_krawczyk() {
        let eps = det::powi(2.0, -10);
        let g = Bern {
            du: 1,
            dv: 0,
            c: vec![-0.5, 0.5],
        };
        let f_no_grad = FieldError::FunctionBounds {
            val_err: eps,
            grad_err_piece: None,
            proved_dom: [0.0, 1.0, 0.0, 1.0],
        };
        // Even inside `proved_dom`, missing independent derivative error MUST refuse Krawczyk.
        assert!(
            f_no_grad
                .krawczyk_errs(&g, [0.0, 1.0, 0.0, 1.0], 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0)
                .is_none(),
            "FunctionBounds without independent grad_err_piece must refuse projected Krawczyk"
        );
        // Box exclusion inside `proved_dom` is permitted and uses `val_err` without amplification.
        assert_eq!(
            f_no_grad.excl_val_err(1, 0, [0.0, 1.0, 0.0, 1.0], 0.0, 1.0, 0.0, 1.0, 0.0),
            Some(eps)
        );
        // Outside `proved_dom` (straddling/grown box), BOTH exclusion and Krawczyk MUST refuse,
        // even when `grad_err_piece` is independently supplied.
        let f_with_grad = FieldError::FunctionBounds {
            val_err: eps,
            grad_err_piece: Some(1e-6),
            proved_dom: [0.0, 1.0, 0.0, 1.0],
        };
        assert!(
            f_with_grad
                .krawczyk_errs(
                    &g,
                    [-0.01, 1.0, 0.0, 1.0],
                    0.0,
                    1.0,
                    -0.01,
                    1.0,
                    0.0,
                    1.0,
                    0.0
                )
                .is_none(),
            "FunctionBounds must NEVER extrapolate outside proved_dom"
        );
        assert!(
            f_with_grad
                .excl_val_err(1, 0, [-0.01, 1.0, 0.0, 1.0], -0.01, 1.0, 0.0, 1.0, 0.0)
                .is_none(),
            "FunctionBounds must NEVER exclude outside proved_dom"
        );
    }

    /// Doot Round 7k #1: preprocessing error `hom_err` / `edge_hom_err` MUST reach
    /// every boundary root proof (values AND Jacobians).
    /// Counterexample: working piece `P(s, t) = (s, t, 0)` with supplied
    /// `hom_err = [δ, 0, 0, 0]` (`δ = 2^-20`, enclosing authoritative `P*(s, t) = (s + δ, t, 0)`),
    /// edge `E(τ) = (δ/2, 1/2, τ - 1/2)`.
    /// 1) 3D Krawczyk (`krawczyk_edge_piece`) MUST NOT certify `Unique` inside `[0, 1]³`.
    /// 2) Coordinate-edge 2×2 Krawczyk (`krawczyk_curve_curve`) MUST NOT certify `Unique` inside `[0, 1]²`.
    /// 3) `Emit::emit` with an adjacent `Outside` gap MUST refuse (`None`) rather than
    ///    claiming either a bogus interior crossing or falsely dismissing an unresolved `[0, δ/2]` sliver.
    /// 4) Non-zero `edge_hom_err` widens the edge Jacobian in `krawczyk3_contraction` and
    ///    `krawczyk_cc_contraction` so an uncertain edge slope never certifies a false contraction.
    #[test]
    fn doot_r7k_hom_err_prevents_false_boundary_root_proof() {
        let delta = det::powi(2.0, -20);
        let piece = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
            ],
            [false, false],
        )
        .with_hom_err([delta, 0.0, 0.0, 0.0]);
        let edge: Vec<H> = vec![[0.5 * delta, 0.5, -0.5, 1.0], [0.5 * delta, 0.5, 0.5, 1.0]];

        // 1) 3D Krawczyk must NOT falsely certify a unique interior root in `[0, 1]^3`.
        assert!(
            !matches!(
                krawczyk_edge_piece(&edge, None, [0.0; 4], &piece),
                Krawczyk3::Unique(..)
            ),
            "krawczyk_edge_piece falsely certified Unique despite hom_err=[2^-20,0,0,0]"
        );

        // 2) Coordinate-edge curve-curve Krawczyk must NOT certify a unique interior root either.
        let c_edge: Vec<H> = vec![[0.0, 0.5, 0.0, 1.0], [1.0, 0.5, 0.0, 1.0]];
        assert!(
            !matches!(
                krawczyk_curve_curve(
                    &edge,
                    None,
                    [0.0; 4],
                    &c_edge,
                    None,
                    [delta, 0.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    0.0,
                ),
                Krawczyk2::Unique(..)
            ),
            "krawczyk_curve_curve falsely certified Unique despite c_err=[2^-20,0,0,0]"
        );

        // 3) Full `Emit::emit` on the half-plane `B: x <= δ/2, y ∈ [0, 1], z ∈ [-1/2, 1/2]`
        //    (so `E` is B's `x = δ/2` edge, sweep `y = 0.5, s ∈ [0, 1]`):
        //    authoritative `P*(s,t) = (s + δ, t, 0)` has 0 intersection while `P(s,t) = (s, t, 0)`
        //    has an arc `[0, δ/2]` -> MUST refuse (`None`), never return empty or bogus crossing!
        let patch_b = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [-1.0, 0.5, -0.5],
                [-1.0, 0.5, 0.5],
                [0.5 * delta, 0.5, -0.5],
                [0.5 * delta, 0.5, 0.5],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces_b = patch_b.bezier_pieces(1).unwrap();
        let side_b = Side::with_pieces(&patch_b, 1, pieces_b).unwrap();
        let carriers = BoundaryCarriers {
            planes: Vec::new(),
            edges: vec![EdgeCarrier {
                curve: edge.clone(),
                min_stretch: 1.0,
                side_edge: 1,
                piece_idx: Some(0),
                exact_from_patch: true,
                hom_err_3d: 0.0,
                hom_err: [0.0; 4],
                c_err: None,
            }],
        };
        let g = Bern {
            du: 0,
            dv: 1,
            c: vec![-0.5, 0.5],
        };
        let sweep = Sweep {
            cell_s: (0.0, 1.0),
            cell_t: (0.0, 1.0),
            g: g.clone(),
            dg: g.derivative(1),
            clear: 1e-14,
            dir: 0,
            x0: 0.0,
            x1: 1.0,
            bracket: Bracket::Whole,
            from_zero_edge: false,
        };
        let spacing = Spacing {
            max_step: 0.5,
            max_sag: 0.01,
        };
        let ctx = Emit::new(
            &piece,
            &side_b,
            true,
            &spacing,
            None,
            None,
            None,
            None,
            Some((&g, 0.5, None)),
            &carriers,
            1e-9,
        );
        assert!(
            ctx.emit(&sweep, true, false).is_none(),
            "Emit::emit must refuse unresolved hom_err boundary sliver instead of returning empty or bogus arc"
        );

        // 4) Non-zero `edge_hom_err` on a short edge MUST widen the edge Jacobian and prevent
        //    spurious Krawczyk contraction when the true edge derivative can vanish.
        let tiny_edge: Vec<H> = vec![[0.5, 0.5, -0.5 * delta, 1.0], [0.5, 0.5, 0.5 * delta, 1.0]];
        let exact_piece = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
            ],
            [false, false],
        );
        // Nominal `E'(τ) = (0, 0, δ)`; with `edge_hom_err[2] = δ`, true `E_z'(τ)` can be `0`!
        let k3 = krawczyk3_contraction(&tiny_edge, None, [0.0, 0.0, delta, 0.0], &exact_piece);
        assert!(
            k3.is_none_or(|d| d.alpha >= 1.0),
            "edge_hom_err allowing E'=0 must prevent alpha < 1 contraction"
        );
    }

    /// Rounded-alias quadratic endpoint-zero regression:
    /// For `e = 2^-52`, weight `w = 3`, `h0 = [0, 3+4e, 0, 3]`, `h1 = [3, 3+2e, 0, 3]`,
    /// `h2 = [3, 3+4e, 0, 3]`:
    /// - Dehomogenized `p1` and `p2` round identically equal in binary64, yet
    ///   `C(t) - C_lin(1 - (1 - t)^2) = (0, -4e * t * (1 - t) / 3, 0)` (max `e / 3` at `t = 0.5`).
    /// - `quadratic_end_surrogate_delta` MUST require exact projective equality for `delta_c == 0`
    ///   and MUST return outward `delta_c >= e / 3 > 0` for the rounded-alias triple.
    /// - Nonzero `extra_err` in `krawczyk_curve_curve` MUST be an enclosing surrogate only (NEVER
    ///   returning `Unique` or `BoundaryCandidate`), while `solve_edge_curve_curve` still excludes
    ///   disjoint edges, certifies genuine transverse crossings via fallback to the original
    ///   quadratic, and NEVER drops the exact touch at `y = 1 + e, t = 0.5`.
    #[test]
    fn doot_r7l_rounded_alias_quadratic_not_zero_delta_or_false_unique() {
        let e = f64::EPSILON;
        let h0: H = [0.0, 3.0 + 4.0 * e, 0.0, 3.0];
        let h1: H = [3.0, 3.0 + 2.0 * e, 0.0, 3.0];
        let h2: H = [3.0, 3.0 + 4.0 * e, 0.0, 3.0];
        // Preconditions: rounded dehomogenization collapses `p1 == p2`, while exact projective
        // poles differ.
        assert_eq!(h1[1] / h1[3], h2[1] / h2[3]);
        assert!(!exact_hom_eq(h1, h2));

        // 1) Rounded-alias triple MUST NOT yield `delta_c == 0` or `exact_end == true`.
        let (tail_zero, exact_end, delta_c) =
            quadratic_end_surrogate_delta(&[h0, h1, h2]).expect("tail near-zero triggers");
        assert!(tail_zero);
        assert!(!exact_end);
        assert!(
            delta_c > 0.0 && delta_c >= e / 3.0,
            "delta_c must strictly enclose e/3 = {:e}, got {:e}",
            e / 3.0,
            delta_c
        );

        // 2) Exact projective equality `[h0, h2, h2]` DOES yield `(true, true, 0.0)`.
        assert_eq!(
            quadratic_end_surrogate_delta(&[h0, h2, h2]),
            Some((true, true, 0.0))
        );

        // 3) Nonzero `extra_err` in `krawczyk_curve_curve` MUST NOT certify `Unique` or
        //    `BoundaryCandidate` even on a clean transverse crossing of the linear surrogate.
        let c_lin: Vec<H> = vec![h0, h2];
        let cross_edge: Vec<H> = vec![[0.75, 0.0, 0.0, 1.0], [0.75, 2.0, 0.0, 1.0]];
        let k2 = krawczyk_curve_curve(
            &cross_edge,
            None,
            [0.0; 4],
            &c_lin,
            None,
            [0.0; 4],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            delta_c,
        );
        assert!(
            !matches!(
                k2,
                Krawczyk2::Unique(_, _) | Krawczyk2::BoundaryCandidate(_)
            ),
            "nonzero extra_err surrogate must never certify Unique or BoundaryCandidate"
        );

        let c_alias: Vec<H> = vec![h0, h1, h2];

        // 4) Disjoint edge is still excluded cleanly via the enclosing surrogate.
        let far_edge: Vec<H> = vec![[0.0, 2.0, 0.0, 1.0], [1.0, 2.0, 0.0, 1.0]];
        let mut far_events = Vec::new();
        let mut far_coinc = EdgeCoinc::None;
        assert!(solve_edge_curve_curve(
            None,
            &c_alias,
            None,
            [0.0; 4],
            &far_edge,
            None,
            [0.0; 4],
            1.0,
            Some([0.0, 0.0, 1.0]),
            2.0,
            0.0,
            0,
            &mut far_events,
            &mut far_coinc,
        )
        .is_some());
        assert!(far_events.is_empty());

        // 5) Genuine transverse crossing at `x = 0.75` (`t = 0.5`) falls through from the
        //    surrogate to exact 2x2 Krawczyk on the original quadratic and certifies `t = 0.5`.
        let mut cross_events = Vec::new();
        let mut cross_coinc = EdgeCoinc::None;
        assert!(solve_edge_curve_curve(
            None,
            &c_alias,
            None,
            [0.0; 4],
            &cross_edge,
            None,
            [0.0; 4],
            1.0,
            Some([0.0, 0.0, 1.0]),
            2.0,
            0.0,
            0,
            &mut cross_events,
            &mut cross_coinc,
        )
        .is_some());
        assert!(
            cross_events.len() == 1 && cross_events[0].contains(0.5, 1e-12),
            "expected unique crossing at t = 0.5 via original quadratic, got {cross_events:?}"
        );

        // 6) Horizontal line `y = 1 + e` touches `C(0.5) = (0.75, 1 + e, 0)` while strictly
        //    missing `C_lin` (`y = 1 + 4e/3`): solver MUST NOT falsely return `Some(())` with
        //    zero events.
        let touch_edge: Vec<H> = vec![[0.0, 1.0 + e, 0.0, 1.0], [1.0, 1.0 + e, 0.0, 1.0]];
        let mut touch_events = Vec::new();
        let mut touch_coinc = EdgeCoinc::None;
        let touch_res = solve_edge_curve_curve(
            None,
            &c_alias,
            None,
            [0.0; 4],
            &touch_edge,
            None,
            [0.0; 4],
            1.0,
            Some([0.0, 0.0, 1.0]),
            2.0,
            0.0,
            0,
            &mut touch_events,
            &mut touch_coinc,
        );
        assert!(
            touch_res.is_none() || touch_events.iter().any(|ev| ev.contains(0.5, 1e-9)),
            "rounded-alias touch at t = 0.5 must never be falsely excluded: res={touch_res:?} events={touch_events:?}"
        );
    }

    /// Zero-margin review regression: a nonconstant micro-span curve
    /// `C(l) = (d * (2*l - 1), 1/2, 0)` with `d = 2^-46` (span `2^-45 < 512 * eps`)
    /// crossing `E(tau) = (0, tau, 0)` at `(l, tau) = (1/2, 1/2)` MUST NEVER exit
    /// `solve_edge_curve_curve` with `Some(())` and empty events. It must either return
    /// `Some(())` with an event covering `l = 1/2`, or conservatively `None` (`Unresolved`).
    #[test]
    fn doot_r7m_micro_span_curve_never_skips_boundary_crossing() {
        let d = det::powi(2.0, -46);
        let c_edge: Vec<H> = vec![[-d, 0.5, 0.0, 1.0], [d, 0.5, 0.0, 1.0]];
        let edge: Vec<H> = vec![[0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]];
        assert!(!curve_is_exact_point(&c_edge));

        let mut events = Vec::new();
        let mut coinc = EdgeCoinc::None;
        let res = solve_edge_curve_curve(
            None,
            &c_edge,
            None,
            [0.0; 4],
            &edge,
            None,
            [0.0; 4],
            1.0,
            None,
            1.0,
            0.0,
            0,
            &mut events,
            &mut coinc,
        );
        assert!(
            res.is_none() || events.iter().any(|ev| ev.contains(0.5, 1e-9)),
            "nonconstant micro-span curve crossing E(tau) at l=0.5 must return event covering 0.5 or Unresolved, never Some(empty): res={res:?} events={events:?}"
        );

        // Exact collapsed curve `C(l) == (0, 1/2, 0)` still takes the exact-point early return.
        let c_exact_pt: Vec<H> = vec![[0.0, 0.5, 0.0, 1.0], [0.0, 0.5, 0.0, 1.0]];
        assert!(curve_is_exact_point(&c_exact_pt));
        let mut pt_events = Vec::new();
        let mut pt_coinc = EdgeCoinc::None;
        assert!(solve_edge_curve_curve(
            None,
            &c_exact_pt,
            None,
            [0.0; 4],
            &edge,
            None,
            [0.0; 4],
            1.0,
            None,
            1.0,
            0.0,
            0,
            &mut pt_events,
            &mut pt_coinc,
        )
        .is_some());
        assert!(pt_events.is_empty());
    }

    /// Second completeness review regression: collinear micro-span curve crossing
    /// an endpoint of `E` (`E(tau) = (0, tau, 0)`, `C(l) = (0, d * (2*l - 1), 0)` with
    /// `d = 2^-50`, unit weights, zero errors, `min_stretch = 1.0`) MUST NOT silently
    /// omit the genuine overlap start at `l = 0.5` due to `p_max <= clear` from `t_max = 1`.
    /// Also verifies the tilted non-axis collinear variant (`E(tau) = (tau, tau, 0)`,
    /// `C(l) = (d * (2*l - 1), d * (2*l - 1), 0)`) never returns `Some(empty)`.
    #[test]
    fn doot_r7n_collinear_micro_span_endpoint_crossing_never_omitted() {
        let d = det::powi(2.0, -50);

        // 1) Exact coordinate-axis case: endpoint-specific exact `two_sum` bound certifies `l = 0.5`.
        let edge_axis: Vec<H> = vec![[0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]];
        let c_axis: Vec<H> = vec![[0.0, -d, 0.0, 1.0], [0.0, d, 0.0, 1.0]];
        let mut ev_col = Vec::new();
        let col_res =
            collinear_line_overlap_events(&c_axis, &edge_axis, 0.0, 0.0, 1.0, true, 0, &mut ev_col);
        assert!(
            col_res == Some(false) || ev_col.iter().any(|ev| ev.contains(0.5, 1e-9)),
            "collinear_line_overlap_events must certify l=0.5 or refuse, never Some(true) with empty events: res={col_res:?} events={ev_col:?}"
        );
        assert!(
            col_res == Some(true) && ev_col.iter().any(|ev| ev.contains(0.5, 1e-9)),
            "exact axis-aligned case should certify l=0.5 via endpoint-specific two_sum bound: res={col_res:?} events={ev_col:?}"
        );

        let mut ev_solve = Vec::new();
        let mut coinc_axis = EdgeCoinc::None;
        let res_axis = solve_edge_curve_curve(
            None,
            &c_axis,
            None,
            [0.0; 4],
            &edge_axis,
            None,
            [0.0; 4],
            1.0,
            None,
            1.0,
            0.0,
            0,
            &mut ev_solve,
            &mut coinc_axis,
        );
        assert!(
            res_axis.is_some() && ev_solve.iter().any(|ev| ev.contains(0.5, 1e-9)),
            "solve_edge_curve_curve must certify l=0.5 on exact axis-aligned collinear endpoint crossing: res={res_axis:?} events={ev_solve:?}"
        );

        // 2) Tilted non-axis collinear variant: when `p_max <= clear_end` without exact identity,
        //    `collinear_line_overlap_events` refuses (`Some(false)`) and `solve_edge_curve_curve`
        //    returns either an event covering `0.5` or `None` (`Unresolved`), never `Some(empty)`.
        let edge_tilt: Vec<H> = vec![[0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 0.0, 1.0]];
        let c_tilt: Vec<H> = vec![[-d, -d, 0.0, 1.0], [d, d, 0.0, 1.0]];
        let mut ev_tilt_col = Vec::new();
        let tilt_col_res = collinear_line_overlap_events(
            &c_tilt,
            &edge_tilt,
            0.0,
            0.0,
            1.0,
            true,
            0,
            &mut ev_tilt_col,
        );
        assert!(
            tilt_col_res == Some(false) || ev_tilt_col.iter().any(|ev| ev.contains(0.5, 1e-9)),
            "tilted collinear endpoint crossing must refuse or emit event covering 0.5: res={tilt_col_res:?} events={ev_tilt_col:?}"
        );

        let mut ev_tilt = Vec::new();
        let mut coinc_tilt = EdgeCoinc::None;
        let res_tilt = solve_edge_curve_curve(
            None,
            &c_tilt,
            None,
            [0.0; 4],
            &edge_tilt,
            None,
            [0.0; 4],
            1.0,
            None,
            1.0,
            0.0,
            0,
            &mut ev_tilt,
            &mut coinc_tilt,
        );
        assert!(
            res_tilt.is_none() || ev_tilt.iter().any(|ev| ev.contains(0.5, 1e-9)),
            "tilted collinear solve_edge_curve_curve must return event covering 0.5 or Unresolved, never Some(empty): res={res_tilt:?} events={ev_tilt:?}"
        );
    }
}
