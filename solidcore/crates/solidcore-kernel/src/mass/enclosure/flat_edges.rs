//! How far the area inside a flat face's trims can be from the area inside its edges (not
//! upstream).
//!
//! An edge's tolerance covers its trims (`docs/validity-and-tolerances.md` §5.2), so a trim's
//! image runs beside the edge's curve, not on it, and the area over the trims misses the strip
//! between the two, or has it twice. On a plane the difference is bounded by strips and corners:
//!
//! - The loop of the trims' images, with the straight lines that close it, and the loop of the
//!   edges' curves, joined at their vertices and seen along the plane's normal, are two closed
//!   curves in the plane. The areas they enclose, each point counted by its winding number,
//!   differ by the integral of the winding number of any surface swept from one to the other: at
//!   most by the area of that surface, and seeing it along the normal makes no area larger.
//! - **Strips.** An edge's curve `E(t)` and its trim's image `P(t)` have one parameter. The
//!   ruled surface `P + s (E - P)` has an area of at most
//!   `int |E - P| (|P'| + |E'|) / 2 dt`: its area vector is
//!   `((1 - s) P' + s E') x (E - P)`, integrated over `s` in `[0, 1]`.
//! - **Corners.** At a vertex what is left is a closed curve: from one trim's end over its edge's
//!   end, the vertex and the next edge's start to the next trim's start, and back along the
//!   line that closes the trims' loop. A cone over a closed curve of length `L` from a point of
//!   it has an area of at most `L^2 / 4`, as no point of the curve is farther than `L / 2` from
//!   the tip.
//!
//! Everything is enclosed. With `P = A / a` and `E = B / b` in homogeneous form,
//! `E - P = (B a - A b) / (a b)`, and on a knot piece of both curves the numerator is a polynomial:
//! its coefficients at a cell's middle, each enclosed after the difference is taken, bound it over
//! the cell with no remainder, and the weights are positive. A trim that is its edge's own image
//! then has a strip as wide as the rounding, on one cell a piece; enclosing the two curves apart
//! would leave the width of either enclosure. The edge's tolerance is not read, as it may come
//! from samples. The curves are read in their NURBS form, and the plane in the net the face's
//! area is integrated on, so both sides of the difference are on one map.
//!
//! Deviations: none (not upstream). Bounded work: at most [`STRIP_CELLS`] cells a strip beyond
//! its knot pieces, no recursion, the kernel's cancel token polled at each cell.

use crate::blend::fillet_section::certificate::{curve_derivs_over_about, NurbsCurve};
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::{v_add, v_scale, v_sub, V3, VZ};
use crate::blend::fillet_section::station::{knot, span, Nurbs};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::mass::MassFailure;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::curve_enclosure::ders_basis_flat;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{Brep, FaceId};
use crate::{Result, SolidError};

use super::{defect, inverse_factorial, null_defect, NO_DERIVATIVE, NO_ENTRY, OP};

/// The most cells one strip is cut into beyond its knot pieces.
const STRIP_CELLS: usize = 256;

/// The most a bilinear net's fourth corner is off the parallelogram's for the net to be a
/// plane's, in the size of what its corners are made from: each is the plane's origin and two
/// multiples of its axes, summed with a few roundings of the greatest of these.
const CORNER_ROUNDING: f64 = 64.0 * f64::EPSILON;

/// A strip is cut until what cutting can still take off its bound is at most this part of it.
const STRIP_SLACK: f64 = 0.1;

/// A strip is cut no further once its bound is at most this times its length squared: there it is
/// the rounding of the gap's coefficients, sums of some hundred products of the size of the
/// strip, along its length, which no cut takes off.
const STRIP_ROUNDING: f64 = 1024.0 * f64::EPSILON;

/// A bound, rounded up, on the difference between the area inside the trims of face `f` of `b`,
/// which exist, and the area inside its edges, for the face's surface as the net `net` its area
/// is integrated on; `None` where the difference is not bounded here, and the area stays the one
/// inside the trims: a net that is not a plane's ([`Plane::of`]), an edge whose curve has no
/// NURBS data ([`nurbs_form`]), or an edge use without its vertex.
///
/// # Errors
///
/// [`SolidError::Mass`] for a link the area itself is read through; [`SolidError::Cancelled`];
/// those of the topology walks and evaluations.
pub(super) fn area_gap(k: &Kernel, b: &Brep, f: FaceId, net: &Nurbs) -> Result<Option<f64>> {
    let Some(plane) = Plane::of(net) else {
        return Ok(None);
    };
    let fu = crate::topology::face::p2::upward_faceuse(b, f)?
        .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceWithoutFaceuse))?;
    let mut gap = Ivl::from(0.0);
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        if crate::topology::loopuse::is_vertex_loopuse(b, lu)? {
            continue;
        }
        let mut strips = Vec::new();
        for eu in eu1::loopuse_edgeuses(b, lu)? {
            let trim = eu1::uv_trim_curve(b, eu)?.0.ok_or_else(|| {
                null_defect("the edge use has no pcurve though the face's area was read over it")
            })?;
            let start = match b.edgeuse(eu)?.vertexuse {
                Some(vu) => b.vertexuse(vu)?.vertex,
                None => None,
            };
            let Some(v) = start else {
                return Ok(None);
            };
            // the vertex the use starts at
            let vertex = b.vertex(v)?.point;
            let e = eu1::edge(b, eu)?
                .ok_or_else(|| SolidError::mass(OP, MassFailure::EdgeuseWithoutEdge))?;
            let interval = b.edge(e)?.interval;
            let edge = match crate::topology::edge::curve(b, e)? {
                Some(c) => match nurbs_form(c) {
                    Some(c) => Some((c, [interval.min(), interval.max()])),
                    None => return Ok(None),
                },
                None => None,
            };
            let Some(trim) = nurbs_form(trim) else {
                return Ok(None);
            };
            let image = plane.about(&trim, vertex);
            let mut strip = Pair { image, trim, edge }.strip(k)?;
            if eu1::orientation(b, eu)? != OrientType::Same {
                strip.ends.reverse();
            }
            gap = gap + strip.area;
            strips.push((vertex, strip));
        }
        for ((at, this), (next_at, next)) in strips.iter().zip(strips.iter().cycle().skip(1)) {
            let ([_, from], [to, _]) = (&this.ends, &next.ends);
            // (each strip's ends are about its own first vertex)
            let moved = difference(*at, *next_at);
            let (from_trim, from_edge) = (v_add(from.trim, moved), v_add(from.edge, moved));
            let around = from.open
                + length(v_sub(from_edge, from_trim))
                + length(from_edge)
                + length(to.edge)
                + length(v_sub(to.edge, to.trim))
                + to.open
                + length(v_sub(to.trim, from_trim));
            gap = gap + cone(around);
        }
    }
    Ok(Some(gap.hi))
}

/// A curve's NURBS data; `None` for a kind that has none (a Hermite curve), for data that was
/// never made and for a weight that is not positive.
fn nurbs_form(c: &Curve) -> Option<NurbsCurve> {
    if let CurveKind::Line(l) = c.kind() {
        return NurbsCurve::of(&*l.base_with_nurb().ok()?).ok();
    }
    NurbsCurve::of(c.b_spline_base()?).ok()
}

/// `a - b`, enclosed.
fn difference(a: Point3, b: Point3) -> V3<Ivl> {
    v_sub(V3::from_vec3(a), V3::from_vec3(b))
}

/// The length of a vector, enclosed.
fn length(v: V3<Ivl>) -> Ivl {
    (v.x.square() + v.y.square() + v.z.square()).sqrt()
}

/// The most a cone over a closed curve of length `around` from a point of it has of area.
fn cone(around: Ivl) -> Ivl {
    around * around / Ivl::from(4.0)
}

/// The net of a plane: bilinear, of one weight, its fourth corner the parallelogram's to rounding.
struct Plane {
    /// The least u and v, and the net's extent in each.
    low: [f64; 2],
    extent: [Ivl; 2],
    /// The corner at `low`, the sides from it along u and v, and what the fourth corner is off
    /// the parallelogram's.
    corner: Point3,
    sides: [V3<Ivl>; 2],
    twist: V3<Ivl>,
}

impl Plane {
    fn of(net: &Nurbs) -> Option<Self> {
        // (the one span of a net of degree 1 with two points runs from its second knot to its
        // third; the outer two lie elsewhere where the net is not clamped)
        let (&[_, u0, u1, _], &[_, v0, v1, _]) = (&net.u[..], &net.v[..]) else {
            return None;
        };
        let &[ax, ay, az, aw, bx, by, bz, bw, cx, cy, cz, cw, dx, dy, dz, dw] = &net.pw[..] else {
            return None;
        };
        let bilinear = [net.p, net.q, net.nu, net.nv] == [1, 1, 2, 2] && u0 < u1 && v0 < v1;
        if !bilinear || [aw, bw, cw, dw] != [1.0; 4] {
            return None;
        }
        // (the net is u-major: `a` and `b` are its corners at the least u)
        let [a, b, c, d] = [
            Point3::new(ax, ay, az),
            Point3::new(bx, by, bz),
            Point3::new(cx, cy, cz),
            Point3::new(dx, dy, dz),
        ];
        let sides = [difference(c, a), difference(b, a)];
        let twist = v_sub(difference(d, c), difference(b, a));
        let size = [a, b, c, d]
            .iter()
            .flat_map(|p| [p.x.abs(), p.y.abs(), p.z.abs()])
            .fold(0.0, f64::max);
        let extent = [Ivl::from(u1) - Ivl::from(u0), Ivl::from(v1) - Ivl::from(v0)];
        // (the corner less the parameters times the sides is the plane's origin)
        let [side_u, side_v] = sides.map(|s| length(s).hi);
        let [far_u, far_v] = [u0.abs().max(u1.abs()), v0.abs().max(v1.abs())];
        let [extent_u, extent_v] = extent;
        let size = size + far_u * side_u / extent_u.lo + far_v * side_v / extent_v.lo;
        let flat = [twist.x, twist.y, twist.z]
            .iter()
            .all(|t| t.mag() <= CORNER_ROUNDING * size);
        flat.then_some(Self {
            low: [u0, v0],
            extent,
            corner: a,
            sides,
            twist,
        })
    }

    /// The map over the parameters `trim` runs in, less the point `p`: `S(u, v)` is the corner,
    /// `u - u0` times the side along u at that v and `v - v0` times the side along v, each side
    /// enclosed over the control points of the trim, which its points lie between.
    fn about(&self, trim: &NurbsCurve, p: Point3) -> Image {
        let range = |axis: usize, low: f64, extent: Ivl| {
            (trim.pw.chunks_exact(4))
                .filter_map(|c| Some(Ivl::from(*c.get(axis)?) / Ivl::from(*c.get(3)?)))
                .reduce(Ivl::hull)
                .map_or(Ivl::whole(), |x| (x - Ivl::from(low)) / extent)
        };
        let ([u0, v0], [along_u, along_v]) = (self.low, self.extent);
        // (and the net's least sides, which the map starts along)
        let (at_u, at_v) = (
            range(0, u0, along_u).hull(Ivl::from(0.0)),
            range(1, v0, along_v).hull(Ivl::from(0.0)),
        );
        let side = |side: V3<Ivl>, across: Ivl, extent: Ivl| {
            let s = v_add(side, v_scale(self.twist, across));
            V3 {
                x: s.x / extent,
                y: s.y / extent,
                z: s.z / extent,
            }
        };
        let [side_u, side_v] = self.sides;
        let (along_u, along_v) = (side(side_u, at_v, along_u), side(side_v, at_u, along_v));
        let low = v_add(
            v_scale(along_u, Ivl::from(u0)),
            v_scale(along_v, Ivl::from(v0)),
        );
        Image {
            about: p,
            origin: v_sub(difference(self.corner, p), low),
            along_u,
            along_v,
        }
    }
}

/// The map of a plane's parameters into space, less a point near the curves read: a face's
/// distance from the origin then widens no enclosure.
struct Image {
    about: Point3,
    origin: V3<Ivl>,
    along_u: V3<Ivl>,
    along_v: V3<Ivl>,
}

impl Image {
    /// The image of a trim's derivatives of all orders (`d[0]` its point).
    fn of(&self, d: &[V3<Ivl>]) -> Vec<V3<Ivl>> {
        d.iter()
            .enumerate()
            .map(|(order, uv)| {
                let along = v_add(v_scale(self.along_u, uv.x), v_scale(self.along_v, uv.y));
                if order == 0 {
                    v_add(self.origin, along)
                } else {
                    along
                }
            })
            .collect()
    }
}

/// An edge use's trim, on its plane, and its edge's curve on the edge's interval (`None`: an
/// edge without a curve, its vertex).
struct Pair {
    image: Image,
    trim: NurbsCurve,
    edge: Option<(NurbsCurve, [f64; 2])>,
}

/// One end of a strip: the trim's and the edge's end there, and the length either runs on past
/// the parameters the two share.
struct End {
    trim: V3<Ivl>,
    edge: V3<Ivl>,
    open: Ivl,
}

/// A strip's area, bounded, and its ends in the direction of the edge.
struct Strip {
    area: Ivl,
    ends: [End; 2],
}

/// A cell of a strip: its parameters, its area's bound, and what of that a cut may take off.
struct Cell {
    range: [f64; 2],
    area: Ivl,
    slack: f64,
}

/// A knot piece of a curve in homogeneous form about a cell's middle: the coefficients of its
/// point times its weight and of its weight, from the constant one up, and the least weight of
/// the piece's control points, which no weight on it is below.
struct Piece {
    point: Vec<V3<Ivl>>,
    weight: Vec<Ivl>,
    least: f64,
}

impl Piece {
    /// The piece of `c` that starts at or before `from`, about `mid`, its points less `about`:
    /// taken off each control point, so a small curve far from the origin rounds at its own
    /// size. Its weights are divided by their greatest, so none of their products overflows, and
    /// a rational control point is held to the three roundings its data went through on
    /// its way here (divided by its weight, in two steps, and multiplied back).
    fn at(c: &NurbsCurve, from: f64, mid: f64, about: Point3) -> Result<Self> {
        let piece = span(&c.u, c.p, c.n, from);
        let first = 4 * piece.checked_sub(c.p).ok_or_else(|| defect(NO_ENTRY))?;
        let controls = (c.pw.get(first..first + 4 * (c.p + 1))).ok_or_else(|| defect(NO_ENTRY))?;
        let basis = ders_basis_flat(&c.u, piece, c.p, Ivl::from(mid), c.p);
        let greatest = (controls.chunks_exact(4))
            .filter_map(|c| c.last().copied())
            .fold(0.0, f64::max);
        let controls: Vec<[Ivl; 4]> = controls
            .chunks_exact(4)
            .filter_map(|c| match *c {
                [x, y, z, w] if w == 1.0 && greatest == 1.0 => {
                    let [x, y, z] = [(x, about.x), (y, about.y), (z, about.z)]
                        .map(|(x, o)| Ivl::from(x) - Ivl::from(o));
                    Some([x, y, z, Ivl::from(1.0)])
                }
                [x, y, z, w] => {
                    let w = Ivl::from(w) / Ivl::from(greatest);
                    let [x, y, z] = [(x, about.x), (y, about.y), (z, about.z)]
                        .map(|(x, o)| round_trip(x) / Ivl::from(greatest) - Ivl::from(o) * w);
                    Some([x, y, z, w])
                }
                _ => None,
            })
            .collect();
        let (mut point, mut weight) = (Vec::new(), Vec::new());
        for order in 0..=c.p {
            let mut sum = [Ivl::from(0.0); 4];
            for (i, control) in controls.iter().enumerate() {
                let share = basis.at(order as isize, i as isize) * inverse_factorial(order);
                for (s, &x) in sum.iter_mut().zip(control) {
                    *s = *s + share * x;
                }
            }
            let [x, y, z, w] = sum;
            point.push(V3 { x, y, z });
            weight.push(w);
        }
        let weights = controls.iter().map(|&[_, _, _, w]| w.lo);
        Ok(Self {
            point,
            weight,
            least: weights.fold(f64::INFINITY, f64::min),
        })
    }

    /// The least weight at most `half` from the middle, rounded down.
    fn least_weight(&self, half: Ivl) -> Ivl {
        let mut low = Ivl::from(0.0);
        let mut power = Ivl::from(1.0);
        for (order, w) in self.weight.iter().enumerate() {
            low = if order == 0 {
                *w
            } else {
                low - Ivl::from(w.mag()) * power
            };
            power = power * half;
        }
        Ivl::from(low.lo.max(self.least))
    }
}

/// `x` within three roundings: each widening is of more than two.
fn round_trip(x: f64) -> Ivl {
    let once = Ivl::checked(x, x);
    Ivl::checked(once.lo, once.hi)
}

/// The parameters of a curve's knot domain.
fn domain(c: &NurbsCurve) -> [f64; 2] {
    [knot(&c.u, c.p as isize), knot(&c.u, c.n as isize)]
}

impl Pair {
    /// The trim's image and its derivatives to order `n` over `t`, on the knot piece that starts
    /// at or before `from` (a cell's start: its middle may round to the knot it ends at).
    fn trim_at(&self, t: Ivl, n: usize, from: f64) -> Result<Vec<V3<Ivl>>> {
        let c = &self.trim;
        let piece = Some(span(&c.u, c.p, c.n, from));
        let d = curve_derivs_over_about(c, t, n, piece, [0.0; 3])?;
        Ok(self.image.of(&d))
    }

    /// The edge's curve and its derivatives to order `n` over `t`, as [`Pair::trim_at`].
    fn edge_at(&self, c: &NurbsCurve, t: Ivl, n: usize, from: f64) -> Result<Vec<V3<Ivl>>> {
        let piece = Some(span(&c.u, c.p, c.n, from));
        let Point3 { x, y, z } = self.image.about;
        curve_derivs_over_about(c, t, n, piece, [x, y, z])
    }

    fn trim_point(&self, t: f64) -> Result<V3<Ivl>> {
        nth(&self.trim_at(Ivl::from(t), 0, t)?, 0)
    }

    /// A bound on a curve's length over `range`, `speed` its derivative over a part of a knot
    /// piece. A part whose speed is not bounded, or past twice that at its middle, is cut in two:
    /// over a wide part the enclosure of uneven weights may reach zero.
    fn run(
        k: &Kernel,
        c: &NurbsCurve,
        range: [f64; 2],
        speed: impl Fn(Ivl, f64) -> Result<V3<Ivl>>,
    ) -> Result<Ivl> {
        let mut parts: Vec<[f64; 2]> = cuts(range, &[c])
            .windows(2)
            .filter_map(|w| <[f64; 2]>::try_from(w).ok())
            .collect();
        let mut sum = Ivl::from(0.0);
        let mut left = STRIP_CELLS;
        while let Some([a, z]) = parts.pop() {
            k.check_cancelled(OP)?;
            let mid = 0.5 * (a + z);
            let along = length(speed(Ivl::new(a, z), a)?).hi;
            let at_middle = length(speed(Ivl::from(mid), a)?).hi;
            let even = along.is_finite() && along <= 2.0 * at_middle;
            if !even && left > 0 && a < mid && mid < z {
                left -= 1;
                parts.extend([[a, mid], [mid, z]]);
                continue;
            }
            sum = sum + Ivl::from(along) * (Ivl::from(z) - Ivl::from(a));
        }
        Ok(sum)
    }

    fn trim_run(&self, k: &Kernel, range: [f64; 2]) -> Result<Ivl> {
        Self::run(k, &self.trim, range, |t, from| {
            nth(&self.trim_at(t, 1, from)?, 1)
        })
    }

    fn strip(&self, k: &Kernel) -> Result<Strip> {
        let [c0, c1] = domain(&self.trim);
        let (first, last) = (self.trim_point(c0)?, self.trim_point(c1)?);
        let Some((edge, [e0, e1])) = &self.edge else {
            // the trim's whole image closes onto the vertex, the point all is taken about
            let around = self.trim_run(k, [c0, c1])? + length(first) + length(last);
            let end = |trim| End {
                trim,
                edge: VZ,
                open: Ivl::from(0.0),
            };
            return Ok(Strip {
                area: cone(around),
                ends: [end(first), end(last)],
            });
        };
        let (e0, e1) = (*e0, *e1);
        let edge_point = |t: f64| nth(&self.edge_at(edge, Ivl::from(t), 0, t)?, 0);
        let edge_run = |range| {
            Self::run(k, edge, range, |t, from| {
                nth(&self.edge_at(edge, t, 1, from)?, 1)
            })
        };
        let (t0, t1) = (c0.max(e0), c1.min(e1));
        let (start, stop) = (edge_point(e0)?, edge_point(e1)?);
        if t0.partial_cmp(&t1) != Some(core::cmp::Ordering::Less) {
            // no shared parameters: both curves whole, closed end to end
            let around = self.trim_run(k, [c0, c1])?
                + edge_run([e0, e1])?
                + length(v_sub(start, first))
                + length(v_sub(stop, last));
            let end = |trim, edge| End {
                trim,
                edge,
                open: Ivl::from(0.0),
            };
            return Ok(Strip {
                area: cone(around),
                ends: [end(first, start), end(last, stop)],
            });
        }
        let end = |trim, edge, rest: [f64; 2], t: f64, own: [f64; 2]| -> Result<End> {
            let mut open = self.trim_run(k, rest)? + edge_run(own)?;
            if rest[0] < rest[1] || own[0] < own[1] {
                // the strip ends at the shared parameter, short of an end
                open = open + length(v_sub(edge_point(t)?, self.trim_point(t)?));
            }
            Ok(End { trim, edge, open })
        };
        Ok(Strip {
            area: self.cells(k, edge, [t0, t1])?,
            ends: [
                end(first, start, [c0, t0], t0, [e0, t0])?,
                end(last, stop, [t1, c1], t1, [t1, e1])?,
            ],
        })
    }

    /// The strip's area over the shared parameters `range`: a cell for each piece between the
    /// knots of either curve, the one with the most slack cut in two until the slack is small.
    fn cells(&self, k: &Kernel, edge: &NurbsCurve, range: [f64; 2]) -> Result<Ivl> {
        let mut cells = Vec::new();
        let mut run = 0.0_f64;
        for piece in cuts(range, &[&self.trim, edge]).windows(2) {
            if let &[a, z] = piece {
                k.check_cancelled(OP)?;
                let (cell, along) = self.cell(edge, [a, z])?;
                run += along;
                cells.push(cell);
            }
        }
        let floor = STRIP_ROUNDING * run * run;
        let sum = |cells: &[Cell]| {
            (cells.iter()).fold(Ivl::from(0.0), |sum, c| sum + Ivl::from(c.area.hi))
        };
        for _ in 0..STRIP_CELLS {
            k.check_cancelled(OP)?;
            let (area, slack) = (sum(&cells).hi, cells.iter().map(|c| c.slack).sum::<f64>());
            // (a cell whose weights' enclosure reaches zero has no bound yet: it is cut)
            if area.is_finite() && (slack <= STRIP_SLACK * area || area <= floor) {
                break;
            }
            let widest = cells
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.slack.total_cmp(&b.slack))
                .map(|(i, _)| i);
            let Some(cell) = widest.and_then(|i| cells.get_mut(i)) else {
                break;
            };
            let [a, z] = cell.range;
            let mid = 0.5 * (a + z);
            if !(a < mid && mid < z) {
                break;
            }
            *cell = self.cell(edge, [a, mid])?.0;
            cells.push(self.cell(edge, [mid, z])?.0);
        }
        Ok(sum(&cells))
    }

    /// One cell of the strip, inside one knot piece of each curve, and about the length of the
    /// trim's image over it, by its speed at the middle.
    fn cell(&self, edge: &NurbsCurve, [a, z]: [f64; 2]) -> Result<(Cell, f64)> {
        let mid = 0.5 * (a + z);
        let over = Ivl::new(a, z);
        let wide = Ivl::from(z) - Ivl::from(a);
        // the farthest a parameter of the cell is from its middle
        let (up, down) = (Ivl::from(z) - Ivl::from(mid), Ivl::from(mid) - Ivl::from(a));
        let half = Ivl::from(up.hi.max(down.hi));
        // the trim's image and the edge's curve, both less the point all is taken about
        let mut p = Piece::at(&self.trim, a, mid, Point3::ZERO)?;
        for (x, w) in p.point.iter_mut().zip(&p.weight) {
            let image = &self.image;
            let along = v_add(v_scale(image.along_u, x.x), v_scale(image.along_v, x.y));
            *x = v_add(v_scale(image.origin, *w), along);
        }
        let e = Piece::at(edge, a, mid, self.image.about)?;
        // `B a - A b`, coefficient by coefficient
        let mut apart = vec![VZ; p.point.len() + e.point.len()];
        for (i, (pp, pw)) in p.point.iter().zip(&p.weight).enumerate() {
            for (j, (ep, ew)) in e.point.iter().zip(&e.weight).enumerate() {
                if let Some(d) = apart.get_mut(i + j) {
                    *d = v_add(*d, v_sub(v_scale(*ep, *pw), v_scale(*pp, *ew)));
                }
            }
        }
        let least = p.least_weight(half) * e.least_weight(half);
        let (mut most, mut power) = (Ivl::from(0.0), Ivl::from(1.0));
        for d in &apart {
            most = most + Ivl::from(length(*d).hi) * power;
            power = power * half;
        }
        let most = most / least;
        let middle = length(nth(&apart, 0)?) / (nth(&p.weight, 0)? * nth(&e.weight, 0)?);
        let (trim_over, edge_over) = (self.trim_at(over, 1, a)?, self.edge_at(edge, over, 1, a)?);
        let speed = |d: &[V3<Ivl>]| -> Result<Ivl> { Ok(Ivl::from(length(nth(d, 1)?).hi)) };
        let along = speed(&trim_over)?;
        let half_wide = wide / Ivl::from(2.0);
        let area = Ivl::from(most.hi) * half_wide * (along + speed(&edge_over)?);
        // what the gap and the speeds at the middle sweep: the cell's area to second order
        let at = Ivl::from(mid);
        let along_middle = speed(&self.trim_at(at, 1, a)?)?;
        let speeds = along_middle + speed(&self.edge_at(edge, at, 1, a)?)?;
        let swept = Ivl::from(middle.hi) * half_wide * speeds;
        let cell = Cell {
            range: [a, z],
            area,
            slack: (area - swept).hi.max(0.0),
        };
        Ok((cell, (along_middle * wide).hi))
    }
}

/// `range` cut at the knots of `curves` inside it, ascending.
fn cuts([a, z]: [f64; 2], curves: &[&NurbsCurve]) -> Vec<f64> {
    if a.partial_cmp(&z) != Some(core::cmp::Ordering::Less) {
        return Vec::new();
    }
    let inside = curves.iter().flat_map(|c| c.u.iter().copied());
    let mut out: Vec<f64> = inside.filter(|&t| a < t && t < z).collect();
    out.extend([a, z]);
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

fn nth<T: Copy>(d: &[T], order: usize) -> Result<T> {
    d.get(order).copied().ok_or_else(|| defect(NO_DERIVATIVE))
}

#[cfg(test)]
mod tests {
    use super::super::{
        enclose_face_area, enclose_face_area_relative, EnclosureStop, VolumeEnclosure,
    };
    use super::{area_gap, Pair, Plane};
    use crate::blend::fillet_section::certificate::NurbsCurve;
    use crate::blend::fillet_section::station::{as_b_spline, Nurbs};
    use crate::curve::curve::Curve;
    use crate::curve::hermite_curve::HermiteCurve;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::extent1d::Extent1d;
    use crate::kernel::Kernel;
    use crate::math::{Point3, Vec3, PI};
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::topology::{Brep, EdgeId, FaceId};
    use crate::SolidError;

    /// The bound of face `f` on the net its area is integrated on.
    fn gap(k: &Kernel, b: &Brep, f: FaceId) -> crate::Result<Option<f64>> {
        let surface = b.face(f).unwrap().surface.as_ref().unwrap();
        let net = Nurbs::of(&as_b_spline(k, surface).unwrap().unwrap()).unwrap();
        area_gap(k, b, f, &net)
    }

    /// The edges of face `f`.
    fn edges(b: &Brep, f: FaceId) -> Vec<EdgeId> {
        crate::topology::face::p4::edges(b, f, None, false, None).unwrap()
    }

    /// The middle of an edge's curve on its interval.
    fn middle(k: &Kernel, b: &Brep, e: EdgeId) -> Point3 {
        let e = b.edge(e).unwrap();
        let c = e.curve.as_ref().unwrap();
        c.evaluate_point(k, e.interval.evaluate(0.5)).unwrap()
    }

    /// The face all of whose edges' middles lie at the height `z`.
    fn face_at(k: &Kernel, b: &Brep, z: f64) -> FaceId {
        let flat = |f: FaceId| (edges(b, f).iter()).all(|&e| (middle(k, b, e).z - z).abs() < 1e-3);
        let found: Vec<FaceId> = b.faces().ids().filter(|&f| flat(f)).collect();
        assert_eq!(found.len(), 1, "one face at {z}");
        found[0]
    }

    /// Edge `e`'s curve moved by `by` and scaled by `scale` about the world's origin, its trims
    /// and vertices left where they are.
    fn move_edge(k: &Kernel, b: &mut Brep, e: EdgeId, by: Vec3, scale: Option<Vec3>) {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let curve = b.edge_mut(e).unwrap().curve.as_mut().unwrap();
        curve
            .transform(k, &Axis2Placement::new(by, x, y), scale)
            .unwrap();
    }

    /// `area` lies in the enclosure, which is at most `wide` wide.
    fn holds(e: &VolumeEnclosure, area: f64, wide: f64) {
        assert!(e.lo <= area && area <= e.hi, "{area} not in {e:?}");
        assert!(e.hi - e.lo <= wide, "wider than {wide}: {e:?}");
    }

    /// A box's side 10 x 10 whose edge along y = 0 is moved outward by `d`, its trims left where
    /// they were: inside its edges the side is `100 + 10 d` (the moved edge joined to its
    /// vertices along x = 0 and x = 10), inside its trims 100. The enclosure holds the first, at
    /// most `2 (10 d + 2 d^2)` and the width asked wide: a strip `10 d`, stated to a tenth, and
    /// at each end of the edge a corner run out and back over `d`, a cone of `(2 d)^2 / 4`. The
    /// same 1000 times the box's size from the origin.
    #[test]
    fn a_flat_faces_area_is_the_one_inside_its_moved_edge() {
        for x in [0.0, 1e4] {
            for d in [1e-6, 1e-5, 1e-3] {
                let mut k = Kernel::default();
                let mut b = create_box(&mut k, Point3::new(x, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
                let f = face_at(&k, &b, 10.0);
                let e = *(edges(&b, f).iter())
                    .find(|&&e| middle(&k, &b, e).y.abs() < 1e-6)
                    .unwrap();
                move_edge(&k, &mut b, e, Vec3::new(0.0, -d, 0.0), None);
                let asked = 1e-7;
                let found = enclose_face_area(&k, &mut b, &[f], asked).unwrap();
                let strip = 10.0 * d + 2.0 * d * d;
                holds(&found, 100.0 + 10.0 * d, 2.0 * 1.12 * strip + 2.0 * asked);
                assert!(found.least >= 20.0 * d, "{found:?}");
            }
        }
    }

    /// A cylinder's end of radius 5 whose circle is widened by `d`: `pi (5 + d)^2` inside its
    /// edge. The strip is `d` wide along circles of radius 5 and `5 + d`, `pi d (10 + d)`, and
    /// the corner at the circle's vertex runs over it out and back twice.
    #[test]
    fn a_disks_area_is_the_one_inside_its_widened_circle() {
        for d in [1e-6, 1e-4] {
            let mut k = Kernel::default();
            let mut b = create_cylinder(&mut k, Point3::ZERO, 5.0, 8.0).unwrap();
            let f = face_at(&k, &b, 0.0);
            let [e] = edges(&b, f)[..] else {
                panic!("the disk's edge is one circle");
            };
            let s = 1.0 + d / 5.0;
            move_edge(&k, &mut b, e, Vec3::ZERO, Some(Vec3::new(s, s, s)));
            let asked = 1e-8;
            let found = enclose_face_area(&k, &mut b, &[f], asked).unwrap();
            let strip = PI * d * (10.0 + d) + 4.0 * d * d;
            let area = PI * (5.0 + d) * (5.0 + d);
            holds(&found, area, 2.0 * 1.12 * strip + 2.0 * asked);
        }
    }

    /// A face whose trims lie on its edges states only rounding, so its enclosure still reaches a
    /// width of 1e-10 of its area, the narrowest the kernel's proofs ask of one; a cylinder's
    /// side, on no plane, states nothing.
    #[test]
    fn a_face_on_its_edges_states_only_rounding() {
        let reaches = |k: &Kernel, b: &mut Brep, z: f64, area: f64| -> FaceId {
            let f = face_at(k, b, z);
            let e = enclose_face_area_relative(k, b, &[f], 1e-10).unwrap();
            assert_eq!(e.stop, EnclosureStop::Reached, "{e:?}");
            holds(&e, area, 1e-10 * e.hi);
            f
        };
        let mut k = Kernel::default();
        let far = Point3::new(100.0, 200.0, 300.0);
        let mut b = create_box(&mut k, far, 10.0, 20.0, 30.0).unwrap();
        for z in [300.0, 330.0] {
            reaches(&k, &mut b, z, 200.0);
        }
        for r in [0.01, 5.0, 2000.0] {
            let mut b = create_cylinder(&mut k, Point3::ZERO, r, 8.0).unwrap();
            let ends = [0.0, 8.0].map(|z| reaches(&k, &mut b, z, PI * r * r));
            let side = b.faces().ids().find(|f| !ends.contains(f)).unwrap();
            assert_eq!(gap(&k, &b, side).unwrap(), None);
        }
    }

    /// An edge whose curve has no NURBS form (a Hermite curve along the same segment) leaves its
    /// face measured inside its trims, as it was before the edges were read: not refused.
    #[test]
    fn a_face_with_a_hermite_edge_is_enclosed_over_its_trims() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = face_at(&k, &b, 10.0);
        let e = edges(&b, f)[0];
        let [p, q] = (b.edge(e).unwrap().vertices).map(|v| b.vertex(v).unwrap().point);
        let hermite = Curve::from(HermiteCurve::new(p, q - p, q, q - p, 3));
        b.edge_mut(e).unwrap().curve = Some(hermite);
        assert_eq!(gap(&k, &b, f).unwrap(), None);
        let found = enclose_face_area(&k, &mut b, &[f], 1e-8).unwrap();
        assert_eq!(found.stop, EnclosureStop::Reached, "{found:?}");
        holds(&found, 100.0, 1e-8);
    }

    /// The side of [`a_flat_faces_area_is_the_one_inside_its_moved_edge`], its edge moved outward
    /// by `d` and its two vertices moved out by 1 along it and to the middle of the step: each
    /// joins the moved edge to its neighbour over a triangle on the step, `d / 2` more than the
    /// strip's `10 d`. The strip alone leaves that out; the corners are cones over loops of
    /// `d + 2 sqrt(1 + d^2 / 4)`.
    #[test]
    fn a_flat_faces_area_holds_the_corners_at_moved_vertices() {
        let d = 1e-2;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = face_at(&k, &b, 10.0);
        let e = *(edges(&b, f).iter())
            .find(|&&e| middle(&k, &b, e).y.abs() < 1e-6)
            .unwrap();
        move_edge(&k, &mut b, e, Vec3::new(0.0, -d, 0.0), None);
        for v in b.edge(e).unwrap().vertices {
            let p = b.vertex(v).unwrap().point;
            let out = if p.x < 5.0 { -1.0 } else { 1.0 };
            b.vertex_mut(v).unwrap().point = p + Vec3::new(out, -0.5 * d, 0.0);
        }
        let found = enclose_face_area(&k, &mut b, &[f], 1e-8).unwrap();
        let around = d + 2.0 * (1.0 + 0.25 * d * d).sqrt();
        let wide = 2.0 * (1.12 * 10.0 * d + 2.0 * around * around / 4.0) + 1e-7;
        holds(&found, 100.0 + 10.0 * d + d, wide);
    }

    /// The same side with the edge's interval cut to 1 to 9 of its trim's 0 to 10: its ends,
    /// joined to the vertices, enclose the same 100. At each end the trim runs on for 1, and the
    /// loop over it and back to the vertex is 4 long at most.
    #[test]
    fn a_flat_faces_area_holds_an_edge_shorter_than_its_trim() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = face_at(&k, &b, 10.0);
        let e = edges(&b, f)[0];
        let ivl = b.edge(e).unwrap().interval;
        let cut = Extent1d::from_min_max(ivl.evaluate(0.1), ivl.evaluate(0.9));
        b.edge_mut(e).unwrap().interval = cut;
        let bound = gap(&k, &b, f).unwrap().unwrap();
        assert!(0.0 < bound && bound <= 2.0 * 4.0 + 1e-9, "{bound}");
        // and an edge without a curve: its trim's image, 10 long, closed onto the vertex
        b.edge_mut(e).unwrap().curve = None;
        let bound = gap(&k, &b, f).unwrap().unwrap();
        assert!(0.0 < bound && bound.is_finite(), "{bound}");
    }

    /// A cancelled kernel stops the bound: on a face with a gap to refine.
    #[test]
    fn a_cancelled_bound_returns_cancelled() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 5.0, 8.0).unwrap();
        let f = face_at(&k, &b, 0.0);
        let e = edges(&b, f)[0];
        move_edge(&k, &mut b, e, Vec3::ZERO, Some(Vec3::new(1.1, 1.1, 1.1)));
        assert!(gap(&k, &b, f).unwrap().is_some_and(|g| g > 0.0));
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let r = gap(&k, &b, f);
        assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{r:?}");
    }

    /// A quarter circle and its trim on the unit square's plane, 1e-3 apart along x, each `pi / 2`
    /// long: the strip's bound is `1e-3 pi / 2`, stated to a tenth. Scaling every weight of either
    /// curve by 1e200, which moves no point of it, leaves it finite and the same to rounding.
    #[test]
    fn a_strip_does_not_depend_on_its_weights_scale() {
        let round = [1.0, 0.5_f64.sqrt(), 1.0];
        let arc = |shift: f64, weights: [f64; 3], scale: f64| {
            let points = [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
            NurbsCurve {
                p: 2,
                n: 3,
                u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                pw: (points.iter().zip(weights))
                    .flat_map(|(&[x, y], w)| [(x + shift) * w, y * w, 0.0, w].map(|c| c * scale))
                    .collect(),
            }
        };
        let square = Nurbs {
            p: 1,
            q: 1,
            nu: 2,
            nv: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw: [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]]
                .iter()
                .flat_map(|&[x, y]| [x, y, 0.0, 1.0])
                .collect(),
        };
        let k = Kernel::default();
        let strip = |weights: [f64; 3], trim: f64, edge: f64| {
            let trim = arc(0.0, weights, trim);
            let image = Plane::of(&square).unwrap().about(&trim, Point3::ZERO);
            let pair = Pair {
                image,
                trim,
                edge: None,
            };
            let edge = arc(1e-3, weights, edge);
            pair.cells(&k, &edge, [0.0, 1.0]).unwrap().hi
        };
        let one = strip(round, 1.0, 1.0);
        let exact = 1e-3 * PI / 2.0;
        assert!(exact <= one && one <= 1.12 * exact, "{one}");
        for (trim, edge) in [(1e200, 1.0), (1.0, 1e200), (1e200, 1e-200)] {
            let scaled = strip(round, trim, edge);
            assert!((scaled - one).abs() <= 1e-9 * one, "{scaled} for {one}");
        }
        // uneven weights, whose enclosure over the whole piece is near zero or past it: the conic
        // is longer than its chord, sqrt 2, and shorter than its control polygon, 2
        for w in [2.0, 2.99, 2.999, 4.0, 100.0] {
            for weights in [[1.0, 1.0, w], [w, 1.0, 1.0]] {
                let uneven = strip(weights, 1.0, 1.0);
                let chord = 1e-3 * 2.0_f64.sqrt();
                assert!(chord <= uneven && uneven <= 1.12 * 2e-3, "{w}: {uneven}");
            }
        }
    }

    /// A net whose corners are no parallelogram is not a plane's, and one whose are is read as it
    /// stands, whatever parameters it runs over.
    #[test]
    fn a_plane_is_read_from_its_nets_corners() {
        let net = |dx: f64| Nurbs {
            p: 1,
            q: 1,
            nu: 2,
            nv: 2,
            u: vec![2.0, 2.0, 4.0, 4.0],
            v: vec![-1.0, -1.0, 0.0, 0.0],
            pw: [[0.0, 0.0], [0.0, 3.0], [0.5, 0.0], [0.5 + dx, 3.0]]
                .iter()
                .flat_map(|&[x, y]| [x, y, 7.0, 1.0])
                .collect(),
        };
        assert!(Plane::of(&net(1e-3)).is_none());
        // corners made about an origin 1e4 away round at that size, not at their own
        let mut far = net(1e-11);
        assert!(Plane::of(&far).is_none());
        for u in &mut far.u {
            *u += 4e4;
        }
        assert!(Plane::of(&far).is_some());
        // the outer knots, off the span where the net is not clamped, do not move its points
        for outer in [0.0, 1e-5, 1.0] {
            let mut plane = net(0.0);
            for knots in [&mut plane.u, &mut plane.v] {
                knots[0] -= outer;
                knots[3] += outer;
            }
            let trim = super::super::segment([3.0, -1.0], [4.0, 0.0]).unwrap();
            let image = Plane::of(&plane).unwrap().about(&trim, Point3::ZERO);
            let pair = Pair {
                image,
                trim,
                edge: None,
            };
            for (t, at) in [(0.0, [0.25, 0.0, 7.0]), (1.0, [0.5, 3.0, 7.0])] {
                let p = pair.trim_point(t).unwrap();
                for (x, at) in [p.x, p.y, p.z].into_iter().zip(at) {
                    assert!(
                        x.lo <= at && at <= x.hi && x.hi - x.lo < 1e-13,
                        "{x:?} {at}"
                    );
                }
            }
        }
    }
}
