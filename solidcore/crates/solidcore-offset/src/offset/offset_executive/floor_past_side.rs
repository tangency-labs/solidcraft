//! Not upstream (solidcraft#18803): an inset shell with a round notch whose floor, moved in by
//! the wall, runs out through the moved side of the body.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`cavity`] | none |
//! | `notch`, `Side`, `decide` (private) | none |
//!
//! **The event.** A notch is a blind bore cut into the body beside its side: its floor F is a
//! whole disc on a plane P, its wall W a cylinder square to P, and W leaves the body through a
//! side S that leans out below, above F. The inset by `t` moves F down by `t` and W out by `t`,
//! and S in. From some wall on the rim of the moved disc lies past the moved S. The curve where
//! the moved W and S meet then dips below the moved F, and the hollow's outline there needs an
//! arc of F with S, two faces that share no edge in the body. An offset that keeps each face's
//! loops has no such arc: the moved S keeps the whole dip as a hole.
//!
//! **How it is decided** (`decide`), before anything is offset, in closed form: how far the disc
//! of radius `r + t`, `t` below P, reaches past the inset of a plane, a cone or a cylinder about
//! an axis square to P, or a sphere, by more than the tolerance.
//!
//! **What is built.** Two insets, united, neither of which has the event:
//! - the one of the body with the notch made deeper, until its moved floor is clear of every
//!   moved side. Above the moved F it is the hollow of the body: a deeper floor changes nothing
//!   there;
//! - the one of the body's part below P, closed on P. Its top is the moved F's plane, and below
//!   that the notch takes nothing from the hollow.
//!
//! Both parts lie in the body, so no wall is thinner in either than in the body's own inset.
//! Notches with floors on several planes are each taken so.
//!
//! **When it runs.** Only for a shell that was refused without it
//! ([`crate::kernel::FloorsPastSides`]): many bodies with the event build as they are, and keep
//! their shell.
//!
//! **Where it declines** (`None`: the ordinary offset of the whole body runs, and says why a
//! shell is refused). No event is proved; an open face is not flat or passes through P; the
//! deeper notch could meet something: each face that reaches below P is to be clear of it, as a
//! side the moved disc stays within, as a bore beside it or as a face wholly below it; or a step
//! of the construction is refused.
//!
//! Deviations: none (no upstream counterpart). No recursion; the searches are bounded by the
//! body's faces and their edges.

use super::cancel::privately;
use super::clip::{face_hull, projection};
use super::consumed::{plane, Plane};
use super::covered_opening::{hollow, openings, Opening};
use super::isolated;
use super::p2::{OffsetNotifications, ShellOptions};
use super::past_opening::{as_it_came, declined, on_plane, side, Side as Part};
use crate::boolean::api_brep::boolean_union;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::math::gamma;
use crate::offset::offset_faces::OffsetFacesExecutive;
use crate::query::api_queries::face_normal_at_vertex;
use crate::surface::implicit::AnalyticSupport;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{edge, Brep, FaceId};

const OP: &str = "offset::offset_executive::floor_past_side";

/// A round notch or blind bore: its floor, on a plane that faces out of the body, and its wall.
struct Notch {
    floor: FaceId,
    walls: Vec<FaceId>,
    plane: Plane,
    centre: Point3,
    radius: f64,
}

/// A face's outward normal at a vertex of its boundary, and that vertex.
fn outward(k: &Kernel, probe: &mut Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(outer) = face2::outer_faceuse(probe, f)? else {
        return Ok(None);
    };
    for e in face4::edges(probe, f, None, false, None)? {
        if let Some(v) = edge::start_vertex(probe, e)? {
            let at = probe.vertex(v)?.point;
            let normal = face_normal_at_vertex(k, probe, v, f, outer)?.value;
            return Ok(Some((at, normal)));
        }
    }
    Ok(None)
}

/// Whether two directions are one line within rounding.
fn parallel(a: Vec3, b: Vec3) -> bool {
    a.cross(b).length() <= gamma(64) * a.length() * b.length()
}

/// The part of `v` square to the unit vector `axis`.
fn across(v: Vec3, axis: Vec3) -> Vec3 {
    v - axis * axis.dot(v)
}

/// The notch whose floor `floor` is: a whole disc, every face round it on one cylinder square to
/// it that is the wall of a hole. `None` for any other face.
fn notch(k: &Kernel, b: &Brep, probe: &mut Brep, floor: FaceId) -> Result<Option<Notch>> {
    let Some(plane) = plane(b, floor)? else {
        return Ok(None);
    };
    if face2::loops(b, floor, false, None)?.len() != 1 {
        return Ok(None);
    }
    let mut found: Option<Notch> = None;
    for e in face4::edges(b, floor, None, false, None)? {
        k.check_cancelled(OP)?;
        let &[g, h] = edge::faces(b, e, None)?.as_slice() else {
            return Ok(None);
        };
        let wall = if g == floor { h } else { g };
        let Some(AnalyticSupport::Cylinder { placement, radius }) =
            face2::surface(b, wall)?.and_then(AnalyticSupport::of)
        else {
            return Ok(None);
        };
        if !parallel(placement.z_axis(), plane.normal) {
            return Ok(None);
        }
        let axis = plane.normal;
        let centre = placement.origin() + axis * axis.dot(plane.origin - placement.origin());
        let Some((at, normal)) = outward(k, probe, wall)? else {
            return Ok(None);
        };
        if normal.dot(across(at - centre, axis)) >= 0.0 {
            return Ok(None);
        }
        match found.as_mut() {
            None => {
                found = Some(Notch {
                    floor,
                    walls: vec![wall],
                    plane,
                    centre,
                    radius,
                });
            }
            Some(n) => {
                if (n.centre - centre).length() > b.tolerance()
                    || (n.radius - radius).abs() > b.tolerance()
                {
                    return Ok(None);
                }
                if !n.walls.contains(&wall) {
                    n.walls.push(wall);
                }
            }
        }
    }
    Ok(found)
}

/// A side of the body that is convex or flat, as the notch's axis sees it. Heights are over the
/// floor's plane, distances from the notch's axis; `far` is the distance between the axes.
#[derive(Clone, Copy, Debug)]
enum Side {
    /// `out` over the plane at the notch's centre; the normal's parts across the axis and along it.
    Flat { out: f64, across: f64, rising: f64 },
    /// A cone, or a cylinder where `rising` is 0, through (`radius`, `height`) in its half plane.
    Round {
        far: f64,
        radius: f64,
        height: f64,
        across: f64,
        rising: f64,
    },
    /// A ball about a point at `height`.
    Ball { far: f64, height: f64, radius: f64 },
}

impl Side {
    /// The side that face `f` is; `None` for a hollow one or another surface.
    fn of(k: &Kernel, b: &Brep, probe: &mut Brep, f: FaceId, n: &Notch) -> Result<Option<Self>> {
        let axis = n.plane.normal;
        if let Some(p) = plane(b, f)? {
            return Ok(Some(Self::Flat {
                out: p.normal.dot(n.centre - p.origin),
                across: p.normal.cross(axis).length(),
                rising: p.normal.dot(axis),
            }));
        }
        let Some(support) = face2::surface(b, f)?.and_then(AnalyticSupport::of) else {
            return Ok(None);
        };
        let Some((at, normal)) = outward(k, probe, f)? else {
            return Ok(None);
        };
        match support {
            AnalyticSupport::Cone { placement, .. }
            | AnalyticSupport::Cylinder { placement, .. } => {
                if !parallel(placement.z_axis(), axis) {
                    return Ok(None);
                }
                let radial = across(at - placement.origin(), axis);
                let radius = radial.length();
                if radius <= b.tolerance() {
                    return Ok(None);
                }
                let outwards = normal.dot(radial) / radius;
                Ok((outwards > 0.0).then(|| Self::Round {
                    far: across(n.centre - placement.origin(), axis).length(),
                    radius,
                    height: axis.dot(at - n.centre),
                    across: outwards,
                    rising: normal.dot(axis),
                }))
            }
            AnalyticSupport::Sphere { placement, radius } => {
                let to = placement.origin() - n.centre;
                Ok(
                    (normal.dot(at - placement.origin()) > 0.0).then(|| Self::Ball {
                        far: across(to, axis).length(),
                        height: axis.dot(to),
                        radius,
                    }),
                )
            }
            _ => Ok(None),
        }
    }

    /// How far the disc of radius `disc` about the notch's axis, `depth` below its floor, reaches
    /// past this side moved in by `wall` (negative where it stays within).
    fn passed(self, disc: f64, depth: f64, wall: f64) -> f64 {
        match self {
            Self::Flat {
                out,
                across,
                rising,
            } => out + across * disc - rising * depth + wall,
            Self::Round {
                far,
                radius,
                height,
                across,
                rising,
            } => across * (far + disc - radius) - rising * (depth + height) + wall,
            Self::Ball {
                far,
                height,
                radius,
            } => {
                let (l, h) = (far + disc, depth + height);
                (l * l + h * h).sqrt() - (radius - wall)
            }
        }
    }

    /// The least depth at which that disc is within this side: `None` where no deeper disc is.
    fn clear_from(self, disc: f64, wall: f64) -> Option<f64> {
        match self {
            Self::Flat { rising, .. } | Self::Round { rising, .. } => {
                (rising > det::sin(gamma(64))).then(|| self.passed(disc, 0.0, wall) / rising)
            }
            Self::Ball {
                far,
                height,
                radius,
            } => {
                let (l, r) = (far + disc, radius - wall);
                (r > l).then(|| -height - ((r - l) * (r + l)).sqrt())
            }
        }
    }
}

/// How much deeper `n` is to be made, where its floor's inset by `wall` runs out through a side
/// (module docs): `None` where none is proved to, or where the deeper notch could meet a face.
fn decide(
    k: &Kernel,
    b: &Brep,
    probe: &mut Brep,
    open: &[FaceId],
    n: &Notch,
    wall: f64,
) -> Result<Option<f64>> {
    let tolerance = b.tolerance();
    let disc = n.radius + wall;
    let mut sides = Vec::new();
    // the faces that are no such side: their tops, and whether a bore beside the notch is one
    let mut tops: Vec<f64> = Vec::new();
    let mut from: Option<f64> = None;
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if f == n.floor || n.walls.contains(&f) {
            continue;
        }
        let (mut low, mut top) = (f64::INFINITY, f64::NEG_INFINITY);
        if !face_hull(k, b, f, &mut |q| {
            let (lower, upper) = projection(q, n.plane.origin, n.plane.normal);
            low = low.min(lower);
            top = top.max(upper);
            lower.is_finite() && upper.is_finite()
        })? {
            return Ok(None);
        }
        if low >= -tolerance {
            continue;
        }
        if open.contains(&f) {
            if top > tolerance {
                return Ok(None);
            }
            tops.push(top);
            continue;
        }
        let Some(s) = Side::of(k, b, probe, f, n)? else {
            if !bore_beside(b, f, n, wall)? {
                tops.push(top);
            }
            continue;
        };
        if s.passed(disc, wall, wall) > tolerance {
            let Some(depth) = s.clear_from(disc, wall) else {
                return Ok(None);
            };
            from = Some(from.map_or(depth, |d: f64| d.max(depth)));
        }
        sides.push(s);
    }
    let Some(from) = from else {
        return Ok(None);
    };
    // the moved floor of the deeper notch lies a wall below the first depth clear of the sides
    let depth = from + wall;
    let clear = sides
        .iter()
        .all(|s| s.passed(disc, depth, wall) < -tolerance)
        && tops.iter().all(|&top| top < -(depth + wall));
    let deeper = depth - wall;
    Ok((clear && deeper > tolerance).then_some(deeper))
}

/// Whether face `f` is the wall of a hole along the notch `n` and at least two walls from it.
fn bore_beside(b: &Brep, f: FaceId, n: &Notch, wall: f64) -> Result<bool> {
    let Some(AnalyticSupport::Cylinder { placement, radius }) =
        face2::surface(b, f)?.and_then(AnalyticSupport::of)
    else {
        return Ok(false);
    };
    let axis = n.plane.normal;
    let far = across(n.centre - placement.origin(), axis).length();
    Ok(parallel(placement.z_axis(), axis) && far > n.radius + radius + 2.0 * wall + b.tolerance())
}

/// The notches of `b` whose floors run out through a side, each with how much deeper it is to be
/// made, and the openings; `None` where there is none or the construction declines.
#[allow(clippy::type_complexity)] // the two lists of one decision
fn events(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<Option<(Vec<(Notch, f64)>, Vec<Opening>)>> {
    let mut found = Vec::new();
    // (reading a normal may build UV points, which the ordinary offset must not inherit)
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if open.contains(&f) {
            continue;
        }
        let Some(n) = notch(k, b, &mut probe, f)? else {
            continue;
        };
        if let Some(deeper) = decide(k, b, &mut probe, open, &n, wall)? {
            found.push((n, deeper));
        }
    }
    if found.is_empty() {
        return Ok(None);
    }
    Ok(openings(k, b, open)?.map(|openings| (found, openings)))
}

/// The faces of `b` on the planes of `openings`, facing out as they do.
fn opened(b: &Brep, openings: &[Opening]) -> Result<Vec<FaceId>> {
    let mut open = Vec::new();
    for f in bp1::faces(b, None)? {
        for o in openings {
            if on_plane(b, f, o.plane, b.tolerance())? == Some(true) {
                open.push(f);
            }
        }
    }
    Ok(open)
}

/// The floor of notch `n` in `b`, the body with other notches made deeper: moving their floors
/// may give the faces other ids.
fn floor_again(k: &Kernel, b: &Brep, n: &Notch) -> Result<Option<FaceId>> {
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if on_plane(b, f, n.plane, b.tolerance())? != Some(true) {
            continue;
        }
        if let Some(found) = notch(k, b, &mut probe, f)? {
            if (found.centre - n.centre).length() <= b.tolerance() {
                return Ok(Some(f));
            }
        }
    }
    Ok(None)
}

/// The two insets united (module docs, "What is built"), or `None` where a step is refused.
fn united(
    k: &mut Kernel,
    source: &Brep,
    notches: &[(Notch, f64)],
    openings: &[Opening],
    options: ShellOptions,
) -> Result<Option<Brep>> {
    // the hollows below the floors first: they cost least, and one refused ends it
    let mut cut: Vec<Plane> = Vec::new();
    let mut lower = Vec::new();
    for (n, _) in notches {
        k.check_cancelled(OP)?;
        let mut done = false;
        for &p in &cut {
            done |= on_plane(source, n.floor, p, source.tolerance())? == Some(true);
        }
        if done {
            continue;
        }
        cut.push(n.plane);
        let Some(Part { part, .. }) = side(k, source, n.plane, false)? else {
            return Ok(None);
        };
        // an opening on the cut's own plane is above the floor's inset: closed here
        let mut open = Vec::new();
        for f in opened(&part, openings)? {
            if on_plane(&part, f, n.plane, part.tolerance())? != Some(true) {
                open.push(f);
            }
        }
        lower.push(hollow(k, Part { part, open }, options)?);
    }
    let mut deep = source.clone_standing_for_self_keeping_definitions()?;
    for (n, deeper) in notches {
        k.check_cancelled(OP)?;
        let Some(floor) = floor_again(k, &deep, n)? else {
            return Ok(None);
        };
        privately(k, |k| {
            OffsetFacesExecutive::new().offset_faces(k, &mut deep, &[floor], -deeper)
        })?;
    }
    if !is_manifold_solid(&deep)? {
        return Ok(None);
    }
    let open = opened(&deep, openings)?;
    let mut made = hollow(k, Part { part: deep, open }, options)?;
    for below in lower {
        k.check_cancelled(OP)?;
        made = as_it_came(k, |k| privately(k, |k| boolean_union(k, made, below)))?;
        made.refresh_cached_topology();
    }
    Ok(is_manifold_solid(&made)?.then_some(made))
}

/// The cavity of the inset shell of `source` (`open` kept, `options` inward) where the moved
/// floor of a notch runs out through a moved side, registered with `caller` as the offset's
/// result (module docs). `None` where it declines; `source` is then as it came.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made; those of the attribute stores.
pub(super) fn cavity(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
    caller: &mut OffsetNotifications<'_>,
) -> Result<Option<Brep>> {
    // a query the decision cannot answer declines it
    let decided = match events(k, source, open, -options.offset.distance) {
        Ok(decided) => decided,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some((notches, openings)) = decided else {
        return Ok(None);
    };
    if !k.floors_past_sides.taken() {
        k.floors_past_sides.note();
        return Ok(None);
    }
    if k.floors_past_sides.refused() {
        return Ok(None);
    }
    let made = match united(k, source, &notches, &openings, options) {
        Ok(Some(made)) => made,
        Ok(None) => {
            k.floors_past_sides.note_refused();
            return Ok(None);
        }
        Err(e) => {
            k.floors_past_sides.note_refused();
            return declined(Err(e));
        }
    };
    // adopting writes into the caller's stores: a cancellation stops before it
    k.check_cancelled(OP)?;
    isolated::adopt(made, caller).map(Some)
}
