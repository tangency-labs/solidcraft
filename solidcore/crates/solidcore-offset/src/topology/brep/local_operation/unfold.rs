//! The part of a face's B-spline surface the face does not use, unfolded (not upstream).
//!
//! A wall that is moved towards the side it bends to folds where it bends tighter than it moved.
//! Where such a strip is cut away, as beside an edge at which two walls overlap once moved, the
//! face itself is sound, but its surface still runs on past the face's edge to the corners of its
//! parameter box, folded there, and the check refuses the surface (`SmBSplineSurface` test #5).
//!
//! A control point shapes the surface only over its own `degree + 1` knot spans each way. One
//! whose spans the face nowhere enters is free: moving it changes no point of the face. The free
//! ones are laid out again where the control net bends least, smooth across each joint the net is
//! smooth across.
//!
//! A wall that keeps its definition, the offset of a surface by a distance, is not laid out itself:
//! it would no longer be that offset. The surface it is of is, and is offset again. Over the face
//! that surface is as it was, so the face is within the two nets' tolerances of where it was, and
//! the next move starts from a definition that is true.

use std::collections::BTreeSet;

use crate::curve::curve::Curve;
use crate::error::{ignored, EntityRef, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::ordered_solve::{error as solve_error, Normal};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::nurbs::b_spline_surface::p1::{BSplineSurface, SurfParamType};
use crate::nurbs::math::NOW;
use crate::nurbs::srf_basic::Direction;
use crate::nurbs::srf_tool::p1::insert_knots;
use crate::offset::offset_executive::p1::certified_offset_surface;
use crate::query::face::p2::{point_classify, PointClassifyOptions};
use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::{p1 as face1, p2 as face2, p4 as face4};
use crate::topology::{Brep, FaceId};

/// The spans are halved, for free control points nearer the face, while the net has no more control
/// points than this.
const MAX_POINTS: usize = 1 << 15;
/// How many times a trim curve's piece is halved at most to tell the spans it enters.
const TRIM_HALVINGS: usize = 14;
/// How many spans are looked at between two polls of the cancel token.
const SPANS_A_POLL: usize = 64;

const OP: &str = "topology::brep::local_operation::unfold::unfold_unused";

/// Unfolds what is unused of each face's surface that fails its check, and leaves every other
/// face, and one it does not cure, as it is. Returns how many faces it cured. No point of a face
/// moves whose surface is a bare net; one that is kept as an offset is offset anew, within the
/// body's tolerance, and keeps its definition.
///
/// # Errors
///
/// Those of the surfaces' checks, the trims' boxes and the classification.
pub(super) fn unfold_unused(k: &Kernel, b: &mut Brep) -> Result<usize> {
    let mut cured = 0;
    for f in bp1::faces(b, None)? {
        let Some(failing) = failing_net(k, b, f)? else {
            continue;
        };
        let made = match failing {
            Failing::Net(net) => unfolded(k, b, f, net, &|made| Ok(Some(made)))?,
            Failing::Offset(base, distance) => {
                let tolerance = b.tolerance();
                unfolded(k, b, f, base, &|base| {
                    ignored(offset_of(k, base, distance, tolerance))
                })?
            }
        };
        if let Some(made) = made {
            let this = b.owner_identity(EntityRef::Face(f));
            face1::set_surface_continued(k, b, f, this, made)?;
            cured += 1;
        }
    }
    Ok(cured)
}

/// What is laid out again of a face's surface that fails its check.
enum Failing {
    /// The surface's own net.
    Net(BSplineSurface),
    /// The surface it is kept as the offset of, at its parameters, and the distance. The offset's own
    /// net is not touched: laid out again, it is no longer the offset its definition says it is.
    Offset(BSplineSurface, f64),
}

/// The offset of `base` by `distance`, its net within `tolerance`, with its definition.
fn offset_of(k: &Kernel, base: Surface, distance: f64, tolerance: f64) -> Result<Surface> {
    let offset = OffsetSurface::new(k, distance, base, true, SS_UNKNOWN)?;
    Ok(certified_offset_surface(k, &offset, tolerance)?.0)
}

/// What to lay out again of `f`'s surface where it is a B-spline surface that fails its own check:
/// its net, or its base where it is an offset that keeps its definition. `None` for one that keeps
/// another definition.
fn failing_net(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Failing>> {
    let Some(s) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::BSpline(net) = s.kind() else {
        return Ok(None);
    };
    if passes(k, s)? {
        return Ok(None);
    }
    if let Some(definition) = s.offset_definition() {
        let domain = s.natural_uv_domain_with_nurb(k)?;
        let (base, distance) = definition.base_at_net(k, &domain, false)?;
        return Ok(match base.kind() {
            SurfaceKind::BSpline(base) => Some(Failing::Offset(base.clone_exact(), distance)),
            _ => None,
        });
    }
    if s.procedural_definition().is_some() {
        return Ok(None);
    }
    Ok(Some(Failing::Net(net.clone_exact())))
}

fn passes(k: &Kernel, s: &Surface) -> Result<bool> {
    s.assert_valid(k, None, 2, crate::geom::assert_array::ObjectKey(1))
}

/// What `finish` makes of `net` with its free control points laid out again so that it passes its
/// check, the spans halved as often as that takes, up to [`MAX_POINTS`]; `None` where it still fails.
fn unfolded(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    mut net: BSplineSurface,
    finish: &dyn Fn(Surface) -> Result<Option<Surface>>,
) -> Result<Option<Surface>> {
    let tolerance = b.tolerance();
    for halving in 0_usize.. {
        if halving > 0 {
            for (direction, along) in [
                (SurfParamType::U, Direction::U),
                (SurfParamType::V, Direction::V),
            ] {
                let (knots, _) = net.knots(direction, None)?;
                let middles: Vec<f64> = knots
                    .windows(2)
                    .filter_map(|w| match *w {
                        [lo, hi] => {
                            let mid = lo + 0.5 * (hi - lo);
                            (lo < mid && mid < hi).then_some(mid)
                        }
                        _ => None,
                    })
                    .collect();
                // (every knot stays where it is: a net made anew takes close ones together)
                let Some(nurb) = net.gw_nurb() else {
                    return Ok(None);
                };
                net = BSplineSurface::keeping_knots(&insert_knots(nurb, &middles, along)?);
            }
        }
        let (nu, nv, _) = net.control_points()?;
        if nu.saturating_mul(nv) > MAX_POINTS {
            break;
        }
        let Some(spans) = Spans::of(k, b, f, &net)? else {
            return Ok(None);
        };
        if let Some(laid) = laid_out(k, &net, &spans, tolerance)? {
            let made = finish(Surface::from(laid))?;
            let good = match &made {
                Some(made) => passes(k, made)?,
                None => false,
            };
            if good {
                return Ok(made);
            }
        }
    }
    Ok(None)
}

/// The knots of a net as they are, none taken together with one near it, and which of its knot spans
/// the face enters.
struct Spans {
    knots: [Vec<f64>; 2],
    unique: [Vec<f64>; 2],
    /// By the span in u, then in v, of the unique knots.
    entered: BTreeSet<(usize, usize)>,
}

impl Spans {
    /// The spans of `net` that `f` enters: those a trim curve of it may run through, each curve
    /// boxed piece by piece, and those of the pieces the trims part the rest into that a point of
    /// it lies in. `None` where a trim has no certified box.
    fn of(k: &Kernel, b: &mut Brep, f: FaceId, net: &BSplineSurface) -> Result<Option<Self>> {
        let Some(nurb) = net.gw_nurb() else {
            return Ok(None);
        };
        // (a control point between two knots nearer each other than the knot tolerance shapes what
        // is between them, however narrow)
        let knots = [nurb.u_knots().to_vec(), nurb.v_knots().to_vec()];
        let unique = knots.clone().map(|mut one| {
            one.dedup();
            one
        });
        let mut entered = BTreeSet::new();
        for lu in face4::upward_loopuses(b, f, false, None)? {
            for edgeuse in eu::loopuse_edgeuses(b, lu)? {
                let Some(trim) = eu::uv_trim_curve(b, edgeuse)?.0 else {
                    return Ok(None);
                };
                let all = trim.natural_interval();
                if !enter(k, trim, &all, &unique, TRIM_HALVINGS, &mut entered)? {
                    return Ok(None);
                }
            }
        }
        // what the trims leave falls into pieces wholly on the face or wholly off it
        let [us, vs] = &unique;
        let (nu, nv) = (us.len().saturating_sub(1), vs.len().saturating_sub(1));
        let mut seen = entered.clone();
        for start in (0..nu).flat_map(|i| (0..nv).map(move |j| (i, j))) {
            if !seen.insert(start) {
                continue;
            }
            let mut piece = vec![start];
            let mut at = 0;
            while let Some(&(i, j)) = piece.get(at) {
                // (a poll is a unit of an operation's work, a span far less)
                if at % SPANS_A_POLL == 0 {
                    k.check_cancelled(OP)?;
                }
                at += 1;
                for next in [
                    (i.wrapping_sub(1), j),
                    (i + 1, j),
                    (i, j.wrapping_sub(1)),
                    (i, j + 1),
                ] {
                    if next.0 < nu && next.1 < nv && seen.insert(next) {
                        piece.push(next);
                    }
                }
            }
            let middle = |list: &[f64], i: usize| {
                let (lo, hi) = (list.get(i).copied(), list.get(i + 1).copied());
                lo.zip(hi).map(|(lo, hi)| lo + 0.5 * (hi - lo))
            };
            let Some((u, v)) = middle(us, start.0).zip(middle(vs, start.1)) else {
                return Ok(None);
            };
            let mut pc = PointClassification::new(0.0);
            let options = PointClassifyOptions::default();
            point_classify(k, b, f, Point2::new(u, v), &mut pc, options)?;
            if pc.point_class() != PointClassType::Unknown {
                entered.extend(piece);
            }
        }
        Ok(Some(Self {
            knots,
            unique,
            entered,
        }))
    }

    /// Whether the control point `(i, j)` shapes no point of the face, for a net of degrees `p`
    /// and `q`.
    fn free(&self, (i, j): (usize, usize), (p, q): (usize, usize)) -> bool {
        let [us, vs] = &self.knots;
        let [uu, uv] = &self.unique;
        // the unique spans between the control point's first and last knot
        let within = |all: &[f64], one: &[f64], i: usize, degree: usize| {
            let (lo, hi) = (all.get(i).copied()?, all.get(i + degree + 1).copied()?);
            let from = one.iter().position(|&x| x >= lo)?;
            let to = one.iter().position(|&x| x >= hi)?;
            Some(from..to)
        };
        let Some((a, b)) = within(us, uu, i, p).zip(within(vs, uv, j, q)) else {
            return false;
        };
        !a.into_iter()
            .any(|i| b.clone().any(|j| self.entered.contains(&(i, j))))
    }
}

/// Marks the spans that `trim` may enter over `piece`; `false` where a box is not certified.
fn enter(
    k: &Kernel,
    trim: &Curve,
    piece: &Extent1d,
    unique: &[Vec<f64>; 2],
    halvings: usize,
    entered: &mut BTreeSet<(usize, usize)>,
) -> Result<bool> {
    k.check_cancelled(OP)?;
    let Some(bx) = trim.certified_bounding_box(k, piece)? else {
        return Ok(false);
    };
    let bx = Extent2d::from_extent3d(&bx);
    let [us, vs] = unique;
    // every span the box meets, its sides taken in, and one outside the knots to the last
    let met = |list: &[f64], lo: f64, hi: f64| {
        let last = list.len().saturating_sub(2);
        let from = list.iter().skip(1).filter(|&&x| x < lo).count().min(last);
        let to = list.iter().skip(1).filter(|&&x| x <= hi).count().min(last);
        (from, to)
    };
    let (a, b) = (
        met(us, bx.min().x, bx.max().x),
        met(vs, bx.min().y, bx.max().y),
    );
    if halvings > 0 && (a.1 > a.0 + 1 || b.1 > b.0 + 1) {
        let mid = piece.evaluate(0.5);
        return Ok([(piece.min(), mid), (mid, piece.max())]
            .into_iter()
            .map(|(lo, hi)| {
                let half = Extent1d::from_min_max(lo, hi);
                enter(k, trim, &half, unique, halvings - 1, entered)
            })
            .collect::<Result<Vec<bool>>>()?
            .into_iter()
            .all(|x| x));
    }
    entered.extend((a.0..=a.1).flat_map(|i| (b.0..=b.1).map(move |j| (i, j))));
    Ok(true)
}

/// What a control point of [`laid_out`] is: a sum of the points looked for, by number, each by its
/// factor, and a fixed one.
#[derive(Clone, Default)]
struct Sum {
    of: Vec<(usize, f64)>,
    fixed: Vec3,
}

impl Sum {
    fn add(&mut self, other: &Self, by: f64) {
        self.of.extend(other.of.iter().map(|&(id, x)| (id, x * by)));
        self.fixed += other.fixed * by;
    }
}

/// Three control points in a row along u or v, by their places in the net, the middle one on a
/// joint: a knot repeated as often as the degree, where the net is only `C0` in its parameter. The
/// surface is smooth across it where the middle one lies on the line of the two beside it, at
/// `at` of the way.
struct Joint {
    places: [usize; 3],
    at: f64,
}

/// The joints of the net's lines that lie straight to within `tolerance`. Knots nearer each other
/// than the knot tolerance are one knot here: the net turns between them as at a joint.
///
/// # Errors
///
/// Those of the net's knots.
fn straight_joints(
    net: &BSplineSurface,
    points: &[Vec3],
    (nu, nv): (usize, usize),
    tolerance: f64,
) -> Result<Vec<Joint>> {
    let mut joints = Vec::new();
    for (along_u, param) in [(true, SurfParamType::U), (false, SurfParamType::V)] {
        let degree = net.degree(param);
        // (of degree 1 every knot is a corner of the net, not a joint)
        if degree < 2 {
            continue;
        }
        let (values, times) = net.knots(param, None)?;
        let knots: Vec<f64> = values
            .iter()
            .zip(&times)
            .flat_map(|(&x, &n)| std::iter::repeat_n(x, n))
            .collect();
        let (count, lines, step) = if along_u { (nu, nv, nv) } else { (nv, nu, 1) };
        for i in 1..count.saturating_sub(1) {
            if knots.get(i + 1) != knots.get(i + degree) {
                continue;
            }
            for line in 0..lines {
                let middle = if along_u {
                    i * nv + line
                } else {
                    line * nv + i
                };
                let places = [middle - step, middle, middle + step];
                let [Some(&a), Some(&m), Some(&b)] = places.map(|x| points.get(x)) else {
                    continue;
                };
                let chord = b - a;
                let at = (m - a).dot(chord) / chord.dot(chord);
                if at > 0.0 && at < 1.0 && (a + chord * at - m).length() <= tolerance {
                    joints.push(Joint { places, at });
                }
            }
        }
    }
    Ok(joints)
}

/// `net` with its free control points where its control net bends least, the others and every weight
/// as they are: the least sum, over the net, of the squares of its second differences along u, along
/// v and across both, by the lengths between its rows. (A straight continuation of each line from
/// the last point held is no such surface: the points held end at another place on each line, and
/// the finer the net, the more the lines beside each other part.) Where the net lies straight across
/// a joint it stays so, in the same proportion, so a surface smooth across it is smooth on.
/// `None` where none is free, or those held do not settle the others.
fn laid_out(
    k: &Kernel,
    net: &BSplineSurface,
    spans: &Spans,
    tolerance: f64,
) -> Result<Option<BSplineSurface>> {
    let degrees = (net.degree(SurfParamType::U), net.degree(SurfParamType::V));
    let (nu, nv, flat) = net.control_points()?;
    let points: Vec<Vec3> = flat
        .iter()
        .map(|c| {
            #[allow(clippy::float_cmp)] // the mark of a point without weight
            let w = if c.w == NOW { 1.0 } else { c.w };
            Vec3::new(c.x / w, c.y / w, c.z / w)
        })
        .collect();
    let mut known: Vec<Option<Vec3>> = points
        .iter()
        .enumerate()
        .map(|(at, &x)| {
            let place = (at.checked_div(nv)?, at.checked_rem(nv)?);
            (!spans.free(place, degrees)).then_some(x)
        })
        .collect();
    if known.iter().all(Option::is_some) {
        return Ok(None);
    }
    let held = known.clone();
    // a point beside a joint whose other two are known is where they say
    let joints = straight_joints(net, &points, (nu, nv), tolerance)?;
    loop {
        k.check_cancelled(OP)?;
        let mut more = false;
        for Joint { places, at } in &joints {
            let [a, m, b] = places.map(|x| known.get(x).copied().flatten());
            let [pa, pm, pb] = *places;
            let (place, x) = match (a, m, b) {
                (Some(a), None, Some(b)) => (pm, a + (b - a) * *at),
                (Some(a), Some(m), None) => (pb, a + (m - a) / *at),
                (None, Some(m), Some(b)) => (pa, b + (m - b) / (1.0 - *at)),
                _ => continue,
            };
            if let Some(slot) = known.get_mut(place) {
                *slot = Some(x);
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    let Some(sums) = sums(&known, &joints, (nu, nv)) else {
        return Ok(None);
    };
    let Some(found) = ignored(least_bent(k, net, &held, &sums, (nu, nv)))? else {
        return Ok(None);
    };
    // (on the knots as they are: the points held shape the face over exactly those)
    let Some(nurb) = net.gw_nurb() else {
        return Ok(None);
    };
    let mut nurb = nurb.clone();
    for (at, sum) in sums.iter().enumerate() {
        let (Some(i), Some(j)) = (at.checked_div(nv), at.checked_rem(nv)) else {
            return Ok(None);
        };
        if !spans.free((i, j), degrees) {
            continue;
        }
        let mut x = sum.fixed;
        for &(id, by) in &sum.of {
            x += found.get(id).copied().unwrap_or_default() * by;
        }
        let point = nurb.cpt_mut(i, j)?;
        #[allow(clippy::float_cmp)] // the mark of a point without weight
        let w = if point.w == NOW { 1.0 } else { point.w };
        (point.x, point.y, point.z) = (x.x * w, x.y * w, x.z * w);
    }
    Ok(Some(BSplineSurface::keeping_knots(&nurb)))
}

/// Every control point as a [`Sum`]: a known one fixed, one on a joint by the two beside it, any
/// other one looked for, numbered line after line along the net's shorter way. One on two joints is
/// put on the one along u. Joints that wait for each other in a ring cannot all be kept so: a point
/// of the ring is looked for too.
fn sums(known: &[Option<Vec3>], joints: &[Joint], (nu, nv): (usize, usize)) -> Option<Vec<Sum>> {
    let mut on: Vec<[Option<&Joint>; 2]> = vec![[None, None]; known.len()];
    for joint in joints {
        let [a, m, _] = joint.places;
        if known.get(m)?.is_none() {
            // (the one along u apart from the one along v: a point may be on both)
            *on.get_mut(m)?.get_mut(usize::from(m - a == 1))? = Some(joint);
        }
    }
    let mut sums: Vec<Sum> = known
        .iter()
        .map(|x| Sum {
            of: Vec::new(),
            fixed: x.unwrap_or_default(),
        })
        .collect();
    let place = |n: usize| {
        if nv <= nu {
            Some(n)
        } else {
            Some(n.checked_rem(nu)? * nv + n.checked_div(nu)?)
        }
    };
    // each joint after those the two beside its point are on
    let mut settled: Vec<bool> = on.iter().map(|on| on.iter().all(Option::is_none)).collect();
    let mut sought: Vec<bool> = known
        .iter()
        .zip(&settled)
        .map(|(known, settled)| known.is_none() && *settled)
        .collect();
    let mut waiting: Vec<(usize, [Option<&Joint>; 2])> = on
        .into_iter()
        .enumerate()
        .filter(|(at, _)| settled.get(*at) == Some(&false))
        .collect();
    let mut order: Vec<(usize, &Joint)> = Vec::new();
    while !waiting.is_empty() {
        let ready = |joint: &&Joint, settled: &[bool]| {
            let [a, _, b] = joint.places;
            settled.get(a) == Some(&true) && settled.get(b) == Some(&true)
        };
        let before = waiting.len();
        // (the one along v of a point on two only where the one along u waits for ever)
        for second in [false, true] {
            waiting.retain(|&(at, [along_u, along_v])| {
                let joint = if second { along_v } else { along_u.or(along_v) };
                let Some(joint) = joint.filter(|joint| ready(joint, &settled)) else {
                    return true;
                };
                order.push((at, joint));
                if let Some(slot) = settled.get_mut(at) {
                    *slot = true;
                }
                false
            });
            if waiting.len() < before {
                break;
            }
        }
        if waiting.len() == before {
            let (at, _) = waiting.pop()?;
            *settled.get_mut(at)? = true;
            *sought.get_mut(at)? = true;
        }
    }
    let mut count = 0;
    for n in 0..known.len() {
        let at = place(n)?;
        if *sought.get(at)? {
            sums.get_mut(at)?.of.push((count, 1.0));
            count += 1;
        }
    }
    for (at, joint) in order {
        let [a, _, b] = joint.places;
        let mut sum = Sum::default();
        sum.add(sums.get(a)?, 1.0 - joint.at);
        sum.add(sums.get(b)?, joint.at);
        *sums.get_mut(at)? = sum;
    }
    Some(sums)
}

/// Where each row (`along_u`) or column of a net is, by the mean length from it to the next between
/// the points `held` of both. Where there are none, as past the face's end, the net goes on as fast
/// in its parameter as at the nearest rows that have some: what is not held may be folded, and says
/// nothing of lengths. `None` where no two rows have any.
///
/// # Errors
///
/// A cancel, and those of the net's abscissae.
fn row_places(
    k: &Kernel,
    net: &BSplineSurface,
    held: &[Option<Vec3>],
    (nu, nv): (usize, usize),
    along_u: bool,
) -> Result<Option<Vec<f64>>> {
    let (count, lines, param) = if along_u {
        (nu, nv, SurfParamType::U)
    } else {
        (nv, nu, SurfParamType::V)
    };
    let point = |i: usize, line: usize| {
        let at = if along_u {
            i * nv + line
        } else {
            line * nv + i
        };
        held.get(at).copied().flatten()
    };
    // each step in the parameter, and the speed over it
    let mut steps = Vec::new();
    for i in 1..count {
        k.check_cancelled(OP)?;
        let lengths: Vec<f64> = (0..lines)
            .filter_map(|line| Some((point(i, line)? - point(i - 1, line)?).length()))
            .collect();
        let step = net.greville_abscissa(param, i)? - net.greville_abscissa(param, i - 1)?;
        let speed = lengths.iter().sum::<f64>() / (lengths.len() as f64 * step);
        steps.push((step, (speed > 0.0 && speed.is_finite()).then_some(speed)));
    }
    // the nearest speed after each step, itself among them, from the last one back
    let mut after = Vec::new();
    let mut last = None;
    for (i, &(_, speed)) in steps.iter().enumerate().rev() {
        last = speed.map(|speed| (i, speed)).or(last);
        after.push(last);
    }
    let mut places = vec![0.0];
    let mut far = 0.0;
    let mut before: Option<(usize, f64)> = None;
    for (i, (&(step, speed), after)) in steps.iter().zip(after.into_iter().rev()).enumerate() {
        before = speed.map(|speed| (i, speed)).or(before);
        // (the one before where both are as near)
        let nearest = [before, after]
            .into_iter()
            .flatten()
            .min_by_key(|&(other, _)| other.abs_diff(i));
        let Some((_, speed)) = nearest else {
            return Ok(None);
        };
        far += step * speed;
        places.push(far);
    }
    Ok(Some(places))
}

/// The points looked for in `sums`, by number, that bend the net least ([`laid_out`]).
///
/// # Errors
///
/// A cancel, and a net whose fixed points do not settle the others.
fn least_bent(
    k: &Kernel,
    net: &BSplineSurface,
    held: &[Option<Vec3>],
    sums: &[Sum],
    (nu, nv): (usize, usize),
) -> Result<Vec<Vec3>> {
    let unsettled = || SolidError::invalid_input(OP, "a net with no length between its rows");
    let us = row_places(k, net, held, (nu, nv), true)?.ok_or_else(unsettled)?;
    let vs = row_places(k, net, held, (nu, nv), false)?.ok_or_else(unsettled)?;
    let count = sums
        .iter()
        .flat_map(|s| s.of.iter().map(|&(id, _)| id + 1))
        .max()
        .unwrap_or(0);

    // the differences: each a sum that is to be nought, by the root of the area it stands for
    let mut nought: Vec<Sum> = Vec::new();
    let mut difference = |of: &[(usize, f64)], by: f64| {
        let mut sum = Sum::default();
        for &(at, x) in of {
            if let Some(s) = sums.get(at) {
                sum.add(s, x * by);
            }
        }
        if !sum.of.is_empty() {
            nought.push(sum);
        }
    };
    // the length a row stands for: half of the way to those beside it
    let share = |places: &[f64], i: usize| {
        let at = |i: usize| places.get(i).copied();
        let here = at(i).unwrap_or(0.0);
        let before = i.checked_sub(1).and_then(at).unwrap_or(here);
        0.5 * (at(i + 1).unwrap_or(here) - before)
    };
    for i in 0..nu {
        k.check_cancelled(OP)?;
        for j in 0..nv {
            let at = i * nv + j;
            let area = (share(&us, i) * share(&vs, j)).sqrt();
            for (places, i, step) in [(&us, i, nv), (&vs, j, 1)] {
                let Some(&[a, m, b]) = i.checked_sub(1).and_then(|i| places.get(i..i + 3)) else {
                    continue;
                };
                let (before, after, half) = (m - a, b - m, 0.5 * (b - a));
                let (x, y) = (1.0 / (before * half), 1.0 / (after * half));
                difference(&[(at - step, x), (at, -x - y), (at + step, y)], area);
            }
            if let (Some(&[u0, u1]), Some(&[v0, v1])) = (us.get(i..i + 2), vs.get(j..j + 2)) {
                let area = (u1 - u0) * (v1 - v0);
                // (the mixed difference counts twice, as in a plate's bending)
                let corners = [
                    (at, 1.0),
                    (at + nv, -1.0),
                    (at + 1, -1.0),
                    (at + nv + 1, 1.0),
                ];
                difference(&corners, (2.0 / area).sqrt());
            }
        }
    }
    let width = nought
        .iter()
        .map(|sum| {
            let ids = || sum.of.iter().map(|&(id, _)| id);
            ids().max().unwrap_or(0) - ids().min().unwrap_or(0)
        })
        .max()
        .unwrap_or(0);
    let mut matrix = Normal::new(count, width).map_err(solve_error)?;
    let mut right = vec![vec![0.0; count]; 3];
    for sum in &nought {
        for &(r, x) in &sum.of {
            for &(s, y) in &sum.of {
                matrix.add(r, s, x * y);
            }
            let fixed = [sum.fixed.x, sum.fixed.y, sum.fixed.z];
            for (column, fixed) in right.iter_mut().zip(fixed) {
                if let Some(slot) = column.get_mut(r) {
                    *slot -= x * fixed;
                }
            }
        }
    }
    let found = matrix.solve_columns(&right).map_err(solve_error)?;
    let [x, y, z] = found.as_slice() else {
        return Err(unsettled());
    };
    Ok(x.iter()
        .zip(y)
        .zip(z)
        .map(|((&x, &y), &z)| Vec3::new(x, y, z))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    use crate::nurbs::math::CPoint;
    use crate::nurbs::srf_basic::Surface as Nurb;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::face::p3 as face3;

    /// The search for the spans a trim enters stops at a cancel.
    #[test]
    fn a_cancel_stops_the_search_for_the_spans_a_trim_enters() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, crate::math::Point3::ZERO, 4.0, 3.0, 2.0).unwrap();
        let f = bp1::faces(&b, None).unwrap()[0];
        face3::create_uv_trim_curves(&k, &mut b, f, false, None).unwrap();
        let lu = face4::upward_loopuses(&b, f, false, None).unwrap()[0];
        let edgeuse = eu::loopuse_edgeuses(&b, lu).unwrap()[0];
        let trim = eu::uv_trim_curve(&b, edgeuse).unwrap().0.unwrap();
        let spans = [vec![-100.0, 100.0], vec![-100.0, 100.0]];
        let marked = |k: &Kernel| {
            let mut entered = BTreeSet::new();
            let all = trim.natural_interval();
            enter(k, trim, &all, &spans, TRIM_HALVINGS, &mut entered).map(|_| entered)
        };
        assert_eq!(marked(&k).unwrap(), BTreeSet::from([(0, 0)]));
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let stopped = marked(&k);
        assert!(matches!(stopped, Err(SolidError::Cancelled { .. })));
    }

    /// A box, its top on `surface(k, plane, u, v)`: of the top's plane, the parameters a net over
    /// the face and as far again past it in u has its rows at, and those of its two columns.
    fn box_topped(
        arena: bool,
        surface: impl Fn(&Kernel, &Surface, &[f64; 10], &[f64; 4]) -> Surface,
    ) -> (Kernel, Brep, FaceId) {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, crate::math::Point3::ZERO, 4.0, 3.0, 2.0).unwrap();
        if arena {
            b.use_arena_naming().unwrap();
        }
        let top = |b: &Brep, f: FaceId| {
            let uv = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
            let s = face2::surface(b, f).unwrap().unwrap();
            s.evaluate_point(&Kernel::default(), uv).unwrap().z
        };
        let faces = bp1::faces(&b, None).unwrap();
        let f = faces
            .into_iter()
            .find(|&f| (top(&b, f) - 2.0).abs() < 1e-9)
            .unwrap();
        face3::create_uv_trim_curves(&k, &mut b, f, false, None).unwrap();
        let plane = face2::surface(&b, f).unwrap().unwrap().clone();
        let on = b.face(f).unwrap().uv_domain;
        let (u0, w) = (on.u_min(), on.u_max() - on.u_min());
        let close = u0 + 0.5 * w;
        let at = |x: f64| u0 + x * w;
        let u = [
            u0,
            u0,
            u0,
            close,
            close + 5e-9,
            at(1.3),
            at(1.6),
            at(2.0),
            at(2.0),
            at(2.0),
        ];
        let v = [on.v_min(), on.v_min(), on.v_max(), on.v_max()];
        let folded = surface(&k, &plane, &u, &v);
        assert!(!passes(&k, &folded).unwrap(), "the net folds");
        let this = b.owner_identity(EntityRef::Face(f));
        face1::set_surface_continued(&k, &mut b, f, this, folded).unwrap();
        (k, b, f)
    }

    /// The net of degrees 2 and 1 on `u` and `v` whose rows are the plane's at their Greville
    /// abscissae, but for the last, which `last` moves from the row before it.
    fn rows(
        k: &Kernel,
        plane: &Surface,
        u: &[f64; 10],
        v: &[f64; 4],
        last: impl Fn(Vec3) -> Vec3,
    ) -> Nurb {
        // (the plane ends at the face's sides)
        let on = |u, v| plane.evaluate_point(k, Point2::new(u, v)).unwrap();
        let along = plane_step(k, plane, u, v);
        let net = (0..7)
            .map(|i: usize| {
                let i_on = i.min(5);
                let at = 0.5 * (u[i_on + 1] + u[i_on + 2]);
                let far = 2.0 * (at - u[0]) / (u[7] - u[0]);
                [v[0], v[3]]
                    .map(|v| {
                        let p = on(u[0], v) + along * far;
                        let p = if i == 6 { last(p) } else { p };
                        CPoint::new(p.x, p.y, p.z, NOW)
                    })
                    .to_vec()
            })
            .collect();
        Nurb::new(net, 2, 1, u.to_vec(), v.to_vec()).unwrap()
    }

    /// The top of a box on a net that is the top's plane over the face and doubles back past it is
    /// laid out flat there. What the face uses stays bit for bit, two knots nearer each other than
    /// a net made anew leaves them included, and the new surface is the face's own by the name
    /// the body gives it, also where that is not the one the Euler operators use.
    #[test]
    fn a_net_folded_past_its_face_is_unfolded_and_the_face_is_as_it_was() {
        for arena in [false, true] {
            let nurb = std::cell::OnceCell::new();
            let (k, mut b, f) = box_topped(arena, |k, plane, u, v| {
                let back = |p| p - plane_step(k, plane, u, v) * 1.8;
                let nurb = nurb.get_or_init(|| rows(k, plane, u, v, back));
                Surface::from(BSplineSurface::keeping_knots(nurb))
            });
            let nurb = nurb.get().unwrap();
            let this = b.owner_identity(EntityRef::Face(f));
            assert_eq!(unfold_unused(&k, &mut b).unwrap(), 1);
            assert_eq!(b.owner_identity(EntityRef::Face(f)), this);
            assert_eq!(b.geometry_owner_key(EntityRef::Face(f)), Some(this));
            let made = face2::surface(&b, f).unwrap().unwrap();
            assert_eq!(made.owner(), Some(this));
            assert!(passes(&k, made).unwrap());
            let SurfaceKind::BSpline(made) = made.kind() else {
                panic!("a net");
            };
            let made = made.gw_nurb().unwrap();
            // (no span had to be halved)
            assert_eq!(made.u_knots(), nurb.u_knots());
            for i in 0..5 {
                for j in 0..2 {
                    assert_eq!(made.cpt(i, j).unwrap(), nurb.cpt(i, j).unwrap(), "{i}, {j}");
                }
            }
        }
    }

    /// The plane's step along u over the face.
    fn plane_step(k: &Kernel, plane: &Surface, u: &[f64; 10], v: &[f64; 4]) -> Vec3 {
        let on = |u| plane.evaluate_point(k, Point2::new(u, v[0])).unwrap();
        on(u[7]) - on(u[0])
    }

    /// The top of a box kept as the offset of a surface a unit below it that turns up past the face,
    /// tighter than a unit, so that the offset folds there. The surface it is of is laid out again,
    /// and the top is its offset: it still is by its definition, and where it was over the face.
    #[test]
    fn an_offset_folded_past_its_face_is_unfolded_and_keeps_its_definition() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let (k, mut b, f) = box_topped(false, |k, plane, u, v| {
            let mut base = rows(k, plane, u, v, |p| p + up * 0.6);
            base.translate(up * -1.0);
            let base = Surface::from(BSplineSurface::keeping_knots(&base));
            // (the way the net's normal points)
            let at = Point2::new(u[0], v[0]);
            let normal = base
                .evaluate(k, at, 1, 1, EvaluateFlags::default())
                .unwrap();
            let by = normal[1][0].cross(normal[0][1]).z.signum();
            offset_of(k, base, by, 1e-6).unwrap()
        });
        let on = b.face(f).unwrap().uv_domain;
        let was = face2::surface(&b, f).unwrap().unwrap().clone();
        assert_eq!(unfold_unused(&k, &mut b).unwrap(), 1);
        let made = face2::surface(&b, f).unwrap().unwrap();
        assert!(passes(&k, made).unwrap());
        let (definition, before) = (
            made.offset_definition().expect("the definition is kept"),
            was.offset_definition().unwrap(),
        );
        assert_eq!(definition.distance(), before.distance());
        assert!(
            definition.bound() <= b.tolerance(),
            "{}",
            definition.bound()
        );
        let SurfaceKind::BSpline(net) = made.kind() else {
            panic!("a net");
        };
        // the bound is proved again from the numbers kept, over the whole net
        assert!(definition.recertify(&k, net).unwrap() <= b.tolerance());
        for i in 0..=8 {
            for j in 0..=8 {
                let uv = on.evaluate(f64::from(i) / 8.0, f64::from(j) / 8.0);
                let (x, y) = (
                    made.evaluate_point(&k, uv).unwrap(),
                    was.evaluate_point(&k, uv).unwrap(),
                );
                assert!((x - y).length() <= b.tolerance(), "{uv:?}: {x:?}, {y:?}");
            }
        }
    }

    /// A control point whose knots are all nearer each other than the knot tolerance shapes the strip
    /// between them: where the face covers it, the point is not free, and stays bit for bit where the
    /// net is laid out again. Past the face a point is free, and moves.
    #[test]
    fn a_point_between_close_knots_is_held_where_the_face_covers_them() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, crate::math::Point3::ZERO, 4.0, 3.0, 2.0).unwrap();
        let f = bp1::faces(&b, None).unwrap()[0];
        face3::create_uv_trim_curves(&k, &mut b, f, false, None).unwrap();
        let on = b.face(f).unwrap().uv_domain;
        let (u0, w) = (on.u_min(), on.u_max() - on.u_min());
        for gap in [1e-14, 1e-8] {
            let c = u0 + 0.3 * w;
            let (d, far, end) = (c + gap, u0 + 1.5 * w, u0 + 2.0 * w);
            assert!(d > c);
            let u = vec![u0, u0, u0, c, c, d, d, far, end, end, end];
            let v = vec![on.v_min(), on.v_min(), on.v_max(), on.v_max()];
            let net = (0..8)
                .map(|i: i32| {
                    // (the last row doubles back)
                    let x = f64::from(if i == 7 { 5 } else { i });
                    let z = f64::from(i * i);
                    [0.0, 1.0].map(|y| CPoint::new(x, y, z, NOW)).to_vec()
                })
                .collect();
            let nurb = Nurb::new(net, 2, 1, u, v).unwrap();
            let net = BSplineSurface::keeping_knots(&nurb);
            let spans = Spans::of(&k, &mut b, f, &net).unwrap().unwrap();
            let free = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| spans.free((i, 0), (2, 1)));
            let past = [false, false, false, false, false, false, false, true];
            assert_eq!(free, past, "{gap:e}");
            let made = laid_out(&k, &net, &spans, 1e-6).unwrap().unwrap();
            let made = made.gw_nurb().unwrap();
            for (i, free) in free.into_iter().enumerate() {
                for j in 0..2 {
                    let kept = made.cpt(i, j).unwrap() == nurb.cpt(i, j).unwrap();
                    assert_eq!(kept, !free, "{gap:e}: {i}, {j}");
                }
            }
        }
    }

    /// A joint's point is where the two beside it say, whichever of them is on a joint itself, and
    /// joints in a ring leave no point without a place: on a net of 7 by 7, a point on a joint along
    /// v beside one on a joint along u, that beside another along v, and two joints that each have the
    /// other's point beside theirs.
    #[test]
    fn a_joint_goes_by_the_joints_beside_it() {
        let joint = |i: usize, j: usize, along_u: bool, at: f64| {
            let (m, step) = (i * 7 + j, if along_u { 7 } else { 1 });
            Joint {
                places: [m - step, m, m + step],
                at,
            }
        };
        let terms = |sum: &Sum, by: f64, all: &mut std::collections::BTreeMap<usize, f64>| {
            for &(id, x) in &sum.of {
                *all.entry(id).or_insert(0.0) += x * by;
            }
        };
        let known = vec![None; 49];
        let chain = [
            joint(4, 4, false, 0.5),
            joint(4, 3, true, 0.25),
            joint(3, 3, false, 0.75),
        ];
        let ring = [joint(2, 2, false, 0.5), joint(2, 3, false, 0.25)];
        for (joints, kept) in [(chain.as_slice(), 3), (ring.as_slice(), 1)] {
            let sums = sums(&known, joints, (7, 7)).unwrap();
            assert!(sums.iter().all(|sum| !sum.of.is_empty()));
            let ids: BTreeSet<usize> = sums.iter().flat_map(|s| &s.of).map(|&(id, _)| id).collect();
            assert_eq!(ids.len(), 49 - kept);
            let straight = joints.iter().filter(|joint| {
                let mut off = std::collections::BTreeMap::new();
                let [a, m, b] = joint.places.map(|at| &sums[at]);
                terms(m, 1.0, &mut off);
                terms(a, joint.at - 1.0, &mut off);
                terms(b, -joint.at, &mut off);
                off.values().all(|x| x.abs() < 1e-15)
            });
            assert_eq!(straight.count(), kept);
        }
    }

    /// A net of unlike arcs that meet smoothly on a double knot, its middle point there at a quarter
    /// of the way between its neighbours and not where the knots say, stays smooth across that joint
    /// where it is laid out again: its offset is one surface there. The points held and every weight
    /// stay as they are.
    #[test]
    fn a_net_laid_out_again_stays_smooth_across_its_joints() {
        let k = Kernel::default();
        let across = [(0.0, 1.0), (1.0, 0.0), (1.5, 0.0), (3.0, 0.0), (4.0, 1.0)];
        let weights = [1.0, 0.8, 1.0, 0.7, 1.0];
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0, 5.0, 5.0];
        let v = [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let net: Vec<Vec<CPoint>> = (0..8)
            .map(|i| {
                let i = f64::from(i);
                across
                    .iter()
                    .zip(weights)
                    .map(|(&(y, z), w)| CPoint::new(i * w, y * w, (z + 0.02 * i * i) * w, w))
                    .collect()
            })
            .collect();
        let nurb = Nurb::new(net, 3, 2, u.to_vec(), v.to_vec()).unwrap();
        let net = BSplineSurface::keeping_knots(&nurb);
        // the face ends sooner beside the one arc than beside the other
        let spans = Spans {
            knots: [u.to_vec(), v.to_vec()],
            unique: [vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0], vec![0.0, 0.5, 1.0]],
            entered: BTreeSet::from([(0, 0), (1, 0), (2, 0), (0, 1), (1, 1)]),
        };
        let made = laid_out(&k, &net, &spans, 1e-6).unwrap().unwrap();
        let after = made.gw_nurb().unwrap();
        let mut free = 0;
        for i in 0..8 {
            let at = |j| {
                let c: CPoint = after.cpt(i, j).unwrap();
                Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w)
            };
            for (j, w) in weights.into_iter().enumerate() {
                assert_eq!(after.cpt(i, j).unwrap().w, w);
                if spans.free((i, j), (3, 2)) {
                    free += 1;
                } else {
                    assert_eq!(after.cpt(i, j).unwrap(), nurb.cpt(i, j).unwrap());
                }
            }
            let off = at(2) - (at(1) + (at(3) - at(1)) * 0.25);
            assert!(off.length() < 1e-12, "row {i}: {off:?}");
        }
        assert_eq!(free, 12);
        offset_of(&k, Surface::from(made), 0.1, 1e-5).expect("no crease at the joint");
    }
}
