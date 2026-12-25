//! The knot lines of a drop surface across which its parameterisation is only
//! position-continuous, which a dropped UV curve turns a corner on (not upstream).
//!
//! Upstream: none. `SmSurface::DropCurve` (`source/SMLib/src/SmSurfaceDropLib.cpp`) does
//! not look at the surface's knots.
//!
//! | Rust          | Upstream |
//! |---------------|----------|
//! | [`KnotLines`] | none     |
//!
//! **Why.** Across a knot of multiplicity at least the degree a B-spline surface is only
//! `C0`: `S_u` (or `S_v`) may jump there, as it does at the sections of a loft and where a
//! surface was extended past its end. The UV curve of a smooth 3D curve solves
//! `S_u u' + S_v v' = C'` on the tangent plane, so where `S_u` jumps `u'` jumps with it:
//! the UV curve has a corner on the line, although its image on the surface is smooth.
//! `DropCurve` builds the UV curve from cubic pieces that share their end tangents. A
//! piece with the line inside it, or with an end a rounding error past it, takes one end
//! tangent from each side of the line and has to turn the corner inside itself: a notch a
//! fraction of the tolerance deep, with a radius of curvature far below the curve's.
//!
//! **The lines.** For a B-spline surface, every interior knot of multiplicity at least
//! the degree in its direction that lies inside the drop domain by more than the
//! parameter zero. A procedural blend has the lines of its net, the B-spline surface it is
//! evaluated as wherever the net's certified bound meets the caller's tolerance
//! ([`crate::surface::procedural_blend::NetScope`]). A round's net can be `C0` there
//! (#25729: a foot round on a lofted part, whose net's `S_u` turns 0.2 degrees across a
//! knot of full multiplicity). Where the blend answers from its definition a line whose
//! two sides agree is no line to [`KnotLines::settle`], which leaves a point where it is. No
//! other kind is given lines by [`KnotLines::of`]: an analytic surface is evaluated from
//! its definition, which has no such line.
//!
//! **In the marcher.** Where the surface/surface trace stalls beside a line across which
//! a first derivative jumps, the curve turns a corner on it ([`KnotLines::of_trace`],
//! `intersect::surface_intersector`, `corner_at_stall`; #18488). There a surface of
//! extrusion has the lines of its B-spline base, whose knots in the profile's direction
//! are the profile's, and a surface of revolution the base's lines in the profile's
//! direction only: the base's knots in the sweep direction are those of its circle's
//! arcs, not the surface's. The marcher takes only the lines where a derivative jumps
//! ([`KnotLines::jumps_at`]); "Smooth lines only" below is the drop's rule.
//!
//! **On a line.** A parameter within the kernel's parameter zero ([`EFF_ZERO_PARAM`]) of
//! a knot, relative to the surface's knot range in that direction, is the knot, the nearest
//! where two are that close ([`KnotLines::settle`]): only at the knot itself do the
//! surface's evaluators answer from the side asked for, and a piece shorter than that has no second derivative left
//! in double precision. The point moves by at most that zero times `|S_u|` (or `|S_v|`),
//! which the drop's measured deviation includes.
//!
//! **Smooth lines only.** A point is put on a line only where the surface is smooth
//! across it there: its unit normals on the two sides agree within one degree, the angle
//! within which `SmSurface::CalculateContinuities` reads a knot line as `G1`. Across
//! such a line only the parameterisation changes, and the corner above is the whole of
//! it. Across a crease the drop itself is not continuous (the points of a wedge all drop
//! onto the crease), the UV curve runs along the line for a stretch, and nothing here is
//! derived for it: a drop point on a crease is left where it is, as upstream's.
//!
//! **Where a derivative jumps.** A point is also left where it is where the first
//! derivatives of the two sides agree (to [`JUMP`]): the surface is `C1` there (a
//! rational circle's double knots), the UV curve turns no corner, and the pieces share
//! their tangent as upstream's.
//!
//! Deviations: not upstream. No recursion.

use crate::error::{ignored, Result};
use crate::geom::extent2d::{Extent2d, SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{EFF_ZERO_PARAM, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::surface::p1::evaluate_1st_derivatives;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;

/// First partial derivatives of `surface` at `uv` from `(u_side, v_side)`, honouring sides on
/// [`SurfaceKind::OffsetSurface`] via [`OffsetSurface::evaluate_on_sides`] (whereas
/// [`Surface::evaluate`] uses `DEFAULT_BASE_SIDES` on an offset surface).
pub(crate) fn evaluate_1st_derivatives_on_sides(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    u_side: Side,
    v_side: Side,
) -> Result<(Point3, Vec3, Vec3)> {
    if let SurfaceKind::OffsetSurface(offset) = surface.kind() {
        let flags = EvaluateFlags {
            u_side,
            v_side,
            only_upper_half: true,
            non_zero_tangents: true,
        };
        let m = offset.evaluate_on_sides(k, uv, 1, 1, flags)?;
        let get = |i: usize, j: usize| {
            m.get(i).and_then(|row| row.get(j)).copied().ok_or_else(|| {
                crate::error::SolidError::invalid_input(
                    "intersect::surface_drop_lib::knot_lines::evaluate_1st_derivatives_on_sides",
                    "offset evaluation matrix missing first derivative",
                )
            })
        };
        return Ok((get(0, 0)?, get(1, 0)?, get(0, 1)?));
    }
    evaluate_1st_derivatives(k, surface, uv, u_side, v_side)
}

/// The cosine of one degree: the surface is smooth across a knot line where its normals
/// on the two sides agree within that angle (`SmSurface::CalculateContinuities`' limit
/// for a `G1` knot line).
const SMOOTH_COSINE: f64 = 0.999_847_695_156_391_3;

/// A first derivative jumps across a knot line where its two sides differ by more than
/// this fraction of the longer one ([`EFF_ZERO_SQRT`]). Below it the UV curve's corner is
/// under a millionth of a radian, which no piece can turn into a small radius, and the
/// two sides are one: a rational circle's double knots, across which the surface is `C1`.
const JUMP: f64 = EFF_ZERO_SQRT;

/// Whether the two sides `a` and `b` of a first derivative at a knot differ by more than
/// [`JUMP`] of the longer. The drop asks it of the surface's partials across a knot line
/// ([`KnotLines::settle`]) and of the dropped curve's derivative at a knot of its own (`p3`'s
/// span walk).
#[must_use]
pub(crate) fn derivative_jumps(a: Vec3, b: Vec3) -> bool {
    (a - b).length() > JUMP * a.length().max(b.length())
}

/// One knot line: the direction whose parameter is constant along it, and that knot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnotLine {
    /// [`SurfParamType::U`] for a line `u = knot`, [`SurfParamType::V`] for `v = knot`.
    pub direction: SurfParamType,
    /// The knot.
    pub knot: f64,
}

impl KnotLine {
    /// How far `uv` is past the line in its direction: negative before the knot, zero on
    /// it.
    #[must_use]
    pub fn offset(&self, uv: Point2) -> f64 {
        if self.direction == SurfParamType::U {
            uv.x - self.knot
        } else {
            uv.y - self.knot
        }
    }

    /// Fraction of a straight step before reaching a line between `from` and `to`.
    pub(crate) fn fraction(&self, from: Point2, to: Point2) -> f64 {
        let a = self.offset(from);
        a / (a - self.offset(to))
    }

    /// `uv` with its parameter in this line's direction put on the knot.
    #[must_use]
    pub fn put_on(&self, uv: Point2) -> Point2 {
        if self.direction == SurfParamType::U {
            Point2::new(self.knot, uv.y)
        } else {
            Point2::new(uv.x, self.knot)
        }
    }

    /// Whether a first derivative of `surface` jumps across this line at `uv` (put on the
    /// line): its two sides differ by more than [`JUMP`] of the longer one, as in
    /// [`KnotLines::settle`] (#18488). Where a side cannot be evaluated, nothing is known to
    /// jump.
    ///
    /// # Errors
    ///
    /// [`crate::error::SolidError::Unported`] and cancellation from the evaluations.
    pub fn jumps_at(&self, k: &Kernel, surface: &Surface, uv: Point2) -> Result<bool> {
        let on = self.put_on(uv);
        let across = if self.direction == SurfParamType::U {
            (Side::Right, Side::Left)
        } else {
            (Side::Left, Side::Right)
        };
        let ahead = ignored(evaluate_1st_derivatives_on_sides(
            k,
            surface,
            on,
            Side::Left,
            Side::Left,
        ))?;
        let behind = ignored(evaluate_1st_derivatives_on_sides(
            k, surface, on, across.0, across.1,
        ))?;
        Ok(ahead.zip(behind).is_some_and(|((_, au, av), (_, bu, bv))| {
            derivative_jumps(au, bu) || derivative_jumps(av, bv)
        }))
    }
}

/// The knot of `knots` nearest to `x`, of those within `zero` of it. Two lines can be nearer
/// each other than the parameter zero (tangency-labs/solidcraft#38296): a point on one of them
/// is within it of both, and is on its own.
fn nearest_knot(x: f64, knots: &[f64], zero: f64) -> Option<f64> {
    knots
        .iter()
        .copied()
        .filter(|&knot| (x - knot).abs() <= zero)
        .min_by(|a, b| (x - a).abs().total_cmp(&(x - b).abs()))
}

/// The `C0` knot lines of a drop surface inside its drop domain (module docs), with the
/// parameter zero of each direction.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KnotLines {
    /// The `u = knot` lines, ascending.
    u: Vec<f64>,
    /// The `v = knot` lines, ascending.
    v: Vec<f64>,
    /// The parameter zero in u and in v.
    zero: [f64; 2],
}

impl KnotLines {
    /// No lines: the drop of a surface without `C0` knot lines.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            u: Vec::new(),
            v: Vec::new(),
            zero: [0.0; 2],
        }
    }

    /// The lines of `surface` inside `uv_domain` (module docs).
    ///
    /// # Errors
    ///
    /// Those of the surface's knots (a B-spline surface without its NURB).
    pub fn of(surface: &Surface, uv_domain: &Extent2d) -> Result<Self> {
        Self::of_with_offset(surface, uv_domain, true)
    }

    /// [`KnotLines::of`], including `OffsetSurface` knot lines only when `include_offset` is true.
    pub(crate) fn of_with_offset(
        surface: &Surface,
        uv_domain: &Extent2d,
        include_offset: bool,
    ) -> Result<Self> {
        Self::of_with_kernel(None, surface, uv_domain, include_offset)
    }

    pub(crate) fn for_crossing(
        k: &Kernel,
        surface: &Surface,
        uv_domain: &Extent2d,
    ) -> Result<Self> {
        Self::of_with_kernel(Some(k), surface, uv_domain, false)
    }

    fn of_with_kernel(
        k: Option<&Kernel>,
        surface: &Surface,
        uv_domain: &Extent2d,
        include_offset: bool,
    ) -> Result<Self> {
        match surface.kind() {
            SurfaceKind::BSpline(b) => Self::of_net(k, b, uv_domain),
            SurfaceKind::ProceduralBlend(p) => Self::of_net(k, p.net(), uv_domain),
            SurfaceKind::OffsetSurface(o) if include_offset => {
                Self::of_offset(k, o, uv_domain, false, 0)
            }
            _ => Ok(Self::none()),
        }
    }

    /// The lines of `surface` inside `uv_domain` where a surface/surface trace may turn a
    /// corner (module docs): those of [`KnotLines::of`]; for a surface of extrusion those
    /// of its B-spline base, from which it is evaluated; for a surface of revolution those
    /// of its base in the profile's direction (#18488); for an offset surface those of its
    /// base (and extended base) plus any base-domain boundary strictly inside `uv_domain`
    /// where extension joins the base (#36079).
    ///
    /// # Errors
    ///
    /// As [`KnotLines::of`], and those of making a revolution's base NURB.
    pub fn of_trace(k: &Kernel, surface: &Surface, uv_domain: &Extent2d) -> Result<Self> {
        Self::of_trace_with_offset(k, surface, uv_domain, true)
    }

    /// [`KnotLines::of_trace`], including `OffsetSurface` knot lines (and extension boundaries)
    /// only when `include_offset` is true.
    pub(crate) fn of_trace_with_offset(
        k: &Kernel,
        surface: &Surface,
        uv_domain: &Extent2d,
        include_offset: bool,
    ) -> Result<Self> {
        match surface.kind() {
            SurfaceKind::SurfOfExtrusion(e) => Self::of_net(None, e.base(), uv_domain),
            SurfaceKind::SurfOfRevolution(r) => {
                let mut lines = Self::of_net(None, surface.analytic_base_with_nurb(k)?, uv_domain)?;
                // the sweep circle's arc ends are no lines of the surface: a line there,
                // the nearest ahead, would hide the profile's (`ahead_within_zero`); the
                // profile runs in v, or in u with `swap_uv` (`gen_dir_param_extent`)
                if r.swap_uv() {
                    lines.v.clear();
                } else {
                    lines.u.clear();
                }
                Ok(lines)
            }
            SurfaceKind::OffsetSurface(o) if include_offset => {
                Self::of_offset(Some(k), o, uv_domain, true, 0)
            }
            SurfaceKind::OffsetSurface(_) => Ok(Self::none()),
            _ => Self::of_with_offset(surface, uv_domain, include_offset),
        }
    }

    /// `C0` knot lines of an offset surface inside `uv_domain`: those of its base and
    /// extended base surfaces, plus the non-periodic, non-singular natural-domain boundaries
    /// of the base that lie strictly inside `uv_domain` when the offset may extend past them.
    fn of_offset(
        k: Option<&Kernel>,
        offset: &OffsetSurface,
        uv_domain: &Extent2d,
        for_trace: bool,
        depth: usize,
    ) -> Result<Self> {
        if depth >= 2 {
            return Ok(Self::none());
        }
        let base = offset.base_surface();
        let mut lines = if let (true, Some(kernel)) = (for_trace, k) {
            match base.kind() {
                SurfaceKind::OffsetSurface(inner) => {
                    Self::of_offset(k, inner, uv_domain, true, depth + 1)?
                }
                _ => Self::of_trace(kernel, base, uv_domain)?,
            }
        } else {
            match base.kind() {
                SurfaceKind::OffsetSurface(inner) => {
                    Self::of_offset(k, inner, uv_domain, false, depth + 1)?
                }
                _ => Self::of_with_kernel(k, base, uv_domain, true)?,
            }
        };
        let ext_lines = offset.with_extended_base_surface(|ext| match ext {
            Some(s) => Self::of_with_kernel(k, s, uv_domain, true).map(Some),
            None => Ok(None),
        })?;
        let has_ext = ext_lines.is_some();
        if let Some(ext) = ext_lines {
            lines.merge(ext);
        }
        let (allow_ext, periodic, singularities) = offset.extension_boundary_info(k)?;
        if allow_ext || has_ext {
            let base_dom = match k {
                Some(kernel) => ignored(base.natural_uv_domain_with_nurb(kernel))?,
                None => Some(base.natural_uv_domain_if_built()),
            };
            if let Some(base_dom) = base_dom {
                if base_dom.is_bounded() {
                    let u_ivl = uv_domain.u_interval();
                    let v_ivl = uv_domain.v_interval();
                    let u_span = base_dom.u_interval().length().max(u_ivl.length()).max(1.0);
                    let v_span = base_dom.v_interval().length().max(v_ivl.length()).max(1.0);
                    let zero_u = lines.zero[0].max(EFF_ZERO_PARAM * u_span);
                    let zero_v = lines.zero[1].max(EFF_ZERO_PARAM * v_span);
                    lines.zero[0] = zero_u;
                    lines.zero[1] = zero_v;
                    if !periodic[0] {
                        if (singularities & SS_UMIN) == 0 {
                            let ku = base_dom.min().x;
                            if ku > u_ivl.min() + zero_u && ku < u_ivl.max() - zero_u {
                                lines.u.push(ku);
                            }
                        }
                        if (singularities & SS_UMAX) == 0 {
                            let ku = base_dom.max().x;
                            if ku > u_ivl.min() + zero_u && ku < u_ivl.max() - zero_u {
                                lines.u.push(ku);
                            }
                        }
                    }
                    if !periodic[1] {
                        if (singularities & SS_VMIN) == 0 {
                            let kv = base_dom.min().y;
                            if kv > v_ivl.min() + zero_v && kv < v_ivl.max() - zero_v {
                                lines.v.push(kv);
                            }
                        }
                        if (singularities & SS_VMAX) == 0 {
                            let kv = base_dom.max().y;
                            if kv > v_ivl.min() + zero_v && kv < v_ivl.max() - zero_v {
                                lines.v.push(kv);
                            }
                        }
                    }
                    lines.dedup_sorted();
                }
            }
        }
        Ok(lines)
    }

    fn merge(&mut self, other: Self) {
        self.u.extend(other.u);
        self.v.extend(other.v);
        self.zero[0] = self.zero[0].max(other.zero[0]);
        self.zero[1] = self.zero[1].max(other.zero[1]);
        self.dedup_sorted();
    }

    fn dedup_sorted(&mut self) {
        for (knots, zero) in [(&mut self.u, self.zero[0]), (&mut self.v, self.zero[1])] {
            knots.sort_by(f64::total_cmp);
            let mut out: Vec<f64> = Vec::new();
            for &val in knots.iter() {
                if out.last().is_none_or(|&prev| val - prev > zero) {
                    out.push(val);
                }
            }
            *knots = out;
        }
    }

    /// The lines of the B-spline surface `b` inside `uv_domain`.
    fn of_net(k: Option<&Kernel>, b: &BSplineSurface, uv_domain: &Extent2d) -> Result<Self> {
        const OP: &str = "intersect::surface_drop_lib::knot_lines::KnotLines::of_net";
        let poll = || k.map_or(Ok(()), |kernel| kernel.check_cancelled(OP));
        let mut lines = Self::none();
        for (direction, inside) in [
            (SurfParamType::U, uv_domain.u_interval()),
            (SurfParamType::V, uv_domain.v_interval()),
        ] {
            poll()?;
            let (knots, multiplicities) = b.knots(direction, None)?;
            let degree = b.degree(direction);
            let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
                continue;
            };
            let zero = EFF_ZERO_PARAM * (last - first);
            let mut found = Vec::new();
            for (i, (&knot, &multiplicity)) in knots.iter().zip(&multiplicities).enumerate() {
                if i % 256 == 0 {
                    poll()?;
                }
                if multiplicity >= degree
                    && knot > first
                    && knot < last
                    && knot > inside.min() + zero
                    && knot < inside.max() - zero
                {
                    found.push(knot);
                }
            }
            if direction == SurfParamType::U {
                lines.u = found;
                lines.zero[0] = zero;
            } else {
                lines.v = found;
                lines.zero[1] = zero;
            }
        }
        Ok(lines)
    }

    /// `uv` put on the nearest line of each direction within the parameter zero of it, where
    /// `surface` is smooth across it and a first derivative jumps (module docs), and whether it
    /// is then on a `u = knot` line and on a `v = knot` line. Across a crease, where the two sides'
    /// derivatives agree, or where the surface cannot be evaluated, `uv` keeps its
    /// parameter and is on no line.
    ///
    /// # Errors
    ///
    /// [`crate::error::SolidError::Unported`] and cancellation from the normals.
    pub fn settle(&self, k: &Kernel, surface: &Surface, uv: Point2) -> Result<(Point2, [bool; 2])> {
        let near = self.on_lines(uv);
        let [mut on_u_line, mut on_v_line] = self.lines_through(near);
        if !(on_u_line || on_v_line) {
            return Ok((uv, [false; 2]));
        }
        // the unit normal and the first derivatives from the sides given
        let side = |u_side, v_side| -> Result<Option<(Vec3, Vec3, Vec3)>> {
            let normal = ignored(surface.evaluate_normal(k, near, u_side, v_side))?;
            let derivatives = ignored(evaluate_1st_derivatives_on_sides(
                k, surface, near, u_side, v_side,
            ))?;
            Ok(normal
                .zip(derivatives)
                .map(|(normal, (_, du, dv))| (normal, du, dv)))
        };
        let ahead = side(Side::Left, Side::Left)?;
        // smooth across the line, and a first derivative that jumps there
        let turns_a_corner = |behind: Option<(Vec3, Vec3, Vec3)>| {
            ahead.zip(behind).is_some_and(|(a, b)| {
                a.0.dot(b.0) >= SMOOTH_COSINE
                    && (derivative_jumps(a.1, b.1) || derivative_jumps(a.2, b.2))
            })
        };
        on_u_line = on_u_line && turns_a_corner(side(Side::Right, Side::Left)?);
        on_v_line = on_v_line && turns_a_corner(side(Side::Left, Side::Right)?);
        let settled = Point2::new(
            if on_u_line { near.x } else { uv.x },
            if on_v_line { near.y } else { uv.y },
        );
        Ok((settled, [on_u_line, on_v_line]))
    }

    /// Whether `uv` is within the parameter zero of `line`.
    #[must_use]
    pub fn is_within_zero(&self, line: KnotLine, uv: Point2) -> bool {
        let zero = if line.direction == SurfParamType::U {
            self.zero[0]
        } else {
            self.zero[1]
        };
        line.offset(uv).abs() <= zero
    }

    /// `uv` with each parameter within the parameter zero of a line put on the nearest one.
    #[must_use]
    fn on_lines(&self, uv: Point2) -> Point2 {
        let put = |x: f64, knots: &[f64], zero: f64| nearest_knot(x, knots, zero).unwrap_or(x);
        Point2::new(
            put(uv.x, &self.u, self.zero[0]),
            put(uv.y, &self.v, self.zero[1]),
        )
    }

    /// Whether `uv` is exactly on a `u = knot` line and on a `v = knot` line.
    fn lines_through(&self, uv: Point2) -> [bool; 2] {
        [self.u.contains(&uv.x), self.v.contains(&uv.y)]
    }

    /// Whether this surface has no interior `C0` knot lines in the domain.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.u.is_empty() && self.v.is_empty()
    }

    /// Parameter zero for `direction` (`EFF_ZERO_PARAM` times the surface's knot range).
    #[must_use]
    pub fn zero(&self, direction: SurfParamType) -> f64 {
        if direction == SurfParamType::U {
            self.zero[0]
        } else {
            self.zero[1]
        }
    }

    /// The nearest `u = knot` and `v = knot` lines within parameter zero of `uv`.
    #[must_use]
    pub fn within_zero(&self, uv: Point2) -> [Option<KnotLine>; 2] {
        let find = |direction: SurfParamType, x: f64, knots: &[f64], zero: f64| {
            nearest_knot(x, knots, zero).map(|knot| KnotLine { direction, knot })
        };
        [
            find(SurfParamType::U, uv.x, &self.u, self.zero[0]),
            find(SurfParamType::V, uv.y, &self.v, self.zero[1]),
        ]
    }

    /// All lines with `a` strictly outside parameter zero on one side and `b` strictly on the
    /// other side, sorted by ascending fraction along the straight step from `a` to `b`.
    ///
    /// A point `a` already within parameter zero of a knot line is on that line, not approaching
    /// it from the other side, so departing steps from a knot line are not clipped back onto it.
    #[must_use]
    pub fn crossed_sorted(&self, a: Point2, b: Point2) -> Vec<(f64, KnotLine)> {
        let mut out = Vec::new();
        for (direction, knots, from, to, zero) in [
            (SurfParamType::U, &self.u, a.x, b.x, self.zero[0]),
            (SurfParamType::V, &self.v, a.y, b.y, self.zero[1]),
        ] {
            for &knot in knots {
                let separates =
                    (from < knot - zero && knot < to) || (to < knot && knot < from - zero);
                if !separates {
                    continue;
                }
                let fraction = (knot - from) / (to - from);
                if fraction.is_finite() {
                    out.push((fraction, KnotLine { direction, knot }));
                }
            }
        }
        out.sort_by(|(fa, _), (fb, _)| fa.total_cmp(fb));
        out
    }

    /// The line with `a` and `b` strictly on its two sides that the straight step from
    /// `a` to `b` reaches first; `None` when no line separates them (a point on a line is
    /// on neither side of it).
    #[must_use]
    pub fn crossed(&self, a: Point2, b: Point2) -> Option<KnotLine> {
        self.crossed_lines(a, b, false)
            .min_by(|x, y| x.fraction(a, b).total_cmp(&y.fraction(a, b)))
    }

    /// Lines inside a UV step, optionally including a line at the arriving point. Search
    /// the sorted knot lists so the work of a short step scales with the lines it reaches.
    pub(crate) fn crossed_lines(
        &self,
        a: Point2,
        b: Point2,
        include_arrival: bool,
    ) -> impl Iterator<Item = KnotLine> + '_ {
        [
            (SurfParamType::U, &self.u, a.x, b.x),
            (SurfParamType::V, &self.v, a.y, b.y),
        ]
        .into_iter()
        .flat_map(move |(direction, knots, from, to)| {
            let include_lo = include_arrival && to < from;
            let include_hi = include_arrival && from < to;
            let (min, max) = (from.min(to), from.max(to));
            let lo = knots.partition_point(|&x| x < min || (!include_lo && x == min));
            let hi = knots.partition_point(|&x| x < max || (include_hi && x == max));
            knots
                .get(lo..hi)
                .unwrap_or_default()
                .iter()
                .map(move |&knot| KnotLine { direction, knot })
        })
    }

    /// The line within the parameter zero of `from` ([`KnotLines::is_within_zero`]) that a
    /// trace at `from` with the UV tangent `along` heads for: `from` strictly before it
    /// and `along` pointing at it. The line a trace that stalls at `from` stalls beside
    /// (#18488); the nearest when two are that close.
    #[must_use]
    pub fn ahead_within_zero(&self, from: Point2, along: Vec2) -> Option<KnotLine> {
        self.ahead_within(from, along, self.zero)
    }

    /// The line within `reach` (in u for a `u = knot` line, in v for a `v = knot` line)
    /// of `from` that a curve at `from` with the UV tangent `along` heads for: `from`
    /// strictly before it and `along` pointing at it; the nearest when two are that close.
    /// [`KnotLines::ahead_within_zero`] with the parameter zero as the reach; the drop's
    /// span walk asks it with a share of its UV tolerances (`p3`'s `knot_beside_line`).
    #[must_use]
    pub fn ahead_within(&self, from: Point2, along: Vec2, reach: [f64; 2]) -> Option<KnotLine> {
        let mut nearest: Option<KnotLine> = None;
        for (direction, knots, x, dx, reach) in [
            (SurfParamType::U, &self.u, from.x, along.x, reach[0]),
            (SurfParamType::V, &self.v, from.y, along.y, reach[1]),
        ] {
            for &knot in knots {
                let line = KnotLine { direction, knot };
                let ahead = (x < knot && dx > 0.0) || (x > knot && dx < 0.0);
                if ahead
                    && line.offset(from).abs() <= reach
                    && nearest.is_none_or(|n| line.offset(from).abs() < n.offset(from).abs())
                {
                    nearest = Some(line);
                }
            }
        }
        nearest
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector2d::Vec2;
    use crate::math::det;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::plane::Plane;

    /// A patch over `[0, 4] x [0, 2]`, cubic in u with the knot 1 three times (a `C0`
    /// line) and the knot 2 once (smooth), quadratic in v with the knot 1 twice (a `C0`
    /// line). With `jump`, `Su` doubles across `u = 1` and `Sv` across `v = 1`; without,
    /// both are the same on the two sides. Its net is the plane `z = 0` folded about the
    /// control points' row on `u = 1` (`x = 3`): each side rises `fold_degrees` from the
    /// plane, so the normals on the two sides of that line are twice that apart.
    fn patch(fold_degrees: f64, jump: bool) -> Surface {
        Surface::from(patch_net(fold_degrees, jump))
    }

    /// [`patch`]'s B-spline surface.
    fn patch_net(fold_degrees: f64, jump: bool) -> BSplineSurface {
        let rise = det::tan(fold_degrees.to_radians());
        let step = if jump { 2.0 } else { 1.0 };
        let net: Vec<Vec<CPoint>> = (0..8_i32)
            .map(|i| {
                let x = f64::from(i.min(3)) + step * f64::from((i - 3).max(0));
                (0..5_i32)
                    .map(|j| {
                        let y = f64::from(j.min(2)) + step * f64::from((j - 2).max(0));
                        CPoint::new(x, y, rise * (x - 3.0).abs(), NOW)
                    })
                    .collect()
            })
            .collect();
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 4.0, 4.0, 4.0, 4.0];
        let v = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        BSplineSurface::from_data(7, 4, 3, 2, 11, 7, &net, &u, &v).unwrap()
    }

    /// #25729: a procedural blend has the lines of its net. Here its net is [`patch`]
    /// folded just under half a degree a side, with `Su` doubling across `u = 1`; its
    /// definition is a round between two squares that the net does not follow, so the
    /// net, not the definition, answers only inside a net scope. There a point 3e-10 before
    /// the `u = 1` line (as far as the foot round's crease ended before its net's line) is
    /// put on it, as on the net itself. In an exact scope the net does not answer, and
    /// the point keeps its parameter.
    #[test]
    fn a_procedural_blend_has_the_lines_of_its_net() {
        use crate::geom::vector3d::Point3;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::surface::procedural_blend::{BlendDefinitionInput, NetScope, ProceduralBlend};
        let k = Kernel::default();
        let whole = Extent2d::from_bounds(0.0, 0.0, 4.0, 2.0);
        let square = |z: f64| {
            Surface::from(
                BSplineSurface::create_bilinear_surface(
                    Point3::new(0.0, 0.0, z),
                    Point3::new(10.0, 0.0, z),
                    Point3::new(0.0, 10.0, z),
                    Point3::new(10.0, 10.0, z),
                )
                .unwrap(),
            )
        };
        let line =
            || BSplineCurve::create_line_segment(3, Point3::new(0.0, 0.0, 0.0), Point3::X).unwrap();
        let (s0, s1) = (square(0.0), square(1.0));
        let (leader, seed0, seed1) = (line(), line(), line());
        let input = BlendDefinitionInput {
            supports: [&s0, &s1],
            sides: [1.0, -1.0],
            offsets: [2.0, 2.0],
            law: None,
            order: 1,
            thumbweight: 0.0,
            leader: &leader,
            seeds: [&seed0, &seed1],
            bound: 1e-6,
            chamfer: None,
        };
        let blend = Surface::from(
            ProceduralBlend::create(&k, &patch_net(0.499, true), &input, |_, w| w < 1.0).unwrap(),
        );
        let lines = KnotLines::of(&blend, &whole).unwrap();
        assert_eq!(lines, KnotLines::of(&patch(0.499, true), &whole).unwrap());
        assert_eq!(
            (lines.u.as_slice(), lines.v.as_slice()),
            (&[1.0][..], &[1.0][..])
        );

        let near = Point2::new(1.0 - 3.0e-10, 0.25);
        {
            let _scope = NetScope::new(&k);
            let (settled, on) = lines.settle(&k, &blend, near).unwrap();
            assert_eq!((settled.x, settled.y, on), (1.0, 0.25, [true, false]));
        }
        let _exact = NetScope::exact(&k);
        assert_eq!(lines.settle(&k, &blend, near).unwrap(), (near, [false; 2]));
    }

    const U_LINE: KnotLine = KnotLine {
        direction: SurfParamType::U,
        knot: 1.0,
    };
    const V_LINE: KnotLine = KnotLine {
        direction: SurfParamType::V,
        knot: 1.0,
    };

    #[test]
    fn knot_line_collection_polls_cancellation() {
        let mut k = Kernel::default();
        k.set_cancel_token(crate::kernel::CancelToken::after_polls(2));
        let domain = Extent2d::from_bounds(0.0, 0.0, 4.0, 2.0);
        assert!(matches!(
            KnotLines::for_crossing(&k, &patch(0.0, true), &domain),
            Err(crate::error::SolidError::Cancelled { .. })
        ));
    }

    /// The lines are the interior knots of multiplicity at least the degree, inside the
    /// drop domain; a parameter within the parameter zero of one (1.2e-8 of the knot
    /// range) is put on it, and one past that is not.
    #[test]
    fn the_lines_are_the_c0_knots_inside_the_domain() {
        let k = Kernel::default();
        let whole = Extent2d::from_bounds(0.0, 0.0, 4.0, 2.0);
        let flat = patch(0.0, true);
        let lines = KnotLines::of(&flat, &whole).unwrap();
        assert_eq!(lines.u, vec![1.0]);
        assert_eq!(lines.v, vec![1.0]);

        let near = Point2::new(1.0 + 4.0e-8, 1.0 - 2.0e-8);
        let (settled, on) = lines.settle(&k, &flat, near).unwrap();
        assert_eq!((settled.x, settled.y, on), (1.0, 1.0, [true, true]));
        let off = Point2::new(1.0 + 6.0e-8, 2.0 - 1.0e-9);
        assert_eq!(lines.settle(&k, &flat, off).unwrap(), (off, [false; 2]));
        let on_u = Point2::new(1.0, 0.3);
        assert_eq!(
            lines.settle(&k, &flat, on_u).unwrap(),
            (on_u, [true, false])
        );
        assert!(lines.is_within_zero(U_LINE, near));
        assert!(!lines.is_within_zero(U_LINE, off));

        // a domain that ends on the u line has only the v line; no other kind has lines
        let part = Extent2d::from_bounds(1.0, 0.0, 4.0, 2.0);
        let lines = KnotLines::of(&flat, &part).unwrap();
        assert_eq!((lines.u.len(), lines.v.len()), (0, 1));
        let plane = Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &whole,
        ));
        assert_eq!(KnotLines::of(&plane, &whole).unwrap(), KnotLines::none());
    }

    /// #38296: two `v` lines 2e-8 apart, under the parameter zero (1.2e-8 of the knot range 2,
    /// 2.4e-8). A point on either is on that one, and a point between them on the nearer. The
    /// sheet is flat, `x = u`, and `y` rises by 1, 5 and 3 per `v` before, between and after the
    /// lines, so a derivative jumps across both.
    #[test]
    fn a_point_near_two_lines_is_put_on_the_nearer() {
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let k = Kernel::default();
        let (v1, v2) = (1.0, 1.0 + 2.0e-8);
        let y2 = 1.0 + 1.0e-7;
        let ys = [0.0, 0.5, 1.0, 1.0 + 0.5e-7, y2, y2 + 1.5, y2 + 3.0];
        let rows: Vec<Vec<CPoint>> = [0.0, 1.0]
            .iter()
            .map(|&x| ys.iter().map(|&y| CPoint::new(x, y, 0.0, NOW)).collect())
            .collect();
        let v = vec![0.0, 0.0, 0.0, v1, v1, v2, v2, 2.0, 2.0, 2.0];
        let net = NlSurface::new(rows, 1, 2, vec![0.0, 0.0, 1.0, 1.0], v).unwrap();
        let sheet = Surface::from(BSplineSurface::from_nurb(net, false));
        let lines = KnotLines::of(&sheet, &Extent2d::from_bounds(0.0, 0.0, 1.0, 2.0)).unwrap();
        assert_eq!(lines.v, vec![v1, v2]);
        for (at, knot) in [
            (v1, v1),
            (v2, v2),
            (1.0 + 0.5e-8, v1),
            (1.0 + 1.5e-8, v2),
            (1.0 - 1.0e-8, v1),
            (1.0 + 3.0e-8, v2),
        ] {
            let uv = Point2::new(0.5, at);
            let (settled, on) = lines.settle(&k, &sheet, uv).unwrap();
            assert_eq!(
                (settled.x, settled.y, on),
                (0.5, knot, [false, true]),
                "{at}"
            );
            let direction = SurfParamType::V;
            assert_eq!(
                lines.within_zero(uv),
                [None, Some(KnotLine { direction, knot })]
            );
        }
    }

    /// A point is put on a line only where the surface is smooth across it and a first
    /// derivative jumps. The patch folded about `u = 1` by just under half a degree a
    /// side (its normals there just under one degree apart) is smooth, and a point near
    /// that line is put on it. Folded by 2 degrees a side it is creased: the point keeps
    /// its parameter and is on no line, also when it is exactly on the knot. The `v = 1`
    /// line of the same patch stays flat and keeps its points. Where the derivatives of
    /// the two sides agree the surface is `C1` across its knot lines, and a point is on
    /// none of them.
    #[test]
    fn a_point_is_put_on_a_line_only_where_the_surface_turns_the_uv_curve() {
        let k = Kernel::default();
        let whole = Extent2d::from_bounds(0.0, 0.0, 4.0, 2.0);
        let near = Point2::new(1.0 - 3.0e-8, 1.0 + 1.0e-8);
        let exact = Point2::new(1.0, 0.25);
        for (fold_degrees, smooth) in [(0.0, true), (0.499, true), (2.0, false)] {
            let surface = patch(fold_degrees, true);
            let lines = KnotLines::of(&surface, &whole).unwrap();
            let (settled, on) = lines.settle(&k, &surface, near).unwrap();
            let want_u = if smooth { 1.0 } else { near.x };
            assert_eq!(
                (settled.x, settled.y, on),
                (want_u, 1.0, [smooth, true]),
                "folded {fold_degrees}"
            );
            assert_eq!(
                lines.settle(&k, &surface, exact).unwrap(),
                (exact, [smooth, false]),
                "folded {fold_degrees}"
            );
        }
        let c1 = patch(0.0, false);
        let lines = KnotLines::of(&c1, &whole).unwrap();
        assert_eq!((lines.u.len(), lines.v.len()), (1, 1));
        assert_eq!(lines.settle(&k, &c1, near).unwrap(), (near, [false; 2]));
        assert_eq!(lines.settle(&k, &c1, exact).unwrap(), (exact, [false; 2]));
    }

    /// A step crosses the line its two ends are strictly on the two sides of, the first
    /// one it reaches; an end on a line is on neither side of it.
    #[test]
    fn a_step_crosses_the_first_line_between_its_ends() {
        let whole = Extent2d::from_bounds(0.0, 0.0, 4.0, 2.0);
        let lines = KnotLines::of(&patch(0.0, true), &whole).unwrap();
        let step = |a: [f64; 2], b: [f64; 2]| {
            lines.crossed(Point2::new(a[0], a[1]), Point2::new(b[0], b[1]))
        };
        assert_eq!(step([0.5, 0.2], [3.0, 0.4]), Some(U_LINE));
        assert_eq!(step([3.0, 0.4], [0.5, 0.2]), Some(U_LINE));
        // both lines between the ends: u = 1 at a fifth of the way, v = 1 at half
        assert_eq!(step([0.5, 0.5], [3.0, 1.5]), Some(U_LINE));
        assert_eq!(step([0.9, 0.2], [1.4, 1.8]), Some(U_LINE));
        assert_eq!(step([0.2, 0.9], [1.8, 1.4]), Some(V_LINE));
        // the smooth knot u = 2 is no line, and an end on a line does not cross it
        assert_eq!(step([1.5, 0.2], [3.0, 0.4]), None);
        assert_eq!(step([1.0, 0.2], [3.0, 0.4]), None);
        assert_eq!(step([0.5, 0.2], [1.0, 0.4]), None);
        assert_eq!(U_LINE.offset(Point2::new(0.5, 7.0)), -0.5);
        assert_eq!(V_LINE.offset(Point2::new(7.0, 1.25)), 0.25);
    }

    /// The surface/surface trace turns a corner where it stalls beside a line across which
    /// a first derivative jumps (#18488). With `jump` one does across both lines of the
    /// patch, flat or folded; without, the patch is `C1` across them and nothing jumps. A
    /// trace stalls beside a line when its last point is within the parameter zero of it
    /// (4.8e-8 over the knot range 4) and heads for it; a point on the line, further from
    /// it, or heading away from it, stalls beside none.
    #[test]
    fn a_derivative_jumps_across_a_line_and_a_stalled_step_reaches_it() {
        let k = Kernel::default();
        let at = Point2::new(0.3, 0.6);
        assert_eq!(U_LINE.put_on(at), Point2::new(1.0, 0.6));
        assert_eq!(V_LINE.put_on(at), Point2::new(0.3, 1.0));
        for (fold_degrees, jump) in [(0.0, true), (2.0, true), (0.0, false)] {
            let surface = patch(fold_degrees, jump);
            for line in [U_LINE, V_LINE] {
                let jumps = line.jumps_at(&k, &surface, at).unwrap();
                assert_eq!(jumps, jump, "folded {fold_degrees}, {line:?}");
            }
        }

        let whole = Extent2d::from_bounds(0.0, 0.0, 4.0, 2.0);
        let flat = patch(0.0, true);
        let lines = KnotLines::of(&flat, &whole).unwrap();
        assert_eq!(KnotLines::of_trace(&k, &flat, &whole).unwrap(), lines);
        let p = |x: f64, y: f64| Point2::new(x, y);
        let ahead = |from: Point2, x: f64, y: f64| lines.ahead_within_zero(from, Vec2::new(x, y));
        assert_eq!(ahead(p(1.0 - 1e-9, 0.4), 1.0, 0.2), Some(U_LINE));
        assert_eq!(ahead(p(1.0 + 1e-9, 0.4), -1.0, 0.2), Some(U_LINE));
        assert_eq!(ahead(p(0.4, 1.0 - 1e-9), 0.0, 1.0), Some(V_LINE));
        // within the zero of both: the nearer
        assert_eq!(ahead(p(1.0 - 2e-9, 1.0 - 1e-9), 1.0, 1.0), Some(V_LINE));
        assert_eq!(ahead(p(1.0 - 1e-7, 0.4), 1.0, 0.0), None);
        assert_eq!(ahead(p(1.0, 0.4), 1.0, 0.0), None);
        assert_eq!(ahead(p(1.0 - 1e-9, 0.4), -1.0, 0.0), None);
        // a reach of its own in each direction: 1e-7 before u = 1 is within a u reach of
        // 1e-6, not within the same reach in v only
        let within =
            |from: Point2, reach: [f64; 2]| lines.ahead_within(from, Vec2::new(1.0, 0.0), reach);
        assert_eq!(within(p(1.0 - 1e-7, 0.4), [1e-6, 0.0]), Some(U_LINE));
        assert_eq!(within(p(1.0 - 1e-7, 0.4), [0.0, 1e-6]), None);
        assert_eq!(within(p(1.0 - 2e-6, 0.4), [1e-6, 1e-6]), None);
    }

    /// Issue #36079: an offset surface reports both its base surface's `C0` knot lines and
    /// any base natural-domain boundary strictly inside `uv_domain` when extension is
    /// allowed, and evaluates one-sided derivatives across both (including the extension
    /// seam) via `OffsetSurface::evaluate_on_sides`.
    #[test]
    fn offset_surface_reports_base_and_extension_knot_lines_with_sided_jumps() {
        let k = Kernel::default();
        let mut off = OffsetSurface::new(&k, 0.25, patch(0.0, true), true, 0).unwrap();
        off.set_allow_extension(true);
        let surface = Surface::from(off);

        let extended = Extent2d::from_bounds(0.0, -0.5, 4.0, 2.0);
        let lines = KnotLines::of_trace(&k, &surface, &extended).unwrap();
        assert_eq!(lines.u, vec![1.0]);
        assert_eq!(lines.v, vec![0.0, 1.0]);

        let at = Point2::new(0.3, 0.6);
        assert!(U_LINE.jumps_at(&k, &surface, at).unwrap());
        assert!(V_LINE.jumps_at(&k, &surface, at).unwrap());

        // On a curved patch (`z = 0.5 * v^2`, `S_vv = (0, 0, 1) != 0` at `v = 0`), the
        // offset's base side (`v > 0`, `Side::Left`) carries curvature `-d * k * S_v`, while
        // the linear extension (`v < 0`, `Side::Right`) has zero curvature: verify `dv_right`
        // matches the independently evaluated extension side (`v < 0`) and differs measurably
        // from `dv_left`.
        let curved_rows: Vec<Vec<CPoint>> = [0.0, 1.0, 2.0]
            .into_iter()
            .map(|u| {
                // Quadratic Bezier in v on [0, 2]: (v, 0.5 v^2) has control points
                // (0, 0), (1, 0), (2, 2).
                [(0.0, 0.0), (1.0, 0.0), (2.0, 2.0)]
                    .into_iter()
                    .map(|(y, z)| CPoint::new(u, y, z, NOW))
                    .collect()
            })
            .collect();
        let curved_base = Surface::from(
            BSplineSurface::from_data(
                2,
                2,
                2,
                2,
                5,
                5,
                &curved_rows,
                &[0.0, 0.0, 0.0, 2.0, 2.0, 2.0],
                &[0.0, 0.0, 0.0, 2.0, 2.0, 2.0],
            )
            .unwrap(),
        );
        let mut curved_off = OffsetSurface::new(&k, 0.4, curved_base, true, 0).unwrap();
        curved_off.set_allow_extension(true);
        let curved_surface = Surface::from(curved_off);

        let (p_left, _, dv_left) = evaluate_1st_derivatives_on_sides(
            &k,
            &curved_surface,
            Point2::new(0.5, 0.0),
            Side::Left,
            Side::Left,
        )
        .unwrap();
        let (p_right, _, dv_right) = evaluate_1st_derivatives_on_sides(
            &k,
            &curved_surface,
            Point2::new(0.5, 0.0),
            Side::Left,
            Side::Right,
        )
        .unwrap();
        let h = 1e-6;
        let p_ext = curved_surface
            .evaluate_point(&k, Point2::new(0.5, -h))
            .unwrap();
        let (_, _, dv_ext_inside) = evaluate_1st_derivatives_on_sides(
            &k,
            &curved_surface,
            Point2::new(0.5, -h),
            Side::Left,
            Side::Left,
        )
        .unwrap();
        let dv_fd = (p_right - p_ext) * (1.0 / h);
        assert!(p_left.distance(p_right) < 1e-10);
        assert!(
            (dv_right - dv_left).length() > 0.1,
            "curved base vs linear extension must have distinct v-derivatives: left={dv_left:?} right={dv_right:?}"
        );
        assert!(
            (dv_right - dv_ext_inside).length() < 1e-4,
            "extension-side derivative at v=0 ({dv_right:?}) must match extension interior ({dv_ext_inside:?})"
        );
        assert!(
            (dv_right - dv_fd).length() < 1e-4,
            "extension-side derivative at v=0 ({dv_right:?}) must match finite difference ({dv_fd:?})"
        );
    }
}
