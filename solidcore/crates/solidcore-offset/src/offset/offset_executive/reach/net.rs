//! A bare B-spline net beside a local operation's edge or at its vertex (a surface with no
//! analytic label and no definition: a B-spline surface, an extrusion or a surface of
//! revolution), and where it meets planes, quadrics and other nets,
//! enclosed for [`super::local_extension_reach`] (not upstream).
//!
//! A net is its own surface over its knots and, past a side the offset executive extends,
//! the extension it builds (`Continuity::Ruled`, definitions-and-certificates.md §6.1;
//! `surface/extend.rs`), side after side in `BoxSide::ALL`'s order, the v sides on the
//! surface the u sides left. Each row across a side continues as the line its end is tangent
//! to: past a side the surface is the set of the lines `G + λ G_u` from the side (`G` and
//! its partials taken at the side), whichever of the executive's two forms is built there,
//! the homogeneous lines `H + s (H_u + μ H)` (`s = Δu`, one `μ` along the side) or, past
//! their reach, the product form `S + s S_u`. Projected, the lines are `G + σ G_u` with
//! `σ = s / (1 + s κ)`, `κ = (p / h) C / W ≥ 0` the lines' weight rate
//! (`C = Σ N_j (ρ w_n − w_(n−1))`, `W = Σ N_j w_n` along the side, [`Lines`]), and the
//! product form is `κ = 0`: where the rows end in one weight ratio `κ` is 0 and the two are
//! one. Which is built
//! depends on the distance asked, which the reach does not know, so both are enclosed, `κ`
//! taken over its hull with 0. Past a v side the lines start from what the u sides left,
//! `E + Δv E_v` at that side (`E` the net on its knots, `G + σ G_u` past a u side): either
//! form runs each line from its point of the side along that point's tangent, only at another
//! pace along it, so the lines are one surface on other parameters (as far as the form built
//! reaches; with no form that reaches, the extension is refused and left short, and the
//! meeting found is not reached: the operation fails, it builds nothing wrong). The meeting
//! is a point, not a parameter, so these parameters serve. At a corner past a u and a
//! v side, `E_v = G_v + σ G_uv + σ_v G_u` carries the u side's parameters, so the corner
//! differs between the two forms; each is enclosed. A closed direction is not extended: the
//! net runs on round its seam. A side collapsed to a point (a pole) is not extended either,
//! and nothing past it is enclosed.
//!
//! A surface of revolution is the net of its generator turned and weighted, exactly. The
//! executive leaves its sides round the axis as they are (`SideExtension::AroundAxis`), but
//! for one whose generator is an arc of one circle (a torus but for its label), which it
//! turns on as a torus's, up to a quarter of the turn it leaves open; past them its end span
//! continued is the surface turned on (a rational quadratic piece continued stays on its
//! conic, the circle each row's point sweeps), which Krawczyk's boxes may straddle. A meeting
//! is taken only where the box proved to hold it is within the B-rep's tolerance of the side
//! as built ([`Net::jet_as_built`]): one past the turn's end by more is not proved, though on
//! a revolved circle it may be on the executive's turned-on surface (the reach then falls
//! short of it: the operation is refused, it builds nothing wrong). Its partials are enclosed
//! about a point near the box ([`Net::jet_near`]): its rows' weights vary round the axis,
//! and taken about the origin the quotient's enclosure grows with the point's distance from
//! it.
//!
//! A meeting is proved by Krawczyk's operator (definitions-and-certificates.md §4.3): a box
//! `Y` about Newton's root `ỹ` with `K(Y) = ỹ − C F(ỹ) + (I − C F′(Y)) (Y − ỹ)` strictly
//! inside it holds a root of `F` [Krawczyk 1969; Moore 1977], whatever the edge parameter
//! in the enclosures `F` is taken over. `F` is continuous across the sides and knot lines a
//! box crosses (the extension is C1 across its side; a net is at least continuous across a
//! knot line), and smooth on each piece, and `F′(Y)` is the hull of the pieces' enclosures
//! of its partials (from either side on a line): along the segment from `ỹ` to any point of
//! `Y`, `F` is the integral of its derivative, which lies in that hull wherever it exists,
//! so the mean-value form `F(y) ∈ F(ỹ) + F′(Y) (y − ỹ)` holds [Neumaier 1990, §2.1]. Taken
//! over enclosures that hold both forms past a u side, `K(Y)` holds each form's own, so a box
//! it proves holds a root of whichever is built. At most
//! [`crate::geom::krawczyk::KRAWCZYK_STEPS`] steps run ([`crate::geom::krawczyk::krawczyk`]).

use super::quadric::value_and_gradient as quadric_value_and_gradient;
use std::cell::Cell;

use crate::blend::fillet_section::certificate::{
    curve_derivs_over, knot_cuts, nurbs_partials_over_box, nurbs_partials_over_piece,
    nurbs_partials_over_piece_about, partials_hull, NurbsCurve,
};
use crate::blend::fillet_section::interval::{round_down, round_up, Ivl};
use crate::blend::fillet_section::station::{nurbs_partials, span, Nurbs};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::krawczyk::{
    inverse_of_columns, inverse_of_columns2, inverse_of_columns3, inverse_of_columns4, krawczyk,
    newton, Linearised, NEWTON_STEPS,
};
use crate::geom::vector3d::{sqrt, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::srf_basic::Direction;
use crate::nurbs::srf_tool::p1::extract_iso_crv;
use crate::surface::implicit::{curve_off_bound, Implicit};
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};

/// The grid each parameter of a net is searched on for Newton's first guess (a guess only:
/// every meeting is proved by its Krawczyk box).
const GUESS_GRID: u32 = 8;

/// The most boxes [`Net::runs_one_way`] cuts a net's parameters into in one direction.
const ONE_WAY_BOXES: usize = 1024;

/// The same where only the heights near a plane count ([`Net::passes_one_way`]): a wall lofted
/// between two curved outlines, bent both ways, takes some 100,000 of them, about two seconds.
const NEAR_BOXES: usize = 1 << 17;

/// How many of those boxes are looked at between two polls of the cancel token: about a millisecond.
const BOXES_A_POLL: usize = 64;

/// The most pieces [`rows_coincide`] proves two boundary rows one over before it gives up.
const ROW_PIECES: usize = 4096;

/// An enclosed point or vector.
pub(super) type I3 = [Ivl; 3];

fn add(a: I3, b: I3) -> I3 {
    let [x, y, z] = a;
    let [p, q, r] = b;
    [x + p, y + q, z + r]
}

fn sub(a: I3, b: I3) -> I3 {
    let [x, y, z] = a;
    let [p, q, r] = b;
    [x - p, y - q, z - r]
}

fn scale(a: I3, s: Ivl) -> I3 {
    let [x, y, z] = a;
    [x * s, y * s, z * s]
}

fn dot(a: I3, b: I3) -> Ivl {
    let [x, y, z] = a;
    let [p, q, r] = b;
    x * p + y * q + z * r
}

fn cross(a: I3, b: I3) -> I3 {
    let [x, y, z] = a;
    let [p, q, r] = b;
    [y * r - z * q, z * p - x * r, x * q - y * p]
}

fn point(v: Vec3) -> I3 {
    [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)]
}

fn middle(a: I3) -> Vec3 {
    let [x, y, z] = a;
    Vec3::new(x.mid(), y.mid(), z.mid())
}

fn of_v3(v: crate::blend::fillet_section::series::V3<Ivl>) -> I3 {
    [v.x, v.y, v.z]
}

/// An upper bound on the length of every vector in `a`.
pub(super) fn length_bound(a: I3) -> f64 {
    let [x, y, z] = a;
    round_up(sqrt(round_up(
        x.mag() * x.mag() + y.mag() * y.mag() + z.mag() * z.mag(),
    )))
}

/// A net followed along a straight path of its parameters over a piece of an edge
/// ([`section_nets_touch`]): its foot's root, its point at the piece's middle, its normals over
/// the piece ([`Net::normals_over`]), and its point's rate along the path over the piece.
type Followed = ([f64; 3], I3, Vec<I3>, I3);

/// Where a net's normal line runs through a point ([`Net::normal_foot`]).
#[derive(Debug, Clone, Copy)]
struct NormalFoot {
    /// The parameters and the signed distance along the normal, for the next search's start.
    root: [f64; 3],
    /// The parameters.
    uv: [f64; 2],
    /// Their rates as the point moves.
    rate: [f64; 2],
}

/// A net's point and first partials over a box of its parameters, enclosed.
#[derive(Debug, Clone, Copy)]
pub(super) struct Jet {
    pub(super) p: I3,
    pub(super) su: I3,
    pub(super) sv: I3,
}

impl Jet {
    fn hull(self, o: Self) -> Self {
        let h = |a: I3, b: I3| {
            let [x, y, z] = a;
            let [p, q, r] = b;
            [x.hull(p), y.hull(q), z.hull(r)]
        };
        Self {
            p: h(self.p, o.p),
            su: h(self.su, o.su),
            sv: h(self.sv, o.sv),
        }
    }
}

/// Where a part of a box lies in one direction of a net: on its knots (`[a, b]`), past
/// the side at `at` by `d` (the extension's ruled part), or past a side the executive leaves
/// on the net's own end span continued (`[a, b]`, beyond the side at `at`: a revolution's
/// side round its axis, [`Net::continues`]).
#[derive(Debug, Clone, Copy)]
enum Part {
    On(f64, f64),
    Past { at: f64, d: Ivl },
    Beyond { at: f64, a: f64, b: f64 },
}

/// A circle about `axis` through `origin`: its radius `rho` and its height `h` along the
/// axis from `origin`, enclosed ([`Net::meeting_circle`]).
#[derive(Debug, Clone, Copy)]
pub(super) struct MeetingCircle {
    pub(super) origin: Vec3,
    pub(super) axis: Vec3,
    pub(super) rho: Ivl,
    pub(super) h: Ivl,
}

/// A surface of revolution's axis: a point of it and its unit direction.
fn axis_of(surface: &Surface) -> Option<(Vec3, Vec3)> {
    match surface.kind() {
        SurfaceKind::SurfOfRevolution(r) => {
            let z = r.position.z_axis().unitize().ok()?;
            Some((r.position.origin(), z))
        }
        _ => None,
    }
}

/// A bare B-spline net (module docs).
#[derive(Debug, Clone)]
pub(super) struct Net {
    cn: Nurbs,
    /// The knots' range: `[u0, u1]`, `[v0, v1]`.
    range: [(f64, f64); 2],
    /// Whether the net is closed in u, in v.
    closed: [bool; 2],
    /// Whether the executive extends each side (`BoxSide::ALL` order).
    extends: [bool; 4],
    /// Whether the surface continues past each side the executive leaves as the net's own
    /// end span continued (`BoxSide::ALL` order): a revolution's sides round its axis, where
    /// that span is its generator turned on (a rational quadratic piece continued stays on
    /// its conic, the circle the row sweeps). Only what is within [`Net::tolerance`] of the
    /// side as built is taken there ([`Net::jet_as_built`]).
    continues: [bool; 4],
    /// How far from the surface as built a point past a continued side may be: the B-rep's
    /// tolerance, within which the mate and the intersection identify points.
    tolerance: f64,
    /// The weights of the homogeneous lines past each u side (low, high), from which the
    /// extension's parameters there follow (module docs); `None` where they are not proved
    /// positive.
    lines: [Option<Lines>; 2],
    /// The signed distance the surface lies off the net along the net's unit normal, for an
    /// offset surface of the net (`O = G + d n`, `n = G_u × G_v / |G_u × G_v|`, the side
    /// `OffsetSurface` moves a positive distance to); `None` for the net itself. The
    /// executive extends an offset surface as the offset of its extended base
    /// (`surface/extend.rs`, `offset_extended`), so past a side `O` is the offset of the
    /// extension above ([`Net::offset_jet`]).
    offset: Option<f64>,
    /// The base B-spline surface's NURB form, kept for boundary-on-quadric certificates.
    nurb: crate::nurbs::srf_basic::Surface,
    /// For the net of a surface of revolution (or an offset of one) that says it is one: a
    /// point of its axis and the axis's unit direction ([`Net::turned_about`]).
    axis: Option<(Vec3, Vec3)>,
    /// The points of the stations ([`Net::nearest_on_knots`]) the first time they are asked
    /// for: the same for every point looked for, so enclosed once, not once per piece of an
    /// edge (a thread's flank winds many turns: its stations are thousands, and on every
    /// piece of every edge they were enclosed again).
    stations: std::sync::OnceLock<Vec<((f64, f64), Vec3)>>,
    /// Whether this is the net of a round that stays ([`Net::of_kept_round`]).
    kept_round: bool,
}

/// The homogeneous lines `H + s (H_u + μ H)` the executive continues the rows by past a u
/// side (`surface/extend.rs`, Ruled), as their weight's rate against the side's weight:
/// `κ = (p / h) C / W ≥ 0` along the side, with `C = Σ N_j (ρ w_n − w_(n−1))` and
/// `W = Σ N_j w_n` the curve `(C, W)` over the v knots (`ρ` the rows' largest end weight
/// ratio, `h` the end span, `p` the degree in u).
#[derive(Debug, Clone)]
struct Lines {
    curve: NurbsCurve,
    scale: Ivl,
}

/// Which extension past a u side a jet encloses ([`Net::jet`]): either one the executive
/// may build, or the homogeneous lines alone (for Newton's steps and the tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Either,
    Lines,
    /// The product form alone (`κ = 0`), for the tests.
    #[cfg(test)]
    Product,
}

impl Net {
    /// `surface` as a bare net: a B-spline surface, an extrusion (its net is made from its
    /// generator's exact form) or a surface of revolution (its net is its generator turned
    /// and weighted, exactly), with no analytic label and no definition, or an exact round
    /// whose form is proved to be its definition. A drafted extrusion's wall also qualifies
    /// (#22809: its certified ruled net is the surface the local operation moves the face onto).
    /// An offset surface of such a net ([`Net::offset`]) qualifies too. Returns `None` for
    /// other surfaces. A revolution's sides round its axis are not extended, as the
    /// executive leaves them (`SideExtension::AroundAxis`; one of a single circle arc it turns
    /// on, which only makes this enclosure short of it):
    /// past them the net's end span continued is enclosed only within `tolerance` of the side
    /// ([`Net::continues`]).
    ///
    /// # Errors
    ///
    /// Those of the net's form and of the closure and side queries; a cancel.
    pub(super) fn of(k: &Kernel, surface: &Surface, tolerance: f64) -> Result<Option<Self>> {
        // an offset surface of a bare net: the net, moved along its normal (an offset of an
        // offset, which upstream evaluates by adding the distances, is not taken)
        if let SurfaceKind::OffsetSurface(o) = surface.kind() {
            let d = o.offset_distance();
            let base = o.base_surface();
            if !d.is_finite() || matches!(base.kind(), SurfaceKind::OffsetSurface(_)) {
                return Ok(None);
            }
            // (the net only bounds the reach; the offset surface is built by `create_offset_surface`)
            let Some(net) = Self::of_bare(k, base, tolerance, true)? else {
                return Ok(None);
            };
            // the offset is a surface only where the base's normal runs on across its knots
            if !offset_is_continuous(&net.cn, d, tolerance) {
                return Ok(None);
            }
            return Ok(Some(Self {
                offset: Some(d),
                ..net
            }));
        }
        Self::of_bare(k, surface, tolerance, false)
    }

    /// The net of a swept wall that a local operation keeps where it is, `None` for any other
    /// surface: the executive extends the wall by its net, and the extension keeps no
    /// definition ([`Surface::procedural_sweep`]), so the net is the surface the neighbours'
    /// new surfaces meet. A wall read back from a record keeps its definition as a label and
    /// is bounded on its net by [`Net::of`]; a wall still live from its sweep is bounded so
    /// here.
    ///
    /// # Errors
    ///
    /// As [`Net::of`].
    pub(super) fn of_kept_sweep(
        k: &Kernel,
        surface: &Surface,
        tolerance: f64,
    ) -> Result<Option<Self>> {
        if surface.procedural_sweep().is_none() {
            return Ok(None);
        }
        Self::of_bare(k, surface, tolerance, true)
    }

    /// The net of a round that a local operation keeps where it is and whose definition is live
    /// (a rolling ball's under a radius law, a curvature-continuous one), `None` for any other
    /// surface: the executive extends the round by its net (`p1::extension_of`),
    /// so the net is the surface the neighbours' new surfaces meet (solidcraft#39536: a variable
    /// round split at a corner of its law, the part's end moved).
    ///
    /// # Errors
    ///
    /// As [`Net::of`].
    pub(super) fn of_kept_round(
        k: &Kernel,
        surface: &Surface,
        tolerance: f64,
    ) -> Result<Option<Self>> {
        let SurfaceKind::ProceduralBlend(round) = surface.kind() else {
            return Ok(None);
        };
        let net = Self::of_bare(k, &Surface::from(round.net.clone()), tolerance, true)?;
        Ok(net.map(|net| Self {
            kept_round: true,
            ..net
        }))
    }

    /// Whether this is the net of a round that stays ([`Net::of_kept_round`]).
    pub(super) fn is_kept_round(&self) -> bool {
        self.kept_round
    }

    /// [`Net::of`] for a surface that is no offset surface. A swept wall's definition
    /// ([`Surface::procedural_sweep`]) rides on its net, which is only within the
    /// definition's bound of the swept surface, so the net itself stands for a wall only
    /// where the net is what is used: `net_used`, for the base of an offset surface, which
    /// the executive offsets and extends as that net (the offset keeps no definition), and
    /// for a wall that is only extended ([`Net::of_kept_sweep`]), whatever the definition
    /// beside it says.
    ///
    /// # Errors
    ///
    /// As [`Net::of`].
    fn of_bare(
        k: &Kernel,
        surface: &Surface,
        tolerance: f64,
        net_used: bool,
    ) -> Result<Option<Self>> {
        if !matches!(
            surface.kind(),
            SurfaceKind::BSpline(_)
                | SurfaceKind::SurfOfExtrusion(_)
                | SurfaceKind::SurfOfRevolution(_)
        ) || crate::surface::implicit::AnalyticSupport::of(surface).is_some()
            || (!net_used && surface.procedural_sweep().is_some())
        {
            return Ok(None);
        }
        if let Some(blend) = surface.procedural_blend() {
            if let Some(round) = blend.exact() {
                round.recertify(k, surface)?;
            } else if blend.draft().is_none() {
                return Ok(None);
            }
        }
        let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, surface)? else {
            return Ok(None);
        };
        let Some(nurb) = form.gw_nurb().cloned() else {
            return Ok(None);
        };
        let cn = match Nurbs::of(&form) {
            Ok(cn) => cn,
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                return Err(e)
            }
            Err(_) => return Ok(None),
        };
        // the box's sides are the end knots and its boundary rows the end control rows only
        // where both ends are clamped (multiplicity `p + 1`), and the net is continuous across
        // every inner knot (multiplicity at most `p`), as the mean-value form needs
        if !(clamped_and_continuous(&cn.u, cn.p) && clamped_and_continuous(&cn.v, cn.q)) {
            return Ok(None);
        }
        let dom = surface.natural_uv_domain_with_nurb(k)?;
        let (lo, hi) = (dom.min(), dom.max());
        let mut closed = [false; 2];
        for (c, param) in closed.iter_mut().zip([SurfParamType::U, SurfParamType::V]) {
            *c = surface.is_closed(k, &dom, param, None, false)?.0;
        }
        let mut extends = [false; 4];
        let mut continues = [false; 4];
        for ((e, c), side) in extends.iter_mut().zip(&mut continues).zip(BoxSide::ALL) {
            let direction_closed = if side.is_u() { closed[0] } else { closed[1] };
            if direction_closed || surface.side_diameter(k, &dom, side)?.lower <= 0.0 {
                continue;
            }
            // (as the executive's extension decides: a closed direction, a collapsed side
            // and a revolution's side round its axis are left, but for one of a single circle
            // arc; the last continues as its net's end span, round the axis)
            if crate::surface::extend::round_the_axis(surface, side) == Some(true) {
                *c = true;
            } else {
                *e = true;
            }
        }
        let lu = cn.nu.saturating_sub(1);
        let lines = [
            Self::lines(&cn, 0, 1, cn.u.get(cn.p + 1).map(|k| k - lo.x)),
            Self::lines(
                &cn,
                lu,
                lu.saturating_sub(1),
                cn.u.len()
                    .checked_sub(cn.p + 2)
                    .and_then(|i| cn.u.get(i))
                    .map(|k| hi.x - k),
            ),
        ];
        let axis = axis_of(surface);
        Ok(Some(Self {
            cn,
            axis,
            range: [(lo.x, hi.x), (lo.y, hi.y)],
            closed,
            extends,
            continues,
            tolerance: if tolerance.is_finite() {
                tolerance.max(0.0)
            } else {
                0.0
            },
            lines,
            offset: None,
            nurb,
            stations: std::sync::OnceLock::new(),
            kept_round: false,
        }))
    }

    /// The lines past the u side whose rows end at column `end`, the column before it
    /// `inner`, its end span `h` long ([`Lines`]), with `ρ` and `ρ w_n − w_(n−1)` in the
    /// floating point the executive forms them in (`extend.rs`, `ruled`); `None` where a
    /// weight or `h` is not positive.
    fn lines(cn: &Nurbs, end: usize, inner: usize, h: Option<f64>) -> Option<Lines> {
        let weight = |i: usize, j: usize| -> Option<f64> {
            let at = i
                .checked_mul(cn.nv)?
                .checked_add(j)?
                .checked_mul(4)?
                .checked_add(3)?;
            cn.pw.get(at).copied().filter(|w| *w > 0.0)
        };
        let ends = (0..cn.nv)
            .map(|j| Some((weight(end, j)?, weight(inner, j)?)))
            .collect::<Option<Vec<_>>>()?;
        let rho = ends
            .iter()
            .fold(f64::NEG_INFINITY, |m, (wn, wn1)| m.max(wn1 / wn));
        let h = h.filter(|h| *h > 0.0)?;
        if !rho.is_finite() {
            return None;
        }
        #[allow(clippy::cast_precision_loss)] // a degree
        let p = cn.p as f64;
        let pw = ends
            .iter()
            .flat_map(|&(wn, wn1)| [rho * wn - wn1, wn, 0.0, 1.0])
            .collect();
        Some(Lines {
            curve: NurbsCurve {
                p: cn.q,
                n: cn.nv,
                u: cn.v.clone(),
                pw,
            },
            scale: Ivl::from(p) / Ivl::from(h),
        })
    }

    /// `κ` and `κ_v` of the lines past the u side `side` (`BoxSide::ALL` order) over `v`
    /// ([`Lines`]): the lines' own for [`Form::Lines`], and hulled with 0 for
    /// [`Form::Either`], as `κ = 0` is the executive's other extension there (module docs);
    /// `None` where they are not enclosed.
    fn kappa(&self, side: usize, v: Ivl, form: Form) -> Result<Option<(Ivl, Ivl)>> {
        let Some(lines) = self.lines.get(side).and_then(Option::as_ref) else {
            return Ok(None);
        };
        let ders = match curve_derivs_over(&lines.curve, v, 1, None) {
            Ok(d) => d,
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                return Err(e)
            }
            Err(_) => return Ok(None),
        };
        let (Some(d0), Some(d1)) = (ders.first(), ders.get(1)) else {
            return Ok(None);
        };
        let (c, w, cv, wv) = (d0.x, d0.y, d1.x, d1.y);
        if w.lo.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return Ok(None);
        }
        let kappa = lines.scale * c / w;
        let rate = lines.scale * (cv * w - c * wv) / (w * w);
        let with_zero = |x: Ivl| match form {
            Form::Lines => x,
            Form::Either => x.hull(Ivl::from(0.0)),
            #[cfg(test)]
            Form::Product => Ivl::from(0.0),
        };
        let (kappa, rate) = (with_zero(kappa), with_zero(rate));
        let finite = |x: Ivl| x.lo.is_finite() && x.hi.is_finite();
        Ok((finite(kappa) && finite(rate)).then_some((kappa, rate)))
    }

    /// `κ`, `κ_v` and `κ_vv` of the lines past the u side `side` over `v`, as
    /// [`Net::kappa`] takes the first two: with `(C, W)` the lines' curve and `c` its scale,
    /// `κ = c C / W`, `κ_v = c (C' W − C W') / W²` and
    /// `κ_vv = c ((C'' W − C W'') / W² − 2 W' (C' W − C W') / W³)`, each hulled with 0 for
    /// [`Form::Either`] (the product form's `κ` is 0 at every `v`, and so are its
    /// derivatives).
    ///
    /// # Errors
    ///
    /// A cancel.
    fn kappa2(&self, side: usize, v: Ivl, form: Form) -> Result<Option<[Ivl; 3]>> {
        let Some(lines) = self.lines.get(side).and_then(Option::as_ref) else {
            return Ok(None);
        };
        let ders = match curve_derivs_over(&lines.curve, v, 2, None) {
            Ok(d) => d,
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                return Err(e)
            }
            Err(_) => return Ok(None),
        };
        let (Some(d0), Some(d1), Some(d2)) = (ders.first(), ders.get(1), ders.get(2)) else {
            return Ok(None);
        };
        let (c, w, cv, wv, cvv, wvv) = (d0.x, d0.y, d1.x, d1.y, d2.x, d2.y);
        if w.lo.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return Ok(None);
        }
        let numerator = cv * w - c * wv;
        let kappa = lines.scale * c / w;
        let rate = lines.scale * numerator / (w * w);
        let rate2 = lines.scale
            * ((cvv * w - c * wvv) / (w * w) - Ivl::from(2.0) * wv * numerator / (w * w * w));
        let with_zero = |x: Ivl| match form {
            Form::Lines => x,
            Form::Either => x.hull(Ivl::from(0.0)),
            #[cfg(test)]
            Form::Product => Ivl::from(0.0),
        };
        let out = [kappa, rate, rate2].map(with_zero);
        Ok(out
            .iter()
            .all(|x| x.lo.is_finite() && x.hi.is_finite())
            .then_some(out))
    }

    /// The parts of `[a, b]` in direction `d` (0 for u): on the knots, past each side the
    /// executive extends, or, in a closed direction, round the seam (at most one period, from
    /// wherever it starts: moved by whole turns onto the knots, each part past an end by one
    /// more); `None` past a side that is not extended.
    fn parts(&self, d: usize, a: f64, b: f64) -> Option<Vec<Part>> {
        let (r0, r1) = *self.range.get(d)?;
        let closed = *self.closed.get(d)?;
        let (low, high) = (*self.extends.get(2 * d)?, *self.extends.get(2 * d + 1)?);
        if !(a <= b && a.is_finite() && b.is_finite()) {
            return None;
        }
        let mut out = Vec::new();
        if closed {
            let period = r1 - r0;
            if period.is_nan() || period <= 0.0 || b - a > period {
                return None;
            }
            // a box starting off the knots moved by whole turns to start on them (a
            // parameter and the one a period on are one point), the move rounded outward:
            // Newton's steps from a root carried past the seam can land a period or more away
            let (a, b) = if r0 <= a && a < r1 {
                (a, b)
            } else {
                let turns = Ivl::from(((a - r0) / period).floor());
                let moved = Ivl::new(a, b) - turns * (Ivl::from(r1) - Ivl::from(r0));
                (moved.lo, moved.hi)
            };
            if !(a <= b && a.is_finite() && b.is_finite()) {
                return None;
            }
            // each part of the box past an end is taken round the seam by one period, that
            // part alone: a box wholly past an end (a point among them, as Newton's steps
            // and Krawczyk's middle may be) is its own copy, not the whole way from the
            // seam to it
            // the period as an interval, so each wrapped end is rounded outward
            let wrap = Ivl::from(r1) - Ivl::from(r0);
            if a < r0 {
                let hi = if b < r0 {
                    (Ivl::from(b) + wrap).hi.min(r1)
                } else {
                    r1
                };
                out.push(Part::On((Ivl::from(a) + wrap).lo.min(hi), hi));
            }
            let (c0, c1) = (a.max(r0), b.min(r1));
            if c0 <= c1 {
                out.push(Part::On(c0, c1));
            }
            if b > r1 {
                let lo = if a > r1 {
                    (Ivl::from(a) - wrap).lo.max(r0)
                } else {
                    r0
                };
                out.push(Part::On(lo, (Ivl::from(b) - wrap).hi.max(lo)));
            }
            let in_range = out
                .iter()
                .all(|p| matches!(*p, Part::On(x, y) if x >= r0 && y <= r1 && x <= y));
            return in_range.then_some(out);
        }
        let (low_on, high_on) = (*self.continues.get(2 * d)?, *self.continues.get(2 * d + 1)?);
        if a < r0 {
            if low {
                out.push(Part::Past {
                    at: r0,
                    d: Ivl::new(a - r0, b.min(r0) - r0),
                });
            } else if low_on {
                // (from the side on: the part's partials bound the way back to it)
                out.push(Part::Beyond { at: r0, a, b: r0 });
            } else {
                return None;
            }
        }
        let (c0, c1) = (a.max(r0), b.min(r1));
        if c0 <= c1 {
            out.push(Part::On(c0, c1));
        }
        if b > r1 {
            if high {
                out.push(Part::Past {
                    at: r1,
                    d: Ivl::new(a.max(r1) - r1, b - r1),
                });
            } else if high_on {
                out.push(Part::Beyond { at: r1, a: r1, b });
            } else {
                return None;
            }
        }
        Some(out)
    }

    /// `cn`'s partials `a + b <= lk` over `[ua, ub] × [va, vb]` on its knots (or past an end,
    /// on the end span continued), enclosed; those of `S − about` where `about` is given
    /// ([`nurbs_partials_over_piece_about`]); `None` where they are not (a weight not proved
    /// positive).
    fn partials(
        cn: &Nurbs,
        (ua, ub): (f64, f64),
        (va, vb): (f64, f64),
        lk: usize,
        about: Option<Vec3>,
    ) -> Result<Option<crate::blend::fillet_section::station::Partials<Ivl>>> {
        // (continuous across every crossed knot line, a net's points are all the mean-value
        // form needs: their partials are enclosed from either side, module docs)
        let found = if about.is_none()
            && Self::within(&cn.u, cn.p, cn.nu, ua, ub)
            && Self::within(&cn.v, cn.q, cn.nv, va, vb)
        {
            nurbs_partials_over_box(cn, ua, ub, va, vb, lk, 0)
        } else {
            // past an end the end span's polynomial continued ([`Part::Beyond`]), or about a
            // point: each direction's pieces (cut at the knot lines as
            // `nurbs_partials_over_box` cuts them) taken in turn and hulled
            let (Some(us), Some(vs)) = (
                Self::pieces(&cn.u, cn.p, cn.nu, ua, ub),
                Self::pieces(&cn.v, cn.q, cn.nv, va, vb),
            ) else {
                return Ok(None);
            };
            let mut out: Option<crate::blend::fillet_section::station::Partials<Ivl>> = None;
            for &(a0, a1, ku) in &us {
                for &(b0, b1, kv) in &vs {
                    let found = match about {
                        Some(o) => nurbs_partials_over_piece_about(
                            cn,
                            ku,
                            kv,
                            a0,
                            a1,
                            b0,
                            b1,
                            lk,
                            [o.x, o.y, o.z],
                        ),
                        None => nurbs_partials_over_piece(cn, ku, kv, a0, a1, b0, b1, lk),
                    };
                    let p = match found {
                        Ok(p) => p,
                        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                            return Err(e)
                        }
                        Err(_) => return Ok(None),
                    };
                    out = Some(match out {
                        None => p,
                        Some(h) => partials_hull(h, &p, lk),
                    });
                }
            }
            return Ok(out);
        };
        match found {
            Ok(p) => Ok(Some(p)),
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
            Err(_) => Ok(None),
        }
    }

    /// Whether `[lo, hi]` lies on the knots `knots` (degree `p`, `n` control points).
    fn within(knots: &[f64], p: usize, n: usize, lo: f64, hi: f64) -> bool {
        let (Some(&first), Some(&last)) = (knots.get(p), knots.get(n)) else {
            return false;
        };
        lo >= first && hi <= last
    }

    /// The polynomial pieces `[lo, hi]` lies on, with their spans: cut at the knot lines on
    /// the knots, the end span past an end; `None` for a range across an end (a box's parts
    /// never are, [`Net::parts`]) or not ordered.
    fn pieces(
        knots: &[f64],
        p: usize,
        n: usize,
        lo: f64,
        hi: f64,
    ) -> Option<Vec<(f64, f64, usize)>> {
        let (&first, &last) = (knots.get(p)?, knots.get(n)?);
        if lo.is_nan() || hi.is_nan() || lo > hi {
            return None;
        }
        if lo >= first && hi <= last {
            return knot_cuts(knots, p, n, lo, hi, 0).ok();
        }
        if lo >= last {
            return Some(vec![(lo, hi, span(knots, p, n, last))]);
        }
        if hi <= first {
            return Some(vec![(lo, hi, span(knots, p, n, first))]);
        }
        None
    }

    /// The point and first partials of the net and its extension (module docs) over
    /// `u × v`, enclosed for either extension the executive may build past a u side;
    /// `None` where they are not (past a side not extended, or as [`Net::partials`] and
    /// [`Net::kappa`]).
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn jet(&self, u: Ivl, v: Ivl) -> Result<Option<Jet>> {
        self.jet_as(u, v, Form::Either, None)
    }

    /// [`Net::jet`], its partials enclosed about `near` (a point near the box: Krawczyk's
    /// middle), where the net's weights vary round an axis ([`Net::centred`]): the same
    /// surface, its partials far narrower than when taken about the origin.
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn jet_near(&self, u: Ivl, v: Ivl, near: Vec3) -> Result<Option<Jet>> {
        self.jet_as(u, v, Form::Either, self.centred(near))
    }

    /// [`Net::jet_near`], the sides of every knot inside the box enclosed together or apart.
    /// Apart, it is the hull of what each side's partials are. Together, the second partials an
    /// offset's partials hold are first boxed over both sides, component by component, and where
    /// they jump the box is several times as wide as the jump of the partials themselves.
    ///
    /// # Errors
    ///
    /// A cancel.
    fn jet_by(&self, u: Ivl, v: Ivl, near: Vec3, knots: Knots) -> Result<Option<Jet>> {
        if matches!(knots, Knots::Together) {
            return self.jet_near(u, v, near);
        }
        let (Some(us), Some(vs)) = (self.parts(0, u.lo, u.hi), self.parts(1, v.lo, v.hi)) else {
            return Ok(None);
        };
        let about = self.centred(near);
        let (us, vs) = (
            Self::cut_at_knots(&self.cn.u, us),
            Self::cut_at_knots(&self.cn.v, vs),
        );
        let mut out: Option<Jet> = None;
        for &pu in &us {
            for &pv in &vs {
                let Some(jet) = self.part_jet(pu, pv, Form::Either, about)? else {
                    return Ok(None);
                };
                out = Some(out.map_or(jet, |h| h.hull(jet)));
            }
        }
        Ok(out)
    }

    /// The point a revolution's partials are enclosed about ([`Net::jet_near`]): `near`
    /// for a net that continues round an axis ([`Net::continues`]), whose rows' weights vary
    /// round it and whose points lie far from the origin along it, where the quotient's
    /// enclosure of a partial takes the point's distance from the origin times its weights'
    /// spread; `None` (about the origin, as before) for every other net.
    fn centred(&self, near: Vec3) -> Option<Vec3> {
        (self.continues.iter().any(|&c| c)
            && near.x.is_finite()
            && near.y.is_finite()
            && near.z.is_finite())
        .then_some(near)
    }

    /// [`Net::jet`] for the extensions past the u sides `form` names.
    fn jet_as(&self, u: Ivl, v: Ivl, form: Form, about: Option<Vec3>) -> Result<Option<Jet>> {
        let (Some(us), Some(vs)) = (self.parts(0, u.lo, u.hi), self.parts(1, v.lo, v.hi)) else {
            return Ok(None);
        };
        let mut out: Option<Jet> = None;
        for &pu in &us {
            for &pv in &vs {
                let Some(jet) = self.part_jet(pu, pv, form, about)? else {
                    return Ok(None);
                };
                out = Some(out.map_or(jet, |h| h.hull(jet)));
            }
        }
        Ok(out)
    }

    /// The jet over one part of a box ([`Net::parts`]): on the knots, the net's own; past a
    /// u side, `E = G + σ G_u` with `σ = Δu / (1 + |Δu| κ)` ([`Net::kappa`]); past a v side,
    /// `E + Δv E_v` at that side (module docs), each with its partials, from the net's
    /// partials at the sides (`Δ` zero along a side the part is on).
    fn part_jet(&self, pu: Part, pv: Part, form: Form, about: Option<Vec3>) -> Result<Option<Jet>> {
        self.part_jet_of(pu, pv, form, about, self.offset)
    }

    /// [`Net::part_jet`] of the net moved by `offset` ([`Net::offset`]; `None` for the net
    /// itself, whatever its own offset).
    fn part_jet_of(
        &self,
        pu: Part,
        pv: Part,
        form: Form,
        about: Option<Vec3>,
        offset: Option<f64>,
    ) -> Result<Option<Jet>> {
        if let Some(d) = offset {
            return self.offset_jet(pu, pv, form, about, d);
        }
        let at = |p: Part| match p {
            Part::On(a, b) | Part::Beyond { a, b, .. } => (a, b),
            Part::Past { at, .. } => (at, at),
        };
        // how far past its side the part is, and that side's index (`BoxSide::ALL`)
        let past = |p: Part, d: usize| match p {
            Part::On(..) | Part::Beyond { .. } => None,
            Part::Past { at, d: by } => {
                let low = self.range.get(d).is_some_and(|&(r0, _)| at <= r0);
                Some((by, if low { 2 * d } else { 2 * d + 1 }))
            }
        };
        let (du, dv) = (past(pu, 0), past(pv, 1));
        let lk = if du.is_none() && dv.is_none() { 1 } else { 2 };
        let Some(g) = Self::partials(&self.cn, at(pu), at(pv), lk, about)? else {
            return Ok(None);
        };
        // (the point taken back from `S − about`)
        let x = match about {
            Some(o) => add(of_v3(g.at(0, 0)), point(o)),
            None => of_v3(g.at(0, 0)),
        };
        let (xu, xv) = (of_v3(g.at(1, 0)), of_v3(g.at(0, 1)));
        if lk == 1 {
            let jet = Jet {
                p: x,
                su: xu,
                sv: xv,
            };
            return Ok(Some(jet));
        }
        let xuv = of_v3(g.at(1, 1));
        let (zero, one) = (Ivl::from(0.0), Ivl::from(1.0));
        // σ and its partials `σ_u`, `σ_v`, `σ_uv`: (0, 1, 0, 0) on the u knots
        let (sigma, sigma_u, sigma_v, sigma_uv) = match du {
            None => (zero, one, zero, zero),
            Some((d, side)) => {
                let (v0, v1) = at(pv);
                let Some((kappa, rate)) = self.kappa(side, Ivl::new(v0, v1), form)? else {
                    return Ok(None);
                };
                // `|Δu|`: past the low side Δu ≤ 0
                let far = if side == 0 { zero - d } else { d };
                let q = one + far * kappa;
                if q.lo.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                    return Ok(None);
                }
                let q2 = q * q;
                (
                    d / q,
                    one / q2,
                    zero - d * far * rate / q2,
                    zero - Ivl::from(2.0) * far * rate / (q2 * q),
                )
            }
        };
        let ev = dv.map_or(zero, |(d, _)| d);
        // the extension past the u side (or the net, on its knots) and its partials at v
        let e = add(x, scale(xu, sigma));
        let eu = scale(xu, sigma_u);
        let ev_ = add(add(xv, scale(xuv, sigma)), scale(xu, sigma_v));
        let euv = add(scale(xuv, sigma_u), scale(xu, sigma_uv));
        let jet = Jet {
            p: add(e, scale(ev_, ev)),
            su: add(eu, scale(euv, ev)),
            sv: ev_,
        };
        Ok(Some(jet))
    }

    /// The jet of the offset `O = E + d n` over one part of a box ([`Net::offset`]), `E` the
    /// net or its extension there as [`Net::part_jet`] takes it and `n = N / |N|`,
    /// `N = E_u × E_v`: `O_u = E_u + d n_u` with `n_u = (N_u − n (n·N_u)) / |N|` and
    /// `N_u = E_uu × E_v + E_u × E_uv` (the same in v), so `E`'s second partials are enclosed
    /// ([`Net::second_order`]). `None` where they are not, or where `|N|` is not proved
    /// positive (a pole of the net, where the offset has no normal to move along).
    fn offset_jet(
        &self,
        pu: Part,
        pv: Part,
        form: Form,
        about: Option<Vec3>,
        d: f64,
    ) -> Result<Option<Jet>> {
        let Some([x, xu, xv, xuu, xuv, xvv]) = self.second_order(pu, pv, form, about)? else {
            return Ok(None);
        };
        let n = cross(xu, xv);
        let length = dot(n, n).sqrt();
        if !(length.lo > 0.0 && length.hi.is_finite()) {
            return Ok(None);
        }
        let unit = scale(n, Ivl::from(1.0) / length);
        let nu = add(cross(xuu, xv), cross(xu, xuv));
        let nv = add(cross(xuv, xv), cross(xu, xvv));
        // the unit normal's partials: the normal's, less their part along it, over its length
        let along = |m: I3| scale(sub(m, scale(unit, dot(unit, m))), Ivl::from(1.0) / length);
        let d = Ivl::from(d);
        Ok(Some(Jet {
            p: add(x, scale(unit, d)),
            su: add(xu, scale(along(nu), d)),
            sv: add(xv, scale(along(nv), d)),
        }))
    }

    /// The point and the first and second partials `[E, E_u, E_v, E_uu, E_uv, E_vv]` of the
    /// net and its extension over one part of a box ([`Net::part_jet`]'s `E`, the point
    /// taken back from `E − about`). On the knots (or beyond a continued side) they are the
    /// net's own. Past a u side, `E = G + σ G_u` from the net's partials `G` at the side, with
    /// `σ = s / q`, `q = 1 + |s| κ(v)` (`s = Δu`, [`Net::kappa`] with its first two
    /// derivatives), whose partials are, `ε` the sign of `s` (`|s| = ε s`):
    ///
    /// ```text
    /// σ_s = 1 / q²,                    σ_ss = −2 ε κ / q³,
    /// σ_v = −s |s| κ_v / q²,           σ_sv = −2 |s| κ_v / q³,
    /// σ_vv = −s |s| κ_vv / q² + 2 s |s|² κ_v² / q³,
    /// σ_ssv = −2 ε κ_v / q³ + 6 ε |s| κ κ_v / q⁴,
    /// ```
    ///
    /// so `E_s = σ_s G_u`, `E_v = G_v + σ_v G_u + σ G_uv`, `E_ss = σ_ss G_u`,
    /// `E_sv = σ_sv G_u + σ_s G_uv` and `E_vv = G_vv + σ_vv G_u + 2 σ_v G_uv + σ G_uvv`. Past
    /// a v side, `F = E + t E_v` at that side (`t = Δv`): `F_u = E_u + t E_uv`, `F_t = E_v`,
    /// `F_uu = E_uu + t E_uuv`, `F_ut = E_uv`, `F_tt = 0`, with `E_uuv` the net's own on the
    /// u knots and `σ_ssv G_u + σ_ss G_uv` past a u side.
    ///
    /// # Errors
    ///
    /// A cancel.
    #[allow(clippy::many_single_char_names)] // the partials' names
    fn second_order(
        &self,
        pu: Part,
        pv: Part,
        form: Form,
        about: Option<Vec3>,
    ) -> Result<Option<[I3; 6]>> {
        let at = |p: Part| match p {
            Part::On(a, b) | Part::Beyond { a, b, .. } => (a, b),
            Part::Past { at, .. } => (at, at),
        };
        // how far past its side the part is, and that side's index (`BoxSide::ALL`)
        let past = |p: Part, d: usize| match p {
            Part::On(..) | Part::Beyond { .. } => None,
            Part::Past { at, d: by } => {
                let low = self.range.get(d).is_some_and(|&(r0, _)| at <= r0);
                Some((by, if low { 2 * d } else { 2 * d + 1 }))
            }
        };
        let (du, dv) = (past(pu, 0), past(pv, 1));
        // the third partials `G_uvv` (past a u side) and `G_uuv` (past a v side) are asked
        // only where a part is past a side
        let lk = if du.is_none() && dv.is_none() { 2 } else { 3 };
        let Some(g) = Self::partials(&self.cn, at(pu), at(pv), lk, about)? else {
            return Ok(None);
        };
        let x = match about {
            Some(o) => add(of_v3(g.at(0, 0)), point(o)),
            None => of_v3(g.at(0, 0)),
        };
        let [xu, xv, xuu, xuv, xvv] =
            [(1, 0), (0, 1), (2, 0), (1, 1), (0, 2)].map(|(a, b)| of_v3(g.at(a, b)));
        let (xuuv, xuvv) = (of_v3(g.at(2, 1)), of_v3(g.at(1, 2)));
        let (zero, one) = (Ivl::from(0.0), Ivl::from(1.0));
        // `E` and its partials, with `E_uuv` for a part past a v side
        let (e, eu, ev, euu, euv, evv, euuv) = match du {
            None => (x, xu, xv, xuu, xuv, xvv, xuuv),
            Some((s, side)) => {
                let (v0, v1) = at(pv);
                let Some([kappa, rate, rate2]) = self.kappa2(side, Ivl::new(v0, v1), form)? else {
                    return Ok(None);
                };
                // `ε` and `|s|`: past the low side `s ≤ 0`
                let sign = if side == 0 { Ivl::from(-1.0) } else { one };
                let far = sign * s;
                let q = one + far * kappa;
                if q.lo.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                    return Ok(None);
                }
                let (q2, two) = (q * q, Ivl::from(2.0));
                let q3 = q2 * q;
                let sigma = s / q;
                let sigma_s = one / q2;
                let sigma_v = zero - s * far * rate / q2;
                let sigma_ss = zero - two * sign * kappa / q3;
                let sigma_sv = zero - two * far * rate / q3;
                let sigma_vv = zero - s * far * rate2 / q2 + two * s * far * far * rate * rate / q3;
                let sigma_ssv = zero - two * sign * rate / q3
                    + Ivl::from(6.0) * sign * far * kappa * rate / (q3 * q);
                (
                    add(x, scale(xu, sigma)),
                    scale(xu, sigma_s),
                    add(add(xv, scale(xu, sigma_v)), scale(xuv, sigma)),
                    scale(xu, sigma_ss),
                    add(scale(xu, sigma_sv), scale(xuv, sigma_s)),
                    add(
                        add(add(xvv, scale(xu, sigma_vv)), scale(xuv, two * sigma_v)),
                        scale(xuvv, sigma),
                    ),
                    add(scale(xu, sigma_ssv), scale(xuv, sigma_ss)),
                )
            }
        };
        Ok(Some(match dv {
            None => [e, eu, ev, euu, euv, evv],
            Some((t, _)) => [
                add(e, scale(ev, t)),
                add(eu, scale(euv, t)),
                ev,
                add(euu, scale(euuv, t)),
                euv,
                [zero; 3],
            ],
        }))
    }

    /// [`Net::jet`] over a box proved to hold a meeting, where that meeting must be on the
    /// surface as built: `None` also where a part of the box past a continued side
    /// ([`Part::Beyond`]) is not within [`Net::tolerance`] of the side ([`Net::near_as_built`]).
    /// Krawczyk's boxes are taken over the continuation (the net's end span continued is the
    /// surface's own, a revolution turned on), and only the box it proves is asked to be
    /// built: a meeting past the side by more than the tolerance is not taken, whether or not
    /// the executive's surface holds it (a revolved circle's, turned on, may).
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn jet_as_built(&self, u: Ivl, v: Ivl, near: Vec3) -> Result<Option<Jet>> {
        self.jet_as_built_about(u, v, self.centred(near))
    }

    /// [`Net::jet_as_built`] with an explicit centring point `about`.
    fn jet_as_built_about(&self, u: Ivl, v: Ivl, about: Option<Vec3>) -> Result<Option<Jet>> {
        let (Some(us), Some(vs)) = (self.parts(0, u.lo, u.hi), self.parts(1, v.lo, v.hi)) else {
            return Ok(None);
        };
        Ok(self
            .jets_over(&us, &vs, about)?
            .and_then(|jets| jets.into_iter().reduce(Jet::hull)))
    }

    /// [`Net::jet_as_built`] piece by piece, centred `about`: each part of the box
    /// ([`Net::parts`]), cut at the knots ([`Net::cut_at_knots`]); every point of the box is in
    /// one of them. At a knot, and at a side the net is extended past, the tangent plane may
    /// carry on where the curvature does not: an offset's partials jump in length there and
    /// keep their plane, and the hull over both sides is far wider in direction than either.
    fn jets_as_built(&self, u: Ivl, v: Ivl, about: Option<Vec3>) -> Result<Option<Vec<Jet>>> {
        let (Some(us), Some(vs)) = (self.parts(0, u.lo, u.hi), self.parts(1, v.lo, v.hi)) else {
            return Ok(None);
        };
        self.jets_over(
            &Self::cut_at_knots(&self.cn.u, us),
            &Self::cut_at_knots(&self.cn.v, vs),
            about,
        )
    }

    /// The net's normals `G_u × G_v` over a box, piece by piece as [`Net::jets_as_built`] cuts it.
    /// An offset has the tangent planes of the net it is an offset of, so they are the net's own,
    /// whatever its offset: enclosed from the offset's partials, which hold the net's second ones,
    /// they are the wider the farther it moved.
    ///
    /// # Errors
    ///
    /// A cancel.
    fn normals_over(&self, u: Ivl, v: Ivl, about: Option<Vec3>) -> Result<Option<Vec<I3>>> {
        let (Some(us), Some(vs)) = (self.parts(0, u.lo, u.hi), self.parts(1, v.lo, v.hi)) else {
            return Ok(None);
        };
        let (us, vs) = (
            Self::cut_at_knots(&self.cn.u, us),
            Self::cut_at_knots(&self.cn.v, vs),
        );
        let mut out = Vec::new();
        for &pu in &us {
            for &pv in &vs {
                let Some(jet) = self.part_jet_of(pu, pv, Form::Either, about, None)? else {
                    return Ok(None);
                };
                out.push(cross(jet.su, jet.sv));
            }
        }
        Ok(Some(out))
    }

    /// The parts `parts` of a direction of knots `knots`, those on the knots ([`Part::On`]) cut
    /// at every knot inside them, so that each lies on one polynomial piece. A point on an inner
    /// knot is held by a box to either side of it, one rounding step wide.
    fn cut_at_knots(knots: &[f64], parts: Vec<Part>) -> Vec<Part> {
        let (first, last) = (knots.first().copied(), knots.last().copied());
        let mut out = Vec::new();
        for part in parts {
            let Part::On(a, b) = part else {
                out.push(part);
                continue;
            };
            let inner = first.is_some_and(|k| k < a) && last.is_some_and(|k| a < k);
            if a == b && inner && knots.contains(&a) {
                out.extend([Part::On(round_down(a), a), Part::On(a, round_up(a))]);
                continue;
            }
            let mut from = a;
            for &knot in knots {
                // (the knots rise; a repeated one cuts once)
                if from < knot && knot < b {
                    out.push(Part::On(from, knot));
                    from = knot;
                }
            }
            out.push(Part::On(from, b));
        }
        out
    }

    /// The jets over the boxes of every part `us` with every part `vs`, each within
    /// [`Net::tolerance`] of the surface as built ([`Net::near_as_built`]), or `None`.
    fn jets_over(&self, us: &[Part], vs: &[Part], about: Option<Vec3>) -> Result<Option<Vec<Jet>>> {
        let mut out = Vec::new();
        for &pu in us {
            for &pv in vs {
                let Some(jet) = self.part_jet(pu, pv, Form::Either, about)? else {
                    return Ok(None);
                };
                if !self.near_as_built(pu, pv, jet) {
                    return Ok(None);
                }
                out.push(jet);
            }
        }
        Ok(Some(out))
    }

    /// Whether a part's points past a continued side ([`Part::Beyond`]) are each within
    /// [`Net::tolerance`] of the surface as built: the point at `t` beyond the side at `s`
    /// differs from the one at `s` (the same other parameter) by the integral of its partial
    /// in that direction, so by at most `|t − s|` times that partial's length bound over the
    /// part (`jet`, the mean-value form), rounded up. Parts on the knots or past an extended
    /// side hold.
    fn near_as_built(&self, pu: Part, pv: Part, jet: Jet) -> bool {
        let off = |p: Part, partial: I3| match p {
            Part::Beyond { at, a, b } => {
                let width = round_up((a - at).abs().max((b - at).abs()));
                round_up(width * length_bound(partial))
            }
            Part::On(..) | Part::Past { .. } => 0.0,
        };
        let (du, dv) = (off(pu, jet.su), off(pv, jet.sv));
        // (a NaN fails)
        du <= self.tolerance && dv <= self.tolerance
    }

    /// Fast floating-point evaluation of point and first partials on the knots or past an
    /// extended v side (Newton / grid search heuristic only; every certified result goes
    /// through [`Net::jet_near`]). Returns `None` for an offset net ([`Net::offset`]) or
    /// outside the fast path to fall back to [`Net::jet_as`].
    fn at_fast(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        if self.offset.is_some() || !(u.is_finite() && v.is_finite()) {
            return None;
        }
        let [(u0, u1), (v0, v1)] = self.range;
        let [closed_u, closed_v] = self.closed;
        let [_, _, ext_v0, ext_v1] = self.extends;
        let wrap = |x: f64, r0: f64, r1: f64| -> Option<f64> {
            let period = r1 - r0;
            if !(period.is_finite() && period > 0.0) {
                return None;
            }
            let w = (r0 + (x - r0).rem_euclid(period)).min(r1);
            (r0 <= w && w <= r1).then_some(w)
        };
        let uu = if closed_u {
            wrap(u, u0, u1)?
        } else if u0 <= u && u <= u1 {
            u
        } else {
            return None;
        };
        let (vv, dv) = if closed_v {
            (wrap(v, v0, v1)?, None)
        } else if v0 <= v && v <= v1 {
            (v, None)
        } else if v < v0 && ext_v0 {
            (v0, Some(v - v0))
        } else if v > v1 && ext_v1 {
            (v1, Some(v - v1))
        } else {
            return None;
        };
        if !(Self::within(&self.cn.u, self.cn.p, self.cn.nu, uu, uu)
            && Self::within(&self.cn.v, self.cn.q, self.cn.nv, vv, vv))
        {
            return None;
        }
        let ku = span(&self.cn.u, self.cn.p, self.cn.nu, uu);
        let kv = span(&self.cn.v, self.cn.q, self.cn.nv, vv);
        let lk = if dv.is_some() { 2 } else { 1 };
        let g = nurbs_partials(&self.cn, ku, kv, uu, vv, lk);
        let vec = |p: crate::blend::fillet_section::series::V3<f64>| Vec3::new(p.x, p.y, p.z);
        let (x, xu, xv) = (vec(g.at(0, 0)), vec(g.at(1, 0)), vec(g.at(0, 1)));
        let (pt, su, sv) = match dv {
            None => (x, xu, xv),
            Some(d) => {
                let xuv = vec(g.at(1, 1));
                (x + xv * d, xu + xuv * d, xv)
            }
        };
        let finite = |a: Vec3| a.x.is_finite() && a.y.is_finite() && a.z.is_finite();
        (finite(pt) && finite(su) && finite(sv)).then_some((pt, su, sv))
    }

    /// The axis the net's surface is turned about, a point of it and its unit direction: the
    /// surface's own where it says it is a surface of revolution, else the one its control
    /// net is read as turned about (`AnalyticSupport::derive_revolution`: a plain B-spline
    /// keeps no such label). `None` for any other net. A candidate only: that a row of the
    /// net is a circle about it is proved by the caller.
    ///
    /// # Errors
    ///
    /// A cancel, or those of the derivation that stop the operation.
    pub(super) fn turned_about(&self, k: &Kernel) -> Result<Option<(Vec3, Vec3)>> {
        if self.axis.is_some() {
            return Ok(self.axis);
        }
        let net = BSplineSurface::from_gw_nurb(&self.nurb);
        match crate::surface::implicit::AnalyticSupport::derive_revolution(k, &net) {
            Ok(turned) => Ok(axis_of(&turned)),
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }),
            ) => Err(e),
            Err(_) => Ok(None),
        }
    }

    /// Where a surface of revolution closed round its axis crosses a plane, cylinder, cone,
    /// sphere or torus `q` turned about the same line: a circle about that line, the one
    /// nearest `near`. Every point of that circle is a meeting, so the distance of a point
    /// from it is the same however the point is turned about the axis, and no normal section
    /// of an edge has to be solved.
    ///
    /// `q` is taken as coaxial where its axis (a plane's normal; a sphere's centre) is the
    /// net's ([`Net::turned_about`]) within [`super::quadric::near_one_line`]'s rounding.
    /// Which parameter goes round is not taken from a label either: each closed direction is
    /// tried, and [`Net::circle_round`] proves the meeting and the circle, which only the
    /// direction round the axis passes.
    ///
    /// `None` for any other net or `q`, or where a step is not proved.
    ///
    /// # Errors
    ///
    /// A cancel, or those of [`Net::turned_about`] and [`Net::circle_round`].
    pub(super) fn meeting_circle(
        &self,
        k: &Kernel,
        q: &Implicit,
        near: I3,
    ) -> Result<Option<MeetingCircle>> {
        if !self.is_closed() {
            return Ok(None);
        }
        let Some((origin, axis)) = self.turned_about(k)? else {
            return Ok(None);
        };
        let x = middle(near);
        let reach = (x - origin).cross(axis).length();
        let coaxial = |centre: Vec3, direction: Vec3| {
            super::quadric::near_one_line(origin, axis, centre, direction, reach).is_some()
        };
        let taken = match *q {
            Implicit::Plane { normal, .. } => normal.unitize().is_ok_and(|n| coaxial(origin, n)),
            Implicit::Cone {
                origin: o, axis: a, ..
            } => coaxial(o, a),
            Implicit::Sphere { centre, .. } => coaxial(centre, axis),
            Implicit::Torus {
                centre, axis: a, ..
            } => coaxial(centre, a),
        };
        if !taken {
            return Ok(None);
        }
        for (round, _) in self.closed.iter().enumerate().filter(|&(_, &c)| c) {
            if let Some(circle) = self.circle_round(q, x, (origin, axis), round)? {
                return Ok(Some(circle));
            }
        }
        Ok(None)
    }

    /// Whether the net and `q` cross at `x`, a point both pass through: their normals there
    /// are more than `tangent_sine` from parallel. `false` too where either normal is not
    /// found.
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn crosses_at(&self, q: &Implicit, x: Vec3, tangent_sine: f64) -> Result<bool> {
        let Some([u, v]) = self.foot(x, None)? else {
            return Ok(false);
        };
        let Some((_, su, sv)) = self.at(u, v)? else {
            return Ok(false);
        };
        let gradient = match *q {
            Implicit::Plane { normal, .. } => Some(normal),
            _ => quadric_value_and_gradient(q, point(x)).map(|(_, g)| middle(g)),
        };
        let Some(g) = gradient else {
            return Ok(false);
        };
        let n = su.cross(sv);
        Ok(n.cross(g).length() > tangent_sine * n.length() * g.length())
    }

    /// [`Net::meeting_circle`]'s proof with the parameter direction `round` (0 = u, 1 = v)
    /// taken to go round the axis `axis` through `origin`.
    ///
    /// The meeting is proved in the meridian at the start of the round direction (every
    /// meridian holds it): one equation, `q` of the net's point, in the profile's parameter,
    /// by Krawczyk's operator, on `q`'s own nappe and on the surface's own profile (not past
    /// its ends). Newton starts at the profile point, inside a knot span, whose distance from
    /// the axis and height are nearest `x`'s: not at `x`'s foot on the net, which can be a
    /// pole (a dome's apex), where the equation has no derivative. That the net's row through
    /// it is a circle about the axis is proved on the row's control points
    /// ([`curve_off_bound`] from the plane across the axis and the cylinder about it, each
    /// within [`Net::tolerance`]); those bounds widen the radius and height.
    ///
    /// # Errors
    ///
    /// A cancel, or those of the row's extraction and of its Bézier decomposition.
    #[allow(clippy::too_many_lines)] // the meeting's proof and the circle's
    fn circle_round(
        &self,
        q: &Implicit,
        x: Vec3,
        (origin, axis): (Vec3, Vec3),
        round: usize,
    ) -> Result<Option<MeetingCircle>> {
        let equation = |p: I3| match *q {
            Implicit::Plane { origin: o, normal } => {
                Some((dot(sub(p, point(o)), point(normal)), point(normal)))
            }
            _ => quadric_value_and_gradient(q, p),
        };
        // `s` runs along the profile, `turn` round the axis
        let (profile, knots) = if round == 0 {
            (1, &self.cn.v)
        } else {
            (0, &self.cn.u)
        };
        let (Some(&(low, high)), Some(&(turn, _))) =
            (self.range.get(profile), self.range.get(round))
        else {
            return Ok(None);
        };
        // a point's distance from the axis and height along it
        let meridian = |p: Vec3| {
            let height = (p - origin).dot(axis);
            ((p - origin - axis * height).length(), height)
        };
        let (rho_x, h_x) = meridian(x);
        let mut start: Option<(f64, f64)> = None;
        for span in knots.windows(2) {
            let [a, b] = *span else {
                continue;
            };
            if !(a < b && a >= low && b <= high) {
                continue;
            }
            for i in 1..GUESS_GRID {
                let s = a + (b - a) * f64::from(i) / f64::from(GUESS_GRID);
                let (u, v) = if round == 0 { (turn, s) } else { (s, turn) };
                let Some((p, _, _)) = self.at(u, v)? else {
                    continue;
                };
                let (rho, h) = meridian(p);
                let off = (rho - rho_x) * (rho - rho_x) + (h - h_x) * (h - h_x);
                if off.is_finite() && start.is_none_or(|(best, _)| off < best) {
                    start = Some((off, s));
                }
            }
        }
        let Some((_, s0)) = start else {
            return Ok(None);
        };
        let turn_at = Ivl::from(turn);
        let uv = |s: Ivl| {
            if round == 0 {
                (turn_at, s)
            } else {
                (s, turn_at)
            }
        };
        let at = |y: [f64; 1]| -> Result<Linearised<1>> {
            let [s] = y;
            let (u, v) = uv(Ivl::from(s));
            let Some(jet) = self.jet_near(u, v, x)? else {
                return Ok(None);
            };
            let ds = if round == 0 { jet.sv } else { jet.su };
            Ok(equation(jet.p).map(|(f, g)| ([f.mid()], [[dot(g, ds).mid()]])))
        };
        let inverse = |j: &[[f64; 1]; 1]| {
            let [[a]] = *j;
            (a.is_finite() && a != 0.0).then(|| [[1.0 / a]])
        };
        let Some([root]) = newton([s0], &at, &inverse)? else {
            return Ok(None);
        };
        let Some((_, j)) = at([root])? else {
            return Ok(None);
        };
        let Some(c) = inverse(&j) else {
            return Ok(None);
        };
        let s_root = Ivl::from(root);
        let value = |_: [Ivl; 1]| -> Result<Option<[Ivl; 1]>> {
            let (u, v) = uv(s_root);
            let Some(jet) = self.jet_near(u, v, x)? else {
                return Ok(None);
            };
            Ok(equation(jet.p).map(|(f, _)| [f]))
        };
        let jacobian = |y: [Ivl; 1]| -> Result<Option<[[Ivl; 1]; 1]>> {
            let [ds] = y;
            let (u, v) = uv(s_root + ds);
            let Some(jet) = self.jet_near(u, v, x)? else {
                return Ok(None);
            };
            let along = if round == 0 { jet.sv } else { jet.su };
            Ok(equation(jet.p).map(|(_, g)| [[dot(g, along)]]))
        };
        let Some([ds]) = krawczyk([0.0], c, &value, &jacobian)? else {
            return Ok(None);
        };
        let s = s_root + ds;
        if !(low <= s.lo && s.hi <= high) {
            return Ok(None);
        }
        let (u, v) = uv(s);
        let Some(met) = self.jet_as_built(u, v, x)? else {
            return Ok(None);
        };
        let on_nappe = matches!(q, Implicit::Plane { .. }) || super::quadric::on_nappe(q, met.p);
        if !on_nappe {
            return Ok(None);
        }
        // the net's own row through the meeting (an offset's base row: a circle about the
        // axis is offset to another)
        let (u, v) = uv(s_root);
        let Some(base) = self
            .part_jet_of(
                Part::On(u.lo, u.hi),
                Part::On(v.lo, v.hi),
                Form::Lines,
                None,
                None,
            )?
            .map(|j| middle(j.p))
        else {
            return Ok(None);
        };
        let (radius, height) = meridian(base);
        let direction = if round == 0 {
            Direction::U
        } else {
            Direction::V
        };
        let row = BSplineCurve::from_nurb(extract_iso_crv(&self.nurb, root, direction)?, 3, false);
        let across = Implicit::Plane {
            origin: origin + axis * height,
            normal: axis,
        };
        let around = Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle: 0.0,
        };
        let (Some(dh), Some(dr)) = (
            curve_off_bound(&row, &across)?,
            curve_off_bound(&row, &around)?,
        ) else {
            return Ok(None);
        };
        if !(dh <= self.tolerance && dr <= self.tolerance) {
            return Ok(None);
        }
        let from = sub(met.p, point(origin));
        let h = dot(from, point(axis));
        let radial = sub(from, scale(point(axis), h));
        let square = dot(radial, radial);
        if !(square.lo > 0.0 && square.is_finite() && h.is_finite()) {
            return Ok(None);
        }
        Ok(Some(MeetingCircle {
            origin,
            axis,
            rho: square.sqrt() + Ivl::new(-dr, dr),
            h: h + Ivl::new(-dh, dh),
        }))
    }

    /// Whether the net is proved to rise, or to fall, along `normal` all the way in one of its
    /// parameter directions: each of its lines in that direction then meets a plane across `normal`
    /// at most once, on the net and on its straight continuation ([`Net::passes_one_way`]).
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn runs_one_way(&self, k: &Kernel, normal: Vec3) -> Result<bool> {
        self.passes_one_way(k, normal, None)
    }

    /// Whether each of the net's lines in one of its parameter directions is proved to rise, or each
    /// to fall, along `normal` wherever it is `near` a plane across it: within a height of a point of
    /// that plane, or anywhere for `None`. A line that rises wherever it is among those heights cannot
    /// come back to them once it has left: it goes through them all in one run, and so through the plane
    /// at most once, on the net and on its straight continuation, with no crest or dip between any two
    /// of its points there. What it does farther from the plane does not matter.
    ///
    /// The partial's sign and the height are enclosed over boxes, each halved both ways where neither
    /// decides it, at most [`NEAR_BOXES`] of them, or
    /// [`ONE_WAY_BOXES`] for the whole net. The lines run on straight from their ends, so a box
    /// clear of the heights at one whose continuation could turn back into them (past them at the lines'
    /// end, short of them at their start) needs the partial's sign as well, on that end alone.
    ///
    /// # Errors
    ///
    /// A cancel.
    #[allow(clippy::many_single_char_names)] // a box of the parameters and its middle
    pub(super) fn passes_one_way(
        &self,
        k: &Kernel,
        normal: Vec3,
        near: Option<(Vec3, f64)>,
    ) -> Result<bool> {
        let [(u0, u1), (v0, v1)] = self.range;
        // (heights are measured along `normal` as it is, of any length)
        let near = near.map(|(on, within)| (on, round_up(within * length_bound(point(normal)))));
        let most = if near.is_some() {
            NEAR_BOXES
        } else {
            ONE_WAY_BOXES
        };
        for (along_u, way) in [(true, 1.0), (true, -1.0), (false, 1.0), (false, -1.0)] {
            let mut boxes = vec![[u0, u1, v0, v1]];
            let mut seen = 0_usize;
            let proved = loop {
                let Some([a, b, c, d]) = boxes.pop() else {
                    break true;
                };
                // (a poll is a unit of an operation's work, a box far less)
                if seen % BOXES_A_POLL == 0 {
                    k.check_cancelled(super::LOCAL_OP)?;
                }
                seen += 1;
                let (u, v) = (0.5 * (a + b), 0.5 * (c + d));
                let Some((about, su, sv)) = self.at(u, v)? else {
                    break false;
                };
                // a middle near the plane that runs the other way, or level (round the axis, along an
                // extrusion's outline), is no proof: the boxes need not be used up on it
                let slope = (if along_u { su } else { sv }).dot(normal) * way;
                let is_near =
                    near.is_none_or(|(on, within)| (about - on).dot(normal).abs() <= within);
                if is_near && (slope.is_nan() || slope <= 0.0) {
                    break false;
                }
                let along = |x: I3| dot(x, point(normal)) * Ivl::from(way);
                let jet = |u: Ivl, v: Ivl| self.jet_as(u, v, Form::Lines, Some(about));
                let rises = |jet: Option<Jet>| {
                    jet.is_some_and(|jet| along(if along_u { jet.su } else { jet.sv }).lo > 0.0)
                };
                let (over_u, over_v) = (Ivl::new(a, b), Ivl::new(c, d));
                let whole = jet(over_u, over_v)?;
                if rises(whole) {
                    continue;
                }
                let height = near.zip(whole).map(|((on, within), jet)| {
                    let height = along(sub(jet.p, point(on)));
                    (height.hi < -within, height.lo > within)
                });
                // the end a line could turn back into the heights from, where the box holds it
                let (at, turns) = match height {
                    Some((true, _)) if along_u => (a, a <= u0),
                    Some((true, _)) => (c, c <= v0),
                    Some((_, true)) if along_u => (b, b >= u1),
                    Some((_, true)) => (d, d >= v1),
                    _ => (0.0, true),
                };
                let clear = height.is_some_and(|(short, past)| short || past);
                if clear && !turns {
                    continue;
                }
                if clear {
                    let end = Ivl::from(at);
                    let (u, v) = if along_u {
                        (end, over_v)
                    } else {
                        (over_u, end)
                    };
                    if rises(jet(u, v)?) {
                        continue;
                    }
                }
                if seen + boxes.len() + 4 > most {
                    break false;
                }
                boxes.extend([[a, u, c, v], [u, b, c, v], [a, u, v, d], [u, b, v, d]]);
            };
            if proved {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// How far the net is moved from where its base's normal line through `x` held `x`, a point of
    /// the wall as it stood: that point is carried so far. `None` for a net that is no offset, and where
    /// no such line is found.
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn carries(&self, x: Vec3) -> Result<Option<f64>> {
        let Some(to) = self.offset else {
            return Ok(None);
        };
        let foot = self.normal_foot(x, Vec3::ZERO, None, self.tolerance)?;
        Ok(foot.map(|foot| (to - foot.root[2]).abs()))
    }

    /// Whether the net is taken offset from its stored control net.
    pub(super) fn is_offset(&self) -> bool {
        self.offset.is_some()
    }

    /// Whether the net closes in at least one parameter direction (e.g. a periodic spline
    /// wall or closed fillet loop).
    pub(super) fn is_closed(&self) -> bool {
        let [u, v] = self.closed;
        u || v
    }

    /// The point and partials at `(u, v)`, as floating point numbers (for Newton's
    /// steps), past a u side on the homogeneous lines ([`Form::Lines`]); `None` where
    /// [`Net::jet`] encloses nothing there.
    fn at(&self, u: f64, v: f64) -> Result<Option<(Vec3, Vec3, Vec3)>> {
        if self.is_closed() {
            if let Some(hit) = self.at_fast(u, v) {
                return Ok(Some(hit));
            }
        }
        Ok(self
            .jet_as(Ivl::from(u), Ivl::from(v), Form::Lines, None)?
            .map(|j| (middle(j.p), middle(j.su), middle(j.sv))))
    }

    /// [`Net::at`] of the offset by `offset` of the net's base, whatever its own offset.
    fn at_offset(&self, u: f64, v: f64, offset: f64) -> Result<Option<(Vec3, Vec3, Vec3)>> {
        let (Some(us), Some(vs)) = (self.parts(0, u, u), self.parts(1, v, v)) else {
            return Ok(None);
        };
        let (Some(&pu), Some(&pv)) = (us.first(), vs.first()) else {
            return Ok(None);
        };
        Ok(self
            .part_jet_of(pu, pv, Form::Lines, None, Some(offset))?
            .map(|j| (middle(j.p), middle(j.su), middle(j.sv))))
    }

    /// The net's point and partials at `(u, v)`, there or on the way ([`Way`]).
    fn on_the_way(&self, u: f64, v: f64, way: Way) -> Result<Option<(Vec3, Vec3, Vec3)>> {
        match (way, self.offset) {
            (Way::Part(from, s), Some(to)) => self.at_offset(u, v, from + (to - from) * s),
            _ => self.at(u, v),
        }
    }

    /// The parameters at which the net stood at `x` before it moved, and its offset then
    /// ([`Net::normal_foot`]); for a net that is no offset, its foot.
    ///
    /// # Errors
    ///
    /// A cancel.
    fn stood_at(&self, x: Vec3) -> Result<Option<([f64; 2], f64)>> {
        if self.offset.is_none() {
            return Ok(self.foot(x, None)?.map(|uv| (uv, 0.0)));
        }
        let foot = self.normal_foot(x, Vec3::ZERO, None, self.tolerance)?;
        Ok(foot.map(|foot| {
            let [_, _, from] = foot.root;
            (foot.uv, from)
        }))
    }

    /// The parameters on a grid over the knots whose point is nearest `x` (Newton's first
    /// guess only).
    fn nearest_on_grid(&self, x: Vec3) -> Result<Option<(f64, f64)>> {
        self.nearest_on_grid_by(&|p| (p - x).length())
    }

    /// The parameters on a grid over the knots whose point is nearest the line `x0 + τ u`
    /// (`u` a unit vector), and that point's `τ`: Newton's first guess for the line's meeting
    /// (the point nearest the line's foot can be where the net is tangent to it, a tangent
    /// edge's, where Newton's step is not defined).
    fn nearest_to_line(&self, x0: Vec3, u: Vec3) -> Result<Option<[f64; 3]>> {
        let off = |p: Vec3| {
            let d = p - x0;
            (d - u * d.dot(u)).length()
        };
        let Some((a, b)) = self.nearest_on_grid_by(&off)? else {
            return Ok(None);
        };
        Ok(self.at(a, b)?.map(|(p, _, _)| [a, b, (p - x0).dot(u)]))
    }

    /// The net's data as bits, for an edge's bound to be taken again from its other face
    /// ([`super::EdgeBounds`]): the offset, the degrees and counts, the knots, the
    /// homogeneous control points, the parameter range, which directions are closed and which
    /// sides are extended or continued, and the tolerance. Two nets with the same bits are the
    /// same surface, extended alike.
    pub(super) fn bits(&self) -> Vec<u64> {
        let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
        let [(u0, u1), (v0, v1)] = self.range;
        let mut out = vec![3, self.offset.map_or(u64::MAX, f64::to_bits)];
        out.extend([self.cn.p, self.cn.q, self.cn.nu, self.cn.nv].map(count));
        for list in [&self.cn.u, &self.cn.v, &self.cn.pw] {
            out.push(count(list.len()));
            out.extend(list.iter().map(|x| x.to_bits()));
        }
        out.extend([u0.to_bits(), u1.to_bits(), v0.to_bits(), v1.to_bits()]);
        out.extend(
            self.closed
                .iter()
                .chain(&self.extends)
                .chain(&self.continues)
                .map(|&b| u64::from(b)),
        );
        out.push(self.tolerance.to_bits());
        out
    }

    /// The parameters of the point of the net itself (not its offset, [`Net::offset`]) on
    /// its knots nearest `x`: Gauss–Newton on `(G − x) · G_u = (G − x) · G_v = 0` from
    /// `start`, kept where it ends within the net's tolerance of `x`, else from the point
    /// nearest `x` among the net's knots and span middles ([`Net::nearest_on_knots`]).
    /// Newton's start only, for a point of the edge, which lies on the net: an offset's
    /// meeting there is the one near those parameters (an offset is parametrised as its
    /// net), where a start from the knots alone may lie a turn away on a thread's flank.
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn foot(&self, x: Vec3, start: Option<[f64; 2]>) -> Result<Option<[f64; 2]>> {
        let [(u0, u1), (v0, v1)] = self.range;
        let on = |u: f64, v: f64| -> Result<Option<(Vec3, Vec3, Vec3)>> {
            let (Some(us), Some(vs)) = (self.parts(0, u, u), self.parts(1, v, v)) else {
                return Ok(None);
            };
            let (Some(&pu), Some(&pv)) = (us.first(), vs.first()) else {
                return Ok(None);
            };
            Ok(self
                .part_jet_of(pu, pv, Form::Lines, None, None)?
                .map(|j| (middle(j.p), middle(j.su), middle(j.sv))))
        };
        let descend = |[mut u, mut v]: [f64; 2]| -> Result<Option<([f64; 2], f64)>> {
            for _ in 0..NEWTON_STEPS {
                let Some((g, gu, gv)) = on(u, v)? else {
                    return Ok(None);
                };
                let r = g - x;
                let (a, b, c) = (gu.dot(gu), gu.dot(gv), gv.dot(gv));
                let det = a * c - b * b;
                if !(det.is_finite() && det > 0.0) {
                    break;
                }
                let (e, f) = (r.dot(gu), r.dot(gv));
                let (nu, nv) = (
                    (u - (c * e - b * f) / det).max(u0).min(u1),
                    (v - (a * f - b * e) / det).max(v0).min(v1),
                );
                #[allow(clippy::float_cmp)] // a step that changes nothing
                let still = nu == u && nv == v;
                (u, v) = (nu, nv);
                if still {
                    break;
                }
            }
            Ok(on(u, v)?.map(|(g, _, _)| ([u, v], (g - x).length())))
        };
        if let Some(s) = start {
            if let Some((uv, d)) = descend(s)? {
                if d <= self.tolerance {
                    return Ok(Some(uv));
                }
            }
        }
        let Some((u, v)) = self.nearest_on_knots(x)? else {
            return Ok(None);
        };
        Ok(descend([u, v])?.map(|(uv, _)| uv))
    }

    /// The parameters `(u, v)` at which the net's normal line runs through `x`, and their rates
    /// as `x` moves at each of `rates`: the root of `G(u, v) + e n(u, v) = x` in `(u, v, e)`,
    /// `n` the net's unit normal, by Newton's steps from `start` (the last piece's root), or
    /// from the net's own nearest point ([`Net::foot`]) with `e` its height there; `None` where
    /// they end more than `tolerance` from `x`. A net and
    /// every offset of it have one normal line at one `(u, v)`, so these are the parameters at
    /// which any of them passes `x`, however far the net itself is from it: where a wall
    /// stood, and where the point it carried is after a move. A choice of parameters only:
    /// what is proved is proved at them, whatever they are.
    ///
    /// # Errors
    ///
    /// A cancel.
    fn normal_foot(
        &self,
        x: Vec3,
        rate: Vec3,
        start: Option<[f64; 3]>,
        tolerance: f64,
    ) -> Result<Option<NormalFoot>> {
        // the point `G + e n − x` and its partials in `u`, `v` and `e`
        let at = |[u, v, e]: [f64; 3]| -> Result<Linearised<3>> {
            let (Some(us), Some(vs)) = (self.parts(0, u, u), self.parts(1, v, v)) else {
                return Ok(None);
            };
            let (Some(&pu), Some(&pv)) = (us.first(), vs.first()) else {
                return Ok(None);
            };
            let (Some(bare), Some(moved)) = (
                self.part_jet_of(pu, pv, Form::Lines, None, None)?,
                self.part_jet_of(pu, pv, Form::Lines, None, Some(e))?,
            ) else {
                return Ok(None);
            };
            let n = middle(bare.su).cross(middle(bare.sv));
            let length = n.length();
            if !(length.is_finite() && length > 0.0) {
                return Ok(None);
            }
            let n = n / length;
            let (r, su, sv) = (middle(moved.p) - x, middle(moved.su), middle(moved.sv));
            Ok(Some((
                [r.x, r.y, r.z],
                [[su.x, su.y, su.z], [sv.x, sv.y, sv.z], [n.x, n.y, n.z]],
            )))
        };
        let solved = |start: [f64; 3]| -> Result<Option<NormalFoot>> {
            let Some(root) = newton(start, &at, &inverse_of_columns3)? else {
                return Ok(None);
            };
            let Some((off, j)) = at(root)? else {
                return Ok(None);
            };
            let [a, b, c] = off;
            // (Newton's steps ended without a root: no normal line through `x` there)
            if Vec3::new(a, b, c).length() > tolerance {
                return Ok(None);
            }
            Ok(inverse_of_columns3(&j).map(|[to_u, to_v, _]| {
                let along = |[a, b, c]: [f64; 3]| Vec3::new(a, b, c).dot(rate);
                let [u, v, _] = root;
                NormalFoot {
                    root,
                    uv: [u, v],
                    rate: [along(to_u), along(to_v)],
                }
            }))
        };
        if let Some(start) = start {
            if let Some(found) = solved(start)? {
                return Ok(Some(found));
            }
        }
        let Some([u, v]) = self.foot(x, None)? else {
            return Ok(None);
        };
        let Some((off, [_, _, n])) = at([u, v, 0.0])? else {
            return Ok(None);
        };
        let ([a, b, c], [nx, ny, nz]) = (off, n);
        let height = -Vec3::new(a, b, c).dot(Vec3::new(nx, ny, nz));
        solved([u, v, height])
    }

    /// The parameters whose point is nearest `x` among the net's knots and the middles of
    /// its spans, every pair of the two directions' (Newton's first guess only: a net that
    /// winds several turns, a thread's flank, meets a section once a turn, and a start on
    /// the grid's coarser cells may lead to another turn's meeting).
    ///
    /// # Errors
    ///
    /// A cancel.
    fn nearest_on_knots(&self, x: Vec3) -> Result<Option<(f64, f64)>> {
        let stations = |knots: &[f64], (r0, r1): (f64, f64)| {
            let mut out: Vec<f64> = Vec::new();
            for w in knots.windows(2) {
                if let [a, b] = *w {
                    if a < b && a >= r0 && b <= r1 {
                        out.extend([a, 0.5 * (a + b), b]);
                    }
                }
            }
            out.dedup();
            out
        };
        if self.stations.get().is_none() {
            let [ru, rv] = self.range;
            let (us, vs) = (stations(&self.cn.u, ru), stations(&self.cn.v, rv));
            let mut points = Vec::new();
            for &u in &us {
                for &v in &vs {
                    if let Some((p, _, _)) = self.at(u, v)? {
                        points.push(((u, v), p));
                    }
                }
            }
            // (a thread that got here first stored the same points)
            let _ = self.stations.set(points);
        }
        let Some(points) = self.stations.get() else {
            return Ok(None);
        };
        let mut best: Option<(f64, (f64, f64))> = None;
        for &(uv, p) in points {
            let d = (p - x).length();
            if d.is_finite() && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, uv));
            }
        }
        Ok(best.map(|(_, uv)| uv))
    }

    /// The parameters on a grid over the knots where `distance` of the point is least.
    fn nearest_on_grid_by(&self, distance: &dyn Fn(Vec3) -> f64) -> Result<Option<(f64, f64)>> {
        let [(u0, u1), (v0, v1)] = self.range;
        let mut best: Option<(f64, (f64, f64))> = None;
        for i in 0..=GUESS_GRID {
            for j in 0..=GUESS_GRID {
                let u = u0 + (u1 - u0) * f64::from(i) / f64::from(GUESS_GRID);
                let v = v0 + (v1 - v0) * f64::from(j) / f64::from(GUESS_GRID);
                let Some((p, _, _)) = self.at(u, v)? else {
                    continue;
                };
                let d = distance(p);
                if d.is_finite() && best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, (u, v)));
                }
            }
        }
        Ok(best.map(|(_, uv)| uv))
    }
}

impl Net {
    /// The original trim coordinates still address this form, including its knot domains.
    pub(super) fn keeps_trim_parameters(&self, form: &BSplineSurface) -> bool {
        self.offset.is_none() && form.gw_nurb() == Some(&self.nurb)
    }

    /// A straight, isoparametric trim along a clamped boundary of the net. The
    /// extracted control row lies on the net and the UV trim supplies its range.
    pub(super) fn boundary_trim(&self, trim: &Curve) -> Result<Option<(BSplineCurve, Extent1d)>> {
        let line;
        let form = match trim.kind() {
            CurveKind::BSpline(form) => form,
            CurveKind::Line(curve) => {
                line = curve.base_with_nurb()?;
                &*line
            }
            _ => return Ok(None),
        };
        let Some(nurb) = form.gw_nurb() else {
            return Ok(None);
        };
        if nurb.degree() != 1 || nurb.cpts().len() != 2 || nurb.is_rational() {
            return Ok(None);
        }
        let ends = form.ends()?;
        let (a, b) = (ends.start, ends.end);
        let [(u0, u1), (v0, v1)] = self.range;
        let (at, direction, start, end, lower, upper) = if a.x == b.x && (a.x == u0 || a.x == u1) {
            (a.x, Direction::V, a.y, b.y, v0, v1)
        } else if a.y == b.y && (a.y == v0 || a.y == v1) {
            (a.y, Direction::U, a.x, b.x, u0, u1)
        } else {
            return Ok(None);
        };
        if !(start.is_finite() && end.is_finite()) {
            return Ok(None);
        }
        let (lo, hi) = (start.min(end), start.max(end));
        if !(lower <= lo && lo < hi && hi <= upper) {
            return Ok(None);
        }
        let curve = extract_iso_crv(&self.nurb, at, direction)?;
        Ok(Some((
            BSplineCurve::from_nurb(curve, 3, false),
            Extent1d::from_min_max(lo, hi),
        )))
    }

    /// The sides (`BoxSide::ALL` order) whose boundary row lies on the plane `plane` within
    /// `tolerance` and passes the vertex `p` within it: the row is then where the plane and
    /// the net meet at that vertex, the corner's curve there. On the plane: every control
    /// point of the row within `tolerance` of it ([`super::plane_distance`], a certified
    /// bound), so the row, in their convex hull (weights positive), is too. Past the vertex:
    /// a point of the row, enclosed, within `tolerance` of `p` ([`Net::row_near`]).
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn rows_through(
        &self,
        plane: super::Tangent,
        tolerance: f64,
        p: Vec3,
    ) -> Result<Vec<usize>> {
        let mut out = Vec::new();
        for side in self.rows_on(plane, tolerance) {
            if self.row_near(side, p)?.is_some_and(|d| d <= tolerance) {
                out.push(side);
            }
        }
        Ok(out)
    }

    /// The row of `side` (`BoxSide::ALL` order) as its fixed parameter, whether it runs
    /// along u, and its parameter range.
    fn row(&self, side: usize) -> Option<(f64, bool, (f64, f64))> {
        let [(u0, u1), (v0, v1)] = self.range;
        Some(match side {
            0 => (u0, false, (v0, v1)),
            1 => (u1, false, (v0, v1)),
            2 => (v0, true, (u0, u1)),
            3 => (v1, true, (u0, u1)),
            _ => return None,
        })
    }

    /// A closed direction runs round its knots, however far the face is extended. A
    /// finite ball holding the whole row therefore holds every possible crossing on it.
    /// An open row can reach a crossing past either end; its knots do not bound it.
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn closed_row_within(&self, side: usize, ball: super::Horizon) -> Result<bool> {
        let Some((fixed, along_u, (lo, hi))) = self.row(side) else {
            return Ok(false);
        };
        let closed = if along_u {
            self.closed[0]
        } else {
            self.closed[1]
        };
        if !closed {
            return Ok(false);
        }
        let t = Ivl::new(lo, hi);
        let fixed = Ivl::from(fixed);
        let (u, v) = if along_u { (t, fixed) } else { (fixed, t) };
        Ok(self.jet_near(u, v, ball.pivot)?.is_some_and(|j| {
            crate::geom::interval_vector::norm(sub(j.p, point(ball.pivot))).hi <= ball.radius
        }))
    }

    /// The parameter, along the row of `side` and within its range, of its point near `p`:
    /// Gauss–Newton from the grid point nearest `p` (a choice only, nothing is proved of it).
    ///
    /// # Errors
    ///
    /// A cancel.
    fn row_foot(&self, side: usize, p: Vec3) -> Result<Option<f64>> {
        let Some((fixed, along_u, (r0, r1))) = self.row(side) else {
            return Ok(None);
        };
        let at = |t: f64| -> Result<Option<(Vec3, Vec3, Vec3)>> {
            if along_u {
                self.at(t, fixed)
            } else {
                self.at(fixed, t)
            }
        };
        let mut best: Option<(f64, f64)> = None;
        for i in 0..=GUESS_GRID {
            let t = r0 + (r1 - r0) * f64::from(i) / f64::from(GUESS_GRID);
            if let Some((x, _, _)) = at(t)? {
                let d = (x - p).length();
                if d.is_finite() && best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, t));
                }
            }
        }
        let Some((_, mut t)) = best else {
            return Ok(None);
        };
        for _ in 0..NEWTON_STEPS {
            let Some((x, su, sv)) = at(t)? else {
                return Ok(None);
            };
            let d = if along_u { su } else { sv };
            let dd = d.dot(d);
            if !(dd.is_finite() && dd > 0.0) {
                break;
            }
            t = (t - (x - p).dot(d) / dd).max(r0).min(r1);
        }
        Ok(Some(t))
    }

    /// An upper bound on the distance from `p` of the row of `side` over its range: the
    /// enclosed distance of one point of it ([`Net::row_foot`]; any point of the row bounds
    /// the distance from above).
    ///
    /// # Errors
    ///
    /// A cancel.
    fn row_near(&self, side: usize, p: Vec3) -> Result<Option<f64>> {
        let (Some((fixed, along_u, _)), Some(t)) = (self.row(side), self.row_foot(side, p)?) else {
            return Ok(None);
        };
        let jet = if along_u {
            self.jet(Ivl::from(t), Ivl::from(fixed))?
        } else {
            self.jet(Ivl::from(fixed), Ivl::from(t))?
        };
        Ok(jet.map(|g| length_bound(sub(g.p, point(p)))))
    }

    /// The sides (`BoxSide::ALL` order) whose boundary row lies on `plane` within
    /// `tolerance` ([`Net::rows_through`]); none for an offset ([`Net::offset`]), whose rows
    /// are not the net's control rows.
    fn rows_on(&self, plane: super::Tangent, tolerance: f64) -> Vec<usize> {
        // an offset's rows are not the net's control rows
        if self.offset.is_some() {
            return Vec::new();
        }
        let point = |i: usize, j: usize| {
            let at = i.checked_mul(self.cn.nv)?.checked_add(j)?.checked_mul(4)?;
            match *self.cn.pw.get(at..at.checked_add(4)?)? {
                [x, y, z, w] if w > 0.0 => Some(Vec3::new(x / w, y / w, z / w)),
                _ => None,
            }
        };
        let (lu, lv) = (self.cn.nu.saturating_sub(1), self.cn.nv.saturating_sub(1));
        let on = |row: Vec<(usize, usize)>| {
            row.into_iter().all(|(i, j)| {
                point(i, j).is_some_and(|x| super::plane_distance(x, plane) <= tolerance)
            })
        };
        [
            on((0..self.cn.nv).map(|j| (0, j)).collect()),
            on((0..self.cn.nv).map(|j| (lu, j)).collect()),
            on((0..self.cn.nu).map(|i| (i, 0)).collect()),
            on((0..self.cn.nu).map(|i| (i, lv)).collect()),
        ]
        .iter()
        .enumerate()
        .filter_map(|(side, &yes)| yes.then_some(side))
        .collect()
    }

    /// Where the boundary row of `side` (`BoxSide::ALL` order), continued along the
    /// extension past the box, crosses the plane `(origin, normal)`: an upper bound on the
    /// distance from `p` of a crossing proved by Krawczyk's test on `normal · (G − origin) = 0`
    /// along the row (module docs), or `None`. The caller has proved the row passes `p`
    /// ([`Net::rows_through`]).
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn row_meets(
        &self,
        side: usize,
        origin: Vec3,
        normal: Vec3,
        p: Vec3,
    ) -> Result<Option<f64>> {
        let Some((fixed, along_u, (r0, r1))) = self.row(side) else {
            return Ok(None);
        };
        let (n, o) = (point(normal), point(origin));
        let jet = |t: Ivl| -> Result<Option<Jet>> {
            if along_u {
                self.jet_near(t, Ivl::from(fixed), p)
            } else {
                self.jet_near(Ivl::from(fixed), t, p)
            }
        };
        let numbers = |t: f64| -> Result<Option<(Vec3, Vec3, Vec3)>> {
            if along_u {
                self.at(t, fixed)
            } else {
                self.at(fixed, t)
            }
        };
        let at = |y: [f64; 1]| -> Result<Linearised<1>> {
            let [t] = y;
            Ok(numbers(t)?.map(|(x, su, sv)| {
                let d = if along_u { su } else { sv };
                ([(x - origin).dot(normal)], [[normal.dot(d)]])
            }))
        };
        // Newton's start: the row's point nearest the plane, on a grid along it (the point
        // nearest the vertex can be where the row is tangent to the plane, a tangent edge's,
        // where Newton's step is not defined)
        let mut start: Option<(f64, f64)> = None;
        for i in 0..=GUESS_GRID {
            let t = r0 + (r1 - r0) * f64::from(i) / f64::from(GUESS_GRID);
            if let Some((x, _, _)) = numbers(t)? {
                let d = (x - origin).dot(normal).abs();
                if d.is_finite() && start.is_none_or(|(b, _)| d < b) {
                    start = Some((d, t));
                }
            }
        }
        let Some((_, t)) = start else {
            return Ok(None);
        };
        let inverse = |j: &[[f64; 1]; 1]| {
            let [[a]] = *j;
            (a.is_finite() && a != 0.0).then(|| [[1.0 / a]])
        };
        let Some(root) = newton([t], &at, &inverse)? else {
            return Ok(None);
        };
        let Some((_, j)) = at(root)? else {
            return Ok(None);
        };
        let Some(c) = inverse(&j) else {
            return Ok(None);
        };
        let value = |y: [Ivl; 1]| -> Result<Option<[Ivl; 1]>> {
            let [t] = y;
            Ok(jet(t)?.map(|g| [dot(n, sub(g.p, o))]))
        };
        let jacobian = |y: [Ivl; 1]| -> Result<Option<[[Ivl; 1]; 1]>> {
            let [t] = y;
            Ok(jet(t)?.map(|g| [[dot(n, if along_u { g.su } else { g.sv })]]))
        };
        let Some([t]) = krawczyk(root, c, &value, &jacobian)? else {
            return Ok(None);
        };
        let built = if along_u {
            self.jet_as_built(t, Ivl::from(fixed), p)?
        } else {
            self.jet_as_built(Ivl::from(fixed), t, p)?
        };
        Ok(built.map(|g| length_bound(sub(g.p, point(p)))))
    }

    /// The sides (`BoxSide::ALL` order) whose boundary row on the net itself (not its offset,
    /// [`Net::offset`]) passes the point `p` of the B-rep within `tolerance`
    /// ([`Net::row_near`]).
    ///
    /// # Errors
    ///
    /// A cancel.
    fn base_rows_at(&self, p: Vec3, tolerance: f64) -> Result<Vec<usize>> {
        let base;
        let net = if self.offset.is_some() {
            base = Self {
                offset: None,
                ..self.clone()
            };
            &base
        } else {
            self
        };
        let mut out = Vec::new();
        for side in 0..BoxSide::ALL.len() {
            if net.row_near(side, p)?.is_some_and(|d| d <= tolerance) {
                out.push(side);
            }
        }
        Ok(out)
    }

    /// Where the boundary row of `side` (`BoxSide::ALL` order), continued along the extension
    /// past the box, crosses the quadric `q` near the vertex `p`: the crossing enclosed, proved
    /// by Krawczyk's test on `Q(G) = 0` along the row (module docs), on the quadric's own nappe
    /// ([`super::quadric::on_nappe`]) and on the surface as built ([`Net::jet_as_built`]), or
    /// `None`. Newton starts from the row's point near `p`: a row can cross a quadric twice (a
    /// ruling square to a cylinder's axis does), and the corner's crossing is the near one.
    ///
    /// # Errors
    ///
    /// A cancel.
    fn row_meets_quadric(&self, side: usize, q: &Implicit, p: Vec3) -> Result<Option<I3>> {
        let (Some((fixed, along_u, _)), Some(start)) = (self.row(side), self.row_foot(side, p)?)
        else {
            return Ok(None);
        };
        let at = |y: [f64; 1]| -> Result<Linearised<1>> {
            let [t] = y;
            let found = if along_u {
                self.at(t, fixed)?
            } else {
                self.at(fixed, t)?
            };
            let Some((x, su, sv)) = found else {
                return Ok(None);
            };
            let d = if along_u { su } else { sv };
            Ok(quadric_value_and_gradient(q, point(x))
                .map(|(f, g)| ([f.mid()], [[middle(g).dot(d)]])))
        };
        let inverse = |j: &[[f64; 1]; 1]| {
            let [[a]] = *j;
            (a.is_finite() && a != 0.0).then(|| [[1.0 / a]])
        };
        let Some(root) = newton([start], &at, &inverse)? else {
            return Ok(None);
        };
        let Some((_, j)) = at(root)? else {
            return Ok(None);
        };
        let Some(c) = inverse(&j) else {
            return Ok(None);
        };
        let jet = |t: Ivl| -> Result<Option<Jet>> {
            if along_u {
                self.jet_near(t, Ivl::from(fixed), p)
            } else {
                self.jet_near(Ivl::from(fixed), t, p)
            }
        };
        let value = |y: [Ivl; 1]| -> Result<Option<[Ivl; 1]>> {
            let [t] = y;
            Ok(jet(t)?
                .and_then(|g| quadric_value_and_gradient(q, g.p))
                .map(|(f, _)| [f]))
        };
        let jacobian = |y: [Ivl; 1]| -> Result<Option<[[Ivl; 1]; 1]>> {
            let [t] = y;
            Ok(jet(t)?.and_then(|g| {
                let along = if along_u { g.su } else { g.sv };
                quadric_value_and_gradient(q, g.p).map(|(_, gradient)| [[dot(gradient, along)]])
            }))
        };
        let Some([t]) = krawczyk(root, c, &value, &jacobian)? else {
            return Ok(None);
        };
        let built = if along_u {
            self.jet_as_built(t, Ivl::from(fixed), p)?
        } else {
            self.jet_as_built(Ivl::from(fixed), t, p)?
        };
        Ok(built
            .map(|g| g.p)
            .filter(|&x| super::quadric::on_nappe(q, x)))
    }

    /// The point and the rate of the row of `side` at `s` in `[0, 1]` along its range,
    /// enclosed over `s`; from its far end where `reversed`. `None` where [`Net::jet`] is.
    ///
    /// # Errors
    ///
    /// A cancel.
    fn row_at(&self, side: usize, s: Ivl, reversed: bool) -> Result<Option<(I3, I3)>> {
        let Some((fixed, along_u, (r0, r1))) = self.row(side) else {
            return Ok(None);
        };
        let (from, to) = if reversed { (r1, r0) } else { (r0, r1) };
        let rate = Ivl::from(to) - Ivl::from(from);
        let t = Ivl::from(from) + rate * s;
        // (the parameter is in the range: what is past it is the enclosure's rounding)
        let (lo, hi) = (t.lo.max(r0), t.hi.min(r1));
        if lo > hi {
            return Ok(None);
        }
        let (t, fixed) = (Ivl::new(lo, hi), Ivl::from(fixed));
        let jet = if along_u {
            self.jet(t, fixed)?
        } else {
            self.jet(fixed, t)?
        };
        Ok(jet.map(|g| (g.p, scale(if along_u { g.su } else { g.sv }, rate))))
    }
}

/// Whether the boundary rows `sa` of the net `a` and `sb` of the net `b` are one curve
/// within `tolerance`, point for point at equal parts of their ranges, in the same sense or
/// the opposite one. Each net is taken as it is given, an offset on its own
/// ([`Net::offset`]). Over a piece of the rows about its middle `m`, the difference `f` of
/// the two points is in `f(m) + f′ (s − m)`, `f′` enclosed over the piece, and the piece is
/// halved until that is no longer than `tolerance` (at most [`ROW_PIECES`] pieces). `false`
/// where it is not proved.
///
/// # Errors
///
/// A cancel.
fn rows_coincide(
    k: &Kernel,
    a: &Net,
    sa: usize,
    b: &Net,
    sb: usize,
    tolerance: f64,
) -> Result<bool> {
    // the difference of the points and of their rates
    let apart = |s: Ivl, reversed: bool| -> Result<Option<(I3, I3)>> {
        Ok(a.row_at(sa, s, false)?
            .zip(b.row_at(sb, s, reversed)?)
            .map(|((p, dp), (q, dq))| (sub(p, q), sub(dp, dq))))
    };
    'sense: for reversed in [false, true] {
        let mut pieces = vec![(0.0_f64, 1.0_f64)];
        let mut seen = 0_usize;
        while let Some((s0, s1)) = pieces.pop() {
            k.check_cancelled(super::LOCAL_OP)?;
            seen += 1;
            let m = 0.5 * (s0 + s1);
            let (Some((middle, _)), Some((_, rate))) = (
                apart(Ivl::from(m), reversed)?,
                apart(Ivl::new(s0, s1), reversed)?,
            ) else {
                continue 'sense;
            };
            let half = round_up((s1 - m).max(m - s0));
            if length_bound(add(middle, scale(rate, Ivl::new(-half, half)))) <= tolerance {
                continue;
            }
            // apart at the middle, or no nearer proved
            let near = length_bound(middle) <= tolerance;
            if !near || seen >= ROW_PIECES || !(s0 < m && m < s1) {
                continue 'sense;
            }
            pieces.push((m, s1));
            pieces.push((s0, m));
        }
        return Ok(true);
    }
    Ok(false)
}

/// The boundary rows (one of `a`, one of `b`, in `BoxSide::ALL` order) that the two nets join
/// along at the point `p` of the B-rep: on the nets themselves both pass `p` within
/// `tolerance` ([`Net::base_rows_at`]), and on the nets as given, each an offset or not, they
/// are one curve within it ([`rows_coincide`]). A swept wall stored in pieces is such nets,
/// one after the other along the sweep, and stays so when every piece is offset alike.
/// `None` where no two rows are proved so: a piece moved alone, or two nets at an angle.
///
/// # Errors
///
/// A cancel.
pub(super) fn joined_rows(
    k: &Kernel,
    a: &Net,
    b: &Net,
    p: Vec3,
    tolerance: f64,
) -> Result<Option<[usize; 2]>> {
    let of_b = b.base_rows_at(p, tolerance)?;
    if of_b.is_empty() {
        return Ok(None);
    }
    for sa in a.base_rows_at(p, tolerance)? {
        for &sb in &of_b {
            if rows_coincide(k, a, sa, b, sb, tolerance)? {
                return Ok(Some([sa, sb]));
            }
        }
    }
    Ok(None)
}

/// An upper bound on the distance from `p` of the row the nets `a` and `b` join along
/// (`rows`, [`joined_rows`]), taken on each of the two and the larger kept.
///
/// # Errors
///
/// A cancel.
pub(super) fn joined_row_distance(
    a: &Net,
    b: &Net,
    rows: [usize; 2],
    p: Vec3,
) -> Result<Option<f64>> {
    let [sa, sb] = rows;
    Ok(a.row_near(sa, p)?
        .zip(b.row_near(sb, p)?)
        .map(|(x, y)| x.max(y)))
}

/// Where the quadric `q` and the nets `a` and `b` meet, near the vertex `p`, for nets that
/// share a boundary row there: an upper bound on the distance from `p` of a point proved to be
/// on the quadric and, within `tolerance`, on both nets, or `None`. Nets that run on into each
/// other (a helical wall stored in half-turn pieces) are tangent along the row they share, so
/// their meeting with a quadric has no isolated root over the two nets' parameters for
/// Krawczyk's test to hold. The row itself crosses the quadric at one: each net's row that
/// passes `p` is continued to it on its own ([`Net::row_meets_quadric`]), and the two
/// crossings must be one point within `tolerance`. Of several such points, the nearest.
///
/// # Errors
///
/// A cancel.
pub(super) fn quadric_and_joined_nets_meet(
    a: &Net,
    b: &Net,
    q: &Implicit,
    p: Vec3,
    tolerance: f64,
) -> Result<Option<f64>> {
    let crossings = |n: &Net| -> Result<Vec<I3>> {
        let mut found = Vec::new();
        for side in n.base_rows_at(p, tolerance)? {
            found.extend(n.row_meets_quadric(side, q, p)?);
        }
        Ok(found)
    };
    let (on_a, on_b) = (crossings(a)?, crossings(b)?);
    let mut nearest: Option<f64> = None;
    for &x in &on_a {
        for &y in &on_b {
            if length_bound(sub(x, y)) <= tolerance {
                let reach = length_bound(sub(x, point(p))).max(length_bound(sub(y, point(p))));
                if reach.is_finite() {
                    nearest = Some(nearest.map_or(reach, |r| r.min(reach)));
                }
            }
        }
    }
    Ok(nearest)
}

/// Whether the offset of `cn` by `distance` has no jump across the base's inner knots of
/// multiplicity `p`, where the base is only C0: there its normal, which the offset moves
/// along, may turn, and the offset then jumps by `distance` times the turn, which the
/// certificates' mean-value enclosures do not hold across. The base's tangent directions
/// either side of such a knot line, at every control column, must agree within an angle
/// whose offset moves a point by at most `tolerance` (and at most 1e-3 radian): a G1 join,
/// such as one circle's arcs make, passes, a crease does not. A knot of lower multiplicity
/// is C1 and its normal runs on.
#[allow(clippy::float_cmp)] // a distance of exactly nought is no offset
fn offset_is_continuous(cn: &Nurbs, distance: f64, tolerance: f64) -> bool {
    if distance == 0.0 {
        return true;
    }
    let limit = (tolerance / distance.abs()).min(1e-3);
    // the homogeneous control point `(i, j)` (u-major)
    let point = |i: usize, j: usize| -> Option<[f64; 4]> {
        let at = i.checked_mul(cn.nv)?.checked_add(j)?.checked_mul(4)?;
        match cn.pw.get(at..at.checked_add(4)?)? {
            [x, y, z, w] => Some([*x, *y, *z, *w]),
            _ => None,
        }
    };
    joins_at_c0_knots(&cn.u, cn.p, cn.nv, &point, limit)
        && joins_at_c0_knots(&cn.v, cn.q, cn.nu, &|k, c| point(c, k), limit)
}

/// [`offset_is_continuous`] along one direction: `at(k, c)` is the control point `k` along
/// the direction in the column `c` of `across`. At a knot of multiplicity `p` the surface
/// passes through control point `k` (the one before the knot's first position), and its
/// one-sided derivative of the weighted points either side is along the step to the
/// neighbour (the surface's, `D_xyz − S D_w` for the step `D` of the homogeneous points and
/// the surface's point `S`, up to a positive factor).
#[allow(clippy::float_cmp)] // knots repeated as stored
fn joins_at_c0_knots(
    knots: &[f64],
    p: usize,
    across: usize,
    at: &dyn Fn(usize, usize) -> Option<[f64; 4]>,
    limit: f64,
) -> bool {
    let end = knots.len().saturating_sub(p.saturating_add(1));
    let mut first = p.saturating_add(1);
    while first < end {
        let Some(&knot) = knots.get(first) else {
            return false;
        };
        let mut run = 1_usize;
        while knots.get(first.saturating_add(run)) == Some(&knot) {
            run = run.saturating_add(1);
        }
        if run == p {
            let Some(k) = first.checked_sub(1) else {
                return false;
            };
            for c in 0..across {
                let (Some(before), Some(mid), Some(after)) = (
                    k.checked_sub(1).and_then(|b| at(b, c)),
                    at(k, c),
                    at(k.saturating_add(1), c),
                ) else {
                    return false;
                };
                let step = |from: [f64; 4], to: [f64; 4]| -> Option<[f64; 3]> {
                    if mid[3] <= 0.0 {
                        return None;
                    }
                    let s = [mid[0] / mid[3], mid[1] / mid[3], mid[2] / mid[3]];
                    let w = to[3] - from[3];
                    Some([
                        (to[0] - from[0]) - s[0] * w,
                        (to[1] - from[1]) - s[1] * w,
                        (to[2] - from[2]) - s[2] * w,
                    ])
                };
                let (Some(a), Some(b)) = (step(before, mid), step(mid, after)) else {
                    return false;
                };
                let len = |v: [f64; 3]| sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
                let cross = [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ];
                let along = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                let (la, lb) = (len(a), len(b));
                if !(la > 0.0 && lb > 0.0 && along > 0.0 && len(cross) <= limit * la * lb) {
                    return false;
                }
            }
        }
        first = first.saturating_add(run);
    }
    true
}

/// Whether the full knot vector `knots` of degree `p` is clamped at both ends (its first
/// and last knots each exactly `p + 1` times: a longer run ends the surface on its last
/// control row alone, at the end knot, where a net clamped `p + 1` times ends on the row
/// before) and has no inner knot of multiplicity above `p`.
fn clamped_and_continuous(knots: &[f64], p: usize) -> bool {
    let Some(ends) = p.checked_add(1) else {
        return false;
    };
    let (Some(head), Some(tail)) = (
        knots.get(..ends),
        knots.len().checked_sub(ends).and_then(|i| knots.get(i..)),
    ) else {
        return false;
    };
    #[allow(clippy::float_cmp)] // knots repeated as stored
    let flat = |run: &[f64]| run.windows(2).all(|w| matches!(w, [a, b] if a == b));
    if !(flat(head) && flat(tail)) || knots.len() < 2 * ends {
        return false;
    }
    // each end exactly `p + 1` times: the knot after the first run and the one before the
    // last differ from them
    let after = knots.get(ends);
    let before = ends
        .checked_add(1)
        .and_then(|e| knots.len().checked_sub(e))
        .and_then(|i| knots.get(i));
    #[allow(clippy::float_cmp)] // knots repeated as stored
    let longer = after == head.first() || before == tail.last();
    if longer {
        return false;
    }
    // an inner knot's multiplicity: a run of more than `p` equal knots
    let inner = knots
        .get(ends..knots.len().saturating_sub(ends))
        .unwrap_or(&[]);
    let mut run = 0_usize;
    let mut last = f64::NAN;
    for &x in inner {
        #[allow(clippy::float_cmp)] // knots repeated as stored
        let same = x == last;
        run = if same { run + 1 } else { 1 };
        last = x;
        if run > p {
            return false;
        }
    }
    true
}

/// A line `x0(s) + τ u(s)` over a parameter piece `[t0, t1]` about its middle `tm`:
/// the point-box values at `tm`, the centred values and first derivatives over the piece,
/// the midpoint values and derivatives as floating-point numbers (for Newton and the linear
/// tangent predictor), and `dt = [t0 - tm, t1 - tm]` holding `0`.
#[derive(Debug, Clone, Copy)]
pub(super) struct LinePiece {
    pub(super) x0_mid: I3,
    pub(super) u_mid: I3,
    pub(super) x0_over: I3,
    pub(super) dx0_over: I3,
    pub(super) u_over: I3,
    pub(super) du_over: I3,
    pub(super) mid_x0: Vec3,
    pub(super) mid_u: Vec3,
    pub(super) mid_dx0: Vec3,
    pub(super) mid_du: Vec3,
    pub(super) dt: Ivl,
}

fn intersect_ivl(a: Ivl, b: Ivl) -> Ivl {
    if a.lo.is_nan() || a.hi.is_nan() {
        return b;
    }
    if b.lo.is_nan() || b.hi.is_nan() {
        return a;
    }
    let lo = a.lo.max(b.lo);
    let hi = a.hi.min(b.hi);
    if lo <= hi {
        Ivl::new(lo, hi)
    } else {
        b
    }
}

fn intersect3(a: I3, b: I3) -> I3 {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [
        intersect_ivl(a0, b0),
        intersect_ivl(a1, b1),
        intersect_ivl(a2, b2),
    ]
}

/// Newton root and inverse Jacobian for `G(a, b) − mx0 − τ mu = 0`.
type LineRoot = ([f64; 3], [[f64; 3]; 3]);

/// Newton root and inverse Jacobian for `G(a, b) − mx0 − τ mu = 0`, warm-started from
/// `guess` (falling back to the grid when Newton fails, and with `near` when it leads nowhere on
/// an open net; to the point of the net nearest the line's foot when it jumps to a far branch).
fn solve_line_root(
    net: &Net,
    mx0: Vec3,
    mu: Vec3,
    guess: &Cell<Option<[f64; 3]>>,
    near: bool,
) -> Result<Option<LineRoot>> {
    let at = |y: [f64; 3]| -> Result<Linearised<3>> {
        let [a, b, tau] = y;
        Ok(net.at(a, b)?.map(|(p, su, sv)| {
            let f = p - mx0 - mu * tau;
            (
                [f.x, f.y, f.z],
                [
                    [su.x, su.y, su.z],
                    [sv.x, sv.y, sv.z],
                    [-mu.x, -mu.y, -mu.z],
                ],
            )
        }))
    };
    // an offset's meeting from the line's foot's own parameters on the net ([`Net::foot`]),
    // the grid's point nearest the line may lie a turn away on a thread's flank
    let first = |net: &Net| -> Result<Option<[f64; 3]>> {
        if net.offset.is_some() {
            if let Some([u, v]) = net.foot(mx0, None)? {
                return Ok(net.at(u, v)?.map(|(p, _, _)| [u, v, (p - mx0).dot(mu)]));
            }
        }
        net.nearest_to_line(mx0, mu)
    };
    let carried = guess.get();
    let start = match carried {
        Some(g) => g,
        None => match first(net)? {
            Some(g) => g,
            None => return Ok(None),
        },
    };
    // Newton stops where its steps no longer shrink, which from a start far from any crossing can
    // be where the line does not meet the net at all: no root
    let meets = |y: [f64; 3]| -> Result<bool> {
        let off = at(y)?.map(|([x, y, z], _)| Vec3::new(x, y, z).length());
        Ok(off.is_some_and(|off| off <= net.tolerance))
    };
    let mut root = newton(start, &at, &inverse_of_columns3)?;
    // (a start carried from a distant piece that leads nowhere is no start to carry on either. Not
    // on a net closed round its turn: the grid's point nearest the line can be the one across the
    // turn, which the line meets too, and a wall reached to there was carried on by the whole turn's
    // width and closed on itself no more. There the piece is left undecided and halved)
    let closed = net.is_closed();
    if let (Some(y), true) = (root, near && carried.is_some() && !closed) {
        if !meets(y)? {
            root = None;
        }
    }
    if root.is_none() && carried.is_some() {
        if let Some(g) = first(net)? {
            root = newton(g, &at, &inverse_of_columns3)?;
        }
    }
    // Jumping between distant pieces in `interval_maximum`'s heap can carry a start from the
    // opposite side of a closed net's loop, or from the other end of an open net's edge, and
    // converge to a far crossing (on an open net, one of its extension, or, where it turns round as
    // half the wall of a cup does, one at its other end), whether or not the edge is followed. When
    // `|tau|` jumps far past the carried root's, also try Newton from the nearest point on the net
    // and keep the nearer crossing.
    if let (Some([_, _, tau_g]), Some([_, _, tau_r])) = (carried, root) {
        if tau_r.abs() > tau_g.abs() * 2.0 + 1e-3 {
            let near_uv = if net.offset.is_some() {
                net.foot(mx0, None)?.map(|[a, b]| (a, b))
            } else {
                net.nearest_on_grid(mx0)?
            };
            if let Some((a, b)) = near_uv {
                if let Some((p, _, _)) = net.at(a, b)? {
                    if let Some(near) =
                        newton([a, b, (p - mx0).dot(mu)], &at, &inverse_of_columns3)?
                    {
                        let [_, _, tau_n] = near;
                        if tau_n.abs() < tau_r.abs() && (closed || meets(near)?) {
                            root = Some(near);
                        }
                    }
                }
            }
        }
    }
    let Some(root) = root else {
        return Ok(None);
    };
    guess.set(Some(root));
    let Some((_, j)) = at(root)? else {
        return Ok(None);
    };
    let Some(c) = inverse_of_columns3(&j) else {
        return Ok(None);
    };
    Ok(Some((root, c)))
}

/// A line `x0 + τ u` (`u` a unit vector, both enclosed over a piece of an edge's
/// parameters; `mid` the same at the piece's middle, as numbers) meeting the net: the
/// enclosure of `τ` at a meeting proved for every parameter of the piece, by Krawczyk's
/// test on `G(u, v) − x0 − τ u = 0` (module docs), or `None`. `guess` carries the last root
/// found from one call to the next (Newton's start; else the grid point nearest the line). The
/// start only steers Newton to a root for Krawczyk's box: a carried start from another piece
/// that leads nowhere is replaced by the grid's once, and what is proved is decided by the box
/// alone.
///
/// # Errors
///
/// A cancel.
pub(super) fn line_meets(
    net: &Net,
    line: (I3, I3),
    mid: (Vec3, Vec3),
    guess: &Cell<Option<[f64; 3]>>,
) -> Result<Option<Ivl>> {
    if let Some(found) = line_meets_near(net, line, mid, guess)? {
        return Ok(Some(found));
    }
    let Some(start) = line_meeting_followed(net, mid)? else {
        return Ok(None);
    };
    guess.set(Some(start));
    line_meets_near(net, line, mid, guess)
}

/// Where the line `x0 + τ u` meets `net`, followed there from the net's own point `x0` as the net
/// moved ([`crossing_followed`], for a plane's trace): `(u, v, τ)`. A choice of start only. `None`
/// for a net that is no offset, and where `x0` was not on it before it moved.
///
/// # Errors
///
/// A cancel.
fn line_meeting_followed(net: &Net, (x0, along): (Vec3, Vec3)) -> Result<Option<[f64; 3]>> {
    let Some(to) = net.offset else {
        return Ok(None);
    };
    let Some(foot) = net.normal_foot(x0, Vec3::ZERO, None, net.tolerance)? else {
        return Ok(None);
    };
    let [u, v, from] = foot.root;
    let moving = |[u, v, tau]: [f64; 3], s: f64| -> Result<Linearised<3>> {
        Ok(net
            .at_offset(u, v, from + (to - from) * s)?
            .map(|(p, su, sv)| {
                let d = p - x0 - along * tau;
                (
                    [d.x, d.y, d.z],
                    [
                        [su.x, su.y, su.z],
                        [sv.x, sv.y, sv.z],
                        [-along.x, -along.y, -along.z],
                    ],
                )
            }))
    };
    followed([u, v, 0.0], &moving, &inverse_of_columns3)
}

/// Where the point the net carried at `x` before it moved meets the plane through `o` across
/// `normal` after: `(u, v)` and the point. The net's own point under `x` ([`Net::normal_foot`])
/// is followed as the net moves, sliding along one of its two parameter lines, the one that
/// climbs from the plane the more steeply, to stay on the plane. Where a wall leans and is short
/// or tightly bent, its new edge draws in from the ends of the old one, and the normal sections
/// there pass it by; the point the wall carried is on it. A choice of direction only. `None` for
/// a net that is no offset, and where the point does not stay on the plane.
///
/// # Errors
///
/// A cancel.
pub(super) fn carried_to_plane(
    net: &Net,
    x: Vec3,
    (o, normal): (Vec3, Vec3),
) -> Result<Option<([f64; 2], Vec3)>> {
    let Some(to) = net.offset else {
        return Ok(None);
    };
    let Some(foot) = net.normal_foot(x, Vec3::ZERO, None, net.tolerance)? else {
        return Ok(None);
    };
    let [mut u, mut v, from] = foot.root;
    let mut along_u = None;
    let mut met = x;
    for step in 1..=CROSSING_STEPS {
        let offset = from + (to - from) * (f64::from(step) / f64::from(CROSSING_STEPS));
        let mut settled = false;
        for _ in 0..NEWTON_STEPS {
            let Some((p, su, sv)) = net.at_offset(u, v, offset)? else {
                return Ok(None);
            };
            let height = normal.dot(p - o);
            let (climb_u, climb_v) = (normal.dot(su), normal.dot(sv));
            let by_u = *along_u
                .get_or_insert_with(|| climb_u.abs() * sv.length() >= climb_v.abs() * su.length());
            met = p;
            let (at, climb) = if by_u {
                (&mut u, climb_u)
            } else {
                (&mut v, climb_v)
            };
            let moved = -height / climb;
            if !moved.is_finite() {
                return Ok(None);
            }
            *at += moved;
            if moved.abs() <= 1e-12 * (1.0 + at.abs()) {
                settled = true;
                break;
            }
        }
        if !settled {
            return Ok(None);
        }
    }
    Ok(Some(([u, v], met)))
}

/// [`line_meets`] from the start `guess` or the grid gives.
///
/// # Errors
///
/// A cancel.
pub(super) fn line_meets_near(
    net: &Net,
    line: (I3, I3),
    mid: (Vec3, Vec3),
    guess: &Cell<Option<[f64; 3]>>,
) -> Result<Option<Ivl>> {
    let (x0, u) = line;
    let (mx0, mu) = mid;
    let Some((root, c)) = solve_line_root(net, mx0, mu, guess, false)? else {
        return Ok(None);
    };
    let value = |y: [Ivl; 3]| -> Result<Option<[Ivl; 3]>> {
        let [a, b, tau] = y;
        Ok(net
            .jet_near(a, b, mx0)?
            .map(|jet| sub(sub(jet.p, x0), scale(u, tau))))
    };
    let minus_u = scale(u, Ivl::from(-1.0));
    let jacobian = |y: [Ivl; 3], knots: Knots| -> Result<Option<[[Ivl; 3]; 3]>> {
        let [a, b, _] = y;
        Ok(net
            .jet_by(a, b, mx0, knots)?
            .map(|jet| [jet.su, jet.sv, minus_u]))
    };
    let Some([a, b, tau]) = krawczyk_across(root, c, &value, &jacobian)? else {
        return Ok(None);
    };
    Ok(net.jet_as_built(a, b, mx0)?.map(|_| tau))
}

/// [`line_meets`] over a parameter piece `[t0, t1]` using a first-order linear predictor
/// `y(δ) = root + δ slope + z(δ)` (`δ = s − tm ∈ piece.dt`) so that the Krawczyk residual
/// `z` shrinks quadratically (`O(h²)`) instead of suffering first-order axis-aligned interval
/// wrapping (`O(h)`). Returns `(tau_piece, tau_mid)` from a single Newton solve and shared
/// midpoint evaluation at `tm`.
///
/// # Errors
///
/// A cancel.
pub(super) fn line_meets_piece(
    net: &Net,
    piece: &LinePiece,
    guess: &Cell<Option<[f64; 3]>>,
) -> Result<Option<(Ivl, Option<Ivl>)>> {
    let (mx0, mu) = (piece.mid_x0, piece.mid_u);
    let Some((root, c)) = solve_line_root(net, mx0, mu, guess, true)? else {
        return Ok(None);
    };
    let [a_m, b_m, tau_m] = root;
    let Some(j_mid) = net.jet_near(Ivl::from(a_m), Ivl::from(b_m), mx0)? else {
        return Ok(None);
    };
    // Value of F_0(root) = G(a_m, b_m) - x0(tm) - tau_m u(tm), shared between the
    // linear-predictor mean-value remainder and the midpoint Krawczyk check.
    let g0 = sub(
        sub(j_mid.p, piece.x0_mid),
        scale(piece.u_mid, Ivl::from(tau_m)),
    );
    let has_continued = net.continues.iter().any(|&flag| flag);
    let dt = piece.dt;
    let dt_has_zero = dt.lo <= 0.0 && dt.hi >= 0.0;

    // Linear tangent predictor y'(0) = C (x0'(tm) + tau_m u'(tm)) in floating point.
    // Any finite slope is sound when `0 ∈ dt`: Krawczyk below certifies a residual z(δ)
    // such that y(δ) = root + δ slope + z(δ) solves F_δ(y(δ)) = 0 for every δ ∈ dt.
    let rhs = piece.mid_dx0 + piece.mid_du * tau_m;
    let cand_slope = c.map(|[c0, c1, c2]| c0 * rhs.x + c1 * rhs.y + c2 * rhs.z);
    let (slope, a_lin, b_lin, j_lin) = if dt_has_zero && cand_slope.iter().all(|x| x.is_finite()) {
        let [a_p, b_p, _] = cand_slope;
        let a_l = Ivl::from(a_m) + dt * Ivl::from(a_p);
        let b_l = Ivl::from(b_m) + dt * Ivl::from(b_p);
        match net.jet_near(a_l, b_l, mx0)? {
            Some(jet) => (cand_slope, a_l, b_l, jet),
            None => ([0.0; 3], Ivl::from(a_m), Ivl::from(b_m), j_mid),
        }
    } else {
        ([0.0; 3], Ivl::from(a_m), Ivl::from(b_m), j_mid)
    };
    let [a_p, b_p, tau_p] = slope;
    let tau_lin = Ivl::from(tau_m) + dt * Ivl::from(tau_p);
    let plain = sub(sub(j_lin.p, piece.x0_over), scale(piece.u_over, tau_lin));
    let f0 = if dt_has_zero {
        // Mean-value enclosure of phi(δ) = G(a_m + δ a_p, b_m + δ b_p) - x0(tm + δ)
        // - (tau_m + δ tau_p) u(tm + δ) about δ = 0, valid across knot lines and
        // extended sides (Neumaier 1990 §2.1), intersected with the plain enclosure.
        let dphi = sub(
            sub(
                sub(
                    add(
                        scale(j_lin.su, Ivl::from(a_p)),
                        scale(j_lin.sv, Ivl::from(b_p)),
                    ),
                    piece.dx0_over,
                ),
                scale(piece.u_over, Ivl::from(tau_p)),
            ),
            scale(piece.du_over, tau_lin),
        );
        intersect3(add(g0, scale(dphi, dt)), plain)
    } else {
        plain
    };
    let minus_u = scale(piece.u_over, Ivl::from(-1.0));
    let value = |_: [Ivl; 3]| -> Result<Option<[Ivl; 3]>> { Ok(Some(f0)) };
    let jacobian = |z: [Ivl; 3], knots: Knots| -> Result<Option<[[Ivl; 3]; 3]>> {
        let [za, zb, _] = z;
        Ok(net
            .jet_by(a_lin + za, b_lin + zb, mx0, knots)?
            .map(|jet| [jet.su, jet.sv, minus_u]))
    };
    let Some([za, zb, ztau]) = krawczyk_across([0.0; 3], c, &value, &jacobian)? else {
        return Ok(None);
    };
    if has_continued && net.jet_as_built(a_lin + za, b_lin + zb, mx0)?.is_none() {
        return Ok(None);
    }
    let tau_piece = tau_lin + ztau;

    // Midpoint root at δ = 0 (steers interval_maximum halving), reusing root, c, and g0.
    let minus_u_mid = scale(piece.u_mid, Ivl::from(-1.0));
    let mid_value = |_: [Ivl; 3]| -> Result<Option<[Ivl; 3]>> { Ok(Some(g0)) };
    let mid_jacobian = |y: [Ivl; 3]| -> Result<Option<[[Ivl; 3]; 3]>> {
        let [a, b, _] = y;
        Ok(net
            .jet_near(a, b, mx0)?
            .map(|jet| [jet.su, jet.sv, minus_u_mid]))
    };
    let tau_mid = match krawczyk(root, c, &mid_value, &mid_jacobian)? {
        Some([a0, b0, tau0]) => {
            (!has_continued || net.jet_as_built(a0, b0, mx0)?.is_some()).then_some(tau0)
        }
        None => None,
    };

    Ok(Some((tau_piece, tau_mid)))
}

/// Where a corner's search for the point three moved surfaces share starts ([`plane_and_nets_meet`],
/// [`three_nets_meet`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CornerStart {
    /// From the vertex's own parameters on each net.
    Vertex,
    /// From the point the move carried there, followed from the corner as it stood
    /// ([`followed`]). Of two walls that touch along their edge it finds a crossing elsewhere, as
    /// far off as it may be, so it is for a corner that nothing else bounds.
    Carried,
}

/// Where the plane `(origin, normal)` and the nets `a` and `b` meet, near the vertex `p`:
/// an upper bound on the distance from `p` of a meeting proved by Krawczyk's test on
/// `A(ua, va) − B(ub, vb) = 0`, `normal · (A − origin) = 0` (module docs), or `None`.
///
/// # Errors
///
/// A cancel.
pub(super) fn plane_and_nets_meet(
    a: &Net,
    b: &Net,
    origin: Vec3,
    normal: Vec3,
    p: Vec3,
    start: CornerStart,
) -> Result<Option<f64>> {
    let system = |y: [f64; 4], way: [Way; 2]| -> Result<Linearised<4>> {
        let ([ua, va, ub, vb], [wa, wb]) = (y, way);
        let (Some((pa, au, av)), Some((pb, bu, bv))) =
            (a.on_the_way(ua, va, wa)?, b.on_the_way(ub, vb, wb)?)
        else {
            return Ok(None);
        };
        let d = pa - pb;
        let h = (pa - origin).dot(normal);
        let col = |s: Vec3, t: Vec3| [s.x - t.x, s.y - t.y, s.z - t.z, normal.dot(s)];
        Ok(Some((
            [d.x, d.y, d.z, h],
            [
                col(au, Vec3::ZERO),
                col(av, Vec3::ZERO),
                [-bu.x, -bu.y, -bu.z, 0.0],
                [-bv.x, -bv.y, -bv.z, 0.0],
            ],
        )))
    };
    let at = |y: [f64; 4]| system(y, [Way::There; 2]);
    let n = point(normal);
    let o = point(origin);
    let value = |y: [Ivl; 4]| -> Result<Option<[Ivl; 4]>> {
        let [ua, va, ub, vb] = y;
        let (Some(ja), Some(jb)) = (a.jet_near(ua, va, p)?, b.jet_near(ub, vb, p)?) else {
            return Ok(None);
        };
        let [dx, dy, dz] = sub(ja.p, jb.p);
        Ok(Some([dx, dy, dz, dot(n, sub(ja.p, o))]))
    };
    let jacobian = |y: [Ivl; 4], knots: Knots| -> Result<Option<[[Ivl; 4]; 4]>> {
        let [ua, va, ub, vb] = y;
        let (Some(ja), Some(jb)) = (a.jet_by(ua, va, p, knots)?, b.jet_by(ub, vb, p, knots)?)
        else {
            return Ok(None);
        };
        let zero = Ivl::from(0.0);
        let col = |s: I3, on_plane: Ivl| {
            let [x, y, z] = s;
            [x, y, z, on_plane]
        };
        let minus = Ivl::from(-1.0);
        Ok(Some([
            col(ja.su, dot(n, ja.su)),
            col(ja.sv, dot(n, ja.sv)),
            col(scale(jb.su, minus), zero),
            col(scale(jb.sv, minus), zero),
        ]))
    };
    // the meeting proved about `root`, and its distance
    let about = |root: [f64; 4]| -> Result<Option<f64>> {
        let Some(c) = at(root)?.and_then(|(_, j)| inverse_of_columns4(&j)) else {
            return Ok(None);
        };
        let Some([ua, va, ub, vb]) = krawczyk_across(root, c, &value, &jacobian)? else {
            return Ok(None);
        };
        if b.jet_as_built(ub, vb, p)?.is_none() {
            return Ok(None);
        }
        Ok(a.jet_as_built(ua, va, p)?
            .map(|jet| length_bound(sub(jet.p, point(p)))))
    };
    if start == CornerStart::Vertex {
        let (Some(ga), Some(gb)) = (a.nearest_on_grid(p)?, b.nearest_on_grid(p)?) else {
            return Ok(None);
        };
        return match newton([ga.0, ga.1, gb.0, gb.1], &at, &inverse_of_columns4)? {
            Some(root) => about(root),
            None => Ok(None),
        };
    }
    let (Some(([ua, va], from_a)), Some(([ub, vb], from_b))) = (a.stood_at(p)?, b.stood_at(p)?)
    else {
        return Ok(None);
    };
    let moving = |y: [f64; 4], s: f64| system(y, [Way::Part(from_a, s), Way::Part(from_b, s)]);
    match followed([ua, va, ub, vb], &moving, &inverse_of_columns4)? {
        Some(root) => about(root),
        None => Ok(None),
    }
}

/// Where the nets `a`, `b` and `c` cross at one point, near the vertex `p` (two walls and the
/// wall above them, a lip's): an upper bound on the distance from `p` of a meeting proved by
/// Krawczyk's test on `A(ua, va) − B(ub, vb) = 0`, `A(ua, va) − C(uc, vc) = 0` (module docs),
/// or `None`. Newton starts from the vertex's parameters on each net ([`Net::foot`]), or as
/// `start` says.
///
/// # Errors
///
/// A cancel.
pub(super) fn three_nets_meet(
    a: &Net,
    b: &Net,
    c: &Net,
    p: Vec3,
    start: CornerStart,
) -> Result<Option<f64>> {
    let system = |y: [f64; 6], way: [Way; 3]| -> Result<Linearised<6>> {
        let ([ua, va, ub, vb, uc, vc], [wa, wb, wc]) = (y, way);
        let (Some((pa, au, av)), Some((pb, bu, bv)), Some((pc, cu, cv))) = (
            a.on_the_way(ua, va, wa)?,
            b.on_the_way(ub, vb, wb)?,
            c.on_the_way(uc, vc, wc)?,
        ) else {
            return Ok(None);
        };
        let (d, e) = (pa - pb, pa - pc);
        let col = |s: Vec3, t: Vec3| [s.x, s.y, s.z, t.x, t.y, t.z];
        let minus = |s: Vec3| Vec3::ZERO - s;
        Ok(Some((
            col(d, e),
            [
                col(au, au),
                col(av, av),
                col(minus(bu), Vec3::ZERO),
                col(minus(bv), Vec3::ZERO),
                col(Vec3::ZERO, minus(cu)),
                col(Vec3::ZERO, minus(cv)),
            ],
        )))
    };
    let at = |y: [f64; 6]| system(y, [Way::There; 3]);
    let jets = |[ua, va, ub, vb, uc, vc]: [Ivl; 6], knots: Knots| -> Result<Option<[Jet; 3]>> {
        let (Some(ja), Some(jb), Some(jc)) = (
            a.jet_by(ua, va, p, knots)?,
            b.jet_by(ub, vb, p, knots)?,
            c.jet_by(uc, vc, p, knots)?,
        ) else {
            return Ok(None);
        };
        Ok(Some([ja, jb, jc]))
    };
    let col = |[x, y, z]: I3, [l, m, n]: I3| [x, y, z, l, m, n];
    let value = |y: [Ivl; 6]| -> Result<Option<[Ivl; 6]>> {
        Ok(jets(y, Knots::Together)?.map(|[ja, jb, jc]| col(sub(ja.p, jb.p), sub(ja.p, jc.p))))
    };
    let jacobian = |y: [Ivl; 6], knots: Knots| -> Result<Option<[[Ivl; 6]; 6]>> {
        let (zero, minus) = ([Ivl::from(0.0); 3], Ivl::from(-1.0));
        Ok(jets(y, knots)?.map(|[ja, jb, jc]| {
            [
                col(ja.su, ja.su),
                col(ja.sv, ja.sv),
                col(scale(jb.su, minus), zero),
                col(scale(jb.sv, minus), zero),
                col(zero, scale(jc.su, minus)),
                col(zero, scale(jc.sv, minus)),
            ]
        }))
    };
    // the meeting proved about `root`, and its distance
    let about = |root: [f64; 6]| -> Result<Option<f64>> {
        let Some(inverse) = at(root)?.and_then(|(_, j)| inverse_of_columns(&j)) else {
            return Ok(None);
        };
        let Some([ua, va, ub, vb, uc, vc]) = krawczyk_across(root, inverse, &value, &jacobian)?
        else {
            return Ok(None);
        };
        if b.jet_as_built(ub, vb, p)?.is_none() || c.jet_as_built(uc, vc, p)?.is_none() {
            return Ok(None);
        }
        Ok(a.jet_as_built(ua, va, p)?
            .map(|jet| length_bound(sub(jet.p, point(p)))))
    };
    if start == CornerStart::Vertex {
        let (Some([ua, va]), Some([ub, vb]), Some([uc, vc])) =
            (a.foot(p, None)?, b.foot(p, None)?, c.foot(p, None)?)
        else {
            return Ok(None);
        };
        return match newton([ua, va, ub, vb, uc, vc], &at, &inverse_of_columns)? {
            Some(root) => about(root),
            None => Ok(None),
        };
    }
    let (Some(([ua, va], from_a)), Some(([ub, vb], from_b)), Some(([uc, vc], from_c))) =
        (a.stood_at(p)?, b.stood_at(p)?, c.stood_at(p)?)
    else {
        return Ok(None);
    };
    let moving = |y: [f64; 6], s: f64| {
        let way = [from_a, from_b, from_c].map(|from| Way::Part(from, s));
        system(y, way)
    };
    match followed([ua, va, ub, vb, uc, vc], &moving, &inverse_of_columns)? {
        Some(root) => about(root),
        None => Ok(None),
    }
}

/// Where the plane `(origin, normal)`, the quadric `q` and the net meet, near the vertex
/// `p`: an upper bound on the distance from `p` of a meeting proved by Krawczyk's test on
/// `normal · (N(u, v) − origin) = 0`, `F(N(u, v)) = 0` (`F` the quadric's implicit
/// function, [`quadric_value_and_gradient`]; module docs), or `None`.
///
/// # Errors
///
/// A cancel.
pub(super) fn plane_quadric_and_net_meet(
    net: &Net,
    q: &Implicit,
    origin: Vec3,
    normal: Vec3,
    p: Vec3,
) -> Result<Option<f64>> {
    let at = |y: [f64; 2]| -> Result<Linearised<2>> {
        let [u, v] = y;
        let Some((x, su, sv)) = net.at(u, v)? else {
            return Ok(None);
        };
        let Some((f, g)) = quadric_value_and_gradient(q, point(x)) else {
            return Ok(None);
        };
        let g = middle(g);
        Ok(Some((
            [(x - origin).dot(normal), f.mid()],
            [[normal.dot(su), g.dot(su)], [normal.dot(sv), g.dot(sv)]],
        )))
    };
    // an offset's meeting from the vertex's own parameters on the net (the grid's nearest
    // point may lie a turn away on a thread's flank, [`Net::foot`])
    let guess = if net.offset.is_some() {
        net.foot(p, None)?.map(|[u, v]| (u, v))
    } else {
        net.nearest_on_grid(p)?
    };
    let Some(guess) = guess else {
        return Ok(None);
    };
    let Some(root) = newton([guess.0, guess.1], &at, &inverse_of_columns2)? else {
        return Ok(None);
    };
    let Some((_, j)) = at(root)? else {
        return Ok(None);
    };
    let Some(c) = inverse_of_columns2(&j) else {
        return Ok(None);
    };
    let (n, o) = (point(normal), point(origin));
    let value = |y: [Ivl; 2]| -> Result<Option<[Ivl; 2]>> {
        let [u, v] = y;
        let Some(jet) = net.jet_near(u, v, p)? else {
            return Ok(None);
        };
        Ok(quadric_value_and_gradient(q, jet.p).map(|(f, _)| [dot(n, sub(jet.p, o)), f]))
    };
    let jacobian = |y: [Ivl; 2]| -> Result<Option<[[Ivl; 2]; 2]>> {
        let [u, v] = y;
        let Some(jet) = net.jet_near(u, v, p)? else {
            return Ok(None);
        };
        Ok(quadric_value_and_gradient(q, jet.p).map(|(_, g)| {
            [
                [dot(n, jet.su), dot(g, jet.su)],
                [dot(n, jet.sv), dot(g, jet.sv)],
            ]
        }))
    };
    let Some([u, v]) = krawczyk(root, c, &value, &jacobian)? else {
        return Ok(None);
    };
    let Some(jet) = net.jet_as_built(u, v, p)? else {
        return Ok(None);
    };
    // the quadric's own nappe, as the meetings of two quadrics and a net: a cone's squared
    // equation holds on both
    Ok(super::quadric::on_nappe(q, jet.p).then(|| length_bound(sub(jet.p, point(p)))))
}

/// Where the quadrics `a` and `b` and the net meet, near the vertex `p`: an upper bound on
/// the distance from `p` of a meeting proved by Krawczyk's test on `F_a(N(u, v)) = 0`,
/// `F_b(N(u, v)) = 0` (each quadric's implicit function, [`quadric_value_and_gradient`];
/// module docs), on both quadrics' own nappes ([`super::quadric::on_nappe`]) and on the
/// surface as built, or `None`. Newton starts from the vertex's parameters on the net
/// ([`Net::foot`]).
///
/// # Errors
///
/// A cancel.
pub(super) fn quadrics_and_net_meet(
    net: &Net,
    a: &Implicit,
    b: &Implicit,
    p: Vec3,
) -> Result<Option<f64>> {
    let at = |y: [f64; 2]| -> Result<Linearised<2>> {
        let [u, v] = y;
        let Some((x, su, sv)) = net.at(u, v)? else {
            return Ok(None);
        };
        let (Some((fa, ga)), Some((fb, gb))) = (
            quadric_value_and_gradient(a, point(x)),
            quadric_value_and_gradient(b, point(x)),
        ) else {
            return Ok(None);
        };
        let (ga, gb) = (middle(ga), middle(gb));
        Ok(Some((
            [fa.mid(), fb.mid()],
            [[ga.dot(su), gb.dot(su)], [ga.dot(sv), gb.dot(sv)]],
        )))
    };
    let Some(start) = net.foot(p, None)? else {
        return Ok(None);
    };
    let Some(root) = newton(start, &at, &inverse_of_columns2)? else {
        return Ok(None);
    };
    let Some((_, j)) = at(root)? else {
        return Ok(None);
    };
    let Some(c) = inverse_of_columns2(&j) else {
        return Ok(None);
    };
    let both = |x: I3| quadric_value_and_gradient(a, x).zip(quadric_value_and_gradient(b, x));
    let value = |y: [Ivl; 2]| -> Result<Option<[Ivl; 2]>> {
        let [u, v] = y;
        let Some(jet) = net.jet_near(u, v, p)? else {
            return Ok(None);
        };
        Ok(both(jet.p).map(|((fa, _), (fb, _))| [fa, fb]))
    };
    let jacobian = |y: [Ivl; 2]| -> Result<Option<[[Ivl; 2]; 2]>> {
        let [u, v] = y;
        let Some(jet) = net.jet_near(u, v, p)? else {
            return Ok(None);
        };
        Ok(both(jet.p).map(|((_, ga), (_, gb))| {
            [
                [dot(ga, jet.su), dot(gb, jet.su)],
                [dot(ga, jet.sv), dot(gb, jet.sv)],
            ]
        }))
    };
    let Some([u, v]) = krawczyk(root, c, &value, &jacobian)? else {
        return Ok(None);
    };
    let Some(jet) = net.jet_as_built(u, v, p)? else {
        return Ok(None);
    };
    let on = super::quadric::on_nappe(a, jet.p) && super::quadric::on_nappe(b, jet.p);
    Ok(on.then(|| length_bound(sub(jet.p, point(p)))))
}

/// A piece of an edge, enclosed over its parameters `t`: the point `p` and its rate `p'`,
/// the tangent `τ` (the normal section's normal) and its rate `τ'`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Moving {
    pub(super) p: I3,
    pub(super) p_rate: I3,
    pub(super) t: I3,
    pub(super) t_rate: I3,
}

/// Where the quadric `q` and the net meet in the normal sections of a piece of an edge, the
/// planes through the edge point `p(t)` across its tangent `τ(t)` (`over` the piece, `mid`
/// its middle `t_m` as point enclosures, `h` the range of `t − t_m`): certified upper and
/// lower bounds on the distance from `p(t)` of a meeting proved in every section of the
/// piece, or `None`.
///
/// The meeting solves `F(u, v; t) = (τ · (N − p), Q(N)) = 0` (`N` the net at `(u, v)`, `Q` the
/// quadric's implicit function, [`quadric_value_and_gradient`]; module docs). Along an edge
/// the root moves with `t`, while the net's parameter along the edge is barely tied by `Q`
/// (the net runs along the quadric there), so a box over all the roots of a piece is long
/// in that parameter, and its Jacobian, enclosed over it, too wide for Krawczyk's test. The
/// root's first-order motion is taken out instead: with `ỹ` Newton's root at `t_m`, `C` the
/// inverse of `F′` there and `s = −C ∂F/∂t` (`∂F/∂t = (τ' · (N − p) − τ · p', 0)` at fixed
/// `(u, v)`), the unknown is `δ` in `(u, v) = ỹ + s (t − t_m) + δ`, and for every `t` of the
/// piece a root `δ(t)` is proved in one small box by Krawczyk's operator: `F` at `δ = 0`
/// enclosed by its mean-value form in `t`, `F(t_m) + (dF/dt) h` with
/// `dF/dt = (τ' · (N − p) + τ · (N_u s_u + N_v s_v − p'), ∇Q · (N_u s_u + N_v s_v))` over
/// the box `B = ỹ + s h`, and `F′` over `B + δ`. The meeting is on the quadric's own nappe
/// ([`super::quadric::on_nappe`]) and on the surface as built ([`Net::jet_as_built`]). Its
/// offset from the edge point is, by the mean-value form from `ỹ`,
/// `N(ỹ) − p(t_m) + (N_u s_u + N_v s_v − p') h + N_u δ_u + N_v δ_v`, the partials over the
/// hull of `ỹ` and the proved box; the upper bound is that vector's length, the lower its
/// least length at `t_m` (the value that steers the halving).
///
/// Newton starts from the parameters of the edge point `p(t_m)` on the net ([`Net::foot`],
/// `guess` carrying them from one piece to the next): the meeting nearest the edge, where a
/// start from anywhere else may reach a meeting a turn away on a thread's flank. It only
/// steers Newton, and what is proved is decided by the box alone.
///
/// # Errors
///
/// A cancel.
#[allow(clippy::too_many_lines)] // the moving root's set-up, its proof and its distance
pub(super) fn section_quadric_meets(
    net: &Net,
    q: &Implicit,
    over: &Moving,
    mid: &Moving,
    h: Ivl,
    guess: &Cell<Option<[f64; 2]>>,
    boundary_sides: &Cell<Option<[bool; 4]>>,
) -> Result<Option<(f64, f64)>> {
    if let Some(found) = section_quadric_transverse_meets(net, q, over, mid, h, guess)? {
        return Ok(Some(found));
    }
    section_quadric_boundary_meets(net, q, over, mid, h, guess, boundary_sides)
}

/// Transverse meeting of `net` and `q` in the edge's normal section, proved by Krawczyk's
/// operator on `[(S(u, v) - p)·t, Q(S(u, v))] = 0`.
///
/// # Errors
///
/// A cancel.
#[allow(clippy::too_many_lines)] // the moving root's set-up, its proof and its distance
fn section_quadric_transverse_meets(
    net: &Net,
    q: &Implicit,
    over: &Moving,
    mid: &Moving,
    h: Ivl,
    guess: &Cell<Option<[f64; 2]>>,
) -> Result<Option<(f64, f64)>> {
    let (mp, mt) = (middle(mid.p), middle(mid.t));
    let at = |y: [f64; 2]| -> Result<Linearised<2>> {
        let [u, v] = y;
        let Some((x, su, sv)) = net.at(u, v)? else {
            return Ok(None);
        };
        let Some((f, g)) = quadric_value_and_gradient(q, point(x)) else {
            return Ok(None);
        };
        let g = middle(g);
        Ok(Some((
            [(x - mp).dot(mt), f.mid()],
            [[mt.dot(su), g.dot(su)], [mt.dot(sv), g.dot(sv)]],
        )))
    };
    // Newton from the edge point's own parameters on the net (the meeting nearest it)
    let Some(start) = net.foot(mp, guess.get())? else {
        return Ok(None);
    };
    guess.set(Some(start));
    let Some(root) = newton(start, &at, &inverse_of_columns2)? else {
        return Ok(None);
    };
    let Some((x, _, _)) = net.at(root[0], root[1])? else {
        return Ok(None);
    };
    let Some((_, j)) = at(root)? else {
        return Ok(None);
    };
    let Some(c) = inverse_of_columns2(&j) else {
        return Ok(None);
    };
    // the root's rate along the edge, `s = −C ∂F/∂t` (a choice of centre only: any `s`
    // keeps the proof valid)
    let f_t = (x - mp).dot(middle(mid.t_rate)) - mt.dot(middle(mid.p_rate));
    let [[c00, _], [c10, _]] = c;
    let rate = [-c00 * f_t, -c10 * f_t];
    if !rate.iter().all(|r| r.is_finite()) {
        return Ok(None);
    }
    let [ru, rv] = rate.map(Ivl::from);
    let [u0, v0] = root.map(Ivl::from);
    let (bu, bv) = (u0 + ru * h, v0 + rv * h);
    // `F` at `t_m` from the root's own point, and its rate over the piece
    let (Some(at_root), Some(over_b)) = (net.jet_near(u0, v0, mp)?, net.jet_near(bu, bv, mp)?)
    else {
        return Ok(None);
    };
    let (Some((q_root, _)), Some((_, g_b))) = (
        quadric_value_and_gradient(q, at_root.p),
        quadric_value_and_gradient(q, over_b.p),
    ) else {
        return Ok(None);
    };
    let moves = add(scale(over_b.su, ru), scale(over_b.sv, rv));
    let f_mid = [dot(mid.t, sub(at_root.p, mid.p)), q_root];
    let f_rate = [
        dot(over.t_rate, sub(over_b.p, over.p)) + dot(over.t, sub(moves, over.p_rate)),
        dot(g_b, moves),
    ];
    let [f0, f1] = f_mid;
    let [d0, d1] = f_rate;
    let at_zero = [f0 + d0 * h, f1 + d1 * h];
    let value = |_: [Ivl; 2]| -> Result<Option<[Ivl; 2]>> { Ok(Some(at_zero)) };
    let jacobian = |y: [Ivl; 2]| -> Result<Option<[[Ivl; 2]; 2]>> {
        let [du, dv] = y;
        let Some(jet) = net.jet_near(bu + du, bv + dv, mp)? else {
            return Ok(None);
        };
        Ok(quadric_value_and_gradient(q, jet.p).map(|(_, g)| {
            [
                [dot(over.t, jet.su), dot(g, jet.su)],
                [dot(over.t, jet.sv), dot(g, jet.sv)],
            ]
        }))
    };
    let Some([du, dv]) = krawczyk([0.0; 2], c, &value, &jacobian)? else {
        return Ok(None);
    };
    let (fu, fv) = (bu + du, bv + dv);
    let Some(met) = net.jet_as_built(fu, fv, mp)? else {
        return Ok(None);
    };
    if !super::quadric::on_nappe(q, met.p) {
        return Ok(None);
    }
    // the partials over the hull of the root and the proved box
    let Some(hull) = net.jet_near(fu.hull(u0), fv.hull(v0), mp)? else {
        return Ok(None);
    };
    let along = sub(add(scale(hull.su, ru), scale(hull.sv, rv)), over.p_rate);
    let off = add(
        add(sub(at_root.p, mid.p), scale(along, h)),
        add(scale(hull.su, du), scale(hull.sv, dv)),
    );
    let upper = length_bound(off);
    let least = sub(at_root.p, mid.p).map(Ivl::mig);
    let lower = sqrt(least.iter().map(|x| x * x).sum::<f64>());
    Ok(upper.is_finite().then_some((upper, lower)))
}

/// Meeting of `net` and `q` along a boundary iso of `net` that is certified to lie on `q`
/// (and on `q`'s nappe) within `net.tolerance` everywhere along that boundary
/// ([`crate::offset::construction::sheets::boundary_lies_on_quadric`]).
///
/// This handles tangent meetings where the 2D transverse Jacobian `[(S - p)·t, Q(S)]` is
/// singular (such as a revolved spline and a coaxial cylinder offset together by one
/// distance across their tangent circle). Once a boundary iso `side` is certified to lie on
/// `q`, the meeting in each normal section reduces to the 1D equation
/// `(S(s, fixed) - p(t))·t(t) = 0` along the free parameter `s`, proved by 1D Krawczyk.
///
/// # Errors
///
/// A cancel or a Bernstein certificate failure.
#[allow(clippy::too_many_lines)] // the boundary certificate lookup and 1D moving Krawczyk proof
fn section_quadric_boundary_meets(
    net: &Net,
    q: &Implicit,
    over: &Moving,
    mid: &Moving,
    h: Ivl,
    guess: &Cell<Option<[f64; 2]>>,
    boundary_sides: &Cell<Option<[bool; 4]>>,
) -> Result<Option<(f64, f64)>> {
    let sides = if let Some(cached) = boundary_sides.get() {
        cached
    } else {
        let d = net.offset.unwrap_or(0.0);
        let mut flags = [false; 4];
        for (slot, side) in flags.iter_mut().zip(BoxSide::ALL) {
            *slot = crate::offset::construction::sheets::boundary_lies_on_quadric(
                &net.nurb,
                side,
                d,
                q,
                net.tolerance,
            )?;
        }
        boundary_sides.set(Some(flags));
        flags
    };
    if !sides.iter().any(|&ok| ok) {
        return Ok(None);
    }
    let (mp, mt) = (middle(mid.p), middle(mid.t));
    let Some(start) = net.foot(mp, guess.get())? else {
        return Ok(None);
    };
    guess.set(Some(start));
    let [start_u, start_v] = start;
    // pick the certified boundary side closest to the edge point's foot on the net
    let [(u0, u1), (v0, v1)] = net.range;
    let side_param = |side: BoxSide| -> (bool, f64) {
        match side {
            BoxSide::UMin => (false, u0),
            BoxSide::UMax => (false, u1),
            BoxSide::VMin => (true, v0),
            BoxSide::VMax => (true, v1),
        }
    };
    let mut best: Option<(f64, BoxSide)> = None;
    for (ok, side) in sides.into_iter().zip(BoxSide::ALL) {
        if !ok {
            continue;
        }
        let (along_u, fixed) = side_param(side);
        let dist = if along_u {
            (start_v - fixed).abs()
        } else {
            (start_u - fixed).abs()
        };
        if best.is_none_or(|(b, _)| dist < b) {
            best = Some((dist, side));
        }
    }
    let Some((side_dist, side)) = best else {
        return Ok(None);
    };
    let (along_u, fixed) = side_param(side);
    // Guard against snapping an edge whose foot lies away from the certified boundary.
    let span = (if along_u { v1 - v0 } else { u1 - u0 }).abs();
    if !(span > 0.0 && side_dist <= 1e-2 * span) {
        return Ok(None);
    }
    let fixed_ivl = Ivl::from(fixed);
    let eval_at = |s: f64| -> Result<Option<(Vec3, Vec3)>> {
        let (u, v) = if along_u { (s, fixed) } else { (fixed, s) };
        Ok(net
            .at(u, v)?
            .map(|(x, su, sv)| (x, if along_u { su } else { sv })))
    };
    let jet_at = |s: Ivl, near: Vec3| -> Result<Option<(I3, I3)>> {
        let (u, v) = if along_u {
            (s, fixed_ivl)
        } else {
            (fixed_ivl, s)
        };
        let about =
            (near.x.is_finite() && near.y.is_finite() && near.z.is_finite()).then_some(near);
        Ok(net
            .jet_as(u, v, Form::Either, about)?
            .map(|j| (j.p, if along_u { j.su } else { j.sv })))
    };
    let at = |y: [f64; 1]| -> Result<Linearised<1>> {
        let [s] = y;
        let Some((x, ds)) = eval_at(s)? else {
            return Ok(None);
        };
        Ok(Some(([(x - mp).dot(mt)], [[mt.dot(ds)]])))
    };
    let inverse = |j: &[[f64; 1]; 1]| {
        let [[a]] = *j;
        (a.is_finite() && a != 0.0).then(|| [[1.0 / a]])
    };
    let s_start = if along_u { start_u } else { start_v };
    let Some([s_root]) = newton([s_start], &at, &inverse)? else {
        return Ok(None);
    };
    let Some((x, _)) = eval_at(s_root)? else {
        return Ok(None);
    };
    // Guard against snapping an edge point to a distant branch or past the end of the net:
    // on a tangent boundary of a cylinder or sphere (or bare cone), the offset intersection
    // point `x` coincides with the closest point `q_foot` of `mp` on `q`.
    let q_foot = match *q {
        Implicit::Sphere { centre, radius } => {
            let d = mp - centre;
            let len2 = d.dot(d);
            if !len2.is_finite() || len2 <= 0.0 {
                return Ok(None);
            }
            centre + d * (radius / sqrt(len2))
        }
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle: 0.0,
        } => {
            let d = mp - origin;
            let z = d.dot(axis);
            let rv = d - axis * z;
            let r2 = rv.dot(rv);
            if !r2.is_finite() || r2 <= 0.0 {
                return Ok(None);
            }
            origin + axis * z + rv * (radius / sqrt(r2))
        }
        Implicit::Cone { .. } if net.offset.is_none() => mp,
        _ => return Ok(None),
    };
    let near_tol = (10.0 * net.tolerance).max(1e-4);
    let dq = x - q_foot;
    let d2 = dq.dot(dq);
    if !d2.is_finite() || d2 > near_tol * near_tol {
        return Ok(None);
    }
    let Some((_, j)) = at([s_root])? else {
        return Ok(None);
    };
    let Some(c) = inverse(&j) else {
        return Ok(None);
    };
    let f_t = (x - mp).dot(middle(mid.t_rate)) - mt.dot(middle(mid.p_rate));
    let [[c00]] = c;
    let rate = -c00 * f_t;
    if !rate.is_finite() {
        return Ok(None);
    }
    let rs = Ivl::from(rate);
    let s0 = Ivl::from(s_root);
    let bs = s0 + rs * h;
    let (Some((p_root, _)), Some((p_over, ds_over))) = (jet_at(s0, x)?, jet_at(bs, x)?) else {
        return Ok(None);
    };
    let moves = scale(ds_over, rs);
    let f_mid = dot(mid.t, sub(p_root, mid.p));
    let f_rate = dot(over.t_rate, sub(p_over, over.p)) + dot(over.t, sub(moves, over.p_rate));
    let at_zero = [f_mid + f_rate * h];
    let value = |_: [Ivl; 1]| -> Result<Option<[Ivl; 1]>> { Ok(Some(at_zero)) };
    let jacobian = |y: [Ivl; 1]| -> Result<Option<[[Ivl; 1]; 1]>> {
        let [ds] = y;
        let Some((_, deriv)) = jet_at(bs + ds, x)? else {
            return Ok(None);
        };
        Ok(Some([[dot(over.t, deriv)]]))
    };
    let Some([ds]) = krawczyk([0.0], c, &value, &jacobian)? else {
        return Ok(None);
    };
    let fs = bs + ds;
    let about_x = (x.x.is_finite() && x.y.is_finite() && x.z.is_finite()).then_some(x);
    let built = if along_u {
        net.jet_as_built_about(fs, fixed_ivl, about_x)?
    } else {
        net.jet_as_built_about(fixed_ivl, fs, about_x)?
    };
    if built.is_none() {
        return Ok(None);
    }
    let Some((_, ds_hull)) = jet_at(fs.hull(s0), x)? else {
        return Ok(None);
    };
    let along = sub(scale(ds_hull, rs), over.p_rate);
    let off = add(add(sub(p_root, mid.p), scale(along, h)), scale(ds_hull, ds));
    let upper = round_up(length_bound(off) + net.tolerance);
    let least = sub(p_root, mid.p).map(Ivl::mig);
    let lower = sqrt(least.iter().map(|v| v * v).sum::<f64>());
    Ok(upper.is_finite().then_some((upper, lower)))
}

/// A boundary row's degree, borrowed knots and homogeneous control points.
type RowPolygon<'a> = (usize, &'a [f64], Vec<[f64; 4]>);

impl Net {
    /// The boundary row of `side` (`BoxSide::ALL` order) as its degree, its knots and its
    /// homogeneous control points, in the order of the row's own parameter.
    fn row_polygon(&self, side: usize) -> Option<RowPolygon<'_>> {
        let (nu, nv) = (self.cn.nu, self.cn.nv);
        let at = |i: usize, j: usize| -> Option<[f64; 4]> {
            let k = i.checked_mul(nv)?.checked_add(j)?.checked_mul(4)?;
            match *self.cn.pw.get(k..k.checked_add(4)?)? {
                [x, y, z, w] => Some([x, y, z, w]),
                _ => None,
            }
        };
        let (last_u, last_v) = (nu.checked_sub(1)?, nv.checked_sub(1)?);
        let (degree, knots, points): (usize, &[f64], Vec<Option<[f64; 4]>>) = match side {
            0 => (
                self.cn.q,
                self.cn.v.as_slice(),
                (0..nv).map(|j| at(0, j)).collect(),
            ),
            1 => (
                self.cn.q,
                self.cn.v.as_slice(),
                (0..nv).map(|j| at(last_u, j)).collect(),
            ),
            2 => (
                self.cn.p,
                self.cn.u.as_slice(),
                (0..nu).map(|i| at(i, 0)).collect(),
            ),
            3 => (
                self.cn.p,
                self.cn.u.as_slice(),
                (0..nu).map(|i| at(i, last_v)).collect(),
            ),
            _ => return None,
        };
        let points = points.into_iter().collect::<Option<Vec<_>>>()?;
        (!points.is_empty()).then_some((degree, knots, points))
    }

    /// Boundary rows with identical rational definitions, including their continuation.
    /// Identity proves zero spatial gap on both surfaces even beyond the stored interval.
    /// None for offsets, whose boundary is not the stored control row.
    pub(super) fn shared_rows(&self, other: &Self, tolerance: f64) -> Vec<usize> {
        if self.offset.is_some()
            || other.offset.is_some()
            || !(tolerance.is_finite() && tolerance > 0.0)
        {
            return Vec::new();
        }
        (0..4)
            .filter(|&a| {
                let Some((da, ka, pa)) = self.row_polygon(a) else {
                    return false;
                };
                (0..4).any(|b| {
                    let Some((db, kb, pb)) = other.row_polygon(b) else {
                        return false;
                    };
                    da == db
                        && ka.len() == kb.len()
                        && pa.len() == pb.len()
                        && [false, true].into_iter().any(|reversed| {
                            same_row((ka, pa.as_slice()), (kb, pb.as_slice()), reversed)
                        })
                })
            })
            .collect()
    }
}

/// Whether the rows `(knots, homogeneous points)` are identically one curve, the
/// second taken `reversed` or not ([`Net::shared_rows`]).
// Identity is required here, including on the polynomial continuation beyond the
// stored knot interval. A tolerance-sized gap on that interval need not stay small
// at a cap crossing. Identical homogeneous coefficients prove zero spatial gap
// without subtracting or rounding Euclidean points.
#[allow(clippy::float_cmp)] // equality of the stored definition, not proximity
fn same_row(
    (ka, pa): (&[f64], &[[f64; 4]]),
    (kb, pb): (&[f64], &[[f64; 4]]),
    reversed: bool,
) -> bool {
    if ka.len() != kb.len() || pa.len() != pb.len() || pa.is_empty() {
        return false;
    }
    let knots_match = if reversed {
        // Reversal on [0, 1]. For binary floats in that interval, x + y = 1
        // is exact only when the subtraction below is exact (Sterbenz).
        ka.iter().zip(kb.iter().rev()).all(|(&x, &y)| {
            x.is_finite()
                && y.is_finite()
                && (0.0..=1.0).contains(&x)
                && (0.0..=1.0).contains(&y)
                && ((x >= 0.5 && 1.0 - x == y) || (y >= 0.5 && 1.0 - y == x))
        })
    } else {
        ka == kb && ka.iter().all(|x| x.is_finite())
    };
    knots_match
        && pa.iter().enumerate().all(|(i, a)| {
            let b = if reversed {
                pb.get(pb.len() - 1 - i)
            } else {
                pb.get(i)
            };
            a[3] > 0.0 && a.iter().all(|x| x.is_finite()) && b == Some(a)
        })
}

/// Where the net's boundary row `side` meets the normal sections of a piece of an edge: the
/// planes through the edge point `p(t)` across its tangent `τ(t)` (`over` the piece, `mid`
/// its middle as point enclosures, `h` the range of `t − t_m`). Certified upper and lower
/// bounds on the distance from `p(t)` of the row's crossing of the section, proved in
/// every section of the piece, or `None`. The row is where a net meets a face that stays
/// tangent to it along the row (another net it shares the row with, [`Net::shared_rows`]),
/// where the two-parameter system of a transverse meeting is singular.
///
/// The crossing solves `g(s; t) = (R(s) − p(t)) · τ(t) = 0` along the row `R`; as in
/// [`section_quadric_meets`] the root's first-order motion along the edge `s = −g′⁻¹ ∂g/∂t` is
/// taken out and the unknown is `δ` in `s = s̃ + ρ (t − t_m) + δ`, proved for every `t` of the
/// piece in one box by Krawczyk's operator, the point as built ([`Net::jet_as_built`]).
///
/// # Errors
///
/// A cancel.
fn section_row_meets(
    net: &Net,
    side: usize,
    over: &Moving,
    mid: &Moving,
    h: Ivl,
) -> Result<Option<(f64, f64)>> {
    let Some((fixed, along_u, (r0, r1))) = net.row(side) else {
        return Ok(None);
    };
    let (mp, mt) = (middle(mid.p), middle(mid.t));
    let fixed_ivl = Ivl::from(fixed);
    let eval_at = |s: f64| -> Result<Option<(Vec3, Vec3)>> {
        let (u, v) = if along_u { (s, fixed) } else { (fixed, s) };
        Ok(net
            .at(u, v)?
            .map(|(x, su, sv)| (x, if along_u { su } else { sv })))
    };
    let jet_at = |s: Ivl, near: Vec3| -> Result<Option<(I3, I3)>> {
        let (u, v) = if along_u {
            (s, fixed_ivl)
        } else {
            (fixed_ivl, s)
        };
        Ok(net
            .jet_near(u, v, near)?
            .map(|j| (j.p, if along_u { j.su } else { j.sv })))
    };
    let at = |y: [f64; 1]| -> Result<Linearised<1>> {
        let [s] = y;
        let Some((x, ds)) = eval_at(s)? else {
            return Ok(None);
        };
        Ok(Some(([(x - mp).dot(mt)], [[mt.dot(ds)]])))
    };
    let inverse = |j: &[[f64; 1]; 1]| {
        let [[a]] = *j;
        (a.is_finite() && a != 0.0).then(|| [[1.0 / a]])
    };
    // Newton's start: the row's point nearest the section, on a grid along it (a guess only)
    let mut start: Option<(f64, f64)> = None;
    for i in 0..=GUESS_GRID {
        let s = r0 + (r1 - r0) * f64::from(i) / f64::from(GUESS_GRID);
        if let Some(([g], _)) = at([s])? {
            let g = g.abs();
            if g.is_finite() && start.is_none_or(|(b, _)| g < b) {
                start = Some((g, s));
            }
        }
    }
    let Some((_, s_start)) = start else {
        return Ok(None);
    };
    let Some([s_root]) = newton([s_start], &at, &inverse)? else {
        return Ok(None);
    };
    let Some((x, _)) = eval_at(s_root)? else {
        return Ok(None);
    };
    let Some((_, j)) = at([s_root])? else {
        return Ok(None);
    };
    let Some(c) = inverse(&j) else {
        return Ok(None);
    };
    let f_t = (x - mp).dot(middle(mid.t_rate)) - mt.dot(middle(mid.p_rate));
    let [[c00]] = c;
    let rate = -c00 * f_t;
    if !rate.is_finite() {
        return Ok(None);
    }
    let rs = Ivl::from(rate);
    let s0 = Ivl::from(s_root);
    let bs = s0 + rs * h;
    let (Some((p_root, _)), Some((p_over, ds_over))) = (jet_at(s0, x)?, jet_at(bs, x)?) else {
        return Ok(None);
    };
    let moves = scale(ds_over, rs);
    let f_mid = dot(mid.t, sub(p_root, mid.p));
    let f_rate = dot(over.t_rate, sub(p_over, over.p)) + dot(over.t, sub(moves, over.p_rate));
    let at_zero = [f_mid + f_rate * h];
    let value = |_: [Ivl; 1]| -> Result<Option<[Ivl; 1]>> { Ok(Some(at_zero)) };
    let jacobian = |y: [Ivl; 1]| -> Result<Option<[[Ivl; 1]; 1]>> {
        let [ds] = y;
        let Some((_, deriv)) = jet_at(bs + ds, x)? else {
            return Ok(None);
        };
        Ok(Some([[dot(over.t, deriv)]]))
    };
    let Some([ds]) = krawczyk([0.0], c, &value, &jacobian)? else {
        return Ok(None);
    };
    let fs = bs + ds;
    let built = if along_u {
        net.jet_as_built(fs, fixed_ivl, x)?
    } else {
        net.jet_as_built(fixed_ivl, fs, x)?
    };
    if built.is_none() {
        return Ok(None);
    }
    let Some((_, ds_hull)) = jet_at(fs.hull(s0), x)? else {
        return Ok(None);
    };
    let along = sub(scale(ds_hull, rs), over.p_rate);
    let off = add(add(sub(p_root, mid.p), scale(along, h)), scale(ds_hull, ds));
    let upper = round_up(length_bound(off) + net.tolerance);
    let least = sub(p_root, mid.p).map(Ivl::mig);
    let lower = sqrt(least.iter().map(|v| v * v).sum::<f64>());
    Ok(upper.is_finite().then_some((upper, lower)))
}

/// Where the nets `a` and `b` meet in the normal sections of a piece of an edge
/// ([`section_quadric_meets`]'s set-up): certified upper and lower bounds on the distance
/// from the edge point of the nearest meeting proved in every section of the piece, or
/// `None`.
///
/// Two meetings are looked for. Where the nets cross, [`section_nets_cross`]. Where they
/// share a boundary row ([`Net::shared_rows`]), the row ([`section_row_meets`]): the new
/// surfaces of two tangent faces touch along it, and the transverse system's Jacobian is
/// singular there. Walls sharing a row at one join may cross at another, so the nearest
/// proved is taken.
///
/// # Errors
///
/// A cancel.
pub(super) fn section_nets_meet(
    a: &Net,
    b: &Net,
    over: &Moving,
    mid: &Moving,
    h: Ivl,
    guess: &Cell<Option<[f64; 2]>>,
) -> Result<Option<(f64, f64, bool)>> {
    let mut best =
        section_nets_cross(a, b, over, mid, h, guess)?.map(|(upper, lower)| (upper, lower, true));
    for side in a.shared_rows(b, a.tolerance.max(b.tolerance)) {
        if let Some((upper, lower)) = section_row_meets(a, side, over, mid, h)? {
            if best.is_none_or(|b| upper < b.0) {
                best = Some((upper, lower, false));
            }
        }
    }
    Ok(best)
}

/// Whether the tangent planes of two nets, `a` and `b` their normals over the pieces of a box each
/// ([`Net::normals_over`]), are proved within the angle of sine `tangent_sine` of each other at
/// every two points of the boxes: `|N_a × N_b| <= tangent_sine |N_a| |N_b|`, enclosed, for every
/// piece of the one with every piece of the other.
fn tangent_within(a: &[I3], b: &[I3], tangent_sine: f64) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && a.iter().all(|&na| {
            b.iter().all(|&nb| {
                let across = cross(na, nb);
                let least = dot(na, na).sqrt() * dot(nb, nb).sqrt();
                // (a NaN fails)
                least.lo > 0.0
                    && dot(across, across).sqrt().hi <= (Ivl::from(tangent_sine) * least).lo
            })
        })
}

/// Where the nets `a` and `b` touch along a piece of an edge ([`section_quadric_meets`]'s
/// set-up): certified upper and lower bounds on the distance from the edge point of a point
/// proved to be on `a` and, within `tolerance`, on `b`, for every parameter of the piece, or
/// `None`.
///
/// Two faces that are tangent along their edge, moved alike, stay tangent, along the curve the
/// edge is carried to. The nets do not cross there, so [`section_nets_cross`] proves nothing,
/// and they need not end there on one row ([`joined_rows`]): each may be trimmed by the edge
/// anywhere on it, and an offset's net lies a whole wall away from the edge. So each net is
/// followed on its own along a straight path of its parameters, `w(t) = w_m + ẇ (t − t_m)`,
/// `w_m` where its normal line runs through the edge's point and `ẇ` that foot's rate
/// ([`Net::normal_foot`]; a choice only). Over the piece the mean-value form encloses the
/// points' difference, `A(w_a(t)) − B(w_b(t)) ∈ A(w_a) − B(w_b) + (A′ẇ_a − B′ẇ_b) h`: no
/// longer than `tolerance`, with the tangent planes within `tangent_sine` over the piece
/// ([`tangent_within`]), it proves the touch. One net moved without the other, or the two by
/// different distances, are apart by the difference and are not proved. The bound is the
/// larger of the two points' distances from the edge point, enclosed the same way.
///
/// # Errors
///
/// A cancel.
#[allow(clippy::too_many_arguments)] // the piece, its start and its two tolerances
pub(super) fn section_nets_touch(
    a: &Net,
    b: &Net,
    over: &Moving,
    mid: &Moving,
    h: Ivl,
    guess: &Cell<[Option<[f64; 3]>; 2]>,
    tangent_sine: f64,
    tolerance: f64,
) -> Result<Option<(f64, f64)>> {
    let (x, rate) = (middle(mid.p), middle(mid.p_rate));
    // a net's jets at the middle and over the piece, and its point's rate along its path
    let followed = |n: &Net, start: Option<[f64; 3]>| -> Result<Option<Followed>> {
        let Some(foot) = n.normal_foot(x, rate, start, tolerance)? else {
            return Ok(None);
        };
        let ([u, v], [ru, rv]) = (foot.uv.map(Ivl::from), foot.rate.map(Ivl::from));
        let (Some(at), Some(on)) = (
            n.jet_as_built(u, v, x)?,
            n.jets_as_built(u + ru * h, v + rv * h, n.centred(x))?,
        ) else {
            return Ok(None);
        };
        let Some(over) = on.iter().copied().reduce(Jet::hull) else {
            return Ok(None);
        };
        let Some(normals) = n.normals_over(u + ru * h, v + rv * h, n.centred(x))? else {
            return Ok(None);
        };
        let along = add(scale(over.su, ru), scale(over.sv, rv));
        Ok(Some((foot.root, at.p, normals, along)))
    };
    let [start_a, start_b] = guess.get();
    let Some((root_a, at_a, on_a, along_a)) = followed(a, start_a)? else {
        return Ok(None);
    };
    let Some((root_b, at_b, on_b, along_b)) = followed(b, start_b)? else {
        return Ok(None);
    };
    guess.set([Some(root_a), Some(root_b)]);
    let apart = length_bound(add(sub(at_a, at_b), scale(sub(along_a, along_b), h)));
    // (a NaN fails)
    let touch = apart <= tolerance && tangent_within(&on_a, &on_b, tangent_sine);
    if !touch {
        return Ok(None);
    }
    let from_edge =
        |at: I3, along: I3| length_bound(add(sub(at, mid.p), scale(sub(along, over.p_rate), h)));
    let upper = from_edge(at_a, along_a).max(from_edge(at_b, along_b));
    let least = |at: I3| {
        let [dx, dy, dz] = sub(at, mid.p).map(Ivl::mig);
        sqrt(dx * dx + dy * dy + dz * dz)
    };
    let lower = least(at_a).max(least(at_b));
    Ok(upper.is_finite().then_some((upper, lower)))
}

/// The third surface at a corner where two nets touch ([`touching_nets_meet`]).
#[derive(Clone, Copy)]
pub(super) enum Third<'a> {
    /// A plane or a quadric, by its equation.
    Implicit(&'a Implicit),
    /// Another net (a lip's wall above the two).
    Net(&'a Net),
}

/// Where an offset net is taken: where it went, or a part of the way there from an earlier
/// offset ([`Net::on_the_way`]).
#[derive(Debug, Clone, Copy)]
enum Way {
    There,
    Part(f64, f64),
}

/// The columns of an `N` by `N` matrix.
type Square<T, const N: usize> = [[T; N]; N];

/// The root of `system` at 1 followed from `root`, one near its root at 0, in steps: a meeting
/// of nets followed as they move. A choice of start only. `None` where a step finds no root.
///
/// # Errors
///
/// Those of `system`.
fn followed<const N: usize>(
    mut root: [f64; N],
    system: &dyn Fn([f64; N], f64) -> Result<Linearised<N>>,
    inverse: &(dyn Fn(&Square<f64, N>) -> Option<Square<f64, N>> + 'static),
) -> Result<Option<[f64; N]>> {
    for step in 1..=CROSSING_STEPS {
        let s = f64::from(step) / f64::from(CROSSING_STEPS);
        let Some(next) = newton(root, &|y| system(y, s), inverse)? else {
            return Ok(None);
        };
        root = next;
    }
    Ok(Some(root))
}

/// How a box's partials are enclosed across the knots inside it ([`Net::jet_by`]).
#[derive(Debug, Clone, Copy)]
enum Knots {
    Together,
    Apart,
}

/// [`krawczyk`] about `mid`, and where `c`, the inverse of `F′` at that point, proves nothing,
/// again with the inverse of the middle of `F′` over a small box about it, in unknowns scaled to
/// how `F′` spreads there. On a knot where a net's curvature jumps, the partials of its offset
/// jump too, the more the farther it moved, and `F′` at the point is one side's: with it,
/// `M = I − C F′` does not contract once the sides differ enough, where with the middle of the
/// two it still does, the sides enclosed each by itself ([`Knots::Apart`]). And the unknowns
/// differ in how far the jump throws them: a box as wide in each contracts only where every row
/// of `|M|` sums below 1, one in the proportions `|M|` itself settles to (its Perron vector)
/// wherever its spectral radius is. Both are choices of centre and shape only: the test is
/// [`krawczyk`]'s, whatever they are.
///
/// # Errors
///
/// Those of [`krawczyk`].
fn krawczyk_across<const N: usize>(
    mid: [f64; N],
    c: [[f64; N]; N],
    value: &dyn Fn([Ivl; N]) -> Result<Option<[Ivl; N]>>,
    jacobian: &dyn Fn([Ivl; N], Knots) -> Result<Option<Square<Ivl, N>>>,
) -> Result<Option<[Ivl; N]>> {
    if let Some(found) = krawczyk(mid, c, value, &|y| jacobian(y, Knots::Together))? {
        return Ok(Some(found));
    }
    let beside = mid.map(|m| {
        let r = KNOT_BOX * (1.0 + m.abs());
        Ivl::new(m - r, m + r)
    });
    let Some(over) = jacobian(beside, Knots::Apart)? else {
        return Ok(None);
    };
    let Some(c) = inverse_of_columns(&over.map(|column| column.map(Ivl::mid))) else {
        return Ok(None);
    };
    // |C| times the half widths of `F′`, by rows: how far each unknown is thrown by each
    let spread: [[f64; N]; N] = c.map(|row| {
        over.map(|column| {
            row.iter()
                .zip(&column)
                .map(|(r, x)| r.abs() * 0.5 * (x.hi - x.lo))
                .sum()
        })
    });
    let mut scale = [1.0_f64; N];
    for _ in 0..SCALE_STEPS {
        let thrown = spread.map(|row| row.iter().zip(&scale).map(|(m, s)| m * s).sum::<f64>());
        let most = thrown.iter().copied().fold(0.0, f64::max);
        if !(most.is_finite() && most > 0.0) {
            return Ok(None);
        }
        scale = thrown.map(|t| (t / most).max(LEAST_SCALE));
    }
    let unscaled = |z: [Ivl; N]| -> [Ivl; N] {
        core::array::from_fn(|i| {
            let (m, s) = (
                mid.get(i).copied().unwrap_or(0.0),
                scale.get(i).copied().unwrap_or(1.0),
            );
            z.get(i)
                .map_or_else(|| Ivl::from(m), |&z| Ivl::from(m) + Ivl::from(s) * z)
        })
    };
    let mut scaled = c;
    for (row, s) in scaled.iter_mut().zip(&scale) {
        for x in row.iter_mut() {
            *x /= s;
        }
    }
    let value = |z: [Ivl; N]| value(unscaled(z));
    let jacobian = |z: [Ivl; N]| -> Result<Option<[[Ivl; N]; N]>> {
        Ok(jacobian(unscaled(z), Knots::Apart)?.map(|mut columns| {
            for (column, &s) in columns.iter_mut().zip(&scale) {
                *column = column.map(|x| x * Ivl::from(s));
            }
            columns
        }))
    };
    Ok(krawczyk([0.0; N], scaled, &value, &jacobian)?.map(unscaled))
}

/// The half width, against the parameter's size, of the box in which [`krawczyk_across`] takes in
/// both sides of a knot.
const KNOT_BOX: f64 = 1e-9;

/// The steps [`krawczyk_across`] settles the proportions of its box in, and the least of them
/// against the greatest.
const SCALE_STEPS: u32 = 32;
const LEAST_SCALE: f64 = 1e-3;

/// The steps [`followed`] and [`carried_to_plane`] move nets in.
const CROSSING_STEPS: u32 = 16;

/// A straight path of a net's parameters, `w(s) = w_0 + ẇ s` ([`touching_nets_meet`]).
#[derive(Clone, Copy)]
struct Path<'a> {
    net: &'a Net,
    from: [f64; 2],
    rate: [f64; 2],
}

impl Path<'_> {
    /// The parameters over `s`.
    fn over(&self, s: Ivl) -> (Ivl, Ivl) {
        let ([u0, v0], [ru, rv]) = (self.from.map(Ivl::from), self.rate.map(Ivl::from));
        (u0 + ru * s, v0 + rv * s)
    }

    /// The point at `s` and its rate, as numbers.
    fn at(&self, s: f64) -> Result<Option<(Vec3, Vec3)>> {
        let ([u0, v0], [ru, rv]) = (self.from, self.rate);
        Ok(self
            .net
            .at(u0 + ru * s, v0 + rv * s)?
            .map(|(x, su, sv)| (x, su * ru + sv * rv)))
    }

    /// The point over `s` and its rate, enclosed about `p`.
    fn jet(&self, s: Ivl, p: Vec3) -> Result<Option<(I3, I3)>> {
        let ((u, v), [ru, rv]) = (self.over(s), self.rate.map(Ivl::from));
        Ok(self
            .net
            .jet_near(u, v, p)?
            .map(|g| (g.p, add(scale(g.su, ru), scale(g.sv, rv)))))
    }

    /// Where the path crosses the plane or quadric `q`: a root in `s` alone, proved by
    /// Krawczyk's test.
    fn meets_implicit(&self, q: &Implicit, p: Vec3) -> Result<Option<Ivl>> {
        // the surface's equation and its gradient
        let third = |x: I3| match *q {
            Implicit::Plane { origin, normal } => {
                let n = point(normal);
                Some((dot(n, sub(x, point(origin))), n))
            }
            _ => quadric_value_and_gradient(q, x),
        };
        let at = |[s]: [f64; 1]| -> Result<Linearised<1>> {
            Ok(self.at(s)?.and_then(|(x, rate)| {
                third(point(x)).map(|(f, g)| ([f.mid()], [[middle(g).dot(rate)]]))
            }))
        };
        let inverse = |j: &[[f64; 1]; 1]| {
            let [[a]] = *j;
            (a.is_finite() && a != 0.0).then(|| [[1.0 / a]])
        };
        let Some(root) = newton([0.0], &at, &inverse)? else {
            return Ok(None);
        };
        let Some((_, j)) = at(root)? else {
            return Ok(None);
        };
        let Some(c) = inverse(&j) else {
            return Ok(None);
        };
        let value = |[s]: [Ivl; 1]| -> Result<Option<[Ivl; 1]>> {
            Ok(self
                .jet(s, p)?
                .and_then(|(x, _)| third(x))
                .map(|(f, _)| [f]))
        };
        let jacobian = |[s]: [Ivl; 1]| -> Result<Option<[[Ivl; 1]; 1]>> {
            Ok(self
                .jet(s, p)?
                .and_then(|(x, rate)| third(x).map(|(_, gradient)| [[dot(gradient, rate)]])))
        };
        Ok(krawczyk(root, c, &value, &jacobian)?.map(|[s]| s))
    }

    /// Where the path crosses the net `n`, on it as built: a root of `A(w(s)) − N(u, v) = 0`,
    /// proved by Krawczyk's test, Newton started from the vertex's parameters on `n`.
    fn meets_net(&self, n: &Net, p: Vec3) -> Result<Option<Ivl>> {
        let at = |[s, u, v]: [f64; 3]| -> Result<Linearised<3>> {
            let (Some((x, rate)), Some((y, nu, nv))) = (self.at(s)?, n.at(u, v)?) else {
                return Ok(None);
            };
            let d = x - y;
            Ok(Some((
                [d.x, d.y, d.z],
                [
                    [rate.x, rate.y, rate.z],
                    [-nu.x, -nu.y, -nu.z],
                    [-nv.x, -nv.y, -nv.z],
                ],
            )))
        };
        let Some([u, v]) = n.foot(p, None)? else {
            return Ok(None);
        };
        let Some(root) = newton([0.0, u, v], &at, &inverse_of_columns3)? else {
            return Ok(None);
        };
        let Some((_, j)) = at(root)? else {
            return Ok(None);
        };
        let Some(c) = inverse_of_columns3(&j) else {
            return Ok(None);
        };
        let value = |[s, u, v]: [Ivl; 3]| -> Result<Option<[Ivl; 3]>> {
            Ok(self
                .jet(s, p)?
                .zip(n.jet_near(u, v, p)?)
                .map(|((x, _), g)| sub(x, g.p)))
        };
        let jacobian = |[s, u, v]: [Ivl; 3]| -> Result<Option<[[Ivl; 3]; 3]>> {
            let minus = Ivl::from(-1.0);
            Ok(self
                .jet(s, p)?
                .zip(n.jet_near(u, v, p)?)
                .map(|((_, rate), g)| [rate, scale(g.su, minus), scale(g.sv, minus)]))
        };
        let Some([s, u, v]) = krawczyk(root, c, &value, &jacobian)? else {
            return Ok(None);
        };
        Ok(n.jet_as_built(u, v, p)?.map(|_| s))
    }
}

/// Where the nets `a` and `b`, tangent along an edge that ends at the vertex `p` in the
/// direction `along`, meet the third surface `q` there: an upper bound on the distance from
/// `p` of a point proved to be on `a` and `q` and, within `tolerance`, on `b`, where the
/// tangent planes of `a` and `b` are within `tangent_sine`; or `None`. The three have no
/// isolated root in the two nets' four parameters for Krawczyk's test to hold
/// ([`plane_and_nets_meet`], [`three_nets_meet`]), as along the edge ([`section_nets_touch`]).
/// So `a` is followed along the path of its parameters that carries the edge on
/// ([`Net::normal_foot`]), whose crossing with `q` is an isolated root, proved by Krawczyk's
/// test; and `b` holds that point within `tolerance` where its normal line through it does.
///
/// # Errors
///
/// A cancel.
pub(super) fn touching_nets_meet(
    a: &Net,
    b: &Net,
    q: Third,
    p: Vec3,
    along: Vec3,
    tangent_sine: f64,
    tolerance: f64,
) -> Result<Option<f64>> {
    let Some(foot) = a.normal_foot(p, along, None, tolerance)? else {
        return Ok(None);
    };
    let path = Path {
        net: a,
        from: foot.uv,
        rate: foot.rate,
    };
    let crossing = match q {
        Third::Implicit(q) => path.meets_implicit(q, p)?,
        Third::Net(n) => path.meets_net(n, p)?,
    };
    let Some(s) = crossing else {
        return Ok(None);
    };
    let (u, v) = path.over(s);
    let Some(parts_a) = a.jets_as_built(u, v, a.centred(p))? else {
        return Ok(None);
    };
    let Some(on_a) = parts_a.iter().copied().reduce(Jet::hull) else {
        return Ok(None);
    };
    // a quadric's own nappe: a cone's squared equation holds on both
    let on_q = match q {
        Third::Implicit(Implicit::Plane { .. }) | Third::Net(_) => true,
        Third::Implicit(q) => super::quadric::on_nappe(q, on_a.p),
    };
    if !on_q {
        return Ok(None);
    }
    let Some(foot) = b.normal_foot(middle(on_a.p), along, None, tolerance)? else {
        return Ok(None);
    };
    let [u, v] = foot.uv.map(Ivl::from);
    let Some(parts_b) = b.jets_as_built(u, v, b.centred(p))? else {
        return Ok(None);
    };
    let Some(on_b) = parts_b.iter().copied().reduce(Jet::hull) else {
        return Ok(None);
    };
    let (u_a, v_a) = path.over(s);
    let (Some(normals_a), Some(normals_b)) = (
        a.normals_over(u_a, v_a, a.centred(p))?,
        b.normals_over(u, v, b.centred(p))?,
    ) else {
        return Ok(None);
    };
    // (a NaN fails)
    let touch = length_bound(sub(on_a.p, on_b.p)) <= tolerance
        && tangent_within(&normals_a, &normals_b, tangent_sine);
    let reach = length_bound(sub(on_a.p, point(p))).max(length_bound(sub(on_b.p, point(p))));
    Ok((touch && reach.is_finite()).then_some(reach))
}

/// Where the nets `a` and `b` cross in the normal sections of a piece of an edge. The meeting
/// solves `F(y; t) = (A(u_a, v_a) − B(u_b, v_b), τ · (A − p)) = 0` in the four parameters,
/// proved for every section of the piece by Krawczyk's operator with the root's first-order
/// motion along the edge taken out, as for a quadric: `ỹ` Newton's root at `t_m`, `C` the
/// inverse of `F′` there, `s = −C ∂F/∂t` with `∂F/∂t = (0, 0, 0, τ′ · (A − p) − τ · p′)`, and
/// `y = ỹ + s (t − t_m) + δ`. Both points are as built ([`Net::jet_as_built`]). `guess`
/// carries `a`'s parameters of the edge point from piece to piece.
///
/// # Errors
///
/// A cancel.
#[allow(clippy::too_many_lines)] // the moving root's set-up, its proof and its distance
fn section_nets_cross(
    a: &Net,
    b: &Net,
    over: &Moving,
    mid: &Moving,
    h: Ivl,
    guess: &Cell<Option<[f64; 2]>>,
) -> Result<Option<(f64, f64)>> {
    let (mp, mt) = (middle(mid.p), middle(mid.t));
    let at = |y: [f64; 4]| -> Result<Linearised<4>> {
        let [ua, va, ub, vb] = y;
        let (Some((pa, au, av)), Some((pb, bu, bv))) = (a.at(ua, va)?, b.at(ub, vb)?) else {
            return Ok(None);
        };
        let d = pa - pb;
        let col =
            |s: Vec3, on_section: bool| [s.x, s.y, s.z, if on_section { mt.dot(s) } else { 0.0 }];
        let minus = |s: Vec3| col(Vec3::new(-s.x, -s.y, -s.z), false);
        Ok(Some((
            [d.x, d.y, d.z, (pa - mp).dot(mt)],
            [col(au, true), col(av, true), minus(bu), minus(bv)],
        )))
    };
    let Some([ua0, va0]) = a.foot(mp, guess.get())? else {
        return Ok(None);
    };
    guess.set(Some([ua0, va0]));
    let Some([ub0, vb0]) = b.foot(mp, None)? else {
        return Ok(None);
    };
    if let Some(root) = newton([ua0, va0, ub0, vb0], &at, &inverse_of_columns4)? {
        if let Some(found) = nets_cross_about(a, b, over, mid, h, root, &at)? {
            return Ok(Some(found));
        }
        // proved in the middle section, the crossing is this one: the piece is too long for
        // it, and no other start proves more
        if nets_cross_about(a, b, mid, mid, Ivl::from(0.0), root, &at)?.is_some() {
            return Ok(None);
        }
    }
    let Some(start) = crossing_followed(a, b, mp, mt)? else {
        return Ok(None);
    };
    let Some(root) = newton(start, &at, &inverse_of_columns4)? else {
        return Ok(None);
    };
    nets_cross_about(a, b, over, mid, h, root, &at)
}

/// Where the nets `a` and `b` cross in the section through `x` of normal `t`, followed there from
/// `x` itself, a point both faces held before they moved: `(u, v)` on each.
///
/// Each net is taken as the offset of its base that passes through `x` ([`Net::normal_foot`]), and
/// the two are moved together to where they are now in equal steps, Newton's root of one step the
/// start of the next. Two walls that overlap as they move lose a strip beside their old edge, so
/// their crossing leaves the edge's feet by as much as the strip is wide; where they bend tighter
/// there than they moved, the strip has folded and Newton's steps from those feet do not come out of
/// it. The crossing itself stays on the part that is kept. A choice of start only: what is proved
/// is proved about the root. `None` where a step has no root, as for nets tangent at `x`.
///
/// # Errors
///
/// A cancel.
fn crossing_followed(a: &Net, b: &Net, x: Vec3, t: Vec3) -> Result<Option<[f64; 4]>> {
    let (Some(fa), Some(fb)) = (
        a.normal_foot(x, Vec3::ZERO, None, a.tolerance)?,
        b.normal_foot(x, Vec3::ZERO, None, b.tolerance)?,
    ) else {
        return Ok(None);
    };
    let ([ua, va, ea], [ub, vb, eb]) = (fa.root, fb.root);
    let (da, db) = (a.offset.unwrap_or(0.0), b.offset.unwrap_or(0.0));
    let moving = |[ua, va, ub, vb]: [f64; 4], s: f64| -> Result<Linearised<4>> {
        let (Some((pa, au, av)), Some((pb, bu, bv))) = (
            a.at_offset(ua, va, ea + (da - ea) * s)?,
            b.at_offset(ub, vb, eb + (db - eb) * s)?,
        ) else {
            return Ok(None);
        };
        let d = pa - pb;
        let of_a = |s: Vec3| [s.x, s.y, s.z, t.dot(s)];
        let of_b = |s: Vec3| [-s.x, -s.y, -s.z, 0.0];
        Ok(Some((
            [d.x, d.y, d.z, (pa - x).dot(t)],
            [of_a(au), of_a(av), of_b(bu), of_b(bv)],
        )))
    };
    followed([ua, va, ub, vb], &moving, &inverse_of_columns4)
}

/// [`section_nets_cross`]'s proof about `root`, Newton's root of its system `at`.
///
/// # Errors
///
/// A cancel.
fn nets_cross_about(
    a: &Net,
    b: &Net,
    over: &Moving,
    mid: &Moving,
    h: Ivl,
    root: [f64; 4],
    at: &dyn Fn([f64; 4]) -> Result<Linearised<4>>,
) -> Result<Option<(f64, f64)>> {
    let (mp, mt) = (middle(mid.p), middle(mid.t));
    let [ua, va, ..] = root;
    let Some((pa, _, _)) = a.at(ua, va)? else {
        return Ok(None);
    };
    let Some((_, j)) = at(root)? else {
        return Ok(None);
    };
    let Some(c) = inverse_of_columns4(&j) else {
        return Ok(None);
    };
    // the root's rate along the edge, `s = −C ∂F/∂t` (a choice of centre only)
    let f_t = (pa - mp).dot(middle(mid.t_rate)) - mt.dot(middle(mid.p_rate));
    let rate = [
        -c[0][3] * f_t,
        -c[1][3] * f_t,
        -c[2][3] * f_t,
        -c[3][3] * f_t,
    ];
    if !rate.iter().all(|r| r.is_finite()) {
        return Ok(None);
    }
    let [ra, rb, rc, rd] = rate.map(Ivl::from);
    let [a_u0, a_v0, b_u0, b_v0] = root.map(Ivl::from);
    let (a_ub, a_vb, b_ub, b_vb) = (a_u0 + ra * h, a_v0 + rb * h, b_u0 + rc * h, b_v0 + rd * h);
    let (Some(a_root), Some(b_root), Some(a_box), Some(b_box)) = (
        a.jet_near(a_u0, a_v0, mp)?,
        b.jet_near(b_u0, b_v0, mp)?,
        a.jet_near(a_ub, a_vb, mp)?,
        b.jet_near(b_ub, b_vb, mp)?,
    ) else {
        return Ok(None);
    };
    let moves_a = add(scale(a_box.su, ra), scale(a_box.sv, rb));
    let moves_b = add(scale(b_box.su, rc), scale(b_box.sv, rd));
    let gap = sub(a_root.p, b_root.p);
    let gap_rate = sub(moves_a, moves_b);
    let section = dot(mid.t, sub(a_root.p, mid.p));
    let section_rate =
        dot(over.t_rate, sub(a_box.p, over.p)) + dot(over.t, sub(moves_a, over.p_rate));
    let at_zero = [
        gap[0] + gap_rate[0] * h,
        gap[1] + gap_rate[1] * h,
        gap[2] + gap_rate[2] * h,
        section + section_rate * h,
    ];
    let value = |_: [Ivl; 4]| -> Result<Option<[Ivl; 4]>> { Ok(Some(at_zero)) };
    let jacobian = |y: [Ivl; 4], knots: Knots| -> Result<Option<[[Ivl; 4]; 4]>> {
        let [da, db, dc, dd] = y;
        let (Some(ja), Some(jb)) = (
            a.jet_by(a_ub + da, a_vb + db, mp, knots)?,
            b.jet_by(b_ub + dc, b_vb + dd, mp, knots)?,
        ) else {
            return Ok(None);
        };
        let zero = Ivl::from(0.0);
        let minus = Ivl::from(-1.0);
        let col = |s: I3, on_section: Ivl| [s[0], s[1], s[2], on_section];
        Ok(Some([
            col(ja.su, dot(over.t, ja.su)),
            col(ja.sv, dot(over.t, ja.sv)),
            col(scale(jb.su, minus), zero),
            col(scale(jb.sv, minus), zero),
        ]))
    };
    let Some([da, db, dc, dd]) = krawczyk_across([0.0; 4], c, &value, &jacobian)? else {
        return Ok(None);
    };
    let (fa_u, fa_v, fb_u, fb_v) = (a_ub + da, a_vb + db, b_ub + dc, b_vb + dd);
    if a.jet_as_built(fa_u, fa_v, mp)?.is_none() || b.jet_as_built(fb_u, fb_v, mp)?.is_none() {
        return Ok(None);
    }
    // the partials over the hull of the root and the proved box
    let Some(hull) = a.jet_near(fa_u.hull(a_u0), fa_v.hull(a_v0), mp)? else {
        return Ok(None);
    };
    let along = sub(add(scale(hull.su, ra), scale(hull.sv, rb)), over.p_rate);
    let off = add(
        add(sub(a_root.p, mid.p), scale(along, h)),
        add(scale(hull.su, da), scale(hull.sv, db)),
    );
    let upper = round_up(length_bound(off));
    let least = sub(a_root.p, mid.p).map(Ivl::mig);
    let lower = sqrt(least.iter().map(|x| x * x).sum::<f64>());
    Ok(upper.is_finite().then_some((upper, lower)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_rows_reject_weight_changes_at_large_model_scale() {
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let a = [
            [-1e6, 0.0, 0.0, 1.0],
            [0.0, 1e6, 0.0, 1.0],
            [1e6, 0.0, 0.0, 1.0],
        ];
        let mut b = a;
        // 2^-30, a weight change far below the tolerance.
        let w = 1.0 + 1.0 / 1_073_741_824.0;
        b[1] = [0.0, 1e6 * w, 0.0, w];
        assert!(!same_row((&knots, &a), (&knots, &b), false));
        assert!(same_row((&knots, &a), (&knots, &a), false));
    }

    #[test]
    fn shared_rows_reject_rulings_that_diverge_at_an_extended_cap() {
        let knots = [0.0, 0.0, 1.0, 1.0];
        let a = [[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]];
        let b = [[0.0, 0.0, 0.0, 1.0], [0.0, 0.75e-6, 1.0, 1.0]];
        assert!(!same_row((&knots, &a), (&knots, &b), false));
        let reversed = [a[1], a[0]];
        assert!(same_row((&knots, &a), (&knots, &reversed), true));
    }

    #[test]
    // The plane x=2 is tangent to the cylindrical spline wall; moving it to x=1
    // makes the new wall cross it, so the executive must mate rather than extend.
    fn transverse_net_meeting_marks_the_edge_for_mating() {
        use super::super::{net_pair_piece, Dv, PieceBound};
        let k = Kernel::default();
        let a = net(&k, &quarter_cylinder());
        let b = net(&k, &plane_net_at_x(1.0));
        let p = [1.0, 1.5, 1.5].map(Ivl::from);
        let section = Moving {
            p,
            p_rate: [Ivl::from(0.0); 3],
            t: [0.0, 0.0, 1.0].map(Ivl::from),
            t_rate: [Ivl::from(0.0); 3],
        };
        let hit = section_nets_meet(&a, &b, &section, &section, Ivl::from(0.0), &Cell::new(None))
            .unwrap()
            .unwrap();
        assert!(hit.2, "a transverse intersection must select mating");
        assert!(hit.0 >= 3.0_f64.sqrt() - 1.5);
        let edge = (
            Dv::constant(Vec3::new(1.0, 1.5, 1.5)),
            Dv::constant(Vec3::Z),
        );
        let piece = net_pair_piece(edge, edge, Ivl::from(0.0), &a, &b, &Cell::new(None)).unwrap();
        assert!(matches!(piece, PieceBound::Value { crosses: true, .. }));
    }

    /// A bilinear net over three rows in u and two in v whose middle row is at height
    /// `middle`: a plane at 0, a crease in u at its knot otherwise (degree 1: the knot of
    /// multiplicity 1 is C0).
    fn creased(middle: f64) -> Nurbs {
        let mut pw = Vec::new();
        for (x, z) in [(0.0, 0.0), (1.0, middle), (2.0, 0.0)] {
            for y in [0.0, 1.0] {
                pw.extend([x, y, z, 1.0]);
            }
        }
        Nurbs {
            p: 1,
            q: 1,
            nu: 3,
            nv: 2,
            u: vec![0.0, 0.0, 1.0, 2.0, 2.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw,
        }
    }

    /// An offset of a base whose normal turns across a C0 knot jumps there, and is not
    /// taken as a net; a flat base, or a distance of nought, is.
    #[test]
    fn an_offset_is_continuous_only_across_joins_of_the_base_that_keep_its_normal() {
        assert!(offset_is_continuous(&creased(0.0), 0.5, 1e-6));
        assert!(!offset_is_continuous(&creased(0.75), 0.5, 1e-6));
        assert!(offset_is_continuous(&creased(0.75), 0.0, 1e-6));
    }
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as Patch;

    /// The quarter of the cylinder r 2 about z from (2, 0) to (0, 2), z from 0 to 3, as its
    /// bare rational net: u along the arc (degree 2), v along the axis (degree 1), both on
    /// [0, 1].
    fn quarter_cylinder() -> Surface {
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let row = |x: f64, y: f64, w: f64| {
            vec![
                CPoint::new(x * w, y * w, 0.0, w),
                CPoint::new(x * w, y * w, 3.0 * w, w),
            ]
        };
        let net = vec![row(2.0, 0.0, 1.0), row(2.0, 2.0, w), row(0.0, 2.0, 1.0)];
        let patch = Patch::new(
            net,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&patch))
    }

    /// A saddle as a bilinear net: corners (0, 0, 0), (10, 0, 0), (0, 10, −5), (10, 10, 5),
    /// so `z = v (10 u − 5)`: the plane z = 0 holds its row v = 0 (y = 0) and its line
    /// u = ½ (x = 5).
    fn saddle() -> Surface {
        let row =
            |x: f64, z1: f64| vec![CPoint::new(x, 0.0, 0.0, NOW), CPoint::new(x, 10.0, z1, NOW)];
        let patch = Patch::new(
            vec![row(0.0, -5.0), row(10.0, 5.0)],
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&patch))
    }

    /// A boundary row on a plane is the corner's only where it passes the corner's vertex:
    /// the saddle's row v = 0 lies on z = 0, which also holds its line x = 5; at a vertex on
    /// that line, (5, 8, 0), the row is no curve of the corner and is not taken, at a vertex
    /// on the row, (3, 0, 0) or its end (0, 0, 0), it is (`BoxSide::VMin`, 2).
    #[test]
    fn a_row_on_the_plane_is_the_corners_only_through_its_vertex() {
        let k = Kernel::default();
        let n = net(&k, &saddle());
        let plane = super::super::Tangent {
            point: Vec3::ZERO,
            normal: Vec3::Z,
            raw: Vec3::Z,
        };
        assert!(n
            .rows_through(plane, 1e-6, Vec3::new(5.0, 8.0, 0.0))
            .unwrap()
            .is_empty());
        assert_eq!(
            n.rows_through(plane, 1e-6, Vec3::new(3.0, 0.0, 0.0))
                .unwrap(),
            vec![2]
        );
        assert_eq!(n.rows_through(plane, 1e-6, Vec3::ZERO).unwrap(), vec![2]);
    }

    /// The net x = 0 ends at z = 5. A plane parallel to that row's plane and apart
    /// from it cannot make a corner. A plane tilted by less than the angular tolerance
    /// still cuts the row: z = 5 + (d - y)/1024 crosses it `d` from the vertex, even
    /// on the extension beyond y = 5.
    #[test]
    fn a_row_meets_a_nearly_parallel_plane_but_not_a_disjoint_one() {
        use super::super::{corner_with_net, CornerMeeting, Tangent};
        let k = Kernel::default();
        let wall = net(&k, &plane_net_at_x(0.0));
        let p = Vec3::new(0.0, 0.0, 5.0);
        let plane = |point, raw: Vec3| Tangent {
            point,
            normal: raw.unitize().unwrap(),
            raw,
        };
        let cap = plane(p, Vec3::Z);
        let slope = 1.0 / 1024.0;
        for crossing in [None, Some(1.0), Some(6.0)] {
            let other = match crossing {
                None => plane(p + Vec3::Z * slope, -Vec3::Z),
                Some(d) => plane(p + Vec3::Z * (d * slope), Vec3::new(0.0, slope, 1.0)),
            };
            for (a, b) in [(cap, other), (other, cap)] {
                let mut horizons = Vec::new();
                let hit = corner_with_net(p, a, b, &wall, 0.01, 1e-6, &mut horizons).unwrap();
                if let Some(d) = crossing {
                    assert!(
                        matches!(hit, CornerMeeting::Within(r) if (d..d + 1e-8).contains(&r)),
                        "{hit:?}"
                    );
                    let ball = super::super::planes_apart_near(a, b, 1e-6).unwrap();
                    assert!(ball.radius < (ball.pivot - Vec3::new(0.0, d, 5.0)).length());
                } else {
                    assert_eq!(hit, CornerMeeting::Nowhere);
                }
                assert!(horizons.is_empty());
            }
        }
    }

    /// The closed rim is inside the separation ball, but the planes really do meet at
    /// y = 64. The corner must pass the finite ball back to the full-face check, not
    /// declare the planes globally parallel. The bottom of this wall is outside it.
    #[test]
    fn a_disjoint_closed_row_records_the_limit_of_the_separation() {
        use super::super::{corner_with_net, CornerMeeting, Tangent};
        let rows = [
            (0.0, -5.0),
            (0.0, 5.0),
            (1.0, 5.0),
            (1.0, -5.0),
            (0.0, -5.0),
        ]
        .map(|(x, y)| vec![CPoint::new(x, y, -100.0, NOW), CPoint::new(x, y, 5.0, NOW)]);
        let patch = Patch::new(
            rows.into(),
            1,
            1,
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let wall = net(
            &Kernel::default(),
            &Surface::from(BSplineSurface::from_gw_nurb(&patch)),
        );
        let p = Vec3::new(0.0, 0.0, 5.0);
        let cap = Tangent {
            point: p,
            normal: Vec3::Z,
            raw: Vec3::Z,
        };
        let raw = Vec3::new(0.0, 1.0 / 1024.0, 1.0);
        let tilted = |y: f64| Tangent {
            point: p + Vec3::Z * (y / 1024.0),
            normal: raw.unitize().unwrap(),
            raw,
        };
        let mut horizons = Vec::new();
        let hit = corner_with_net(p, cap, tilted(64.0), &wall, 0.01, 1e-6, &mut horizons).unwrap();
        assert_eq!(hit, CornerMeeting::Nowhere);
        assert!(
            matches!(&horizons[..], [ball] if ball.pivot == p && (sqrt(26.0)..64.0).contains(&ball.radius)),
            "{horizons:?}"
        );
        // The same tilt with the line at y = 1 cuts the closed rim.
        horizons.clear();
        let hit = corner_with_net(p, cap, tilted(1.0), &wall, 0.01, 1e-6, &mut horizons).unwrap();
        assert!(
            matches!(hit, CornerMeeting::Within(r) if (1.0..1.0 + 1e-8).contains(&r)),
            "{hit:?}"
        );
        assert!(horizons.is_empty());
    }

    /// Newton's start for Krawczyk's box settles wherever the part lies: a quarter cylinder
    /// of radius 0.002 about (1000, 1000), z 1000 to 1000.003, whose points round at about
    /// 1e-13, while its parameters move 500 per unit length. The line through its axis at
    /// z 1000.0015 along (1, 1, 0) / √2 meets it 0.002 along.
    #[test]
    fn a_small_part_far_from_the_origin_is_met() {
        let k = Kernel::default();
        let (c, r, h) = (1000.0, 0.002, 0.003);
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let row = |x: f64, y: f64, w: f64| {
            vec![
                CPoint::new((c + x) * w, (c + y) * w, c * w, w),
                CPoint::new((c + x) * w, (c + y) * w, (c + h) * w, w),
            ]
        };
        let patch = Patch::new(
            vec![row(r, 0.0, 1.0), row(r, r, w), row(0.0, r, 1.0)],
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let n = net(&k, &Surface::from(BSplineSurface::from_gw_nurb(&patch)));
        let guess = Cell::new(None);
        let (x0, u) = (Vec3::new(c, c, c + h / 2.0), Vec3::new(w, w, 0.0));
        let tau = line_meets(&n, (point(x0), point(u)), (x0, u), &guess)
            .unwrap()
            .unwrap();
        assert!(
            tau.lo <= r && r <= tau.hi && tau.hi - tau.lo < 1e-9,
            "{tau:?}"
        );
    }

    /// A cubic profile, its height `z` over the control points, extruded 10 along y, and whether it
    /// passes the plane z = 0 one way within a height of it. A wall that dips far above the plane does,
    /// and does not run one way as a whole; with the dip among the heights it does not. One that turns
    /// down far above the plane and ends so comes back to it on its straight continuation. One that
    /// falls 0.016 below the plane, rises to a crest and falls again passes it both ways.
    #[test]
    fn a_wall_passes_a_plane_one_way_whatever_it_does_far_from_it() {
        let k = Kernel::default();
        let wall = |z: [f64; 4]| {
            let rows = z
                .iter()
                .zip([0.0, 1.0, 2.0, 3.0])
                .map(|(&z, x)| vec![CPoint::new(x, 0.0, z, NOW), CPoint::new(x, 10.0, z, NOW)]);
            let (u, v) = (
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            );
            let patch = Patch::new(rows.collect(), 3, 1, u, v).unwrap();
            net(&k, &Surface::from(BSplineSurface::from_gw_nurb(&patch)))
        };
        let passes = |wall: &Net, within: f64| {
            let turned = [Vec3::Z, Vec3::Z * -3.0].map(|normal| {
                wall.passes_one_way(&k, normal, Some((Vec3::new(7.0, 7.0, 0.0), within)))
                    .unwrap()
            });
            assert_eq!(turned[0], turned[1]);
            turned[0]
        };
        // up to 18 by the middle, where it dips by less than 1
        let dips = wall([-5.0, 40.0, 0.0, 30.0]);
        assert!(!dips.runs_one_way(&k, Vec3::Z).unwrap());
        assert!(passes(&dips, 2.0) && passes(&dips, 10.0));
        assert!(!passes(&dips, 20.0));

        let rises = wall([-5.0, 5.0, 15.0, 20.0]);
        assert!(rises.runs_one_way(&k, Vec3::Z).unwrap() && passes(&rises, 2.0));
        assert!(!passes(&wall([-5.0, 5.0, 15.0, 10.0]), 2.0));

        let crest = wall([0.0, -0.4, 7.0, -10.0]);
        assert!(!passes(&crest, 0.9) && !passes(&crest, 0.1));

        let mut stopped = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        stopped.set_cancel_token(token);
        let found = rises.runs_one_way(&stopped, Vec3::Z);
        assert!(matches!(found, Err(SolidError::Cancelled { .. })));
    }

    /// The plane x = `x` as a bilinear net over y in [−5, 5], z in [−5, 5].
    fn plane_net_at_x(x: f64) -> Surface {
        plane_net_at_height(x, 0.0)
    }

    fn plane_net_at_height(x: f64, height: f64) -> Surface {
        let row = |y: f64| {
            vec![
                CPoint::new(x, y, height - 5.0, NOW),
                CPoint::new(x, y, height + 5.0, NOW),
            ]
        };
        let patch = Patch::new(
            vec![row(-5.0), row(5.0)],
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&patch))
    }

    /// #36571: half an ellipsoid of revolution, a = 40 across and c = 48 up about z, met by
    /// the cone r(z) = 10 − (z − 48) t, t = tan 5°, a boss's drafted wall. They cross on the
    /// circle where (z / c)² + ((k − t z) / a)² = 1, k = 10 + 48 t: A z² − 2 B z + C = 0 with
    /// A = 1/c² + t²/a², B = k t / a², C = k²/a² − 1, so z* = (B + √(B² − A C)) / A and
    /// r* = k − t z*. Found whether the surface says it is a surface of revolution or is its
    /// bare B-spline net, and whichever of its parameters goes round.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own oracle
    fn an_ellipsoid_dome_and_a_coaxial_cone_meet_on_the_circle_their_closed_form_says() {
        use crate::surface::surf_of_revolution::SurfOfRevolution;
        let k = Kernel::default();
        let (a, c, t) = (40.0_f64, 48.0_f64, 0.087_488_663_525_924);
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let quarter = crate::nurbs::crv_basic::Curve::new(
            vec![
                CPoint::new(a, 0.0, 0.0, 1.0),
                CPoint::new(a * w, 0.0, c * w, w),
                CPoint::new(0.0, 0.0, c, 1.0),
            ],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let cone = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 48.0),
            axis: Vec3::Z,
            radius: 10.0,
            tan_angle: -t,
        };
        let big = 10.0 + 48.0 * t;
        let qa = 1.0 / (c * c) + t * t / (a * a);
        let qb = big * t / (a * a);
        let qc = big * big / (a * a) - 1.0;
        let z = (qb + (qb * qb - qa * qc).sqrt()) / qa;
        let r = big - t * z;
        for swap_uv in [false, true] {
            let profile = Curve::from(BSplineCurve::from_nurb(quarter.clone(), 3, false));
            let turned =
                SurfOfRevolution::create_canonical(&k, profile, Vec3::ZERO, Vec3::Z, swap_uv)
                    .unwrap();
            let turned = Surface::from(turned);
            let made = match turned.kind() {
                SurfaceKind::SurfOfRevolution(rev) => rev.base().gw_nurb(),
                _ => None,
            };
            let bare = Surface::from(BSplineSurface::from_gw_nurb(made.unwrap()));
            for surface in [&turned, &bare] {
                let n = Net::of(&k, surface, 1e-6).unwrap().unwrap();
                // near points of the drafted wall's old edge, on two sides of the dome
                for near in [[10.0, 0.0, 46.475_8], [-7.071, -7.071, 46.475_8]] {
                    let near = point(Vec3::new(near[0], near[1], near[2]));
                    let circle = n.meeting_circle(&k, &cone, near).unwrap().unwrap();
                    let along = circle.axis.z;
                    let height = circle.h * Ivl::from(along) + Ivl::from(circle.origin.z);
                    assert!((circle.rho.mid() - r).abs() < 1e-9, "{:?} {r}", circle.rho);
                    assert!((height.mid() - z).abs() < 1e-9, "{height:?} {z}");
                }
            }
        }
    }

    /// The plane z = 0 over x in [9, 11] as a bilinear net, y (its u) from `y0` to `y1`.
    fn strip(y0: f64, y1: f64) -> Surface {
        let row = |y: f64| {
            vec![
                CPoint::new(9.0, y, 0.0, NOW),
                CPoint::new(11.0, y, 0.0, NOW),
            ]
        };
        let patch = Patch::new(
            vec![row(y0), row(y1)],
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&patch))
    }

    /// Two strips of the plane z = 0 share the row y = 0, x in [9, 11], and run on into each
    /// other across it. Continued, that row meets the cylinder r 12 about z at (12, 0, 0), 1
    /// from its end (11, 0, 0), and the cylinder r 10 at (10, 0, 0), 1 the other way. Both
    /// offset by 0.5 off that plane, to one side, they share the row over y = 0, which meets the
    /// cylinder r 12 `√(1 + 0.25)` from that end and lies 0.5 from every point of the old row. One offset alone shares no row with the other: nothing is proved.
    #[test]
    fn nets_joined_along_a_row_meet_a_quadric_where_the_row_does() {
        let k = Kernel::default();
        let (a, b) = (net(&k, &strip(-1.0, 0.0)), net(&k, &strip(0.0, 1.0)));
        let moved = |n: &Net| Net {
            offset: Some(0.5),
            ..n.clone()
        };
        let cylinder = |radius: f64| Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius,
            tan_angle: 0.0,
        };
        let (end, inside) = (Vec3::new(11.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
        let meets = |a: &Net, b: &Net, r: f64| {
            quadric_and_joined_nets_meet(a, b, &cylinder(r), end, 1e-6).unwrap()
        };
        for radius in [12.0, 10.0] {
            let reach = meets(&a, &b, radius).unwrap();
            assert!((reach - 1.0).abs() < 1e-9, "{radius}: {reach}");
        }
        let reach = meets(&moved(&a), &moved(&b), 12.0).unwrap();
        assert!((reach - sqrt(1.25)).abs() < 1e-9, "{reach}");
        assert_eq!(meets(&moved(&a), &b, 12.0), None);

        // the last row of `a` (`UMax`) is the first of `b` (`UMin`), offset alike or not
        assert_eq!(joined_rows(&k, &a, &b, inside, 1e-6).unwrap(), Some([1, 0]));
        let rows = joined_rows(&k, &moved(&a), &moved(&b), inside, 1e-6)
            .unwrap()
            .unwrap();
        assert_eq!(rows, [1, 0]);
        let apart = joined_row_distance(&moved(&a), &moved(&b), rows, inside)
            .unwrap()
            .unwrap();
        assert!((apart - 0.5).abs() < 1e-9, "{apart}");
        assert_eq!(joined_rows(&k, &moved(&a), &b, inside, 1e-6).unwrap(), None);
    }

    /// Two strips of the plane z = 0 lie over each other about the line y = 0, x in [9, 11],
    /// where the edge between them runs: neither ends there. Moved 0.5 off that plane they touch
    /// all along the line moved with them, 0.5 from the edge; continued past its end (11, 0, 0),
    /// that line meets the cylinder r 12 about z, and the plane x = 12 (as a plane and as a net),
    /// `sqrt(1 + 0.25)` from it.
    /// One moved alone, the two moved unlike, or turned to each other by more than the sine
    /// allowed: nothing is proved.
    #[test]
    fn tangent_nets_touch_along_an_edge_that_neither_ends_at() {
        let k = Kernel::default();
        let (a, b) = (net(&k, &strip(-1.0, 0.5)), net(&k, &strip(-0.25, 1.0)));
        let moved = |n: &Net, d: f64| Net {
            offset: Some(d),
            ..n.clone()
        };
        let (tolerance, sine) = (1e-6, 0.03);
        // the edge's points (10 + t, 0, 0), t in [-1, 1]
        let h = Ivl::new(-1.0, 1.0);
        let zero = Ivl::from(0.0);
        let piece = |t: Ivl| Moving {
            p: [Ivl::from(10.0) + t, zero, zero],
            p_rate: point(Vec3::X),
            t: point(Vec3::X),
            t_rate: [zero; 3],
        };
        let touch = |a: &Net, b: &Net| {
            let guess = Cell::new([None; 2]);
            section_nets_touch(a, b, &piece(h), &piece(zero), h, &guess, sine, tolerance).unwrap()
        };
        assert_eq!(
            joined_rows(&k, &a, &b, Vec3::new(10.0, 0.0, 0.0), 1e-6).unwrap(),
            None
        );
        let (upper, lower) = touch(&moved(&a, 0.5), &moved(&b, 0.5)).unwrap();
        assert!(
            lower <= 0.5 && 0.5 <= upper && upper - lower < 1e-9,
            "{lower} {upper}"
        );
        assert_eq!(touch(&moved(&a, 0.5), &b), None);
        assert_eq!(touch(&moved(&a, 0.5), &moved(&b, 0.4)), None);
        // b turned about the edge: one line in common still, but no tangent plane
        let turned = |angle: f64| {
            let row = |y: f64| {
                [9.0, 11.0]
                    .map(|x| CPoint::new(x, y, y * angle, NOW))
                    .to_vec()
            };
            let ends = || vec![0.0, 0.0, 1.0, 1.0];
            let patch = Patch::new(vec![row(-0.25), row(1.0)], 1, 1, ends(), ends()).unwrap();
            net(&k, &Surface::from(BSplineSurface::from_gw_nurb(&patch)))
        };
        assert!(touch(&a, &turned(0.02)).is_some());
        assert_eq!(touch(&a, &turned(0.04)), None);

        let end = Vec3::new(11.0, 0.0, 0.0);
        let cylinder = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 12.0,
            tan_angle: 0.0,
        };
        let plane = Implicit::Plane {
            origin: Vec3::new(12.0, 0.0, 0.0),
            normal: Vec3::X,
        };
        // the same plane as a net of its own, a wall past the edge's end
        let wall = net(&k, &plane_net_at_x(12.0));
        for q in [
            Third::Implicit(&cylinder),
            Third::Implicit(&plane),
            Third::Net(&wall),
        ] {
            let meets = |a: &Net, b: &Net| {
                touching_nets_meet(a, b, q, end, Vec3::X, sine, tolerance).unwrap()
            };
            let reach = meets(&moved(&a, 0.5), &moved(&b, 0.5)).unwrap();
            assert!((reach - sqrt(1.25)).abs() < 1e-9, "{reach}");
            assert_eq!(meets(&moved(&a, 0.5), &b), None);
            assert_eq!(meets(&a, &turned(0.04)), None);
        }
    }

    /// Half a turn of a trapezoid swept about Z: a slanted side's wall keeps its sweep's
    /// definition. Moved, it has no net of its own here; kept, its net stands, since the
    /// executive's extension of it keeps no definition.
    #[test]
    fn a_kept_sweep_wall_is_bounded_on_the_net_its_extension_is_made_of() {
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::sweep::screw::screw_sweep_walls;

        let mut k = Kernel::default();
        let corners = [
            Vec3::new(9.2, 0.0, -2.1),
            Vec3::new(9.2, 0.0, -1.1),
            Vec3::new(7.1, 0.0, -0.6),
            Vec3::new(7.1, 0.0, -2.6),
        ];
        let profile: [Curve; 4] = core::array::from_fn(|i| {
            Curve::from(Line::from_points(
                corners[i],
                corners[(i + 1) % corners.len()],
                3,
            ))
        });
        let swept =
            screw_sweep_walls(&mut k, &profile, Vec3::ZERO, Vec3::Z, 3.4, 0.5, 1e-4).unwrap();
        let wall = swept
            .walls
            .iter()
            .filter_map(|&(id, _)| swept.brep.face(id).unwrap().surface.as_ref())
            .find(|surface| surface.procedural_sweep().is_some())
            .unwrap();

        assert!(Net::of(&k, wall, 1e-4).unwrap().is_none());
        assert!(Net::of_kept_sweep(&k, wall, 1e-4).unwrap().is_some());
        let extended = super::super::extended_by_margin(&k, wall, 0.1, &[]).unwrap();
        assert!(extended.procedural_sweep().is_none());
        assert!(Net::of(&k, &extended, 1e-4).unwrap().is_some());
        // no sweep, nothing to add to `Net::of`
        let plain = strip(0.0, 1.0);
        assert!(Net::of_kept_sweep(&k, &plain, 1e-4).unwrap().is_none());
    }

    #[test]
    fn cancelling_joined_rows_stops_the_boundary_certificate() {
        use crate::kernel::CancelToken;

        let mut k = Kernel::default();
        let (a, b) = (net(&k, &strip(-1.0, 0.0)), net(&k, &strip(0.0, 1.0)));
        k.set_cancel_token(CancelToken::after_polls(1));
        let error = joined_rows(&k, &a, &b, Vec3::new(10.0, 0.0, 0.0), 1e-6).unwrap_err();
        assert!(error.is_cancelled(), "{error}");
    }

    fn net(k: &Kernel, s: &Surface) -> Net {
        Net::of(k, s, 0.0).unwrap().unwrap()
    }

    fn holds(x: Ivl, want: f64) -> bool {
        x.lo <= want && want <= x.hi && x.hi - x.lo <= 1e-12
    }

    /// Past the top (v = 1) the quarter cylinder runs on along its rulings, on the cylinder:
    /// `G + (v − 1) G_v` with `G_v` the ruling, so v = 1.25 is z = 3.75 at
    /// radius 2. Past the arc's end (u = 1, at (0, 2)) it is the tangent line along −x there,
    /// y = 2, and past both its corner is their plane y = 2, above z = 3. Each point is
    /// enclosed tightly about its closed form.
    #[test]
    fn past_its_sides_a_net_runs_on_its_tangent_lines_and_past_a_corner_their_plane() {
        let k = Kernel::default();
        let n = net(&k, &quarter_cylinder());
        let up = n.jet(Ivl::from(0.5), Ivl::from(1.25)).unwrap().unwrap();
        let [x, y, z] = up.p;
        assert!(holds(z, 3.75), "{z:?}");
        let radius = (x * x + y * y).sqrt();
        assert!(
            holds(radius, 2.0) || (radius.lo - 2.0).abs() < 1e-12,
            "{radius:?}"
        );
        let along = n.jet(Ivl::from(1.5), Ivl::from(0.5)).unwrap().unwrap();
        let [x, y, z] = along.p;
        assert!(holds(y, 2.0) && holds(z, 1.5) && x.hi < 0.0, "{along:?}");
        let corner = n.jet(Ivl::from(1.5), Ivl::from(1.5)).unwrap().unwrap();
        let [x, y, z] = corner.p;
        assert!(holds(y, 2.0) && z.lo > 3.0 && x.hi < 0.0, "{corner:?}");
        // the jets agree across the side (C1): the extension's partials at v = 1 are the
        // net's there
        let on = n.jet(Ivl::from(0.5), Ivl::from(1.0)).unwrap().unwrap();
        let past = n
            .jet(Ivl::from(0.5), Ivl::new(1.0, 1.0 + 1e-9))
            .unwrap()
            .unwrap();
        for (a, b) in on.sv.iter().zip(&past.sv) {
            assert!((a.mid() - b.mid()).abs() < 1e-6, "{on:?} {past:?}");
        }
    }

    /// The distance of `x`, the built extension's point at `(u, v)`, from the model's
    /// extension of `form` (module docs): on the v knots the model's point at `(u, v)` (past
    /// a u side the parameters are the construction's own); past a v side, from the line
    /// `E + λ E_v` the model runs from that side at `u` (the built extension runs the same
    /// line at another pace).
    fn model_distance(n: &Net, form: Form, x: Vec3, (u, v): (f64, f64)) -> f64 {
        let at = |u: f64, v: f64| {
            let j = n
                .jet_as(Ivl::from(u), Ivl::from(v), form, None)
                .unwrap()
                .unwrap();
            (middle(j.p), middle(j.sv))
        };
        let [_, (v0, v1)] = n.range;
        if (v0..=v1).contains(&v) {
            return (at(u, v).0 - x).length();
        }
        let (e, ev) = at(u, if v < v0 { v0 } else { v1 });
        let r = x - e;
        (r - ev * (r.dot(ev) / ev.dot(ev))).length()
    }

    /// The points of `source` extended `Ruled` by `distance` on every side
    /// (`extended_sides_keeping_parameters`, as the offset executive asks) past its unit
    /// box, on a 9 × 9 grid over the result's box, each with its distance from the model's
    /// extension of `form`.
    fn built_against_model(source: &Surface, distance: f64, form: Form) -> Vec<((f64, f64), f64)> {
        use crate::surface::extend::Continuity;
        let k = Kernel::default();
        let n = net(&k, source);
        let built = source
            .extended_sides_keeping_parameters(&k, &BoxSide::ALL, Continuity::Ruled, distance)
            .unwrap()
            .surface;
        let dom = built.natural_uv_domain_with_nurb(&k).unwrap();
        let (lo, hi) = (dom.min(), dom.max());
        let mut out = Vec::new();
        for i in 0..=8 {
            for j in 0..=8 {
                let u = lo.x + (hi.x - lo.x) * f64::from(i) / 8.0;
                let v = lo.y + (hi.y - lo.y) * f64::from(j) / 8.0;
                if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                    continue;
                }
                let x = built
                    .evaluate_point(&k, crate::geom::vector2d::Point2::new(u, v))
                    .unwrap();
                let x = Vec3::new(x.x, x.y, x.z);
                out.push(((u, v), model_distance(&n, form, x, (u, v))));
            }
        }
        out
    }

    /// The model of the extension past the sides and the corner (module docs) is the surface
    /// the executive builds: the quarter cylinder extended by 1.5, whose rows end in one
    /// weight ratio, and the uneven bump extended by 1, whose rows do not (the homogeneous
    /// lines past its u sides, their corners with the v sides carrying the lines'
    /// parameters), and by 200, past the lines' reach (the product form past its u sides,
    /// `κ = 0`): every point past the sides and the corners lies on the model within
    /// rounding.
    #[test]
    fn the_extension_model_is_the_ruled_extension_the_executive_builds() {
        let cases = [
            (quarter_cylinder(), 1.5, Form::Lines),
            (uneven_bump(), 1.0, Form::Lines),
            (uneven_bump(), 200.0, Form::Product),
        ];
        for (source, distance, form) in cases {
            let found = built_against_model(&source, distance, form);
            for ((u, v), d) in &found {
                assert!(*d < 1e-9, "({u}, {v}): {d}");
            }
            // past the two ends in u, the two in v, and the four corners
            assert!(found.len() >= 32, "{}", found.len());
        }
        // the two forms' corners differ there: the lines' model misses the product form's
        let lines = built_against_model(&uneven_bump(), 200.0, Form::Lines);
        let most = lines.iter().map(|(_, d)| *d).fold(0.0, f64::max);
        assert!(most > 1e-6, "{most}");
    }

    /// A line through the axis at z 1.5 along (1, 1, 0) / √2 meets the cylinder 2 along it;
    /// the line x = −1, z = 1.5 along +y from y = 0 meets the extension past the arc's end,
    /// the plane y = 2, 2 along it.
    #[test]
    fn a_line_meets_a_net_and_its_extension_where_the_closed_forms_say() {
        let k = Kernel::default();
        let n = net(&k, &quarter_cylinder());
        let h = core::f64::consts::FRAC_1_SQRT_2;
        let guess = Cell::new(None);
        let (x0, u) = (Vec3::new(0.0, 0.0, 1.5), Vec3::new(h, h, 0.0));
        let tau = line_meets(&n, (point(x0), point(u)), (x0, u), &guess)
            .unwrap()
            .unwrap();
        assert!(
            tau.lo <= 2.0 && 2.0 <= tau.hi && tau.hi - tau.lo < 1e-9,
            "{tau:?}"
        );
        let guess = Cell::new(None);
        let (x0, u) = (Vec3::new(-1.0, 0.0, 1.5), Vec3::new(0.0, 1.0, 0.0));
        let tau = line_meets(&n, (point(x0), point(u)), (x0, u), &guess)
            .unwrap()
            .unwrap();
        assert!(
            tau.lo <= 2.0 && 2.0 <= tau.hi && tau.hi - tau.lo < 1e-9,
            "{tau:?}"
        );
    }

    /// A bump 10 × 10 over the square, biquadratic, whose rows end in different weight
    /// ratios across every side (as a variable round's): middle weights 0.8, 0.9, 0.7 along
    /// u, so the ratios across u = 0 are 0.8, 0.9, 0.7 and across v = 0 are 1, 1.125, 1.
    fn uneven_bump() -> Surface {
        let w = [[1.0, 1.0, 1.0], [0.8, 0.9, 0.7], [1.0, 1.0, 1.0]];
        let z = [[0.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 0.0]];
        let net = (0..3_u8)
            .map(|i| {
                (0..3_u8)
                    .map(|j| {
                        let (x, y) = (5.0 * f64::from(i), 5.0 * f64::from(j));
                        let (a, b) = (usize::from(i), usize::from(j));
                        let (z, w) = (z[a][b], w[a][b]);
                        CPoint::new(x * w, y * w, z * w, w)
                    })
                    .collect()
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let patch = Patch::new(net, 2, 2, knots.clone(), knots).unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&patch))
    }

    /// A quadratic strip given the knots 0, 0, 0, 1 − 1e-13, 1, 1, 1 in u: a span narrower
    /// than the knots' scaled zero, which the stored surface takes as a repeat, so its u knots
    /// are 0, 0, 0, a, a, a, a (`a = 1 − 1e-13`), the end knot four times for degree 2. Its
    /// rows run at z = 0 but the last, at z = 1.
    fn strip_with_a_sliver_of_a_span() -> Surface {
        let row = |x: f64, z: f64| vec![CPoint::new(x, 0.0, z, NOW), CPoint::new(x, 10.0, z, NOW)];
        let patch = Patch::new(
            vec![row(0.0, 0.0), row(5.0, 0.0), row(10.0, 0.0), row(10.0, 1.0)],
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0 - 1e-13, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&patch))
    }

    /// A net is its surface at its sides: the strip ends on its last row (z = 1 at the end
    /// of its domain), while the rows before it, which a net clamped `p + 1` times would end
    /// on, are at z = 0. Where the net is taken at all, what it encloses at the side holds
    /// the surface's point there.
    #[test]
    fn a_net_is_taken_only_where_it_ends_on_its_surfaces_side() {
        let k = Kernel::default();
        let s = strip_with_a_sliver_of_a_span();
        let side = s.natural_uv_domain_with_nurb(&k).unwrap().max().x;
        let Some(n) = Net::of(&k, &s, 0.0).unwrap() else {
            return;
        };
        for v in [0.0, 0.5, 1.0] {
            let want = s
                .evaluate_point(&k, crate::geom::vector2d::Point2::new(side, v))
                .unwrap();
            assert!((want.z - 1.0).abs() < 1e-9, "{want:?}");
            let Some(jet) = n.jet(Ivl::from(side), Ivl::from(v)).unwrap() else {
                continue;
            };
            let [x, y, z] = jet.p;
            let holds = |i: Ivl, w: f64| i.lo <= w && w <= i.hi;
            assert!(
                holds(x, want.x) && holds(y, want.y) && holds(z, want.z),
                "at v {v}: {:?} against {want:?}",
                jet.p
            );
        }
    }

    /// The net point nearest a point among the stations (the knots and span middles) is looked
    /// for on every piece of an edge ([`Net::foot`]'s fallback), where a thread's flank has
    /// thousands of stations: they are enclosed once, on the first look, and held, so a
    /// reach over a many-turn thread does not enclose the whole grid again on each piece of
    /// each edge (#15715: a one-face Offset Faces of a thread's root ran for hours).
    #[test]
    fn the_stations_nearest_a_point_are_enclosed_once_and_held() {
        let k = Kernel::default();
        let n = net(&k, &quarter_cylinder());
        assert!(n.stations.get().is_none());
        // the middle of the arc at the top, then its start at the bottom
        let top = core::f64::consts::SQRT_2;
        let first = n
            .nearest_on_knots(Vec3::new(top, top, 3.0))
            .unwrap()
            .unwrap();
        assert!(
            (first.0 - 0.5).abs() < 1e-9 && (first.1 - 1.0).abs() < 1e-9,
            "{first:?}"
        );
        let held = n.stations.get().map(|s| (s.len(), s.as_ptr()));
        assert_eq!(
            held.map(|h| h.0),
            Some(9),
            "3 stations along the arc, 3 up the axis"
        );
        let second = n
            .nearest_on_knots(Vec3::new(2.0, 0.0, 0.0))
            .unwrap()
            .unwrap();
        assert!(second.0.abs() < 1e-9 && second.1.abs() < 1e-9, "{second:?}");
        assert_eq!(n.stations.get().map(|s| (s.len(), s.as_ptr())), held);
    }

    /// A line along the normal through the bump's corner (u, v) = (1, 0), from 0.5 below it,
    /// meets it at the corner, 0.5 along: Krawczyk's box about the corner runs past both sides
    /// there, whose rows end in different weight ratios, and is enclosed all the same.
    #[test]
    fn a_line_through_the_corner_of_a_net_with_uneven_end_weights_meets_it() {
        let k = Kernel::default();
        let n = net(&k, &uneven_bump());
        let (x, su, sv) = n.at(1.0, 0.0).unwrap().unwrap();
        let normal = su.cross(sv).unitize().unwrap();
        let x0 = x - normal * 0.5;
        let guess = Cell::new(None);
        let tau = line_meets(&n, (point(x0), point(normal)), (x0, normal), &guess)
            .unwrap()
            .unwrap();
        assert!(
            tau.lo <= 0.5 + 1e-12 && 0.5 - 1e-12 <= tau.hi && tau.hi - tau.lo < 1e-9,
            "{tau:?}"
        );
    }

    /// The plane z = 2 (as a plane and as a net), the quarter cylinder and the plane x = 1 as
    /// a net meet at (1, √3, 2); and the plane x = 1 with the cylinder and the sphere about (0, 0, 1.5) of
    /// radius √5 at (1, √3, 2.5). Each bound holds the distance from `p` within rounding.
    #[test]
    fn a_plane_meets_two_nets_and_a_net_and_a_quadric_where_the_closed_forms_say() {
        let k = Kernel::default();
        let (a, b) = (net(&k, &quarter_cylinder()), net(&k, &plane_net_at_x(1.0)));
        let p = Vec3::new(1.0, 1.5, 2.0);
        let want = 3.0_f64.sqrt() - 1.5;
        let found = plane_and_nets_meet(
            &a,
            &b,
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::Z,
            p,
            CornerStart::Vertex,
        )
        .unwrap()
        .unwrap();
        assert!(found >= want && found <= want + 1e-9, "{found} vs {want}");
        // the plane z = 2 as a net too; three nets, two of them one plane, meet in no one point
        let row = |x: f64| [-5.0, 5.0].map(|y| CPoint::new(x, y, 2.0, NOW)).to_vec();
        let ends = || vec![0.0, 0.0, 1.0, 1.0];
        let level = Patch::new(vec![row(-5.0), row(5.0)], 1, 1, ends(), ends()).unwrap();
        let level = net(&k, &Surface::from(BSplineSurface::from_gw_nurb(&level)));
        let found = three_nets_meet(&a, &b, &level, p, CornerStart::Vertex)
            .unwrap()
            .unwrap();
        assert!(found >= want && found <= want + 1e-9, "{found} vs {want}");
        assert_eq!(
            three_nets_meet(&a, &b, &b, p, CornerStart::Vertex).unwrap(),
            None
        );
        let sphere = Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, 1.5),
            radius: 5.0_f64.sqrt(),
        };
        let p = Vec3::new(1.0, 1.5, 2.5);
        let found = plane_quadric_and_net_meet(&a, &sphere, Vec3::new(1.0, 0.0, 0.0), Vec3::X, p)
            .unwrap()
            .unwrap();
        assert!(found >= want && found <= want + 1e-9, "{found} vs {want}");
    }
    /// The shared cone evaluator preserves the previous projected expression's value
    /// and gradient enclosures exactly for cardinal unit axes, even at large heights.
    /// The expanded v.v-z² form loses that sharpness by subtracting large squares.
    #[test]
    fn a_cardinal_cones_enclosures_match_the_previous_projected_form() {
        use super::super::{quadric, Di, Dv};
        for axis in [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::Z] {
            for height in [0.0, 1000.0, -1e6, 1e6, 1e8] {
                for slope in [0.0, 0.02, -0.05] {
                    let q = Implicit::Cone {
                        origin: Vec3::ZERO,
                        axis,
                        radius: 2.0,
                        tan_angle: slope,
                    };
                    let centre = axis * height + Vec3::new(1.0, 1.5, 0.5);
                    let x = [centre.x, centre.y, centre.z].map(|c| Ivl::new(c - 1e-4, c + 1e-4));
                    let [xx, yy, zz] = x.map(|v| Di {
                        v,
                        d: Ivl::from(0.0),
                    });
                    let v = Dv {
                        x: xx,
                        y: yy,
                        z: zz,
                    }
                    .sub(Dv::constant(Vec3::ZERO));
                    let a = Dv::constant(axis);
                    let z = v.dot(a);
                    let t = Di::constant(slope);
                    let r = Di::constant(2.0) + t * z;
                    let pv = v.sub(a.scale(z));
                    let old_f = (pv.dot(pv) - r * r).v;
                    let old_g = pv
                        .scale(Di::constant(2.0))
                        .sub(a.scale(Di::constant(2.0) * r * t));
                    let (f, g) = quadric::value_and_gradient(&q, x).unwrap();
                    let bits = |v: Ivl| (v.lo.to_bits(), v.hi.to_bits());
                    assert_eq!(bits(f), bits(old_f));
                    assert_eq!(g.map(bits), [old_g.x.v, old_g.y.v, old_g.z.v].map(bits));
                }
            }
        }
    }

    /// A plane/net x = 1, a cylinder r = 2 and the plane z = H meet at
    /// (1, √3, H), distance √3-1.5 from (1, 1.5, H), independently of H.
    /// This exercises the existing plane/quadric/net corner certificate itself.
    #[test]
    fn a_plane_quadric_net_corner_still_certifies_at_large_axial_heights() {
        let k = Kernel::default();
        let q = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 2.0,
            tan_angle: 0.0,
        };
        let want = 3.0_f64.sqrt() - 1.5;
        for height in [0.0, -1e6, 1e6, 1000.0] {
            let n = net(&k, &plane_net_at_height(1.0, height));
            let p = Vec3::new(1.0, 1.5, height);
            let found = plane_quadric_and_net_meet(&n, &q, Vec3::new(0.0, 0.0, height), Vec3::Z, p)
                .unwrap()
                .unwrap_or_else(|| panic!("H={height}: the corner was not certified"));
            assert!(
                found >= want && found <= want + 1e-8,
                "H={height}: {found} vs {want}"
            );
        }
    }

    /// #22808: on a curved net (quarter cylinder r = 2) moved vertically by +2 past its top
    /// side, a non-axis-aligned arc piece around θ = π/4 has exact meeting τ(s) = 0 across
    /// the whole piece. Linear-predictor Krawczyk (`line_meets_piece`) shrinks the residual
    /// quadratically (`O(h²)`) instead of suffering first-order box wrapping (`O(h)`).
    #[test]
    fn line_meets_piece_eliminates_first_order_wrapping_on_curved_net() {
        use crate::math::det;
        let k = Kernel::default();
        let n = net(&k, &quarter_cylinder());
        let r = 2.0_f64;
        let z = 5.0_f64;
        let theta_m = core::f64::consts::FRAC_PI_4;
        let half = 0.05_f64;
        let dt = Ivl::checked(-half, half);
        let t0 = theta_m - half;
        let t1 = theta_m + half;
        let cos_over = Ivl::new(det::cos(t1), det::cos(t0));
        let sin_over = Ivl::new(det::sin(t0), det::sin(t1));
        let (cm, sm) = (det::cos(theta_m), det::sin(theta_m));
        let x0_mid = [Ivl::from(r * cm), Ivl::from(r * sm), Ivl::from(z)];
        let u_mid = [Ivl::from(-cm), Ivl::from(-sm), Ivl::from(0.0)];
        let dx0_over = [
            Ivl::from(-r) * sin_over,
            Ivl::from(r) * cos_over,
            Ivl::from(0.0),
        ];
        let du_over = [sin_over, Ivl::from(-1.0) * cos_over, Ivl::from(0.0)];
        let x0_over = [
            x0_mid[0] + dx0_over[0] * dt,
            x0_mid[1] + dx0_over[1] * dt,
            Ivl::from(z),
        ];
        let u_over = [
            u_mid[0] + du_over[0] * dt,
            u_mid[1] + du_over[1] * dt,
            Ivl::from(0.0),
        ];
        let mid_x0 = Vec3::new(r * cm, r * sm, z);
        let mid_u = Vec3::new(-cm, -sm, 0.0);
        let mid_dx0 = Vec3::new(-r * sm, r * cm, 0.0);
        let mid_du = Vec3::new(sm, -cm, 0.0);
        let piece = LinePiece {
            x0_mid,
            u_mid,
            x0_over,
            dx0_over,
            u_over,
            du_over,
            mid_x0,
            mid_u,
            mid_dx0,
            mid_du,
            dt,
        };
        let guess = Cell::new(None);
        let (tau_piece, tau_mid) = line_meets_piece(&n, &piece, &guess)
            .unwrap()
            .expect("linear-predictor Krawczyk certifies the piece");
        assert!(
            tau_piece.lo <= 0.0 && tau_piece.hi >= 0.0,
            "tau_piece must enclose 0: {tau_piece:?}"
        );
        let tau_mid = tau_mid.expect("midpoint root certified");
        assert!(
            tau_mid.lo <= 0.0 && tau_mid.hi >= 0.0 && tau_mid.mag() < 1e-11,
            "tau_mid must tightly enclose 0: {tau_mid:?}"
        );
        // Compare against plain box wrapping (without linear predictor): at `half = 0.05`,
        // plain box wrapping either fails to certify altogether or produces a >=5x wider
        // enclosure (O(h) wrapping vs O(h^2) linear-predictor residual).
        let guess_plain = Cell::new(None);
        if let Some(tau_plain) =
            line_meets(&n, (x0_over, u_over), (mid_x0, mid_u), &guess_plain).unwrap()
        {
            assert!(
                tau_piece.mag() * 5.0 < tau_plain.mag(),
                "expected >=5x tighter tau bound: piece={tau_piece:?} vs plain={tau_plain:?}"
            );
        }
    }

    /// `Net::bits` produces identical bits for equal nets and differs when geometry or
    /// tolerance changes.
    #[test]
    fn net_bits_tracks_geometry_and_tolerance() {
        let k = Kernel::default();
        let surf = quarter_cylinder();
        let a = Net::of(&k, &surf, 1e-6).unwrap().unwrap();
        let b = Net::of(&k, &surf, 1e-6).unwrap().unwrap();
        let c = Net::of(&k, &surf, 2e-6).unwrap().unwrap();
        let d = Net::of(&k, &plane_net_at_height(1.0, 0.0), 1e-6)
            .unwrap()
            .unwrap();
        assert_eq!(a.bits(), b.bits());
        assert_ne!(a.bits(), c.bits());
        assert_ne!(a.bits(), d.bits());
    }

    /// `section_quadric_boundary_meets` certifies a tangent edge point on the certified
    /// boundary (`VMin`, `z = 20`) and refuses edge points away from that boundary (both in
    /// the interior of the net and past the end where `net.foot` clamps to `VMin`).
    #[test]
    fn section_quadric_boundary_meets_certifies_tangent_edge_and_refuses_distant_points() {
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let arc = [(1.0, 0.0, 1.0), (1.0, 1.0, w), (0.0, 1.0, 1.0)];
        let gen = [(25.0, 20.0), (25.0, 31.0), (15.0, 45.0), (15.0, 60.0)];
        let ctrl: Vec<Vec<CPoint>> = arc
            .iter()
            .map(|&(cx, cy, wt)| {
                gen.iter()
                    .map(|&(r, z)| CPoint::new(cx * r * wt, cy * r * wt, z * wt, wt))
                    .collect()
            })
            .collect();
        let patch = Patch::new(
            ctrl,
            2,
            3,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let base = Surface::from(BSplineSurface::from_gw_nurb(&patch));
        let off = Surface::from(OffsetSurface::new(&k, 3.0, base, true, 0).unwrap());
        let n = Net::of(&k, &off, 1e-5).unwrap().unwrap();
        let q = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 28.0,
            tan_angle: 0.0,
        };
        let moving_at = |p: Vec3, t: Vec3| Moving {
            p: [Ivl::from(p.x), Ivl::from(p.y), Ivl::from(p.z)],
            p_rate: [Ivl::from(t.x), Ivl::from(t.y), Ivl::from(t.z)],
            t: [Ivl::from(t.x), Ivl::from(t.y), Ivl::from(t.z)],
            t_rate: [Ivl::from(0.0); 3],
        };
        let h = Ivl::new(-1e-4, 1e-4);

        // On the tangent VMin circle (r = 25, z = 20, angle pi/4): certifies distance ~3.0.
        let s = core::f64::consts::FRAC_1_SQRT_2;
        let on_vmin = moving_at(Vec3::new(25.0 * s, 25.0 * s, 20.0), Vec3::new(-s, s, 0.0));
        let guess = Cell::new(None);
        let sides = Cell::new(None);
        let (upper, lower) =
            section_quadric_boundary_meets(&n, &q, &on_vmin, &on_vmin, h, &guess, &sides)
                .unwrap()
                .expect("tangent point on VMin must certify");
        assert!(
            (upper - 3.0).abs() < 1e-2 && (lower - 3.0).abs() < 1e-2,
            "{upper} {lower}"
        );

        // Interior point near the middle of the wall (z = 40): foot is away from VMin -> None.
        let interior = moving_at(Vec3::new(20.0 * s, 20.0 * s, 40.0), Vec3::new(-s, s, 0.0));
        assert!(
            section_quadric_boundary_meets(
                &n,
                &q,
                &interior,
                &interior,
                h,
                &Cell::new(None),
                &sides,
            )
            .unwrap()
            .is_none(),
            "interior point must not snap to VMin"
        );

        // Point past the VMin end (z = 5): foot clamps to VMin, but root is 15 mm from mp -> None.
        let past_end = moving_at(Vec3::new(25.0 * s, 25.0 * s, 5.0), Vec3::new(-s, s, 0.0));
        assert!(
            section_quadric_boundary_meets(
                &n,
                &q,
                &past_end,
                &past_end,
                h,
                &Cell::new(None),
                &sides,
            )
            .unwrap()
            .is_none(),
            "point past VMin must not snap to VMin"
        );
    }
}
