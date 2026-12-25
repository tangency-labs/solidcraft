//! Not upstream (solidcraft#37123): the piece of a hole's inset wall past the side next to the
//! one the hole runs into, taken out of an inset shell's cavity.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`pieces`] | none |
//! | [`cavity`] | none |
//!
//! **The event** is [`short_wall::cut_open`]'s: a hole runs into a wall P of a pocket, and moved
//! in by the wall it crosses the line or circle of the pocket's next side N twice past their
//! corner. Between the two crossings the hole's moved wall lies in the material beyond N', where
//! no edge of the body leads to it, so the offset leaves it out and the cavity comes within less
//! than the wall of the hole.
//!
//! **What is built.** The cavity is made as if the event were not there, and the part of the
//! grown hole past N' is subtracted from it: a prism over the lens between the hole's moved
//! circle and N', its flat or round back moved off N' into the void so that it lies on no face of
//! the cavity. All of the prism is inside the hole grown by the wall, which belongs to no cavity,
//! so nothing is taken away that should stay, wherever the back lies. It is moved by half the
//! depth at which the hole's moved wall meets P': short of there the cavity has no face on the
//! hole's cylinder for the prism to lie on. The prism's round face is marked as the hole's offset
//! and carries the hole's tags.
//!
//! **Its ends.** P, N and the hole run between the same two planes square to them, both facing
//! out of the body (a hole and a pocket right through). At a plane kept closed the cavity ends a
//! wall short of it, and the prism ends on the plane. At an opening the cavity ends on the plane,
//! and the prism goes on past it by the wall; the body must not reach past the plane there.
//!
//! **Where it declines** (the shell is then refused, as `eliminated_strip::rails` says): other
//! ends, such as a blind pocket's; a prism that is not made; a cavity that is no solid once the
//! prism is taken out; a prism that takes nothing away, the event then being no lost piece of the
//! hole's wall; or a cavity that still reaches into the grown hole. The last happens where
//! another wall the hole runs into closes to nothing in the same inset, and it is read off the
//! cavity itself: no end, quarter or middle of its edges may lie inside the grown hole between
//! the prism's ends.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::cancel::privately;
use super::clip::{face_hull, projection};
use super::consumed::plane;
use super::eliminated_strip::neighbour;
use super::isolated;
use super::p2::ShellOptions;
use super::short_wall::{self, PastSide, Section};
use super::step_gaps::LoopGaps;
use crate::boolean::api_brep::{boolean_difference, boolean_intersection};
use crate::error::{EntityRef, Result};
use crate::geom::attribute::{ids, Attribute, AttributeValue, Behavior};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume_default;
use crate::math::{Point3, Vec3};
use crate::primitive::api_primitives::{create_box, create_cylinder_on};
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::{p1 as bp1, p5 as bp5};
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{Brep, FaceId};

const OP: &str = "offset::offset_executive::past_side";

/// A piece of a hole's inset wall to take out of the cavity.
pub(super) struct Piece {
    /// The wall P the hole runs into: the offset need not refuse its event.
    pub(super) wall: FaceId,
    prism: Brep,
    grown: Grown,
}

/// A hole grown by the wall: its axis from `from` along the unit `v` for `height`, radius `r`.
struct Grown {
    from: Point3,
    v: Vec3,
    height: f64,
    r: f64,
}

impl Grown {
    /// Whether an end, a quarter or the middle of an edge of `cavity` lies deeper inside than
    /// twice the tolerance, between the ends or on one.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and the curve evaluations; a cancellation.
    fn is_entered(&self, k: &Kernel, cavity: &Brep) -> Result<bool> {
        let tol = 2.0 * cavity.tolerance();
        for e in bp1::edges(cavity, None)? {
            k.check_cancelled(OP)?;
            let Some(curve) = edge::curve(cavity, e)? else {
                continue;
            };
            let span = edge::interval(cavity, e)?;
            for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let to = curve.evaluate_point(k, span.evaluate(part))? - self.from;
                let h = to.dot(self.v);
                if h >= -tol && h <= self.height + tol && (to - self.v * h).length() < self.r - tol
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// Whether the outside of the body lies along face `p`.
fn on_the_outside(b: &Brep, p: FaceId) -> Result<bool> {
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(false);
    };
    Ok(match (b.faceuse(fu)?.shell, b.infinite_region()) {
        (Some(shell), Some(infinite)) => b.shell(shell)?.region == Some(infinite),
        _ => false,
    })
}

/// The pieces of `b`'s holes past a pocket's next side in its inset by `d`, `open` the faces
/// the shell opens and `parallel` the sine of the tangency tolerance. A piece whose prism is
/// not made is left out: the offset refuses it.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations; a cancellation, or an unported
/// step, of the prisms.
pub(super) fn pieces(
    k: &mut Kernel,
    b: &Brep,
    open: &[FaceId],
    d: f64,
    parallel: f64,
) -> Result<Vec<Piece>> {
    let mut out = Vec::new();
    for p in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if open.contains(&p) || !on_the_outside(b, p)? {
            continue;
        }
        let Some(fu) = face2::outer_faceuse(b, p)? else {
            continue;
        };
        let [lu] = b.faceuse(fu)?.loopuses[..] else {
            continue;
        };
        let uses = eu1::loopuse_edgeuses(b, lu)?;
        let &[u0, u1, u2, u3] = uses.as_slice() else {
            continue;
        };
        for (across, ends) in [([u0, u2], [u1, u3]), ([u1, u3], [u0, u2])] {
            let (Some((e1, f1)), Some((e2, f2))) =
                (neighbour(b, p, across[0])?, neighbour(b, p, across[1])?)
            else {
                continue;
            };
            if e1 == e2 || f1 == f2 || open.contains(&f1) || open.contains(&f2) {
                continue;
            }
            let Some(past) = short_wall::cut_open(k, b, p, across, d, parallel, open)? else {
                continue;
            };
            let (Some((_, end1)), Some((_, end2))) =
                (neighbour(b, p, ends[0])?, neighbour(b, p, ends[1])?)
            else {
                continue;
            };
            let Some(heights) = heights(k, b, &past, [end1, end2], p, open, d)? else {
                continue;
            };
            let Section::Circle { at, r, .. } = past.round else {
                continue;
            };
            let ([x, y, v], [low, high]) = (past.axes, heights);
            let grown = Grown {
                from: past.origin + x * at[0] + y * at[1] + v * low,
                v,
                height: high - low,
                r,
            };
            match privately(k, |k| prism(k, b, &past, heights)) {
                Ok(Some(prism)) => out.push(Piece {
                    wall: p,
                    prism,
                    grown,
                }),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(None) | Err(_) => {}
            }
        }
    }
    Ok(out)
}

/// From where to where along the walls the prism runs, measured from the section's origin;
/// `None` where the walls do not run between two planes as the module notes ask.
fn heights(
    k: &Kernel,
    b: &Brep,
    past: &PastSide,
    ends: [FaceId; 2],
    p: FaceId,
    open: &[FaceId],
    d: f64,
) -> Result<Option<[f64; 2]>> {
    let tol = b.tolerance();
    let [_, _, v] = past.axes;
    let mut at = [None; 2];
    for end in ends {
        let Some(face) = plane(b, end)? else {
            return Ok(None);
        };
        if face.normal.cross(v).length() > past.slack {
            return Ok(None);
        }
        // facing out of the body: up at the top, down at the bottom
        let slot = usize::from(face.normal.dot(v) > 0.0);
        if let Some(h) = at.get_mut(slot) {
            *h = Some(((face.origin - past.origin).dot(v), end));
        }
    }
    let [Some((low, bottom)), Some((high, top))] = at else {
        return Ok(None);
    };
    if high - low <= tol {
        return Ok(None);
    }
    for f in [p, past.side, past.hole] {
        let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
        for u in face4::vertices(b, f, None, false, None)? {
            let h = (b.vertex(u)?.point - past.origin).dot(v);
            from = from.min(h);
            to = to.max(h);
        }
        if (from - low).abs() > tol || (to - high).abs() > tol {
            return Ok(None);
        }
    }
    let mut out = [low, high];
    for (end, sign, h) in [(bottom, -1.0, 0), (top, 1.0, 1)] {
        if !open.contains(&end) {
            continue;
        }
        let Some(h) = out.get_mut(h) else {
            return Ok(None);
        };
        let from = past.origin + v * *h;
        for f in bp1::faces(b, None)? {
            k.check_cancelled(OP)?;
            if !face_hull(k, b, f, &mut |q| projection(q, from, v * sign).1 <= tol)? {
                return Ok(None);
            }
        }
        *h += sign * d;
    }
    Ok(Some(out))
}

/// The prism over the lens of `past` between the heights `low` and `high` (the module notes),
/// its round face carrying the hole's tags; `None` where it is no solid.
fn prism(k: &mut Kernel, b: &Brep, past: &PastSide, [low, high]: [f64; 2]) -> Result<Option<Brep>> {
    let [x, y, v] = past.axes;
    let place = |q: [f64; 2], h: f64| past.origin + x * q[0] + y * q[1] + v * h;
    let way = |n: [f64; 2]| x * n[0] + y * n[1];
    let on = |centre: Point3, seam: Vec3| Axis2Placement::from_stored(centre, seam, v.cross(seam));
    let Section::Circle { at, r, .. } = past.round else {
        return Ok(None);
    };
    // the way out of the material at the back: the seam lies on that side, off the lens
    let n = match past.back {
        Section::Line { n, .. } => n,
        Section::Circle {
            at: centre, out, ..
        } => {
            let to = [at[0] - centre[0], at[1] - centre[1]];
            let far = (to[0] * to[0] + to[1] * to[1]).sqrt();
            to.map(|t| t * out / far)
        }
    };
    if !(n[0].is_finite() && n[1].is_finite()) {
        return Ok(None);
    }
    let round = create_cylinder_on(k, &on(place(at, low), way(n)), r, high - low)?;
    // the other body goes past the cylinder's ends
    let over = high - low;
    let mut made = match past.back {
        Section::Line { n, c } => {
            let off = c - (n[0] * at[0] + n[1] * at[1]);
            let foot = [at[0] + off * n[0], at[1] + off * n[1]];
            let (into, reach) = (way(n) * -1.0, 2.0 * (r + off.abs()));
            let mut beyond = create_box(
                k,
                Point3::new(-reach, 0.0, 0.0),
                2.0 * reach,
                reach,
                3.0 * over,
            )?;
            let placement =
                Axis2Placement::from_stored(place(foot, low - over), into.cross(v), into);
            bp5::transform(k, &mut beyond, &placement, None, false)?;
            boolean_intersection(k, round, beyond)?
        }
        Section::Circle { at: centre, r, out } => {
            // off the lens, which lies towards the hole's axis from this one's
            let seam = way(n) * -out;
            let other = create_cylinder_on(k, &on(place(centre, low - over), seam), r, 3.0 * over)?;
            if out > 0.0 {
                boolean_intersection(k, round, other)?
            } else {
                boolean_difference(k, round, other)?
            }
        }
    };
    made.refresh_cached_topology();
    if !is_manifold_solid(&made)? {
        return Ok(None);
    }
    let mut found = Vec::new();
    for f in bp1::faces(&made, None)? {
        if past.is_round(k, &made, f)? {
            found.push(f);
        }
    }
    let [f] = found[..] else {
        return Ok(None);
    };
    for (_, a) in b.entity_attributes(EntityRef::Face(past.hole)) {
        if a.behavior() != Behavior::Temp
            && (a.attribute_id() >= ids::USER_1 || a.attribute_id() == ids::OPS_HISTORY)
        {
            made.add_attribute(EntityRef::Face(f), carried(a))?;
        }
    }
    made.add_attribute(
        EntityRef::Face(f),
        Attribute::long(ids::OFFSET_ROLE, ids::OFFSET_ROLE_COPY, Behavior::Copy),
    )?;
    Ok(Some(made))
}

/// A copy of `a` for another B-rep, one given by reference staying so.
fn carried(a: &Attribute) -> Attribute {
    let (id, behavior) = (a.attribute_id(), a.behavior());
    match a.value() {
        AttributeValue::Long(v) if behavior.is_reference() => Attribute::long(id, *v, behavior),
        AttributeValue::Vector3d(v) if behavior.is_reference() => {
            Attribute::vector3d(id, *v, behavior)
        }
        AttributeValue::Color(v) if behavior.is_reference() => Attribute::color(id, *v, behavior),
        _ => a.make_copy(),
    }
}

/// The least share of the cavity's volume a piece of a hole's wall takes out of it. A cut that
/// takes less only divides the cavity's faces and edges.
const LEAST_TAKEN: f64 = 1e-8;

/// The volume `b` holds.
fn volume(k: &Kernel, b: &Brep) -> Result<f64> {
    let mut own = b.clone_standing_for_self_keeping_definitions()?;
    Ok(brep_volume_default(k, &mut own, 0.1 * LEAST_TAKEN)?.abs())
}

/// The private cavity of `source` (`open` kept) with `pieces` taken out of it, not yet
/// registered with a caller ([`isolated::adopt`]); `None` where it is not made, `source` then
/// as it came.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made.
pub(super) fn cavity(
    k: &mut Kernel,
    source: &Brep,
    options: ShellOptions,
    open: &[FaceId],
    recharted_shell_triangles: bool,
    loop_gaps: LoopGaps,
    pieces: Vec<Piece>,
) -> Result<Option<Brep>> {
    let doing_boolean = k.context.doing_boolean();
    let made: Result<Option<Brep>> = (|| {
        let mut source = source.clone_standing_for_self_keeping_definitions()?;
        let walls: Vec<FaceId> = pieces.iter().map(|p| p.wall).collect();
        let mut cavity = isolated::private_cavity(
            k,
            &mut source,
            options,
            open,
            recharted_shell_triangles,
            loop_gaps,
            &walls,
        )?;
        let mut holes = Vec::new();
        for piece in pieces {
            k.check_cancelled(OP)?;
            cavity.refresh_cached_topology();
            let before = volume(k, &cavity)?;
            cavity = privately(k, |k| boolean_difference(k, cavity, piece.prism))?;
            if volume(k, &cavity)? >= before * (1.0 - LEAST_TAKEN) {
                return Ok(None);
            }
            holes.push(piece.grown);
        }
        cavity.refresh_cached_topology();
        for hole in holes {
            if hole.is_entered(k, &cavity)? {
                return Ok(None);
            }
        }
        Ok(is_manifold_solid(&cavity)?.then_some(cavity))
    })();
    // a Boolean leaves it set where it fails (`past_opening`)
    k.context.set_doing_boolean(doing_boolean);
    match made {
        Err(e) if !e.is_unported_or_cancelled() => Ok(None),
        made => made,
    }
}
