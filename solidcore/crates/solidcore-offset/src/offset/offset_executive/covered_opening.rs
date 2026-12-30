//! Not upstream (solidcraft#40880): an inset shell whose opening is a rim the wall covers, or
//! part of it.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`cavity`] | none |
//! | `Rail`, `outlines_pass` (private) | none |
//! | `clear_beyond` (private) | none |
//!
//! **The event.** An open face O on a plane P runs between a concave edge with a face that
//! stands on it (a pocket's wall round its floor) and a convex edge with a face that falls
//! away from it (the side of a recess in that floor). The inset moves the convex edge's face
//! into O and the concave edge's face away from it. In P the first moves by `t / sin` of its
//! angle to P, so a shallow side runs far: past the wall's inset, once O is narrow enough
//! there. O's inset, which has the loops of O, then has two that cross.
//!
//! **How it is decided** (`outlines_pass`), before anything is offset. An edge of O is read
//! as a rail where it is a segment between O and a plane, or a whole circle between O and a
//! cone or cylinder about an axis square to P. The rails move in P in closed form, and a
//! convex one is to pass a concave one by more than the tolerance.
//!
//! **What is built.** Two insets, united, neither of which has that event:
//! - the one of the whole body with O's plane closed. No wall is thinner in it than asked, so it
//!   lies in the cavity whatever is open;
//! - the one of the body's part on its side of P, open on P too: what the opening adds. It
//!   reaches P where the wall leaves O open, and beside O under the walls standing on it, as
//!   the inset of a floor left open does.
//!
//! Faces open on other planes stay open in both.
//!
//! Where the wall covers O wholly, the cavity comes out closed, as it does in a rib the wall
//! fills ([`super::consumed`]).
//!
//! **Where it declines** (`None`: the ordinary offset of the whole body runs). No event is
//! proved; an open face is not flat, or a face left closed lies on its plane; a face beyond P
//! comes nearer to it than the wall without standing on O, where the second inset, which does
//! not know it, could leave a wall thinner than asked.
//!
//! **Where it refuses** (an error). Once the event is proved, the cut at P, both insets and
//! their union have to be made. The ordinary offset keeps two outlines that cross there: of
//! 703 random pockets with such a rim it shelled none right, and gave 129 a wrong shell
//! without a word.
//!
//! Deviations: none (no upstream counterpart). No recursion; the searches are bounded by the
//! pairs of an open face's edges and by the body's faces.

use super::cancel::privately;
use super::clip::{face_hull, projection};
use super::consumed::{plane, regularize, Plane};
use super::isolated;
use super::p2::{OffsetNotifications, ShellOptions};
use super::past_opening::{as_it_came, on_plane, opening_plane, side, side_cavity, Side};
use crate::boolean::api_brep::boolean_union;
use crate::error::offset::{OffsetFailure, Unsoundness};
use crate::error::{Failure, Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::offset::thin_features::TANGENT_DEG;
use crate::query::api_queries::face_normal_at_vertex;
use crate::surface::implicit::AnalyticSupport;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{edge, Brep, EdgeId, FaceId};

const OP: &str = "offset::offset_executive::covered_opening";

/// An edge of an open face, in the opening's plane, and how the inset of the face beyond it
/// moves it there.
#[derive(Clone, Copy, Debug)]
enum Rail {
    /// A segment, moved by `shift`, square to it.
    Segment { ends: [Point3; 2], shift: Vec3 },
    /// A whole circle, its radius growing by `growth`.
    Circle {
        centre: Point3,
        radius: f64,
        growth: f64,
    },
}

/// The interval `[lo, hi]` of the values `a` and `b`.
fn ordered(a: f64, b: f64) -> [f64; 2] {
    [a.min(b), a.max(b)]
}

/// Whether the point at `x` along a segment of the length `length` is on it.
fn along(x: f64, length: f64) -> bool {
    x >= 0.0 && x <= length
}

impl Rail {
    /// The room between this rail, a convex edge of an open face, and `wall`, a concave one
    /// of the same face, as they are and moved, the face between them: below zero where they
    /// have passed each other. `None` where they do not lie across from each other.
    fn room(self, wall: Self) -> Option<[f64; 2]> {
        match (self, wall) {
            (
                Self::Segment { ends, shift },
                Self::Segment {
                    ends: [a, b],
                    shift: out,
                },
            ) => {
                let length = (b - a).length();
                let u = (b - a).unitize().ok()?;
                // from the wall into the open face
                let inward = -out.unitize().ok()?;
                let [p, q] = ends.map(|e| ((e - a).dot(u), (e - a).dot(inward)));
                let moved = (shift.dot(u), (shift - out).dot(inward));
                // the stretch of the moved segment across from the wall's
                let [lo, hi] = ordered(p.0 + moved.0, q.0 + moved.0);
                let (lo, hi) = (lo.max(0.0), hi.min(length));
                if hi.partial_cmp(&lo) != Some(core::cmp::Ordering::Greater) {
                    return None;
                }
                let slope = (q.1 - p.1) / (q.0 - p.0);
                let height = |x: f64| p.1 + (x - moved.0 - p.0) * slope + moved.1;
                Some([p.1.min(q.1), height(lo).min(height(hi))])
            }
            (
                Self::Circle {
                    centre,
                    radius,
                    growth,
                },
                Self::Segment {
                    ends: [a, b],
                    shift,
                },
            ) if growth > 0.0 => {
                let u = (b - a).unitize().ok()?;
                let inward = -shift.unitize().ok()?;
                along((centre - a).dot(u), (b - a).length()).then(|| {
                    let was = (centre - a).dot(inward) - radius;
                    [was, was + shift.length() - growth]
                })
            }
            (
                Self::Segment { ends, shift },
                Self::Circle {
                    centre,
                    radius,
                    growth,
                },
            ) => {
                let [p, q] = ends;
                if growth > 0.0 {
                    let far = |by: Vec3| {
                        let reach = |e: Point3| (e + by - centre).length();
                        reach(p).max(reach(q))
                    };
                    Some([radius - far(Vec3::ZERO), radius + growth - far(shift)])
                } else {
                    let u = (q - p).unitize().ok()?;
                    let inward = shift.unitize().ok()?;
                    along((centre - p).dot(u), (q - p).length()).then(|| {
                        let was = (centre - p).dot(inward) - radius;
                        [was, was - shift.length() - growth]
                    })
                }
            }
            (
                Self::Circle {
                    centre,
                    radius,
                    growth,
                },
                Self::Circle {
                    centre: other,
                    radius: wall,
                    growth: out,
                },
            ) => {
                let apart = (centre - other).length();
                let between = |r: f64, w: f64| match (growth > 0.0, out > 0.0) {
                    // a recess in a round floor, one beside a post, a post on a round top
                    (true, true) => w - apart - r,
                    (true, false) => apart - r - w,
                    (false, false) => r - apart - w,
                    (false, true) => f64::INFINITY,
                };
                Some([between(radius, wall), between(radius + growth, wall + out)])
            }
            (Self::Circle { .. }, Self::Segment { .. }) => None,
        }
    }
}

/// Edge `e` of an open face as a [`Rail`] of the plane `p` for the inset by `wall` of the
/// face `f` beyond it; `None` for any other edge or face (module docs).
fn rail(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    e: EdgeId,
    p: Plane,
    wall: f64,
) -> Result<Option<Rail>> {
    let (Some(v), Some(w)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    let at = b.vertex(v)?.point;
    let ends = [at, b.vertex(w)?.point];
    if let Some(n) = plane(b, f)? {
        let across = n.normal - p.normal * n.normal.dot(p.normal);
        let square = across.dot(across);
        return Ok((v != w && square > 0.0).then(|| Rail::Segment {
            ends,
            shift: across * (-wall / square),
        }));
    }
    let support = face2::surface(b, f)?.and_then(AnalyticSupport::of);
    let Some(AnalyticSupport::Cylinder { placement, .. } | AnalyticSupport::Cone { placement, .. }) =
        support
    else {
        return Ok(None);
    };
    let axis = placement.z_axis().cross(p.normal).length();
    let centre = placement.origin() - p.normal * p.normal.dot(placement.origin() - at);
    let radius = (at - centre).length();
    if v != w || axis * radius > b.tolerance() || radius <= b.tolerance() {
        return Ok(None);
    }
    let Some(outer) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let normal = face_normal_at_vertex(k, b, v, f, outer)?.value;
    let outward = normal.dot(at - centre) / radius;
    Ok((outward != 0.0).then(|| Rail::Circle {
        centre,
        radius,
        growth: -wall / outward,
    }))
}

/// Whether the inset by `wall` moves a convex edge of an open face of `b` past a concave one
/// of the same face (module docs). Read on a copy: an edge's sector and a vertex's normal may
/// build UV points, which the ordinary offset must not inherit where the construction
/// declines.
fn outlines_pass(k: &Kernel, b: &Brep, open: &[FaceId], p: Plane, wall: f64) -> Result<bool> {
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    let tolerance = b.tolerance();
    for &o in open {
        let Some(own) = face2::outer_faceuse(&probe, o)? else {
            continue;
        };
        let (mut convex, mut concave) = (Vec::new(), Vec::new());
        for e in face4::edges(&probe, o, None, false, None)? {
            k.check_cancelled(OP)?;
            let &[g, h] = edge::faces(&probe, e, None)?.as_slice() else {
                continue;
            };
            let f = if g == o { h } else { g };
            if f == o || open.contains(&f) {
                continue;
            }
            let mut used = None;
            for u in edge::edgeuses(&probe, e, None, None)? {
                if eu1::faceuse(&probe, u)? == Some(own) {
                    used = Some(u);
                }
            }
            let (Some(used), Some(rail)) = (used, rail(k, &mut probe, f, e, p, wall)?) else {
                continue;
            };
            // the faces of a segment, and of a circle about their axis, meet at one angle
            if eu2::is_convex_radial_sector(k, &mut probe, used, 1, false, TANGENT_DEG)? {
                convex.push(rail);
            } else {
                concave.push(rail);
            }
        }
        for &falls in &convex {
            for &stands in &concave {
                if let Some([was, moved]) = falls.room(stands) {
                    if was >= -tolerance && moved < -tolerance {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Whether every face of `b` that lies beyond `p` keeps the distance `wall` from it, or stands
/// on an open face: the walls of the others would reach through `p`, into the inset that does
/// not know them.
fn clear_beyond(k: &Kernel, b: &Brep, open: &[FaceId], p: Plane, wall: f64) -> Result<bool> {
    let mut standing: Vec<FaceId> = open.to_vec();
    for &o in open {
        for e in face4::edges(b, o, None, false, None)? {
            standing.extend(edge::faces(b, e, None)?);
        }
    }
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if standing.contains(&f) {
            continue;
        }
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        let bounded = face_hull(k, b, f, &mut |q| {
            let (lower, upper) = projection(q, p.origin, p.normal);
            low = low.min(lower);
            high = high.max(upper);
            lower.is_finite() && upper.is_finite()
        })?;
        let through = low < -b.tolerance() || high <= b.tolerance();
        if !bounded || !(through || low >= wall) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A plane with the open faces on it.
pub(super) struct Opening {
    pub(super) plane: Plane,
    pub(super) faces: Vec<FaceId>,
}

/// The open faces of `b` by their planes; `None` where one is not flat, or lies on a plane
/// that a face left closed lies on too ([`opening_plane`]).
pub(super) fn openings(k: &Kernel, b: &Brep, open: &[FaceId]) -> Result<Option<Vec<Opening>>> {
    let mut found: Vec<Opening> = Vec::new();
    for &f in open {
        if found.iter().any(|o| o.faces.contains(&f)) {
            continue;
        }
        let Some(p) = plane(b, f)? else {
            return Ok(None);
        };
        let mut faces = Vec::new();
        for &g in open {
            if on_plane(b, g, p, b.tolerance())? == Some(true) {
                faces.push(g);
            }
        }
        let Some(plane) = opening_plane(k, b, &faces)? else {
            return Ok(None);
        };
        found.push(Opening { plane, faces });
    }
    Ok(Some(found))
}

/// The opening the construction is made at (module docs, "How it is decided" and "Where it
/// declines"), and the others.
fn covered(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<Option<(Opening, Vec<Opening>)>> {
    let Some(found) = openings(k, b, open)? else {
        return Ok(None);
    };
    let (mut at, mut others) = (None, Vec::new());
    for opening in found {
        let Opening { plane, faces } = &opening;
        if at.is_none()
            && outlines_pass(k, b, faces, *plane, wall)?
            && clear_beyond(k, b, faces, *plane, wall)?
        {
            at = Some(opening);
        } else {
            others.push(opening);
        }
    }
    Ok(at.map(|at| (at, others)))
}

/// The refusal of a step of the construction that leaves no solid.
pub(super) fn no_solid() -> SolidError {
    let what = Unsoundness::NotManifoldSolid;
    Failure::new(OP, OffsetFailure::Unsound { what }).into_error()
}

/// `made`, a step of the construction, where it is a solid.
pub(super) fn solid(mut made: Brep) -> Result<Brep> {
    made.refresh_cached_topology();
    if is_manifold_solid(&made)? {
        Ok(made)
    } else {
        Err(no_solid())
    }
}

/// The inset of `part`, its ribs that the wall fills taken out first
/// ([`super::consumed::regularize`]). `mated` is set where a parted tangent edge was mated.
pub(super) fn hollow(
    k: &mut Kernel,
    part: Side,
    options: ShellOptions,
    mated: &mut bool,
) -> Result<Brep> {
    let wall = -options.offset.distance;
    let part = match regularize(k, &part.part, &part.open, wall)? {
        Some((filled, open)) => Side { part: filled, open },
        None => part,
    };
    solid(side_cavity(k, part, options, mated)?)
}

/// The cavity of the inset shell of `source` (`open` kept, `options` inward) where the wall
/// covers a part of an opening at least: the inset with that opening closed and the one of the
/// body's side of it united, registered with `caller` as the offset's result (module
/// docs). `None` where it declines; `source` is then as it came. `mated` is set where a parted
/// tangent edge was mated.
///
/// # Errors
///
/// A step refused once the event is proved (module docs, "Where it refuses"); a cancellation,
/// or an unported step, of any call made; those of the attribute stores.
pub(super) fn cavity(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
    mated: &mut bool,
    caller: &mut OffsetNotifications<'_>,
) -> Result<Option<Brep>> {
    // a query the decision cannot answer declines it
    let decided = match covered(k, source, open, -options.offset.distance) {
        Ok(decided) => decided,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some((Opening { plane: p, .. }, others)) = decided else {
        return Ok(None);
    };
    let mut near = side(k, source, p, false)?.ok_or_else(no_solid)?;
    for f in bp1::faces(&near.part, None)? {
        for other in &others {
            if on_plane(&near.part, f, other.plane, near.part.tolerance())? == Some(true) {
                near.open.push(f);
            }
        }
    }
    let whole = Side {
        part: source.clone_standing_for_self_keeping_definitions()?,
        open: others.into_iter().flat_map(|o| o.faces).collect(),
    };
    let closed = hollow(k, whole, options, mated)?;
    let added = hollow(k, near, options, mated)?;
    let united = solid(as_it_came(k, |k| {
        privately(k, |k| boolean_union(k, closed, added))
    })?)?;
    // adopting writes into the caller's stores: a cancellation stops before it
    k.check_cancelled(OP)?;
    isolated::adopt(united, caller).map(Some)
}
