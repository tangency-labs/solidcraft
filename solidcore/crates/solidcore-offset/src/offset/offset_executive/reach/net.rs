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
//! one. Which is built depends on the distance asked, which the reach does not know, but on
//! the v knots both are one surface, the lines `G + σ G_u`, only on other parameters: so past
//! a u side a box's coordinate here is the pace `σ` itself, not the parameter `s` of either
//! form, and no `κ` enters. (On `s`, with `κ` taken over its hull with 0, a box past a side was
//! as wide as the two forms are apart, `s² κ`, however small it was halved, and a long
//! extension was never proved.) Past a v side the lines start from what the u sides left,
//! `E + Δv E_v` at that side (`E` the net on its knots, `G + σ G_u` past a u side): either
//! form runs each line from its point of the side along that point's tangent, only at another
//! pace along it, so the lines are one surface on other parameters (as far as the form built
//! reaches; with no form that reaches, the extension is refused and left short, and the
//! meeting found is not reached: the operation fails, it builds nothing wrong). The meeting
//! is a point, not a parameter, so these parameters serve. At a corner past a u and a
//! v side the tangent `E_v` is taken at a constant `s`, and there alone the forms differ:
//! `E_v = G_v + σ G_uv + σ_v G_u` with `σ_v = −σ |σ| κ_v` on the lines and 0 on the product
//! form, so `κ_v` is taken over its hull with 0 and both are enclosed. A closed direction is
//! not extended: the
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
use crate::blend::fillet_section::interval::{round_up, Ivl};
use crate::blend::fillet_section::station::{nurbs_partials, span, Nurbs};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::krawczyk::{
    inverse_of_columns2, inverse_of_columns3, inverse_of_columns4, krawczyk_steady, newton,
    Linearised, NEWTON_STEPS,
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

/// How many steps [`Net::meetings_in_section`] slides a plane in.
const SLIDES: u32 = 32;

/// How many cells of each knot span [`Net::meetings_in_section`] looks for a meeting in.
const SECTION_CELLS: u32 = 16;

/// Two meetings of one section are told apart where they are this many tolerances apart.
pub(super) const APART: f64 = 256.0;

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
    /// Whether this is the net of a round that stays ([`Net::of_kept_round`]).
    kept_round: bool,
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

/// Which extension past a corner a jet encloses ([`Net::jet`]; past a u side alone the forms are
/// one surface, module docs): either one the executive may build, or the homogeneous lines
/// alone (for Newton's steps and the tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Either,
    Lines,
    /// The product form alone (`κ_v = 0`), for the tests.
    #[cfg(test)]
    Product,
}

/// Krawczyk's test widening only the components whose `K` left the box ([`krawczyk_steady`]):
/// the one policy for every net, chosen before the solve, never a retry after another test
/// fails (#35649 review). A net's partials across a knot line where its speed jumps are
/// enclosed as their hull, which does not shrink with the box, so widening every component
/// there chases its own tail. Its first box and test are the plain test's, and a box it
/// accepts holds the root as the plain test's does.
///
/// # Errors
///
/// Those of `value` and `jacobian` (a cancel).
fn krawczyk<const N: usize>(
    mid: [f64; N],
    c: [[f64; N]; N],
    value: &dyn Fn([Ivl; N]) -> Result<Option<[Ivl; N]>>,
    jacobian: &dyn Fn([Ivl; N]) -> Result<Option<[[Ivl; N]; N]>>,
) -> Result<Option<[Ivl; N]>> {
    krawczyk_steady(mid, c, value, jacobian)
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
            kept_round: false,
            nurb,
            stations: std::sync::OnceLock::new(),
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

    /// `κ_v` of the lines past the u side `side` (`BoxSide::ALL` order) over `v`
    /// ([`Lines`]), which turns a corner's lines across the side (module docs): with `(C, W)`
    /// the lines' curve and `c` its scale, `κ_v = c (C' W − C W') / W²`, the lines' own for
    /// [`Form::Lines`], and hulled with 0 for [`Form::Either`], as 0 is the product form's;
    /// `None` where it is not enclosed.
    fn corner_rate(&self, side: usize, v: Ivl, form: Form) -> Result<Option<Ivl>> {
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
        let rate = lines.scale * (cv * w - c * wv) / (w * w);
        let rate = match form {
            Form::Lines => rate,
            Form::Either => rate.hull(Ivl::from(0.0)),
            #[cfg(test)]
            Form::Product => Ivl::from(0.0),
        };
        Ok((rate.lo.is_finite() && rate.hi.is_finite()).then_some(rate))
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
    /// [`Net::corner_rate`]).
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
    /// u side, `E = G + σ G_u` with `σ = Δu`; past a v side, `E + Δv E_v` at that side, whose
    /// `E_v` past a u side too holds `σ_v = −σ |σ| κ_v` ([`Net::corner_rate`], module docs),
    /// each with its partials, from the net's partials at the sides (`Δ` zero along a side
    /// the part is on).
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
        let zero = Ivl::from(0.0);
        // `σ`, and past a corner `σ_v` and its rate along `σ`: 0 on the u knots
        let sigma = du.map_or(zero, |(d, _)| d);
        let (sigma_v, sigma_uv) = match (du, dv) {
            (Some((d, side)), Some(_)) => {
                let (v0, v1) = at(pv);
                let Some(rate) = self.corner_rate(side, Ivl::new(v0, v1), form)? else {
                    return Ok(None);
                };
                // `|σ|`: past the low side σ ≤ 0
                let far = if side == 0 { zero - d } else { d };
                (zero - d * far * rate, zero - Ivl::from(2.0) * far * rate)
            }
            _ => (zero, zero),
        };
        let ev = dv.map_or(zero, |(d, _)| d);
        // the extension past the u side (or the net, on its knots) and its partials at v
        let e = add(x, scale(xu, sigma));
        let ev_ = add(add(xv, scale(xuv, sigma)), scale(xu, sigma_v));
        let euv = add(xuv, scale(xu, sigma_uv));
        let jet = Jet {
            p: add(e, scale(ev_, ev)),
            su: add(xu, scale(euv, ev)),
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
    /// net's own. Past a u side, `E = G + σ G_u` from the net's partials `G` at the side, `σ` the
    /// box's own coordinate: `E_σ = G_u`, `E_v = G_v + σ G_uv`, `E_σσ = 0`, `E_σv = G_uv` and
    /// `E_vv = G_vv + σ G_uvv`. At a corner `E_v` is the tangent at a constant parameter of the
    /// built form instead, `G_v + σ G_uv + σ_v G_u` with `σ_v = −σ |σ| κ_v`
    /// ([`Net::corner_rate`]), so with `ε` the sign of `σ` (`|σ| = ε σ`) its partials along `σ`
    /// are `E_σv = G_uv − 2 |σ| κ_v G_u` and `E_σσv = −2 ε κ_v G_u`. Past
    /// a v side, `F = E + t E_v` at that side (`t = Δv`): `F_u = E_u + t E_uv`, `F_t = E_v`,
    /// `F_uu = E_uu + t E_uuv`, `F_ut = E_uv`, `F_tt = 0`, with `E_uuv` the net's own on the
    /// u knots.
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
        let zero = Ivl::from(0.0);
        // `E` and its partials, with `E_uuv` for a part past a v side
        let (e, eu, ev, euu, euv, evv, euuv) = match du {
            None => (x, xu, xv, xuu, xuv, xvv, xuuv),
            Some((s, side)) => {
                // `κ_v`, past a corner alone (`E_vv` is asked only on the v knots)
                let rate = if dv.is_some() {
                    let (v0, v1) = at(pv);
                    match self.corner_rate(side, Ivl::new(v0, v1), form)? {
                        Some(rate) => rate,
                        None => return Ok(None),
                    }
                } else {
                    zero
                };
                // `ε` and `|σ|`: past the low side `σ ≤ 0`
                let sign = Ivl::from(if side == 0 { -1.0 } else { 1.0 });
                let (far, two) = (sign * s, Ivl::from(2.0));
                (
                    add(x, scale(xu, s)),
                    xu,
                    add(add(xv, scale(xuv, s)), scale(xu, zero - s * far * rate)),
                    [zero; 3],
                    add(xuv, scale(xu, zero - two * far * rate)),
                    add(xvv, scale(xuvv, s)),
                    scale(xu, zero - two * sign * rate),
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
        let mut out: Option<Jet> = None;
        for &pu in &us {
            for &pv in &vs {
                let Some(jet) = self.part_jet(pu, pv, Form::Either, about)? else {
                    return Ok(None);
                };
                if !self.near_as_built(pu, pv, jet) {
                    return Ok(None);
                }
                out = Some(out.map_or(jet, |h| h.hull(jet)));
            }
        }
        Ok(out)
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
        match self.offset {
            Some(_) => None,
            None => self.base_fast(u, v),
        }
    }

    /// [`Net::at_fast`] of the net itself, whether or not the surface is its offset
    /// ([`Net::offset`]).
    fn base_fast(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        if !(u.is_finite() && v.is_finite()) {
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

    /// The distance the surface lies off the net, for an offset surface of the net
    /// ([`Net::offset`]'s field); `None` for the net itself.
    pub(super) fn offset_distance(&self) -> Option<f64> {
        self.offset
    }

    /// The net's tolerance: an edge it bounds runs within it of the boundary row the edge lies
    /// on ([`nets_tangent_over_piece`]).
    pub(super) fn tolerance(&self) -> f64 {
        self.tolerance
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
    /// at most once, on the net and on its straight continuation. The partial's sign is enclosed over
    /// boxes, each halved both ways where it is not decided, at most [`ONE_WAY_BOXES`] of them.
    ///
    /// # Errors
    ///
    /// A cancel.
    #[allow(clippy::many_single_char_names)] // a box of the parameters and its middle
    pub(super) fn runs_one_way(&self, normal: Vec3) -> Result<bool> {
        let [(u0, u1), (v0, v1)] = self.range;
        for along_u in [true, false] {
            // which way it runs: as at the middle of the first box
            let mut way: Option<f64> = None;
            let mut boxes = vec![[u0, u1, v0, v1]];
            let mut seen = 0_usize;
            let proved = loop {
                let Some([a, b, c, d]) = boxes.pop() else {
                    break true;
                };
                seen += 1;
                let (u, v) = (0.5 * (a + b), 0.5 * (c + d));
                // a middle that runs the other way, or level (round the axis, along an extrusion's
                // outline), is no proof: the boxes need not be used up on it
                let Some((about, su, sv)) = self.at(u, v)? else {
                    break false;
                };
                let slope = (if along_u { su } else { sv }).dot(normal);
                let way = *way.get_or_insert_with(|| slope.signum());
                let runs_on = slope * way > 0.0;
                if !runs_on {
                    break false;
                }
                let decided = self
                    .jet_as(Ivl::new(a, b), Ivl::new(c, d), Form::Lines, Some(about))?
                    .map(|jet| dot(if along_u { jet.su } else { jet.sv }, point(normal)))
                    .is_some_and(|rate| {
                        if way > 0.0 {
                            rate.lo > 0.0
                        } else {
                            rate.hi < 0.0
                        }
                    });
                if decided {
                    continue;
                }
                if seen + boxes.len() + 4 > ONE_WAY_BOXES {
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
    /// steps), past a corner on the homogeneous lines ([`Form::Lines`]); `None` where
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

    /// In the section through `p` square to `t` (a unit vector), where the surface meets the plane
    /// through `origin` of the unit normal `n`: the meeting it runs to from the place of `p`'s foot
    /// without turning back from the plane, and the others over its knots. The plane is slid from
    /// that place to its own in [`SLIDES`] steps, the meeting followed by Newton's method; `None`
    /// where it turns back on the way (it touches the plane there) or is lost. Plain numbers: this
    /// tells the meetings of one section apart, and proves none.
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn meetings_in_section(
        &self,
        (p, t): (Vec3, Vec3),
        (origin, n): (Vec3, Vec3),
    ) -> Result<Option<(Vec3, Vec<Vec3>)>> {
        let Some([a0, b0]) = self.foot(p, None)? else {
            return Ok(None);
        };
        let Some((from, su, sv)) = self.at(a0, b0)? else {
            return Ok(None);
        };
        // the meeting with the plane moved by `height`, from `start`: its parameters and point,
        // and which way the surface crosses the plane there
        let meeting = |start: [f64; 2], height: f64| -> Result<Option<([f64; 2], Vec3, f64)>> {
            let [mut a, mut b] = start;
            for _ in 0..NEWTON_STEPS {
                let Some((x, su, sv)) = self.at(a, b)? else {
                    return Ok(None);
                };
                let (f, g) = ((x - p).dot(t), (x - origin).dot(n) - height);
                let (fa, fb, ga, gb) = (su.dot(t), sv.dot(t), su.dot(n), sv.dot(n));
                let det = fa * gb - fb * ga;
                // (far from the origin a height rounds by more than the tolerance's part)
                let rounds = 64.0 * f64::EPSILON * (x.length() + p.length() + origin.length());
                if f.abs().max(g.abs()) <= rounds.max(0.01 * self.tolerance) {
                    return Ok(Some(([a, b], x, det)));
                }
                a -= (f * gb - g * fb) / det;
                b -= (g * fa - f * ga) / det;
                if !(a.is_finite() && b.is_finite()) {
                    return Ok(None);
                }
            }
            Ok(None)
        };
        let height = (from - origin).dot(n);
        let Some((mut at, mut x, way)) = meeting([a0, b0], height)? else {
            return Ok(None);
        };
        let mut last = way;
        for i in 1..=SLIDES {
            let left = height * (1.0 - f64::from(i) / f64::from(SLIDES));
            let Some((next, y, det)) = meeting(at, left)? else {
                return Ok(None);
            };
            // (past a turn the way changes, or the step leaps to another branch)
            let turned = det * way <= 0.0 || det.abs() < 0.1 * last.abs();
            if turned || !det.is_finite() {
                return Ok(None);
            }
            (at, x, last) = (next, y, det);
        }
        // the others: where a line of parameters across the edge passes the plane
        let along_u = (su.dot(t) * sv.length()).abs() < (sv.dot(t) * su.length()).abs();
        let [u, v] = self.range;
        let (knots, (lo, hi)) = if along_u {
            (&self.cn.u, u)
        } else {
            (&self.cn.v, v)
        };
        let mut others: Vec<Vec3> = Vec::new();
        let mut before: Option<(f64, f64)> = None;
        for w in knots.windows(2) {
            let &[k0, k1] = w else { continue };
            if !(k0 < k1 && k0 >= lo && k1 <= hi) {
                continue;
            }
            for i in 0..=SECTION_CELLS {
                let s = k0 + (k1 - k0) * f64::from(i) / f64::from(SECTION_CELLS);
                let on = |s: f64| if along_u { [s, b0] } else { [a0, s] };
                let [a, b] = on(s);
                let Some((y, _, _)) = self.at(a, b)? else {
                    continue;
                };
                let over = (y - origin).dot(n);
                if let Some((s0, was)) = before.replace((s, over)) {
                    if was * over < 0.0 {
                        let start = s0 + (s - s0) * was / (was - over);
                        if let Some((_, y, _)) = meeting(on(start), 0.0)? {
                            others.push(y);
                        }
                    }
                }
            }
        }
        others.retain(|y| (*y - x).length() > APART * self.tolerance);
        Ok(Some((x, others)))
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
    /// A start proves nothing, so its steps are taken in plain numbers ([`Net::base_fast`]),
    /// the enclosures only where those are not to be had: on the two-sided shell of a loft
    /// with a waist, enclosing each step was three quarters of the time.
    ///
    /// # Errors
    ///
    /// A cancel.
    fn foot(&self, x: Vec3, start: Option<[f64; 2]>) -> Result<Option<[f64; 2]>> {
        let [(u0, u1), (v0, v1)] = self.range;
        let on = |u: f64, v: f64| -> Result<Option<(Vec3, Vec3, Vec3)>> {
            if let Some(hit) = self.base_fast(u, v) {
                return Ok(Some(hit));
            }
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
    /// Gauss–Newton from the grid point nearest `p` (a choice only, nothing is proved of it, so
    /// it is made in plain floating point wherever [`Net::at_fast`] evaluates the net).
    ///
    /// # Errors
    ///
    /// A cancel.
    fn row_foot(&self, side: usize, p: Vec3) -> Result<Option<f64>> {
        let Some((fixed, along_u, (r0, r1))) = self.row(side) else {
            return Ok(None);
        };
        let at = |t: f64| -> Result<Option<(Vec3, Vec3, Vec3)>> {
            let (u, v) = if along_u { (t, fixed) } else { (fixed, t) };
            match self.at_fast(u, v) {
                Some(hit) => Ok(Some(hit)),
                None => self.at(u, v),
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
        let met = self.row_meeting(side, origin, normal, p)?;
        Ok(met.map(|x| length_bound(sub(x, point(p)))))
    }

    /// [`Net::row_meets`] for a row that touches the plane `flat` ([`Net::tangent_rows_on`]):
    /// `None` too where the crossing is not proved to lie within `tolerance` of `flat`. The row
    /// is on that plane between its ends alone; continued past one, it can leave it before it
    /// crosses the other plane, and the three then meet nowhere near (#35649 review).
    ///
    /// Pinned by `a_continued_row_that_leaves_its_plane_makes_no_corner`.
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn row_meets_on(
        &self,
        side: usize,
        (origin, normal): (Vec3, Vec3),
        (flat, tolerance): (super::Tangent, f64),
        p: Vec3,
    ) -> Result<Option<f64>> {
        let Some(x) = self.row_meeting(side, origin, normal, p)? else {
            return Ok(None);
        };
        let n = point(flat.raw);
        // `|n . (x - o)| <= tolerance |n|`, squared, with a margin for the rounding on the right
        let off = dot(n, sub(x, point(flat.point))).mag();
        let least = n.iter().map(|c| c.mig() * c.mig()).sum::<f64>();
        let on = off * off <= tolerance * tolerance * least * (1.0 - 1e-12);
        Ok(on.then(|| length_bound(sub(x, point(p)))))
    }

    /// The crossing [`Net::row_meets`] bounds the distance of, enclosed on the surface as built.
    ///
    /// # Errors
    ///
    /// A cancel.
    fn row_meeting(&self, side: usize, origin: Vec3, normal: Vec3, p: Vec3) -> Result<Option<I3>> {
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
        Ok(built.map(|g| g.p))
    }

    /// Whether the net's own boundary row of `side` (not its offset, [`Net::offset`]) can pass
    /// `p` within `tolerance`, read from its control points alone. Each knot span of the row
    /// lies in the box of its `degree + 1` control points while their weights are positive, so
    /// a row whose every such box is further than `tolerance` from `p` along some axis is
    /// further than that itself, and [`Net::row_near`] could prove nothing else. `true` where
    /// that is not shown.
    ///
    /// Asked for every piece of an edge and every side: without it each far row was searched
    /// for its nearest point and enclosed there again (#35649: over 90 % of a shell's time).
    fn base_row_may_pass(&self, side: usize, p: Vec3, tolerance: f64) -> bool {
        let Some((degree, _, row)) = self.row_polygon(side) else {
            return true;
        };
        let points: Option<Vec<[f64; 3]>> = row
            .into_iter()
            .map(|[x, y, z, w]| (w > 0.0).then_some([x / w, y / w, z / w]))
            .collect();
        let Some(points) = points.filter(|points| points.len() > degree) else {
            return true;
        };
        let to = [p.x, p.y, p.z];
        let apart = |piece: &[[f64; 3]]| {
            let first = piece.first().copied().unwrap_or(to);
            let (low, high) = piece.iter().fold((first, first), |(low, high), point| {
                let least =
                    |[a, b, c]: [f64; 3], [x, y, z]: [f64; 3]| [a.min(x), b.min(y), c.min(z)];
                let most =
                    |[a, b, c]: [f64; 3], [x, y, z]: [f64; 3]| [a.max(x), b.max(y), c.max(z)];
                (least(low, *point), most(high, *point))
            });
            low.iter().zip(&high).zip(&to).any(|((low, high), at)| {
                // far above the rounding of the few operations here
                let rounding = 1e-12 * low.abs().max(high.abs()).max(at.abs());
                (low - at).max(at - high) - rounding > tolerance
            })
        };
        let mut spans = 0..points.len().saturating_sub(degree);
        !spans.all(|at| points.get(at..=at + degree).is_some_and(apart))
    }

    /// The sides (`BoxSide::ALL` order) whose boundary row on the net itself (not its offset,
    /// [`Net::offset`]) passes the point `p` of the B-rep within `tolerance`
    /// ([`Net::row_near`]). A side [`Net::base_row_may_pass`] rules out is not searched.
    ///
    /// # Errors
    ///
    /// A cancel.
    fn base_rows_at(&self, p: Vec3, tolerance: f64) -> Result<Vec<usize>> {
        let sides: Vec<usize> = (0..BoxSide::ALL.len())
            .filter(|&side| self.base_row_may_pass(side, p, tolerance))
            .collect();
        if sides.is_empty() {
            return Ok(sides);
        }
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
        for side in sides {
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
/// `guess` (falling back to the grid when Newton fails, and with `near` when it leads nowhere, on
/// an open net, or jumps to a far branch).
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
    // converge to a far crossing (on an open net, one of its extension). When `|tau|` jumps far
    // past the carried root's, also try Newton from the nearest point on the net and keep the
    // nearer crossing.
    if let (Some([_, _, tau_g]), Some([_, _, tau_r])) = (carried.filter(|_| near), root) {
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
    let (x0, u) = line;
    let (mx0, mu) = mid;
    let Some((root, c)) = solve_line_root(net, mx0, mu, guess, net.is_closed())? else {
        return Ok(None);
    };
    let value = |y: [Ivl; 3]| -> Result<Option<[Ivl; 3]>> {
        let [a, b, tau] = y;
        Ok(net
            .jet_near(a, b, mx0)?
            .map(|jet| sub(sub(jet.p, x0), scale(u, tau))))
    };
    let minus_u = scale(u, Ivl::from(-1.0));
    let jacobian = |y: [Ivl; 3]| -> Result<Option<[[Ivl; 3]; 3]>> {
        let [a, b, _] = y;
        Ok(net
            .jet_near(a, b, mx0)?
            .map(|jet| [jet.su, jet.sv, minus_u]))
    };
    let Some([a, b, tau]) = krawczyk(root, c, &value, &jacobian)? else {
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
    let jacobian = |z: [Ivl; 3]| -> Result<Option<[[Ivl; 3]; 3]>> {
        let [za, zb, _] = z;
        Ok(net
            .jet_near(a_lin + za, b_lin + zb, mx0)?
            .map(|jet| [jet.su, jet.sv, minus_u]))
    };
    let Some([za, zb, ztau]) = krawczyk([0.0; 3], c, &value, &jacobian)? else {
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

/// Whether the nets `a` and `b`, with the normals `na` and `nb` where they are tangent, are offsets
/// that one distance moves apart: each is moved along its own normal, so two that face opposite ways go
/// to either side, and what they meet at is not `|d|` away (#35649 review). Nets that are not moved may
/// face either way. Where the sine between the normals is under one, the sign of their product is the
/// same all along the edge, so it is read at one place. Pinned by
/// `offsets_that_face_opposite_ways_are_not_tangent`.
fn moved_apart(a: &Net, b: &Net, na: Vec3, nb: Vec3) -> bool {
    let along = na.dot(nb) > 0.0;
    a.offset.is_some() && b.offset.is_some() && !along
}

/// Whether the nets `a` and `b` are tangent at the point `p` of both (a vertex of their faces):
/// the sine of the angle between their normals at the feet of `p` is at most `sine`, either
/// way round (a face's net may run either way) but for two offsets, which have to face one way
/// ([`moved_apart`]). `false` where a foot or a normal is not found.
///
/// # Errors
///
/// A cancel.
pub(super) fn nets_tangent_at(a: &Net, b: &Net, p: Vec3, sine: f64) -> Result<bool> {
    let normal = |n: &Net| -> Result<Option<Vec3>> {
        let Some(grid) = n.nearest_on_grid(p)? else {
            return Ok(None);
        };
        let Some([u, v]) = n.foot(p, Some([grid.0, grid.1]))? else {
            return Ok(None);
        };
        Ok(n.at(u, v)?.map(|(_, su, sv)| su.cross(sv)))
    };
    let (Some(na), Some(nb)) = (normal(a)?, normal(b)?) else {
        return Ok(false);
    };
    let scale = na.length() * nb.length();
    if !(scale.is_finite() && scale > 0.0) {
        return Ok(false);
    }
    Ok(na.cross(nb).length() <= sine * scale && !moved_apart(a, b, na, nb))
}

/// The most pieces [`nets_tangent_along_shared_row`] encloses for one pair of rows, over all
/// its halvings: each costs two jets, so a row that is not tangent ends in bounded work.
const TANGENT_ROW_PIECES: usize = 8192;

/// Whether the nets `a` and `b` are tangent all along the boundary row they share that the edge
/// curve `edge` runs along over `interval`, within `radius` (its tolerance) of the row
/// ([`Curve::proved_near`]): tangency along another row the two share says nothing of the edge,
/// along which the walls may cross (#35649 review).
///
/// Pinned by `a_tangent_row_is_taken_only_for_an_edge_along_it`: without the edge's check, an
/// edge across a wall was taken for the row the walls are tangent along.
///
/// # Errors
///
/// A cancel; those of the row's extraction.
pub(super) fn nets_tangent_along_edge(
    kernel: &Kernel,
    a: &Net,
    b: &Net,
    sine: f64,
    (edge, interval, radius): (&Curve, &Extent1d, f64),
) -> Result<bool> {
    let mut along =
        |row: &Curve, range: &Extent1d| edge.proved_near(kernel, interval, row, range, radius, &[]);
    nets_tangent_along_shared_row(kernel, a, b, sine, &mut along)
}

/// The parameters of `[0, 1]` that a row read the other way has over the piece `along`: all of
/// `1 - t`, with the rounding of the difference (#35649 review: rounded inward, it left the last of a
/// piece out of the proof).
fn run_the_other_way(along: Ivl) -> Ivl {
    let t = Ivl::from(1.0) - along;
    Ivl::new(t.lo.max(0.0), t.hi.min(1.0))
}

/// Whether the nets `a` and `b` are tangent all along a boundary row their bases share
/// ([`Net::shared_row_pairs`]) that `along` takes (offered as `a`'s row curve over its range):
/// along the row, the normals of both at the same parameter, enclosed over pieces of it
/// ([`Net::jet`]), are within the angle whose sine is `sine`. An offset's normal is its base's,
/// so offsets of the two by one distance are tangent there too. The whole row is enclosed, not
/// sampled (#35649 review): walls whose normals agree at the row's ends may part between them.
/// A piece whose enclosure is too wide to decide is halved, as both nets read the same parameter
/// there, and so is one over which no jet is enclosed; [`TANGENT_ROW_PIECES`] bounds the pieces
/// of one call, so a row that is not tangent costs a bounded amount of work.
///
/// # Errors
///
/// A cancel; those of the row's extraction and of `along`.
fn nets_tangent_along_shared_row(
    kernel: &Kernel,
    a: &Net,
    b: &Net,
    sine: f64,
    along: &mut dyn FnMut(&Curve, &Extent1d) -> Result<bool>,
) -> Result<bool> {
    if !(sine.is_finite() && sine > 0.0 && sine < 1.0) {
        return Ok(false);
    }
    for (sa, sb, reversed) in a.shared_row_pairs(b) {
        let (Some((_, knots, _)), Some(fixed_a), Some(fixed_b)) = (
            a.row_polygon(sa),
            a.side_parameter(sa),
            b.side_parameter(sb),
        ) else {
            continue;
        };
        // the row must be the one asked about: checked first, as it is cheaper than the
        // enclosure of the whole row
        let Some((row, range)) = a.row_curve(sa)? else {
            continue;
        };
        if !along(&row, &range)? {
            continue;
        }
        let proved = proved_along_row(kernel, knots, &mut |k0, k1| {
            // the piece on `b`'s row: the same parameters, or `1 - t` where the rows run
            // against each other (on [0, 1], as `same_row` requires)
            let along_a = Ivl::from(k0).hull(Ivl::from(k1));
            let along_b = if reversed {
                run_the_other_way(along_a)
            } else {
                along_a
            };
            let (Some(ja), Some(jb)) = (
                a.jet_on_side(sa, fixed_a, along_a)?,
                b.jet_on_side(sb, fixed_b, along_b)?,
            ) else {
                // no jet over the whole piece (a row of a loft's waist, #35649): halved, as a
                // piece too wide to decide is
                return Ok(false);
            };
            let (na, nb) = (cross(ja.su, ja.sv), cross(jb.su, jb.sv));
            let least = |n: I3| n.iter().map(|x| x.mig() * x.mig()).sum::<f64>();
            let apart = length_bound(cross(na, nb));
            // `|na × nb| <= sine |na| |nb|`, squared, with a margin for the rounding of the
            // products on the right
            let room = sine * sine * least(na) * least(nb) * (1.0 - 1e-12);
            Ok(apart.is_finite() && apart * apart <= room)
        })?;
        if proved {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `holds` is proved all along a row with the knots `knots`: over each of its spans, a
/// piece it does not prove halved until it does, at most [`TANGENT_ROW_PIECES`] pieces in all and
/// none that no longer narrows. A cancel is seen between the pieces, each of which costs an
/// enclosure or two (#35649 review).
///
/// # Errors
///
/// A cancel; those of `holds`.
fn proved_along_row(
    kernel: &Kernel,
    knots: &[f64],
    holds: &mut dyn FnMut(f64, f64) -> Result<bool>,
) -> Result<bool> {
    let mut pieces: Vec<(f64, f64)> = Vec::new();
    for w in knots.windows(2) {
        if let &[k0, k1] = w {
            if k1 > k0 {
                pieces.push((k0, k1));
            }
        }
    }
    if pieces.is_empty() {
        return Ok(false);
    }
    let mut budget = TANGENT_ROW_PIECES;
    while let Some((k0, k1)) = pieces.pop() {
        if budget == 0 {
            return Ok(false);
        }
        budget -= 1;
        kernel.check_cancelled(super::LOCAL_OP)?;
        if holds(k0, k1)? {
            continue;
        }
        let mid = k0 + (k1 - k0) * 0.5;
        if !(mid > k0 && mid < k1) {
            return Ok(false);
        }
        pieces.push((k0, mid));
        pieces.push((mid, k1));
    }
    Ok(true)
}

/// Whether the edge curve `edge` over `interval` runs along a boundary row of each of the nets
/// `a` and `b`, the rows of their bases ([`Curve::proved_near`]): the least of `radius`,
/// `10 radius` and `100 radius` within which it is proved for both, or `None`. Then every
/// piece of it lies along the row its middle's foot is on, and the edge within that radius of
/// both bases. [`nets_tangent_over_piece`]'s shortcut is taken only for such an edge, with the
/// radius proved (#35649 review): an edge that leaves the row, or one whose bases lie away from
/// it, keeps the certificate's answer. The wider radii are tried because a `false` from
/// `proved_near` proves nothing: its pieces can be too coarse to show `radius` for an edge that
/// does lie on the row (the waist edges of #35649's lofts, on their rows to the last bits at
/// every point sampled, are proved only at ten times the nets' tolerance). The piece's window
/// grows with the radius, so the shortcut stays sound at any of them.
///
/// Pinned by `a_tangent_piece_is_taken_only_for_an_edge_along_both_rows`: without it, an edge
/// across a wall, one leaving the row and one beside displaced bases were all taken. And by the
/// engine's `shell_regressions::every_hard_loft_shell_this_pr_builds_keeps_building_with_its_volume`:
/// with `radius` alone, four of its shells of a loft's waist are refused.
///
/// # Errors
///
/// A cancel; those of the rows' extraction.
pub(super) fn edge_along_rows(
    kernel: &Kernel,
    a: &Net,
    b: &Net,
    (edge, interval, radius): (&Curve, &Extent1d, f64),
) -> Result<Option<f64>> {
    let mut proved = radius;
    for net in [a, b] {
        let mut least = None;
        'radii: for r in [radius, 10.0 * radius, 100.0 * radius] {
            for side in 0..4 {
                let Some((row, range)) = net.row_curve(side)? else {
                    continue;
                };
                if edge.proved_near(kernel, interval, &row, &range, r, &[])? {
                    least = Some(r);
                    break 'radii;
                }
            }
        }
        let Some(r) = least else {
            return Ok(None);
        };
        proved = proved.max(r);
    }
    Ok(Some(proved))
}

/// Whether the nets `a` and `b` are tangent over one piece of the edge they meet at
/// (`over`, `mid` and `h` as [`section_nets_meet`] takes them): the normals of both, each
/// enclosed over the span of its own boundary row the piece runs over ([`Net::jet`]), are
/// within the angle whose sine is `sine`, and two offsets face one way ([`moved_apart`]).
///
/// The edge lies along a boundary row of each net, which the caller proves for the whole edge
/// ([`edge_along_rows`]); the rows here are the ones the middle's foot is on. The piece
/// is found on that row by its length: every point of it lies within `L = |c'| |h|` of the
/// middle's point along the edge (`c'` enclosed over the piece), and the edge within `r` of
/// the row (`along`, the radius the caller proved it at, and at least the nets' tolerance),
/// so a window of the row's parameter around the foot whose least speed `m` gives
/// `m w >= L + 2 r` on each side, or that ends where the row does,
/// holds the whole piece. The two rows need not be one curve.
///
/// Where two walls turn tangent at one end of their edge (a loft from a polygon to a
/// circle, #35649), the crossing of their offsets runs into a double root at that end, which
/// no box proves: the pieces next to it, halved until their normals agree within the
/// tangency tolerance, are tangent instead.
///
/// # Errors
///
/// A cancel.
pub(super) fn nets_tangent_over_piece(
    a: &Net,
    b: &Net,
    over: &Moving,
    mid: &Moving,
    h: Ivl,
    sine: f64,
    along: f64,
) -> Result<bool> {
    if !(sine.is_finite() && sine > 0.0 && sine < 1.0 && along.is_finite() && along >= 0.0) {
        return Ok(false);
    }
    let r = along.max(a.tolerance).max(b.tolerance);
    let reach = round_up(length_bound(over.p_rate) * h.mag() + 2.0 * r);
    if !reach.is_finite() {
        return Ok(false);
    }
    let p = middle(mid.p);
    let (Some(ja), Some(jb)) = (
        row_jet_over_piece(a, p, reach)?,
        row_jet_over_piece(b, p, reach)?,
    ) else {
        return Ok(false);
    };
    let (na, nb) = (cross(ja.su, ja.sv), cross(jb.su, jb.sv));
    let least = |n: I3| n.iter().map(|x| x.mig() * x.mig()).sum::<f64>();
    let apart = length_bound(cross(na, nb));
    // `|na × nb| <= sine |na| |nb|`, squared, with a margin for the rounding of the products
    let room = sine * sine * least(na) * least(nb) * (1.0 - 1e-12);
    let tangent = apart.is_finite() && apart * apart <= room;
    Ok(tangent && !moved_apart(a, b, middle(na), middle(nb)))
}

/// The jet of `n` over the span of the boundary row through the foot of `p` that holds every
/// point of the row within arc length `reach` of the foot ([`nets_tangent_over_piece`]), or
/// `None` where the foot is on no boundary row, or no such span is enclosed.
///
/// # Errors
///
/// A cancel.
fn row_jet_over_piece(n: &Net, p: Vec3, reach: f64) -> Result<Option<Jet>> {
    let Some([u, v]) = n.foot(p, None)? else {
        return Ok(None);
    };
    let [(u0, u1), (v0, v1)] = n.range;
    // the side the foot stands on: sides 0 and 1 stand at u0 and u1 and run along v
    let near = |x: f64, end: f64, lo: f64, hi: f64| (x - end).abs() <= 1e-9 * (hi - lo).abs();
    let side = if near(u, u0, u0, u1) {
        0
    } else if near(u, u1, u0, u1) {
        1
    } else if near(v, v0, v0, v1) {
        2
    } else if near(v, v1, v0, v1) {
        3
    } else {
        return Ok(None);
    };
    let Some(fixed) = n.side_parameter(side) else {
        return Ok(None);
    };
    let (s, lo, hi) = if side < 2 { (v, v0, v1) } else { (u, u0, u1) };
    // the least speed along the row over a span of it
    let speed = |j: &Jet| -> f64 {
        let r = if side < 2 { j.sv } else { j.su };
        sqrt(r.iter().map(|x| x.mig() * x.mig()).sum::<f64>())
    };
    let Some(at_foot) = n.jet_on_side(side, fixed, Ivl::from(s))? else {
        return Ok(None);
    };
    // The row must stand where the foot does: a foot near a side in parameter only (a span
    // compressed to a sliver of the range) can lie far from that side in space, whose normals
    // are then not the edge's (#35649 review).
    let Some((on_net, _, _)) = n.at(u, v)? else {
        return Ok(None);
    };
    let (row_off, foot_off) = (
        length_bound(sub(at_foot.p, point(p))),
        (on_net - p).length() + n.tolerance,
    );
    if row_off.is_nan() || foot_off.is_nan() || row_off > foot_off {
        return Ok(None);
    }
    let m0 = speed(&at_foot);
    if !(m0.is_finite() && m0 > 0.0) {
        return Ok(None);
    }
    let mut w = 2.0 * reach / m0;
    for _ in 0..4 {
        let (k0, k1) = ((s - w).max(lo), (s + w).min(hi));
        if !(k0 <= s && s <= k1) {
            return Ok(None);
        }
        let Some(j) = n.jet_on_side(side, fixed, Ivl::new(k0, k1))? else {
            return Ok(None);
        };
        // each side reaches past the piece, or ends where the row does (a margin for the
        // rounding of the products)
        let m = speed(&j) * (1.0 - 1e-12);
        if (k0 <= lo || m * (s - k0) >= reach) && (k1 >= hi || m * (k1 - s) >= reach) {
            return Ok(Some(j));
        }
        w *= 2.0;
    }
    Ok(None)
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
) -> Result<Option<f64>> {
    let at = |y: [f64; 4]| -> Result<Linearised<4>> {
        let [ua, va, ub, vb] = y;
        let (Some((pa, au, av)), Some((pb, bu, bv))) = (a.at(ua, va)?, b.at(ub, vb)?) else {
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
    let (Some(ga), Some(gb)) = (a.nearest_on_grid(p)?, b.nearest_on_grid(p)?) else {
        return Ok(None);
    };
    let Some(root) = newton([ga.0, ga.1, gb.0, gb.1], &at, &inverse_of_columns4)? else {
        return Ok(None);
    };
    let Some((_, j)) = at(root)? else {
        return Ok(None);
    };
    let Some(c) = inverse_of_columns4(&j) else {
        return Ok(None);
    };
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
    let jacobian = |y: [Ivl; 4]| -> Result<Option<[[Ivl; 4]; 4]>> {
        let [ua, va, ub, vb] = y;
        let (Some(ja), Some(jb)) = (a.jet_near(ua, va, p)?, b.jet_near(ub, vb, p)?) else {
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
    let Some([ua, va, ub, vb]) = krawczyk(root, c, &value, &jacobian)? else {
        return Ok(None);
    };
    if b.jet_as_built(ub, vb, p)?.is_none() {
        return Ok(None);
    }
    Ok(a.jet_as_built(ua, va, p)?
        .map(|jet| length_bound(sub(jet.p, point(p)))))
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
        let mut sides: Vec<usize> = Vec::new();
        for (a, _, _) in self.shared_row_pairs(other) {
            if !sides.contains(&a) {
                sides.push(a);
            }
        }
        sides
    }

    /// The pairs of boundary rows (this net's side, `other`'s side, whether they run against
    /// each other) whose stored definitions are identical ([`same_row`]), offsets or not: the
    /// one rule [`Net::shared_rows`] and [`nets_tangent_along_shared_row`] take.
    pub(super) fn shared_row_pairs(&self, other: &Self) -> Vec<(usize, usize, bool)> {
        self.row_pairs(other, same_row)
    }

    /// The pairs of [`Net::shared_row_pairs`] and those whose control points are the same up to
    /// rounding ([`rounded_row`]): the wall pieces of a loft each work out the ruling between them
    /// for themselves, and the two can differ in the last bits. Such rows are close where they are
    /// stored and nothing is known of them beyond, so a caller takes only what it proves on each
    /// of the two rows by itself.
    pub(super) fn rounded_row_pairs(&self, other: &Self) -> Vec<(usize, usize, bool)> {
        self.row_pairs(other, rounded_row)
    }

    /// The pairs of boundary rows of one degree and size that `same` takes.
    fn row_pairs(&self, other: &Self, same: RowRule) -> Vec<(usize, usize, bool)> {
        let mut out = Vec::new();
        for a in 0..4 {
            let Some((da, ka, pa)) = self.row_polygon(a) else {
                continue;
            };
            for b in 0..4 {
                let Some((db, kb, pb)) = other.row_polygon(b) else {
                    continue;
                };
                if da != db || ka.len() != kb.len() || pa.len() != pb.len() {
                    continue;
                }
                for reversed in [false, true] {
                    if same((ka, pa.as_slice()), (kb, pb.as_slice()), reversed) {
                        out.push((a, b, reversed));
                    }
                }
            }
        }
        out
    }

    /// The boundary row of `side` (`BoxSide::ALL` order) as a curve over its parameter range:
    /// the net's iso-curve there, the row [`Net::row_polygon`] reads.
    ///
    /// # Errors
    ///
    /// Those of the iso-curve's extraction.
    fn row_curve(&self, side: usize) -> Result<Option<(Curve, Extent1d)>> {
        let [(u0, u1), (v0, v1)] = self.range;
        let (at, direction, lo, hi) = match side {
            0 => (u0, Direction::V, v0, v1),
            1 => (u1, Direction::V, v0, v1),
            2 => (v0, Direction::U, u0, u1),
            3 => (v1, Direction::U, u0, u1),
            _ => return Ok(None),
        };
        let curve = extract_iso_crv(&self.nurb, at, direction)?;
        Ok(Some((
            Curve::from(BSplineCurve::from_nurb(curve, 3, false)),
            Extent1d::from_min_max(lo, hi),
        )))
    }

    /// The sides (`BoxSide::ALL` order) whose boundary row, on this offset, lies on `plane` within
    /// `tolerance` because the net is tangent to the plane there: a loft's curved wall beside a
    /// flat one, both moved by one distance (#21312). Along such a row the offset touches the plane
    /// and does not cross it, so no box proves their meeting; the row itself is it.
    ///
    /// Every point `x` of the net's own row stands `d` below the plane (`d` the offset, below as
    /// the net's normal runs), within half the tolerance: its control points do, and it lies in
    /// their hull. The net's unit normal `n` is enclosed all along the row
    /// ([`proved_along_row`]) at an angle `t` to the plane's of `sin t` at most `sine` and
    /// `|d| sin^2 t` at most the other half. So the offset's point `x + d n` lies within the
    /// tolerance of the plane, as `1 - cos t <= sin^2 t`. None for a net that is no offset
    /// ([`Net::rows_through`] has its rows).
    ///
    /// Pinned by `a_curved_walls_row_is_on_the_flat_wall_it_is_tangent_to`.
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn tangent_rows_on(
        &self,
        kernel: &Kernel,
        plane: super::Tangent,
        sine: f64,
        tolerance: f64,
    ) -> Result<Vec<usize>> {
        let mut out = Vec::new();
        let Some(d) = self.offset.filter(|d| d.is_finite() && *d != 0.0) else {
            return Ok(out);
        };
        let half = 0.5 * tolerance;
        // the largest `sin^2 t` the two halves above allow
        let most = (sine * sine).min(half / d.abs());
        if !(most > 0.0 && most < 1.0) {
            return Ok(out);
        }
        let normal = point(plane.raw);
        // the net itself, whose normal the offset runs along
        let base = Self {
            offset: None,
            ..self.clone()
        };
        for side in 0..4 {
            let (Some((_, knots, polygon)), Some(fixed)) =
                (base.row_polygon(side), base.side_parameter(side))
            else {
                continue;
            };
            let below = |way: f64| {
                polygon.iter().all(|&[x, y, z, w]| {
                    let at = Vec3::new(x / w, y / w, z / w);
                    // the plane moved back by the offset, whichever way the net's normal runs
                    w > 0.0 && super::moved_plane_distance(at, plane, -(way * d)) <= half
                })
            };
            let Some(way) = [1.0, -1.0].into_iter().find(|&way| below(way)) else {
                continue;
            };
            let tangent = proved_along_row(kernel, knots, &mut |k0, k1| {
                let along = Ivl::from(k0).hull(Ivl::from(k1));
                let Some(jet) = base.jet_on_side(side, fixed, along)? else {
                    return Ok(false);
                };
                let n = cross(jet.su, jet.sv);
                let least = |n: I3| n.iter().map(|x| x.mig() * x.mig()).sum::<f64>();
                let apart = length_bound(cross(n, normal));
                // `|n x m|^2 <= most |n|^2 |m|^2`, with a margin for the rounding on the right,
                // and `n` running the way the row was found below the plane
                let room = most * least(n) * least(normal) * (1.0 - 1e-12);
                Ok(apart.is_finite()
                    && apart * apart <= room
                    && (dot(n, normal) * Ivl::from(way)).is_positive())
            })?;
            if tangent {
                out.push(side);
            }
        }
        Ok(out)
    }

    /// Whether the edge curve `edge` runs over `interval` along the net's boundary row of `side`,
    /// within `radius` of it ([`Curve::proved_near`]).
    ///
    /// # Errors
    ///
    /// A cancel; those of the row's extraction.
    pub(super) fn row_runs_along(
        &self,
        kernel: &Kernel,
        side: usize,
        (edge, interval, radius): (&Curve, &Extent1d, f64),
    ) -> Result<bool> {
        match self.row_curve(side)? {
            Some((row, range)) => edge.proved_near(kernel, interval, &row, &range, radius, &[]),
            None => Ok(false),
        }
    }

    /// Whether the net's own boundary row of `side`, before any offset, passes `p` within
    /// `tolerance` ([`Net::row_near`]).
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn base_row_passes(&self, side: usize, p: Vec3, tolerance: f64) -> Result<bool> {
        if !self.base_row_may_pass(side, p, tolerance) {
            return Ok(false);
        }
        let base = Self {
            offset: None,
            ..self.clone()
        };
        Ok(base.row_near(side, p)?.is_some_and(|d| d <= tolerance))
    }

    /// The parameter a boundary row of `side` (`BoxSide::ALL` order) stands at: u at the
    /// first two, v at the last two.
    fn side_parameter(&self, side: usize) -> Option<f64> {
        let [(u0, u1), (v0, v1)] = self.range;
        match side {
            0 => Some(u0),
            1 => Some(u1),
            2 => Some(v0),
            3 => Some(v1),
            _ => None,
        }
    }

    /// The jet over a boundary row of `side` standing at `fixed`, along the row's own
    /// parameter `along` ([`Net::jet`]).
    fn jet_on_side(&self, side: usize, fixed: f64, along: Ivl) -> Result<Option<Jet>> {
        if side < 2 {
            self.jet(Ivl::from(fixed), along)
        } else {
            self.jet(along, Ivl::from(fixed))
        }
    }
}

/// A boundary row: its knots and its homogeneous control points.
type Row<'a> = (&'a [f64], &'a [[f64; 4]]);

/// Whether two rows, the second taken reversed or not, count as one.
type RowRule = fn(Row<'_>, Row<'_>, bool) -> bool;

/// Whether the rows `(knots, homogeneous points)` are identically one curve, the
/// second taken `reversed` or not ([`Net::shared_rows`]).
// Identity is required here, including on the polynomial continuation beyond the
// stored knot interval. A tolerance-sized gap on that interval need not stay small
// at a cap crossing. Identical homogeneous coefficients prove zero spatial gap
// without subtracting or rounding Euclidean points.
fn same_row(a: Row<'_>, b: Row<'_>, reversed: bool) -> bool {
    row_agrees(a, b, reversed, 0.0)
}

/// [`same_row`] with control points that may differ by a few units in the last place of the
/// largest coordinate, which is what working out one curve twice leaves (#35649: a hexagon lofted
/// to a circle).
fn rounded_row(a: Row<'_>, b: Row<'_>, reversed: bool) -> bool {
    let largest =
        a.1.iter()
            .chain(b.1)
            .flatten()
            .fold(0.0_f64, |m, x| m.max(x.abs()));
    row_agrees(a, b, reversed, 64.0 * f64::EPSILON * largest)
}

/// Whether the rows have the same knots and control points no more than `off` apart in any
/// coordinate; 0 asks for the identical definition.
#[allow(clippy::float_cmp)] // the knots: equality of the stored definition, not proximity
fn row_agrees((ka, pa): Row<'_>, (kb, pb): Row<'_>, reversed: bool, off: f64) -> bool {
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
            a[3] > 0.0
                && a.iter().all(|x| x.is_finite())
                && b.is_some_and(|b| {
                    b[3] > 0.0 && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= off)
                })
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
    let Some(root) = newton([ua0, va0, ub0, vb0], &at, &inverse_of_columns4)? else {
        return Ok(None);
    };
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
    let jacobian = |y: [Ivl; 4]| -> Result<Option<[[Ivl; 4]; 4]>> {
        let [da, db, dc, dd] = y;
        let (Some(ja), Some(jb)) = (
            a.jet_near(a_ub + da, a_vb + db, mp)?,
            b.jet_near(b_ub + dc, b_vb + dd, mp)?,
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
    let Some([da, db, dc, dd]) = krawczyk([0.0; 4], c, &value, &jacobian)? else {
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

    /// A wall that falls 0.016 below its edge at (10, 0, 0) and rises to a crest beyond, over y from
    /// 0 to 1. Moved in by 0.9 it meets z = 0 three times: where it runs straight on back from its
    /// edge, x = 3.190264, and on both sides of its crest, 12.5117 and 13.5542 (worked out from the
    /// curve's normal offset, without the kernel). The first is the moved edge's. A plane 0.1 below
    /// the edge is past the bottom of the dip: the wall turns back before it, and no meeting is the
    /// edge's.
    #[test]
    fn the_moved_edge_is_at_the_meeting_the_wall_runs_to_from_it() {
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let row = |x: f64, z: f64| vec![CPoint::new(x, 0.0, z, NOW), CPoint::new(x, 1.0, z, NOW)];
        let patch = Patch::new(
            vec![
                row(10.0, 0.0),
                row(13.0, -0.4),
                row(13.5, 7.0),
                row(18.0, -10.0),
            ],
            3,
            1,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let base = Surface::from(BSplineSurface::from_gw_nurb(&patch));
        let section = (Vec3::new(10.0, 0.5, 0.0), Vec3::Y);
        let below = (Vec3::new(0.0, 0.0, -0.1), Vec3::Z);
        let still = net(&k, &base).meetings_in_section(section, below);
        assert!(still.unwrap().is_none());
        // (the normal `S_u × S_v` points up at the edge)
        let moved = Surface::from(OffsetSurface::new(&k, -0.9, base, true, 0).unwrap());
        let met = net(&k, &moved).meetings_in_section(section, (Vec3::ZERO, Vec3::Z));
        let (edge, others) = met.unwrap().unwrap();
        assert!(
            (edge - Vec3::new(3.190_264, 0.5, 0.0)).length() < 1e-5,
            "{edge:?}"
        );
        let at: Vec<f64> = others.iter().map(|p| p.x).collect();
        assert!(
            matches!(at[..], [a, b] if (a - 12.5117).abs() < 2e-3 && (b - 13.5542).abs() < 2e-3),
            "{at:?}"
        );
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

    /// Two walls sharing the row x = 0, z = 0 along y (A's side u = 1, B's side u = 0): A is
    /// the plane z = 0; B leaves the row along +x, flat at the row's ends (y = ±5) but rising
    /// by `rise` over its middle. With a rise, both walls are tangent at the row's ends, as
    /// [`nets_tangent_at`] sees there, but not between them, where B's normal leans by about
    /// `rise / 2`: [`nets_tangent_along_shared_row`] refuses it (#35649 review). Without a rise
    /// B is the plane on, and the whole row is tangent.
    #[test]
    fn walls_tangent_only_at_their_rows_ends_are_not_tangent_along_it() {
        let k = Kernel::default();
        let wall = |x: f64, rise: f64| {
            vec![
                CPoint::new(x, -5.0, 0.0, NOW),
                CPoint::new(x, 0.0, rise, NOW),
                CPoint::new(x, 5.0, 0.0, NOW),
            ]
        };
        let patch = |rows: Vec<Vec<CPoint>>| {
            let patch = Patch::new(
                rows,
                1,
                2,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap();
            net(&k, &Surface::from(BSplineSurface::from_gw_nurb(&patch)))
        };
        let sine = 1e-3;
        let a = patch(vec![wall(-1.0, 0.0), wall(0.0, 0.0)]);
        let bent = patch(vec![wall(0.0, 0.0), wall(1.0, 0.5)]);
        let flat = patch(vec![wall(0.0, 0.0), wall(1.0, 0.0)]);
        assert_eq!(a.shared_row_pairs(&bent), vec![(1, 0, false)]);
        for y in [-5.0, 5.0] {
            let end = Vec3::new(0.0, y, 0.0);
            assert!(nets_tangent_at(&a, &bent, end, sine).unwrap(), "{y}");
        }
        assert!(!nets_tangent_along_shared_row(
            &Kernel::default(),
            &a,
            &bent,
            sine,
            &mut |_, _| Ok(true)
        )
        .unwrap());
        assert!(nets_tangent_along_shared_row(
            &Kernel::default(),
            &a,
            &flat,
            sine,
            &mut |_, _| Ok(true)
        )
        .unwrap());
    }

    /// (#35649 review) A piece of a row between a knot and the middle of two, read the other way, holds
    /// every parameter `1 - t`: 1 less 0.2, the middle of `1 - 0.9` and `1 - 0.7`, rounds up, and as the
    /// piece's end it left the last of it out. `1 - x` is exact for the ends read here (over a half).
    #[test]
    fn a_piece_of_a_row_read_the_other_way_holds_all_of_it() {
        let (from, to) = (1.0 - 0.9, 1.0 - 0.7);
        let middle = 0.5 * (from + to);
        assert!(1.0 - (1.0 - middle) < middle, "the middle does not round");
        for [k0, k1] in [[from, middle], [middle, to], [0.0, from], [0.0, 1.0]] {
            let t = run_the_other_way(Ivl::from(k0).hull(Ivl::from(k1)));
            assert!(0.0 <= t.lo && t.hi <= 1.0, "{k0} {k1}: {t:?}");
            assert!(k1 <= 1.0 - t.lo && 1.0 - t.hi <= k0, "{k0} {k1}: {t:?}");
        }
    }

    /// (#35649 review) Two halves of the plane z = 0 that meet along x = 0, the second's normal up as
    /// the first's or down. Offsets by one distance run on into each other where both face up, and lie
    /// on either side of the plane where one faces down: those are not tangent, at a point or over a
    /// piece of the edge. The nets themselves are, whichever way they face. By the cross product alone
    /// the offsets on either side were taken as well, and their reach was understated.
    #[test]
    fn offsets_that_face_opposite_ways_are_not_tangent() {
        let k = Kernel::default();
        let half = |from: f64, to: f64, offset| {
            let row = |x| {
                [-5.0, 0.0, 5.0]
                    .map(|y| CPoint::new(x, y, 0.0, NOW))
                    .to_vec()
            };
            let ends = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            let patch = Patch::new(
                vec![row(from), row(to)],
                1,
                2,
                vec![0.0, 0.0, 1.0, 1.0],
                ends,
            );
            let surface = Surface::from(BSplineSurface::from_gw_nurb(&patch.unwrap()));
            // a B-rep's tolerance, as the executive's nets have: the row is compared with it
            Net {
                offset,
                tolerance: 1e-5,
                ..net(&k, &surface)
            }
        };
        let zero = Ivl::from(0.0);
        let at = |y: Ivl| Moving {
            p: [zero, y, zero],
            p_rate: [zero, Ivl::from(1.0), zero],
            t: [zero, Ivl::from(1.0), zero],
            t_rate: [zero; 3],
        };
        let piece = Ivl::from(-1.0).hull(Ivl::from(1.0));
        let (over, mid) = (at(piece), at(zero));
        for (offset, down, tangent) in [
            (Some(0.5), false, true),
            (Some(0.5), true, false),
            (None, false, true),
            (None, true, true),
        ] {
            let first = half(-1.0, 0.0, offset);
            let second = if down {
                half(1.0, 0.0, offset)
            } else {
                half(0.0, 1.0, offset)
            };
            let case = format!("{offset:?} {down}");
            let point = nets_tangent_at(&first, &second, Vec3::ZERO, 1e-3).unwrap();
            assert_eq!(point, tangent, "{case}");
            let along =
                nets_tangent_over_piece(&first, &second, &over, &mid, piece, 1e-3, 1e-5).unwrap();
            assert_eq!(along, tangent, "{case}");
        }
    }

    /// (#35649 review) The walls of the test above without a rise, tangent along the row x = 0,
    /// z = 0 they share: an edge along that row is taken ([`nets_tangent_along_edge`]); an edge
    /// across the first wall (y = 0, x from -1 to 0, which meets the row only at its end) is
    /// not, though the walls are tangent along their shared row. Without the edge's check, the
    /// second was taken too.
    #[test]
    fn a_tangent_row_is_taken_only_for_an_edge_along_it() {
        let k = Kernel::default();
        let wall = |x: f64| {
            vec![
                CPoint::new(x, -5.0, 0.0, NOW),
                CPoint::new(x, 0.0, 0.0, NOW),
                CPoint::new(x, 5.0, 0.0, NOW),
            ]
        };
        let patch = |rows: Vec<Vec<CPoint>>| {
            let patch = Patch::new(
                rows,
                1,
                2,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap();
            net(&k, &Surface::from(BSplineSurface::from_gw_nurb(&patch)))
        };
        let (a, flat) = (
            patch(vec![wall(-1.0), wall(0.0)]),
            patch(vec![wall(0.0), wall(1.0)]),
        );
        let line = |p: crate::math::Point3, q: crate::math::Point3| {
            let c =
                Curve::from(crate::curve::line::Line::create_line_segment(3, p, q, None).unwrap());
            let range = c.natural_interval();
            (c, range)
        };
        let point = crate::math::Point3::new;
        let (along_row, row_range) = line(point(0.0, -5.0, 0.0), point(0.0, 5.0, 0.0));
        let (across, across_range) = line(point(-1.0, 0.0, 0.0), point(0.0, 0.0, 0.0));
        let sine = 1e-3;
        assert!(
            nets_tangent_along_edge(&k, &a, &flat, sine, (&along_row, &row_range, 1e-5)).unwrap()
        );
        assert!(
            !nets_tangent_along_edge(&k, &a, &flat, sine, (&across, &across_range, 1e-5)).unwrap()
        );
    }

    /// (#35649 review) The tangent piece shortcut is taken only for an edge proved to run along a
    /// boundary row of each net ([`edge_along_rows`]). The walls of the test above, tangent
    /// along x = 0: an edge along that row is taken; an edge across the first wall, one that
    /// leaves the row (from its end at y = -5 to x = 0.5 at y = 5), and the edge along the row
    /// beside the same walls moved up by 1 (bases away from the edge) are not. With the check
    /// switched off, all four were taken.
    #[test]
    fn a_tangent_piece_is_taken_only_for_an_edge_along_both_rows() {
        let k = Kernel::default();
        let wall = |x: f64, z: f64| {
            vec![
                CPoint::new(x, -5.0, z, NOW),
                CPoint::new(x, 0.0, z, NOW),
                CPoint::new(x, 5.0, z, NOW),
            ]
        };
        let patch = |rows: Vec<Vec<CPoint>>| {
            let patch = Patch::new(
                rows,
                1,
                2,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap();
            net(&k, &Surface::from(BSplineSurface::from_gw_nurb(&patch)))
        };
        let a = patch(vec![wall(-1.0, 0.0), wall(0.0, 0.0)]);
        let flat = patch(vec![wall(0.0, 0.0), wall(1.0, 0.0)]);
        let a_up = patch(vec![wall(-1.0, 1.0), wall(0.0, 1.0)]);
        let flat_up = patch(vec![wall(0.0, 1.0), wall(1.0, 1.0)]);
        let line = |p: crate::math::Point3, q: crate::math::Point3| {
            let c =
                Curve::from(crate::curve::line::Line::create_line_segment(3, p, q, None).unwrap());
            let range = c.natural_interval();
            (c, range)
        };
        let point = crate::math::Point3::new;
        let tol = 1e-5;
        let (along, along_range) = line(point(0.0, -5.0, 0.0), point(0.0, 5.0, 0.0));
        let (across, across_range) = line(point(-1.0, 0.0, 0.0), point(0.0, 0.0, 0.0));
        let (leaving, leaving_range) = line(point(0.0, -5.0, 0.0), point(0.5, 5.0, 0.0));
        assert!(edge_along_rows(&k, &a, &flat, (&along, &along_range, tol))
            .unwrap()
            .is_some());
        assert!(
            edge_along_rows(&k, &a, &flat, (&across, &across_range, tol))
                .unwrap()
                .is_none(),
            "an edge across the first wall"
        );
        assert!(
            edge_along_rows(&k, &a, &flat, (&leaving, &leaving_range, tol))
                .unwrap()
                .is_none(),
            "an edge leaving the row"
        );
        assert!(
            edge_along_rows(&k, &a_up, &flat_up, (&along, &along_range, tol))
                .unwrap()
                .is_none(),
            "bases 1 away from the edge"
        );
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

    /// A side is passed over from its control points only where searching its row finds it too
    /// far as well: a saddle and a quarter cylinder (curved rows, weights not 1), 2000 points
    /// on their rows, beside them and far off, at three tolerances. Every point on a row is
    /// kept, and of the points far off none is searched for.
    #[test]
    fn a_side_is_passed_over_only_where_its_row_is_too_far() {
        let k = Kernel::default();
        let mut passed_over = 0;
        for surface in [saddle(), quarter_cylinder(), strip(-1.0, 0.0)] {
            let n = net(&k, &surface);
            for i in 0..2000_u32 {
                let (step, side) = (f64::from(i), i as usize % 4);
                let (fixed, along_u, (lo, hi)) = n.row(side).unwrap();
                let t = lo + (hi - lo) * (step * 0.618_034).fract();
                let (u, v) = if along_u { (t, fixed) } else { (fixed, t) };
                let (on, _, _) = n.at(u, v).unwrap().unwrap();
                for tolerance in [1e-6, 1e-3, 0.1] {
                    assert!(
                        n.base_row_may_pass(side, on, tolerance),
                        "side {side} at {t}"
                    );
                }
                let off = Vec3::new(
                    (step * 0.7548).fract() - 0.5,
                    (step * 0.5698).fract() - 0.5,
                    (step * 0.3247).fract() - 0.5,
                );
                for scale in [1e-3, 1.0, 1e3] {
                    let p = on + off * scale;
                    for tolerance in [1e-6, 1e-3, 0.1] {
                        if !n.base_row_may_pass(side, p, tolerance) {
                            passed_over += 1;
                            let near = n.row_near(side, p).unwrap().unwrap();
                            assert!(near > tolerance, "side {side}: {near} within {tolerance}");
                        }
                    }
                }
            }
            for side in 0..4 {
                assert!(!n.base_row_may_pass(side, Vec3::new(1e3, 1e3, 1e3), 0.1));
            }
        }
        assert!(passed_over > 10_000, "{passed_over}");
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

    /// The distance of `built`'s point at `(u, v)` from the model's extension of `form` (module
    /// docs). Past a u side the model's coordinate is the pace `σ` along `G_u`, read off the
    /// built point on the row at `v` (or at the v side it is past): the foot of that point on
    /// the line `G + σ G_u`. On the v knots the distance is then the model's point's at
    /// `(σ, v)`; past a v side, from the line `E + λ E_v` the model runs from that side at `σ`
    /// (the built extension runs the same line at another pace).
    fn model_distance(
        n: &Net,
        form: Form,
        built: &dyn Fn(f64, f64) -> Vec3,
        (u, v): (f64, f64),
    ) -> f64 {
        let at = |u: f64, v: f64| {
            let j = n
                .jet_as(Ivl::from(u), Ivl::from(v), form, None)
                .unwrap()
                .unwrap();
            (middle(j.p), middle(j.su), middle(j.sv))
        };
        let foot = |x: Vec3, from: Vec3, along: Vec3| (x - from).dot(along) / along.dot(along);
        let [(u0, u1), (v0, v1)] = n.range;
        let row = if v < v0 {
            v0
        } else if v > v1 {
            v1
        } else {
            v
        };
        let side = if u < u0 { u0 } else { u1 };
        let pace = if (u0..=u1).contains(&u) {
            u
        } else {
            let (g, gu, _) = at(side, row);
            side + foot(built(u, row), g, gu)
        };
        let x = built(u, v);
        if (v0..=v1).contains(&v) {
            return (at(pace, v).0 - x).length();
        }
        // the direction the lines take past the v side, `σ_v` in it (a corner's jet alone holds it)
        let ((e, _, _), (_, _, ev)) = (at(pace, row), at(pace, v));
        (x - e - ev * foot(x, e, ev)).length()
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
        let point_at = |u: f64, v: f64| {
            let x = built
                .evaluate_point(&k, crate::geom::vector2d::Point2::new(u, v))
                .unwrap();
            Vec3::new(x.x, x.y, x.z)
        };
        let mut out = Vec::new();
        for i in 0..=8 {
            for j in 0..=8 {
                let u = lo.x + (hi.x - lo.x) * f64::from(i) / 8.0;
                let v = lo.y + (hi.y - lo.y) * f64::from(j) / 8.0;
                if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                    continue;
                }
                out.push(((u, v), model_distance(&n, form, &point_at, (u, v))));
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

    /// (#35649 review) A flat strip along x whose last span is 1.3e-8 of its range wide and runs from
    /// x = 10 to the side at x = 20 (a surface holds no span much narrower). There 1e-9 of the range,
    /// within which a foot is at the side by its parameter, is 0.77 in space. Only a point of the side
    /// itself has a boundary row under it; for one 0.5 or 0.6 short of it the row's normals are not the
    /// edge's. By the parameter alone the row was taken for all three.
    #[test]
    fn a_foot_far_from_a_side_in_space_is_on_no_boundary_row() {
        let k = Kernel::default();
        let row = |x: f64| {
            vec![
                CPoint::new(x, 0.0, 0.0, NOW),
                CPoint::new(x, 10.0, 0.0, NOW),
            ]
        };
        let patch = Patch::new(
            vec![row(0.0), row(10.0), row(20.0)],
            1,
            1,
            vec![0.0, 0.0, 1.0 - 1.3e-8, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        );
        let n = Net {
            tolerance: 1e-5,
            ..net(
                &k,
                &Surface::from(BSplineSurface::from_gw_nurb(&patch.unwrap())),
            )
        };
        for (x, on_the_row) in [(20.0, true), (19.5, false), (19.4, false)] {
            let p = Vec3::new(x, 5.0, 0.0);
            let [u, v] = n.foot(p, None).unwrap().unwrap();
            assert!((u - 1.0).abs() <= 1e-9, "{x}: the foot is at u = {u}");
            let (at, _, _) = n.at(u, v).unwrap().unwrap();
            assert!((at - p).length() <= 1e-5, "{x}: the foot is at {at:?}");
            let jet = row_jet_over_piece(&n, p, 1.0).unwrap();
            assert_eq!(jet.is_some(), on_the_row, "{x}");
        }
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

    /// A line that crosses the uneven bump's extension 15 to 17 mm past its side, where the two
    /// forms the executive may build have the same point at parameters far apart: the meeting is
    /// proved, as the box is taken on the pace along the side's tangent line, which the two
    /// share. The line runs along the normal of the extension at `G + 2 G_u`, from 0.5 mm below
    /// it, so it meets the extension 0.5 along it, and the extension's offset by `d` at
    /// `0.5 + d`.
    ///
    /// Pinned: with the box on the forms' own parameter (their weight rate hulled with 0) no
    /// meeting is proved, the two forms' points at one parameter being 7 to 28 mm apart.
    #[test]
    fn a_line_meets_a_long_extension_whichever_form_is_built() {
        let k = Kernel::default();
        let n = net(&k, &uneven_bump());
        // the extension's point `G + 2 G_u` on the row at `v`, from the net on its knots
        let row = |v: f64| {
            let (g, gu, _) = n.at(1.0, v).unwrap().unwrap();
            (g + gu * 2.0, gu)
        };
        for v in [0.2, 0.5, 0.9] {
            let (x, gu) = row(v);
            let h = 1e-5;
            let along_v = (row(v + h).0 - row(v - h).0) * (0.5 / h);
            let normal = gu.cross(along_v).unitize().unwrap();
            let x0 = x - normal * 0.5;
            for d in [0.0, 1.0, -1.0] {
                let mut moved = n.clone();
                moved.offset = (d != 0.0).then_some(d);
                let guess = Cell::new(None);
                let tau = line_meets(&moved, (point(x0), point(normal)), (x0, normal), &guess)
                    .unwrap()
                    .unwrap_or_else(|| panic!("no meeting proved at v = {v}, offset {d}"));
                assert!(
                    (tau.mid() - 0.5 - d).abs() < 1e-8 && tau.hi - tau.lo < 1e-6,
                    "v = {v}, offset {d}: {tau:?}"
                );
            }
        }
    }

    /// The plane z = 2, the quarter cylinder and the plane x = 1 as a net meet at
    /// (1, √3, 2); and the plane x = 1 with the cylinder and the sphere about (0, 0, 1.5) of
    /// radius √5 at (1, √3, 2.5). Each bound holds the distance from `p` within rounding.
    #[test]
    fn a_plane_meets_two_nets_and_a_net_and_a_quadric_where_the_closed_forms_say() {
        let k = Kernel::default();
        let (a, b) = (net(&k, &quarter_cylinder()), net(&k, &plane_net_at_x(1.0)));
        let p = Vec3::new(1.0, 1.5, 2.0);
        let want = 3.0_f64.sqrt() - 1.5;
        let found = plane_and_nets_meet(&a, &b, Vec3::new(0.0, 0.0, 2.0), Vec3::Z, p)
            .unwrap()
            .unwrap();
        assert!(found >= want && found <= want + 1e-9, "{found} vs {want}");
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
