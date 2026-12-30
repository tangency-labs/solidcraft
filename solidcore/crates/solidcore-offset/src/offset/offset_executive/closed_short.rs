//! Not upstream (solidcraft#13704): an inset shell whose hollow closes before it reaches an
//! opening.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`cavity`] | none |
//! | [`staying_closed`] | none |
//! | `end_beyond`, `cap` (private) | none |
//!
//! **The event.** An open face O on a plane P is a whole disc, and the face N round it is a
//! sphere or a cone that narrows towards P and on past it. The inset of N narrows too, and from
//! some wall on it has closed, in the ball's top or the cone's tip, before it gets to P. The
//! hollow does not reach O there. An offset that keeps each face's loops still gives N's inset a
//! rim on P, where it has no point.
//!
//! **When.** Only once the ordinary offset of the body, with all its retries, was refused
//! (`shell_completed`, `p2.rs`): many such parts build without this, and stay as they are.
//!
//! **How it is decided** (`end_beyond`), in closed form: the inset of
//! a ball of radius R ends `R - t` from its centre, the inset of a cone in a tip `t / sin` of
//! its semi-angle before the cone's own. That end is to lie on the body's side of P by more
//! than the tolerance.
//!
//! **What is built.** The body is completed past O with what is missing of the ball or the
//! cone (`cap`), and the inset of that body is the cavity. Every wall of the body is a wall of
//! the completed one, and past P it has none but N's own, whose inset ends below P: so the
//! hollow is that of the body, and nothing of it lies past P. Faces open elsewhere stay open.
//!
//! **Where it declines** (the shell stays refused, and says why the ordinary offset was). No
//! event is proved: also where the hollow just touches P, which leaves no wall in that point. An
//! open face is not flat, or a face left closed lies on its plane; the body reaches past P, where
//! the cap could meet it; or the cap, the completed body or its inset is refused. So is an inset
//! that lost its end ([`hollow_ends_at`]): a hole across the body can part it from the rest of the
//! hollow, and such a piece can go missing without a word.
//!
//! The shell's own check that each opening is open ([`crate::offset::wall_room::opening_lost`])
//! leaves out the faces of [`staying_closed`].
//!
//! Deviations: none (no upstream counterpart). No recursion; the searches are bounded by the
//! open faces' edges and by the body's faces.

use super::cancel::privately;
use super::clip::{cutter_beyond, face_hull, projection};
use super::consumed::Plane;
use super::covered_opening::{hollow, no_solid, openings, solid, Opening};
use super::isolated;
use super::p2::{OffsetNotifications, ShellOptions};
use super::past_opening::{as_it_came, on_plane, Side};
use crate::boolean::api_brep::{boolean_intersection, boolean_union};
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::offset::wall_room::hollow_ends_at;
use crate::primitive::api_primitives::{create_cone, create_sphere};
use crate::query::api_queries::face_normal_at_vertex;
use crate::surface::implicit::AnalyticSupport;
use crate::topology::brep::seam_turn::join_split_ends;
use crate::topology::brep::{p1 as bp1, p5 as bp5};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{edge, vertex, Brep, FaceId, VertexId};

const OP: &str = "offset::offset_executive::closed_short";

/// What completes the body past an open disc on the plane `at`.
#[derive(Clone, Copy, Debug)]
enum End {
    /// The part past the plane of the ball of `radius` placed at `placement`.
    Ball {
        placement: Axis2Placement,
        radius: f64,
    },
    /// The cone on the disc of `radius` placed at `placement`, `height` high.
    Tip {
        placement: Axis2Placement,
        radius: f64,
        height: f64,
    },
}

/// Whether every face of `b` but the open face `o` stays on the body's side of `p`. The faces
/// `round` it do: they meet `p` in `o`'s rim, which is the whole circle their surface has on `p`
/// and an edge of theirs, so none of them goes on past it.
fn nothing_beyond(k: &Kernel, b: &Brep, o: FaceId, round: &[FaceId], p: Plane) -> Result<bool> {
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if f != o
            && !round.contains(&f)
            && !face_hull(k, b, f, &mut |q| {
                projection(q, p.origin, p.normal).1 <= b.tolerance()
            })?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// How the body goes on past its open face `o` on the plane `p` where the inset by `wall` of the
/// one surface round `o` ends before it reaches `p` (module docs); `None` for any other face. The
/// faces `round` it are added to the list.
fn end_beyond(
    k: &Kernel,
    b: &Brep,
    o: FaceId,
    p: Plane,
    wall: f64,
    round: &mut Vec<FaceId>,
) -> Result<Option<End>> {
    if face2::loops(b, o, false, None)?.len() != 1 {
        return Ok(None);
    }
    let mut rim: Option<(VertexId, FaceId, Point3)> = None;
    for e in face4::edges(b, o, None, false, None)? {
        k.check_cancelled(OP)?;
        let &[g, h] = edge::faces(b, e, None)?.as_slice() else {
            return Ok(None);
        };
        let f = if g == o { h } else { g };
        round.push(f);
        let Some(v) = edge::start_vertex(b, e)? else {
            return Ok(None);
        };
        let at = b.vertex(v)?.point;
        let Some((_, first, from)) = rim else {
            rim = Some((v, f, at));
            continue;
        };
        // the pieces a seam splits the face into lie on one surface
        if f != first {
            let (Some(one), Some(other)) = (face2::surface(b, first)?, face2::surface(b, f)?)
            else {
                return Ok(None);
            };
            let region = Extent3d::from_points(from, at);
            if one.same_analytic_surface(other, b.tolerance(), &region) != Some(true) {
                return Ok(None);
            }
        }
    }
    let Some((v, f, at)) = rim else {
        return Ok(None);
    };
    let Some(support) = face2::surface(b, f)?.and_then(AnalyticSupport::of) else {
        return Ok(None);
    };
    let Some(outer) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    // (reading a normal may build UV points, which the ordinary offset must not inherit)
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    let normal = face_normal_at_vertex(k, &mut probe, v, f, outer)?.value;
    let rising = normal.dot(p.normal);
    let tolerance = b.tolerance();
    match support {
        AnalyticSupport::Sphere { placement, radius } => {
            let height = p.normal.dot(p.origin - placement.origin());
            let outward = normal.dot(at - placement.origin()) > 0.0;
            // the inset's top lies this far below the plane
            let short = height - (radius - wall);
            Ok((outward && height > 0.0 && short > tolerance)
                .then_some(End::Ball { placement, radius }))
        }
        AnalyticSupport::Cone { placement, .. } => {
            let axis = placement.z_axis();
            let centre = placement.origin() + axis * axis.dot(at - placement.origin());
            let radius = (at - centre).length();
            if axis.cross(p.normal).length() * radius > tolerance || radius <= tolerance {
                return Ok(None);
            }
            let across = normal.dot(at - centre) / radius;
            if !(across > 0.0 && rising > 0.0) {
                return Ok(None);
            }
            let short = (wall - radius * across) / rising;
            let x = placement.x_axis();
            Ok((short > tolerance).then(|| End::Tip {
                placement: Axis2Placement::from_stored(centre, x, p.normal.cross(x)),
                radius,
                height: radius * across / rising,
            }))
        }
        _ => Ok(None),
    }
}

/// The solid `end` past the plane `p`.
fn cap(k: &mut Kernel, end: End, p: Plane) -> Result<Brep> {
    let origin = Point3::ZERO;
    match end {
        End::Tip {
            placement,
            radius,
            height,
        } => {
            let mut tip = create_cone(k, origin, radius, 0.0, height)?;
            privately(k, |k| bp5::transform(k, &mut tip, &placement, None, false))?;
            Ok(tip)
        }
        End::Ball { placement, radius } => {
            let mut ball = create_sphere(k, origin, radius)?;
            privately(k, |k| bp5::transform(k, &mut ball, &placement, None, false))?;
            let cutter = cutter_beyond(k, &ball, p)?.ok_or_else(no_solid)?;
            as_it_came(k, |k| {
                privately(k, |k| boolean_intersection(k, ball, cutter))
            })
        }
    }
}

/// Takes out the vertices the completed body `b` keeps on the plane `p` where the rim crossed the
/// seam of the face round it: left there, each splits the seam of one face, and a seam that has no
/// end there has no such corner in its inset either.
fn join_seam(k: &mut Kernel, b: &mut Brep, p: Plane) -> Result<()> {
    for v in bp1::vertices(b, None)? {
        k.check_cancelled(OP)?;
        let (low, high) = projection(b.vertex(v)?.point, p.origin, p.normal);
        let on = low >= -b.tolerance() && high <= b.tolerance();
        if let (true, &[f]) = (on, vertex::faces(b, v)?.as_slice()) {
            privately(k, |k| join_split_ends(k, b, f, &[v]))?;
        }
    }
    b.refresh_cached_topology();
    Ok(())
}

impl End {
    /// Where the inset by `wall` ends towards the plane whose unit normal is `n`.
    fn of_inset(self, n: Vec3, wall: f64) -> Point3 {
        match self {
            Self::Ball { placement, radius } => placement.origin() + n * (radius - wall),
            Self::Tip {
                placement,
                radius,
                height,
            } => {
                let slant = (radius * radius + height * height).sqrt();
                placement.origin() + n * (height - wall * slant / radius)
            }
        }
    }
}

/// An opening the hollow does not reach: its face, the faces round it, its plane and what
/// completes the body there.
struct Unreached {
    face: FaceId,
    round: Vec<FaceId>,
    plane: Plane,
    end: End,
}

/// The openings of `b` that its hollow does not reach (module docs, "How it is decided"), among
/// all of them; none where they are not all flat.
fn unreached(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<(Vec<Opening>, Vec<Unreached>)> {
    let Some(found) = openings(k, b, open)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let mut ends = Vec::new();
    for &Opening { plane, ref faces } in &found {
        for &face in faces {
            let mut round = Vec::new();
            if let Some(end) = end_beyond(k, b, face, plane, wall, &mut round)? {
                if nothing_beyond(k, b, face, &round, plane)? {
                    ends.push(Unreached {
                        face,
                        round,
                        plane,
                        end,
                    });
                }
            }
        }
    }
    Ok((found, ends))
}

/// The faces of `open` that the hollow of the inset by `wall` of `b`, those faces kept, is proved
/// to close before it reaches: the shell keeps them whole.
///
/// # Errors
///
/// A cancellation, or an unported step, of any query made.
pub(super) fn staying_closed(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<Vec<FaceId>> {
    match unreached(k, b, open, wall) {
        Ok((_, ends)) => Ok(ends.into_iter().map(|end| end.face).collect()),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(Vec::new()),
    }
}

/// The cavity of the inset shell of `source` (`open` kept, `options` inward) where it closes
/// before it reaches an opening: the inset of the body completed past that opening, registered
/// with `caller` as the offset's result (module docs). `None` where it declines; `source` is
/// then as it came. `mated` is set where a parted tangent edge was mated.
///
/// # Errors
///
/// A refused step; a cancellation, or an unported step, of any call made; those of the attribute stores.
pub(super) fn cavity(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
    mated: &mut bool,
    caller: &mut OffsetNotifications<'_>,
) -> Result<Option<Brep>> {
    // a query the decision cannot answer declines it
    let wall = -options.offset.distance;
    let (found, ends) = match unreached(k, source, open, wall) {
        Ok(decided) => decided,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    if ends.is_empty() {
        return Ok(None);
    }
    let mut part = source.clone_standing_for_self_keeping_definitions()?;
    for &Unreached { plane, end, .. } in &ends {
        k.check_cancelled(OP)?;
        let cap = cap(k, end, plane)?;
        part = solid(as_it_came(k, |k| {
            privately(k, |k| boolean_union(k, part, cap))
        })?)?;
        join_seam(k, &mut part, plane)?;
    }
    let mut kept = Vec::new();
    for f in bp1::faces(&part, None)? {
        for opening in &found {
            if on_plane(&part, f, opening.plane, part.tolerance())? == Some(true) {
                kept.push(f);
            }
        }
    }
    let made = hollow(k, Side { part, open: kept }, options, mated)?;
    for Unreached {
        round, plane, end, ..
    } in &ends
    {
        let at = end.of_inset(plane.normal, wall);
        if !hollow_ends_at(k, source, &made, [open, round], at, wall)? {
            return Err(no_solid());
        }
    }
    // adopting writes into the caller's stores: a cancellation stops before it
    k.check_cancelled(OP)?;
    isolated::adopt(made, caller).map(Some)
}
