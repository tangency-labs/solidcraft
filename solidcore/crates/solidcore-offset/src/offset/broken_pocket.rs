//! An inward shell of a solid with a round pocket that breaks out through its outside, as a notch
//! cut down through the rim of a dome.
//!
//! The pocket is one cylinder, closed by no floor (a notch all the way through), one or two, each
//! square to its axis, and its rim runs over two faces of the outside or more. The wall grows it
//! while the faces beside it move in, so the pocket can break through where it did not: the
//! offset of the notch's side then meets the offset of the dome all the way down and past the
//! floor. The hollow has other edges there than the body, the floor's offset is cut where the
//! floor is a whole disc, and the seam of the side's offset lies off the hollow. The offset gives
//! each face the loops its own face has, and the shell is refused.
//!
//! [`shell_growing_pockets`] fills each such pocket, the faces beside it run on over it, makes the
//! hollow of what is left, and cuts the pockets, grown by the wall, out of that hollow.
//!
//! **Why the hollow is right.** The body is the filled body `A` less a pocket `P`. The offset is
//! mitred, as this kernel's is. Along each edge of the pocket's rim the body is what lies behind
//! both faces, so its hollow is what lies behind both offsets: the hollow of `A` less `P` grown.
//! Between the side and a floor `P` is what lies before both, so it grows to the cylinder a wall
//! wider with its floor a wall deeper. Where a floor does not end it, the pocket is cut as the
//! cylinder run on past the body; that `A` less it is the body, no more and no less, is measured.
//! A point of the grown cylinder is no farther than the wall from the cylinder, or lies in the
//! mitred corner round a floor. Where such a point is inside the body but not beside the pocket,
//! the way to the cylinder leaves the body within the wall, so the point is in no hollow.
//!
//! **An inside corner the pocket cut away** (solidcraft#46038). Filling the pocket can bring back
//! an inside corner that the body does not have: a hole over the corner of a slot. The wall round
//! such a corner is mitred, and its tip lies farther from the corner than the wall. Where that tip
//! lies in the grown cylinder, so does all of the corner's wall, as the cylinder is convex, and
//! nothing of it is left. Where it does not, the rest would stay solid with nothing beside it to
//! keep a wall from ([`corner_stays`]).
//!
//! **Beside an open dome** (solidcraft#46115, [`shell_keeping_the_dome`]). A wall that runs smoothly
//! into an open dome keeps the dome's rim up to where its inset meets the dome. Where a hole or a
//! cut runs near that meeting, the offset doesn't prove the rim and ends the wall square where the
//! dome begins, with too little left and no word of it. The same way round makes that rim whole:
//! fill, hollow, cut the grown pocket out. Here the pocket may have flat sides, and need not break
//! out; it has an edge with an open face. What is made stands only where more is left than with the
//! square end, and the body filled has no such end itself. Where the filled body has a hollow and
//! nothing of it is left, the shell is refused, and says that the walls around the cuts take it.
//!
//! **Where it declines** (`None`: the refusal, or the square end, stands). A pocket has another
//! face, meets its rim smoothly or has a part in the opening; it does not fill; the wall of an
//! inside corner that only the filled body has reaches past the grown pocket; a step does not
//! build; the hollow is no solid; or the wall is thinner than asked somewhere ([`wall_kept`]).
//!
//! Upstream: none (solidcraft#22792). Deviations: none. No recursion; the searches are bounded by
//! the body's faces.

use std::collections::{BTreeMap, BTreeSet};

use super::boss_over_edge::any_square_to;
use super::offset_executive::cancel::privately;
use super::offset_executive::clip::{edge_hull, projection};
use super::offset_executive::consumed::plane;
use super::offset_executive::p2::{shell_brep_simple_reporting, ShellOptions, SimpleShell};
use super::offset_executive::past_opening::as_it_came;
use super::offset_executive::patch_solid::inherit;
use super::thin_features::{oriented_cylinder, remove_cap_rims, MAX_FEATURES, TANGENT_DEG};
use super::wall_room::wall_kept;
use crate::blend::feature_executive::{defeature_and_rebuild, RebuildBrepType};
use crate::boolean::api_brep::boolean_difference;
use crate::curve::curve::CurveKind;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Reason, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, Behavior};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume_default;
use crate::math::{Point3, Vec3};
use crate::primitive::api_primitives::create_cylinder_on;
use crate::query::api_queries::brep_bounding_box;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::p5::{
    remove_topological_edges_and_vertices, remove_topological_joins_between_curves,
};
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2, p3 as eu3};
use crate::topology::face::p2::outer_faceuse;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};

/// The relative accuracy the volumes are measured to.
const ACCURACY: f64 = 1e-9;

/// The steps an edge is looked at in for where it runs through a pocket.
const STEPS: usize = 32;

/// How much longer than straight a [`STEPS`]th of an edge is taken to be at most: a half circle is
/// pi / 2 times its chord.
const LONGER: f64 = 2.0;

/// The most pieces a curved edge is looked at in, where it runs along beside a pocket.
const MOST_LOOKS: usize = 4096;

/// The halvings that find where an edge enters a pocket, to the last bits of its parameter.
const HALVINGS: usize = 52;

/// A round pocket that breaks out, or a cut with flat sides (module docs).
struct Pocket {
    /// Its side's faces and its floors, in id order.
    faces: Vec<FaceId>,
    origin: Point3,
    axis: Vec3,
    sides: Sides,
}

/// What a pocket takes away.
enum Sides {
    /// A cylinder about the axis.
    Round {
        radius: f64,
        /// The heights of its floors along the axis from `origin`, where it has them: the lower,
        /// which faces along the axis, and the upper.
        floors: [Option<f64>; 2],
    },
    /// What lies before every one of these flat sides, each a point and its normal, into the cut.
    Flat {
        first: (Point3, Vec3),
        others: Vec<(Point3, Vec3)>,
    },
}

impl Pocket {
    /// What it takes away, grown by `wall`: a cylinder from floor to floor, and to the height in
    /// `ends` where no floor ends it; or what lies before the flat sides, each moved out, farther
    /// than `ends` lie apart.
    fn tool(&self, k: &mut Kernel, wall: f64, ends: (f64, f64)) -> Result<Brep> {
        let (radius, [lower, upper]) = match &self.sides {
            Sides::Round { radius, floors } => (*radius, *floors),
            Sides::Flat { first, others } => return self.before(k, *first, others, wall, ends),
        };
        let from = lower.map_or(ends.0, |h| h - wall);
        let to = upper.map_or(ends.1, |h| h + wall);
        let x = self.axis.cross(any_square_to(self.axis)).unitize()?;
        let base = self.origin + self.axis * from;
        let frame = Axis2Placement::from_stored(base, x, self.axis.cross(x));
        create_cylinder_on(k, &frame, radius + wall, to - from)
    }

    /// [`Self::tool`] of a cut with the flat sides `first` and `others`.
    fn before(
        &self,
        k: &mut Kernel,
        first: (Point3, Vec3),
        others: &[(Point3, Vec3)],
        wall: f64,
        ends: (f64, f64),
    ) -> Result<Brep> {
        // what lies before one side is a disc wider than the body run on along its normal; what
        // lies behind another is taken off it the same way
        let far = 2.0 * (ends.1 - ends.0);
        let before = |k: &mut Kernel, (on, n): (Point3, Vec3), turned: f64| {
            let beside = self.origin - on;
            let base = on - n * wall + (beside - n * n.dot(beside));
            let n = n * turned;
            let x = n.cross(any_square_to(n)).unitize()?;
            let frame = Axis2Placement::from_stored(base, x, n.cross(x));
            create_cylinder_on(k, &frame, far, far)
        };
        let mut tool = before(k, first, 1.0)?;
        for &side in others {
            let behind = before(k, side, -1.0)?;
            tool = privately(k, |k| boolean_difference(k, tool, behind))?;
        }
        Ok(tool)
    }

    /// How far `q` lies outside the pocket grown by `wall`, endless where no floor ends it:
    /// negative inside.
    fn outside(&self, q: Point3, wall: f64) -> f64 {
        let (radius, [lower, upper]) = match &self.sides {
            Sides::Round { radius, floors } => (*radius, *floors),
            Sides::Flat { first, others } => {
                let behind = |&(on, n): &(Point3, Vec3)| n.dot(on - q);
                return others.iter().map(behind).fold(behind(first), f64::max) - wall;
            }
        };
        let from = q - self.origin;
        let height = self.axis.dot(from);
        let side = (from - self.axis * height).length() - radius;
        let ends = [lower.map(|h| h - height), upper.map(|h| height - h)];
        ends.into_iter().flatten().fold(side, f64::max) - wall
    }
}

/// Gives the faces of `tool`, the pocket `p` of `b` grown, the attributes of the pocket's own,
/// and names them as offsets of those.
fn name_after(k: &Kernel, b: &Brep, p: &Pocket, tool: &mut Brep) -> Result<()> {
    for f in bp1::faces(tool, None)? {
        let flat = plane(tool, f)?;
        for &own in &p.faces {
            let same = match (flat, plane(b, own)?) {
                // a floor faces into the pocket, the tool's end away from it
                (Some(end), Some(floor)) => end.normal.dot(floor.normal) < 1e-6 - 1.0,
                (None, None) => oriented_cylinder(k, b, own)?.is_some(),
                _ => false,
            };
            if same {
                let made = EntityRef::Face(f);
                inherit(b, EntityRef::Face(own), tool, made)?;
                let role = Attribute::long(ids::OFFSET_ROLE, ids::OFFSET_ROLE_COPY, Behavior::Copy);
                tool.add_attribute(made, role)?;
                break;
            }
        }
    }
    Ok(())
}

/// The pocket face `side` of `b` belongs to; `None` where that is no round pocket that breaks out,
/// or, with `any_rim`, no round pocket at all.
/// `probe` is a measurement copy of `b`, and `size` how far `b` reaches.
fn pocket(
    k: &Kernel,
    b: &Brep,
    probe: &mut Brep,
    side: FaceId,
    size: f64,
    any_rim: bool,
) -> Result<Option<Pocket>> {
    let hole =
        |f| -> Result<Option<(Point3, Vec3, f64)>> {
            Ok(oriented_cylinder(k, b, f)?
                .and_then(|(o, a, r, inside)| (!inside).then_some((o, a, r))))
        };
    let Some((origin, axis, radius)) = hole(side)? else {
        return Ok(None);
    };
    let near = b.tolerance();
    let leans = |d: Vec3| d.cross(axis).length() * size > slack(near);
    let mut floors: [Option<f64>; 2] = [None; 2];
    let mut faces = BTreeSet::from([side]);
    let mut todo = vec![side];
    let mut rim: BTreeSet<EdgeId> = BTreeSet::new();
    let mut beside: BTreeSet<FaceId> = BTreeSet::new();
    while let Some(f) = todo.pop() {
        k.check_cancelled("offset::broken_pocket")?;
        if let Some((o, a, r)) = hole(f)? {
            let apart = (o - origin).cross(axis).length();
            if leans(a) || apart > near || (r - radius).abs() > near {
                return Ok(None);
            }
        } else {
            let Some(p) = plane(b, f)? else {
                return Ok(None);
            };
            if leans(p.normal) {
                return Ok(None);
            }
            let end = usize::from(p.normal.dot(axis) < 0.0);
            let height = axis.dot(p.origin - origin);
            let Some(floor) = floors.get_mut(end) else {
                return Ok(None);
            };
            if floor.is_some_and(|h| (h - height).abs() > near) {
                return Ok(None);
            }
            *floor = Some(height);
        }
        let own = outer_faceuse(probe, f)?;
        for e in face_edges(b, f)? {
            let sides = edge::faces(b, e, None)?;
            // (a seam has the one face)
            let (Some(&one), Some(&two)) = (sides.first(), sides.get(1)) else {
                continue;
            };
            if one == two {
                continue;
            }
            let mut used = None;
            for u in edge::edgeuses(probe, e, None, None)? {
                if own.is_some() && eu1::faceuse(probe, u)? == own {
                    used = Some(u);
                }
            }
            let Some(used) = used else {
                return Ok(None);
            };
            let other = if one == f { two } else { one };
            // the faces past a smooth edge are the pocket's own, or it has another face
            if !eu2::is_tangent_sector(k, probe, used, TANGENT_DEG, false, true)?
                && eu2::is_convex_radial_sector(k, probe, used, 5, false, TANGENT_DEG)?
            {
                rim.insert(e);
                beside.insert(other);
            } else if faces.insert(other) {
                todo.push(other);
            }
        }
    }
    // a hole through one face has no corner in its rim: its offset is a hole still
    let mut corner = any_rim;
    'rim: for &e in &rim {
        k.check_cancelled("offset::broken_pocket")?;
        let ends = edge::start_end_vertices(b, e)?;
        for &g in rim.iter().filter(|&&g| g != e) {
            let others = edge::start_end_vertices(b, g)?;
            let meet = [ends.0, ends.1]
                .iter()
                .any(|v| v.is_some() && (*v == others.0 || *v == others.1));
            if meet {
                let past = |e| -> Result<Vec<FaceId>> {
                    let mut on = edge::faces(b, e, None)?;
                    on.retain(|f| !faces.contains(f));
                    Ok(on)
                };
                if past(e)? != past(g)? {
                    corner = true;
                    break 'rim;
                }
            }
        }
    }
    if !corner || faces.iter().any(|f| beside.contains(f)) {
        return Ok(None);
    }
    Ok(Some(Pocket {
        faces: faces.into_iter().collect(),
        origin,
        axis,
        sides: Sides::Round { radius, floors },
    }))
}

/// The pockets of `b`, which reaches `size` far, that break out and have no part in the opening
/// `open`.
fn pockets(k: &Kernel, b: &Brep, open: &[FaceId], size: f64) -> Result<Vec<Pocket>> {
    let mut probe: Option<Brep> = None;
    let mut found: Vec<Pocket> = Vec::new();
    for f in b.faces().ids() {
        if found.iter().any(|p| p.faces.contains(&f)) || oriented_cylinder(k, b, f)?.is_none() {
            continue;
        }
        let probe = match &mut probe {
            Some(probe) => probe,
            none => none.insert(b.clone_standing_for_self()?),
        };
        if let Some(p) = pocket(k, b, probe, f, size, false)? {
            if !p.faces.iter().any(|f| open.contains(f)) {
                found.push(p);
            }
        }
    }
    Ok(found)
}

/// The cut with flat sides that the flat face `side` of `b` belongs to: the flat faces that follow
/// each other over inside corners, and what lies before them all, seen from `middle`; `None` where it
/// has another face. Whether that is the cut, no more and no less, is measured by the caller.
fn flat_cut(
    k: &Kernel,
    b: &Brep,
    probe: &mut Brep,
    side: FaceId,
    middle: Point3,
) -> Result<Option<Pocket>> {
    let mut faces = BTreeSet::from([side]);
    let mut todo = vec![side];
    let mut flats = Vec::new();
    while let Some(f) = todo.pop() {
        k.check_cancelled("offset::broken_pocket")?;
        let Some(p) = plane(b, f)? else {
            return Ok(None);
        };
        flats.push((p.origin, p.normal));
        let own = outer_faceuse(probe, f)?;
        for e in face_edges(b, f)? {
            let sides = edge::faces(b, e, None)?;
            let (Some(&one), Some(&two)) = (sides.first(), sides.get(1)) else {
                continue;
            };
            let mut used = None;
            for u in edge::edgeuses(probe, e, None, None)? {
                if own.is_some() && eu1::faceuse(probe, u)? == own {
                    used = Some(u);
                }
            }
            let Some(used) = used else {
                return Ok(None);
            };
            let smooth = eu2::is_tangent_sector(k, probe, used, TANGENT_DEG, false, true)?;
            if !smooth && eu2::is_convex_radial_sector(k, probe, used, 5, false, TANGENT_DEG)? {
                continue;
            }
            let other = if one == f { two } else { one };
            if faces.insert(other) {
                todo.push(other);
            }
        }
    }
    let mut flats = flats.into_iter();
    Ok(flats.next().map(|first| Pocket {
        faces: faces.into_iter().collect(),
        origin: middle,
        axis: first.1,
        sides: Sides::Flat {
            first,
            others: flats.collect(),
        },
    }))
}

/// The pockets and flat cuts of `b` beside the open faces `open`: those with a face that shares an
/// edge with one, and runs not smoothly into it. `middle` is a point well inside what `b` reaches.
fn beside_the_opening(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    (size, middle): (f64, Point3),
) -> Result<Vec<Pocket>> {
    let mut probe = b.clone_standing_for_self()?;
    let mut found: Vec<Pocket> = Vec::new();
    let mut seen: BTreeSet<FaceId> = BTreeSet::new();
    for &o in open {
        let own = outer_faceuse(&probe, o)?;
        for e in face_edges(b, o)? {
            for f in edge::faces(b, e, None)? {
                if open.contains(&f)
                    || !seen.insert(f)
                    || found.iter().any(|p| p.faces.contains(&f))
                {
                    continue;
                }
                let mut used = None;
                for u in edge::edgeuses(&probe, e, None, None)? {
                    if own.is_some() && eu1::faceuse(&probe, u)? == own {
                        used = Some(u);
                    }
                }
                let Some(used) = used else {
                    continue;
                };
                if eu2::is_tangent_sector(k, &mut probe, used, TANGENT_DEG, false, true)? {
                    continue;
                }
                let cut = if plane(b, f)?.is_some() {
                    flat_cut(k, b, &mut probe, f, middle)?
                } else {
                    pocket(k, b, &mut probe, f, size, true)?
                };
                if let Some(p) = cut.filter(|p| !p.faces.iter().any(|f| open.contains(f))) {
                    found.push(p);
                }
            }
        }
    }
    Ok(found)
}

/// Takes the rims out of `filled` that the pocket `p` of `b` left between the faces beside it
/// and what they were run on by, so that each is one face again.
fn run_on(k: &mut Kernel, b: &Brep, filled: &mut Brep, p: &Pocket, seams_too: bool) -> Result<()> {
    remove_cap_rims(k, b, filled, &p.faces)?;
    if !seams_too && filled.faces().ids().all(|f| b.face(f).is_ok()) {
        return Ok(());
    }
    // that takes none out where one would leave a wider tolerance; here one may, and what is
    // built is measured
    let mut gone = BTreeSet::new();
    for &f in &p.faces {
        gone.extend(face_edges(b, f)?);
    }
    let mut ends = BTreeSet::new();
    for &e in &gone {
        let (from, to) = edge::start_end_vertices(b, e)?;
        ends.extend(from.into_iter().chain(to));
    }
    // (a seam that ran into the pocket is one edge again)
    let mut cut_seams = BTreeSet::new();
    if seams_too {
        for e in b.edges().ids() {
            let (from, to) = edge::start_end_vertices(b, e)?;
            let met = from.into_iter().chain(to).any(|v| ends.contains(&v));
            let on = edge::faces(b, e, None)?;
            if met && on.first() == on.last() {
                cut_seams.insert(e);
            }
        }
    }
    let edges: Vec<_> = b
        .edges()
        .ids()
        .filter(|e| !gone.contains(e) && !cut_seams.contains(e))
        .collect();
    let vertices: Vec<_> = b.vertices().ids().filter(|v| !ends.contains(v)).collect();
    remove_topological_edges_and_vertices(k, filled, Some(&edges), Some(&vertices))?;
    if seams_too {
        // (the piece of a seam built anew may hold the seam's circle its own way)
        let left: Vec<_> = filled.vertices().ids().collect();
        for v in left {
            if !vertices.contains(&v) && filled.vertex(v).is_ok() {
                remove_topological_joins_between_curves(k, filled, &[v])?;
            }
        }
    }
    filled.refresh_cached_topology();
    Ok(())
}

/// How far a pocket's surfaces may lie from where they are read, in a body of the tolerance
/// `near`: a small part of it. A direction leans by the rounding of where the body stands, and
/// takes a surface that much times the body's reach off.
fn slack(near: f64) -> f64 {
    near * 1e-3
}

/// The faces `open` of `b`, which reaches `size` far, in `filled`; `None` where one is not found.
/// A flat one may have become one with what it was run on by, under that piece's id; not with a
/// face of `b` that is not open.
fn openings(b: &Brep, filled: &Brep, open: &[FaceId], size: f64) -> Result<Option<Vec<FaceId>>> {
    let slack = slack(b.tolerance());
    let mut kept = Vec::new();
    for &f in open {
        if filled.face(f).is_ok() {
            kept.push(f);
            continue;
        }
        let Some(on) = plane(b, f)? else {
            return Ok(None);
        };
        let level = |of: &Brep, g: FaceId| -> Result<bool> {
            Ok(plane(of, g)?.is_some_and(|p| {
                p.normal.dot(on.normal) > 0.0
                    && p.normal.cross(on.normal).length() * size <= slack
                    && on.normal.dot(p.origin - on.origin).abs() <= slack
            }))
        };
        for g in b.faces().ids() {
            if filled.face(g).is_err() && !open.contains(&g) && level(b, g)? {
                return Ok(None);
            }
        }
        let mut new = Vec::new();
        for g in filled.faces().ids().filter(|&g| b.face(g).is_err()) {
            if level(filled, g)? {
                new.push(g);
            }
        }
        let &[f] = new.as_slice() else {
            return Ok(None);
        };
        kept.push(f);
    }
    Ok(Some(kept))
}

/// Where the edge `e` of `b`, run from 0 to 1, lies in the pocket `p`, by more than `slack`: every
/// place it enters or leaves, and places between. `None` where that can't be told.
///
/// The pocket is convex, so a straight edge has one stretch in it at most, about the place where it
/// is deepest in. Any other edge is halved until each piece is short enough to stay out, its ends
/// being as far out as they are ([`LONGER`]): no stretch is passed over.
fn within(k: &Kernel, b: &Brep, e: EdgeId, p: &Pocket, slack: f64) -> Result<Option<Vec<f64>>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(Some(Vec::new()));
    };
    let interval = b.edge(e)?.interval;
    let at = |s: f64| curve.evaluate_point(k, interval.evaluate(s));
    let out = |s: f64| -> Result<f64> { Ok(p.outside(at(s)?, -slack)) };
    // where it crosses between a place inside and one outside
    let crossing = |mut inner: f64, mut outer: f64| -> Result<f64> {
        for _ in 0..HALVINGS {
            let middle = 0.5 * (inner + outer);
            if out(middle)? < 0.0 {
                inner = middle;
            } else {
                outer = middle;
            }
        }
        Ok(inner)
    };
    if matches!(curve.kind(), CurveKind::Line(_)) {
        let (mut from, mut to) = (0.0, 1.0);
        for _ in 0..2 * HALVINGS {
            let third = (to - from) / 3.0;
            if out(from + third)? < out(to - third)? {
                to -= third;
            } else {
                from += third;
            }
        }
        // (the ends themselves, which the thirds only come near)
        let mut deepest = (0.5 * (from + to), out(0.5 * (from + to))?);
        for end in [0.0, 1.0] {
            let depth = out(end)?;
            if depth <= deepest.1 {
                deepest = (end, depth);
            }
        }
        if deepest.1 >= 0.0 {
            return Ok(Some(Vec::new()));
        }
        let end = |end: f64| -> Result<f64> {
            if out(end)? < 0.0 {
                Ok(end)
            } else {
                crossing(deepest.0, end)
            }
        };
        let (enters, leaves) = (end(0.0)?, end(1.0)?);
        let even = (0..=STEPS).map(|i| i as f64 / STEPS as f64);
        return Ok(Some(even.map(|t| enters + (leaves - enters) * t).collect()));
    }
    let mut found = Vec::new();
    let mut pieces = Vec::new();
    for i in 0..STEPS {
        pieces.push((i as f64 / STEPS as f64, (i + 1) as f64 / STEPS as f64));
    }
    let mut looks = 0;
    while let Some((from, to)) = pieces.pop() {
        looks += 1;
        if looks > MOST_LOOKS {
            return Ok(None);
        }
        let (first, last) = (out(from)?, out(to)?);
        found.extend(
            [(from, first), (to, last)]
                .iter()
                .filter(|x| x.1 < 0.0)
                .map(|x| x.0),
        );
        match (first < 0.0, last < 0.0) {
            (true, true) => {}
            (true, false) => found.push(crossing(from, to)?),
            (false, true) => found.push(crossing(to, from)?),
            (false, false) => {
                let way = LONGER * (at(to)? - at(from)?).length();
                if first + last < way {
                    let middle = 0.5 * (from + to);
                    pieces.extend([(from, middle), (middle, to)]);
                }
            }
        }
    }
    Ok(Some(found))
}

/// Where the offsets by `wall` of three faces meet, whose normals are `l`, `m` and `n` and which
/// meet at `at`. The nearer the normals lie to one plane, the farther off; no finite point where
/// they lie in one.
fn corner_tip(at: Point3, [l, m, n]: [Vec3; 3], wall: f64) -> Point3 {
    let mn = m.cross(n);
    at - (mn + n.cross(l) + l.cross(m)) * (wall / l.dot(mn))
}

/// Whether the wall round an inside corner of `filled` that the pocket `p` cuts away reaches past
/// the pocket grown by `wall` (module docs). The corner's edge runs through the pocket, so the
/// body has no such corner there. On a curved edge the tip is looked at from the places [`within`]
/// gives, not between them.
fn corner_stays(k: &Kernel, filled: &Brep, p: &Pocket, wall: f64) -> Result<bool> {
    let near = filled.tolerance();
    let mut probe = filled.clone_standing_for_self()?;
    // (a sliver no wider than what the kernel takes for one point is none; a tip endlessly far
    // off, or that is no number, is past)
    let past = |tip: Point3| !(tip - p.origin).length().is_finite() || p.outside(tip, wall) > near;
    // the normals of the faces at an inside corner of edges
    let mut corners: BTreeMap<VertexId, (Point3, BTreeMap<FaceId, Vec3>)> = BTreeMap::new();
    for e in filled.edges().ids() {
        k.check_cancelled("offset::broken_pocket")?;
        let sides = edge::faces(filled, e, None)?;
        let (Some(&one), Some(&two)) = (sides.first(), sides.get(1)) else {
            continue;
        };
        if one == two {
            continue;
        }
        let lost = within(k, filled, e, p, near)?;
        if lost.as_ref().is_some_and(Vec::is_empty) {
            continue;
        }
        let mut uses = Vec::new();
        for f in [one, two] {
            let own = outer_faceuse(&probe, f)?;
            for u in edge::edgeuses(&probe, e, None, None)? {
                if own.is_some() && eu1::faceuse(&probe, u)? == own {
                    uses.push(u);
                }
            }
        }
        let &[a, c] = uses.as_slice() else {
            return Ok(true);
        };
        if eu2::is_tangent_sector(k, &mut probe, a, TANGENT_DEG, false, true)?
            || eu2::is_convex_radial_sector(k, &mut probe, a, 5, false, TANGENT_DEG)?
        {
            continue;
        }
        // (only now: an edge along the pocket's wall, as a split of a dome can run, has no place to
        // find, and is no inside corner where it is smooth or an outside edge)
        let Some(lost) = lost else {
            return Ok(true);
        };
        let options = eu3::BinormalOptions::default();
        let interval = filled.edge(e)?.interval;
        let (start, end) = edge::start_end_vertices(filled, e)?;
        for s in lost {
            let t = interval.evaluate(s);
            let on = eu3::evaluate_binormal(k, &mut probe, a, t, false, &options)?;
            let other = eu3::evaluate_binormal(k, &mut probe, c, t, false, &options)?;
            let (m, n) = (on.face_normal.unitize()?, other.face_normal.unitize()?);
            // where both faces' offsets meet: a wall behind each
            if past(on.point - (m + n) * (wall / (1.0 + m.dot(n)))) {
                return Ok(true);
            }
            let at = [(0.0, start), (1.0, end)].into_iter().find(|v| v.0 == s);
            if let Some(v) = at.and_then(|v| v.1) {
                let (_, normals) = corners
                    .entry(v)
                    .or_insert_with(|| (on.point, BTreeMap::new()));
                normals.extend([(one, m), (two, n)]);
            }
        }
    }
    for (at, normals) in corners.into_values() {
        // faces flat to each other are one here; two make no more than the edge looked at above
        let mut apart: Vec<Vec3> = Vec::new();
        for n in normals.into_values() {
            let flat = |m: &Vec3| m.dot(n) > 0.0 && m.cross(n).length() < TANGENT_DEG.to_radians();
            if !apart.iter().any(flat) {
                apart.push(n);
            }
        }
        match *apart.as_slice() {
            [] | [_] | [_, _] => {}
            [l, m, n] if !past(corner_tip(at, [l, m, n], wall)) => {}
            _ => return Ok(true),
        }
    }
    Ok(false)
}

/// Whether `a` and `b` hold the same volume, to what the measure answers for.
fn same_volume(k: &Kernel, a: &Brep, b: &Brep) -> Result<bool> {
    let volume = |b: &Brep| brep_volume_default(k, &mut b.clone_standing_for_self()?, ACCURACY);
    let (a, b) = (volume(a)?, volume(b)?);
    Ok((a - b).abs() <= 2.0 * ACCURACY * a.abs().max(b.abs()))
}

/// How far the edges of `b` and `size` more reach along the axis of `p` from its origin.
fn reach(k: &Kernel, b: &Brep, p: &Pocket, size: f64) -> Result<Option<(f64, f64)>> {
    let mut ends = (f64::INFINITY, f64::NEG_INFINITY);
    for f in b.faces().ids() {
        for e in face_edges(b, f)? {
            if !edge_hull(k, b, e, &mut |q| {
                let (lower, upper) = projection(q, p.origin, p.axis);
                ends = (ends.0.min(lower), ends.1.max(upper));
                true
            })? {
                return Ok(None);
            }
        }
    }
    let ends = (ends.0 - size, ends.1 + size);
    Ok((ends.0.is_finite() && ends.1.is_finite()).then_some(ends))
}

/// The inward shell of `b` (`options`, `open` left open) with each round pocket that breaks out
/// grown on its own (module docs), for a shell the offset refused; `None` where `b` has no such
/// pocket or a step declines. The inside corners it has sharp are those of the shell without the
/// pockets.
///
/// # Errors
///
/// A cancellation of any call made. A step that fails any other way declines: this only adds to a
/// shell that was refused without it.
pub(super) fn shell_growing_pockets(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<SimpleShell>> {
    match as_it_came(k, |k| growing(k, b, options, open, Before::Refused)) {
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// The inward shell of `b` whose rim at an open dome was cut off flat, as `now` has it, or refused
/// (`None`), because a hole or a cut runs near where the wall's inset meets the dome: with each such
/// pocket grown on its own (module docs). `None` where `b` has no such pocket, a step declines, or no
/// more is left than in `now`: a flat rim only ever leaves too little.
///
/// # Errors
///
/// A cancellation; [`OffsetFailure::ShellCutsTakeHollow`] where the grown pockets take all of the
/// hollow.
pub(super) fn shell_keeping_the_dome(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
    now: Option<&Brep>,
) -> Result<Option<SimpleShell>> {
    let before = now.map_or(Before::DomeRefused, Before::FlatRim);
    match as_it_came(k, |k| growing(k, b, options, open, before)) {
        Err(e) if e.is_cancelled() || no_room(&e) => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// Whether `e` says that a shell leaves no hollow.
fn no_room(e: &SolidError) -> bool {
    matches!(
        e.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::ShellCutsTakeHollow { .. }))
    )
}

/// What came of a shell before its pockets are grown.
#[derive(Clone, Copy)]
enum Before<'a> {
    /// Refused, for pockets that break out ([`shell_growing_pockets`]).
    Refused,
    /// Refused, open at a dome ([`shell_keeping_the_dome`]).
    DomeRefused,
    /// Built, with the rim at the open dome cut off flat.
    FlatRim(&'a Brep),
}

/// [`shell_growing_pockets`], any failure of a step its own.
fn growing(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
    before: Before<'_>,
) -> Result<Option<SimpleShell>> {
    let wall = -options.offset.distance;
    let dome = !matches!(before, Before::Refused);
    let sharp = options.offset.extend_convex_edges && options.create_offset_solid;
    if !(wall.is_finite() && wall > 0.0 && sharp && is_manifold_solid(b)?) {
        return Ok(None);
    }
    let bounds = brep_bounding_box(k, b, false)?;
    let size = (bounds.max() - bounds.min()).length() + wall;
    let found = if dome {
        let middle = bounds.min() + (bounds.max() - bounds.min()) * 0.5;
        beside_the_opening(k, b, open, (size, middle))?
    } else {
        pockets(k, b, open, size)?
    };
    if found.is_empty() || found.len() > MAX_FEATURES {
        return Ok(None);
    }
    let mut filled = b.clone_standing_for_self_keeping_definitions()?;
    for p in &found {
        let taken = defeature_and_rebuild(
            k,
            &mut filled,
            &p.faces,
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::FromOtherBrep,
        )?;
        if taken.is_none() {
            return Ok(None);
        }
        filled.refresh_cached_topology();
        run_on(k, b, &mut filled, p, dome)?;
    }
    let Some(kept) = openings(b, &filled, open, size)? else {
        return Ok(None);
    };
    if !is_manifold_solid(&filled)? {
        return Ok(None);
    }
    for p in &found {
        if corner_stays(k, &filled, p, wall)? {
            return Ok(None);
        }
    }
    let mut again = filled.clone_standing_for_self_keeping_definitions()?;
    // (the shell of the filled body has its own second tries, which the offset alone has not)
    k.flat_rims.take();
    let SimpleShell {
        shell,
        seams,
        sharp_inside,
    } = shell_brep_simple_reporting(k, &filled, options, &kept)?;
    if k.flat_rims.take() && dome {
        return Ok(None);
    }
    let mut hollow = privately(k, |k| boolean_difference(k, filled, shell))?;
    hollow.refresh_cached_topology();
    let empty = |hollow: &Brep| hollow.faces().ids().next().is_none();
    // (only a hollow that is there can be taken by the pockets' walls)
    if empty(&hollow) {
        return Ok(None);
    }
    for p in &found {
        k.check_cancelled("offset::broken_pocket")?;
        let Some(ends) = reach(k, b, p, size)? else {
            return Ok(None);
        };
        let tool = p.tool(k, 0.0, ends)?;
        again = privately(k, |k| boolean_difference(k, again, tool))?;
        let mut tool = p.tool(k, wall, ends)?;
        name_after(k, b, p, &mut tool)?;
        hollow = privately(k, |k| boolean_difference(k, hollow, tool))?;
    }
    if !same_volume(k, &again, b)? {
        return Ok(None);
    }
    if dome && empty(&hollow) {
        let distance = options.offset.distance;
        return Err(SolidError::offset(
            "offset::broken_pocket",
            OffsetFailure::ShellCutsTakeHollow { distance },
        ));
    }
    let whole = b.clone_standing_for_self_keeping_definitions()?;
    let mut made = boolean_difference(k, whole, hollow)?;
    made.refresh_cached_topology();
    let mut whole = is_manifold_solid(&made)? && wall_kept(k, b, &made, open, wall)?;
    if let (true, Before::FlatRim(now)) = (whole, before) {
        let volume = |b: &Brep| brep_volume_default(k, &mut b.clone_standing_for_self()?, ACCURACY);
        let (is, was) = (volume(&made)?, volume(now)?);
        whole = is - was > 2.0 * ACCURACY * is.abs().max(was.abs());
    }
    Ok(whole.then_some(SimpleShell {
        shell: made,
        seams,
        sharp_inside,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::create_box;

    /// A plate with a 10 × 10 pocket through it, and a hole r 1 over the pocket's corner at
    /// (10, 10), its axis half a unit from that corner along the diagonal. The tip of the corner's
    /// wall of 3 lies at (7, 7), 4.243 from the corner; the grown hole is 4. With the axis moved
    /// towards the tip, the tip is 3.743 from it, inside; the other way 4.743, outside.
    #[test]
    fn a_corner_s_wall_stays_only_where_its_tip_is_past_the_grown_hole() {
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 40.0, 10.0).unwrap();
        let slot = create_box(&mut k, Point3::new(10.0, 10.0, -1.0), 10.0, 10.0, 12.0).unwrap();
        let plate = boolean_difference(&mut k, plate, slot).unwrap();
        for (off, stays) in [(-0.5, false), (0.5, true)] {
            let along = off * std::f64::consts::FRAC_1_SQRT_2;
            let hole = Pocket {
                faces: Vec::new(),
                origin: Point3::new(10.0 + along, 10.0 + along, 0.0),
                axis: Vec3::new(0.0, 0.0, 1.0),
                sides: Sides::Round {
                    radius: 1.0,
                    floors: [None; 2],
                },
            };
            assert_eq!(
                corner_stays(&k, &plate, &hole, 3.0).unwrap(),
                stays,
                "{off}"
            );
        }
    }

    /// A pin whose rims run along the pocket's wall all the way round. Where they enter it can't be
    /// told, but they are outside edges, so no inside corner was there.
    #[test]
    fn an_outside_edge_along_the_pocket_s_wall_is_no_corner() {
        let mut k = Kernel::default();
        let (base, up) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let frame =
            Axis2Placement::from_stored(base, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let pin = create_cylinder_on(&mut k, &frame, 1.0, 5.0).unwrap();
        let pocket = Pocket {
            faces: Vec::new(),
            origin: base,
            axis: up,
            sides: Sides::Round {
                radius: 1.0,
                floors: [None; 2],
            },
        };
        let near = pin.tolerance();
        let told = |e| within(&k, &pin, e, &pocket, near).unwrap().is_some();
        assert!(pin.edges().ids().any(|e| !told(e)), "no rim runs along");
        assert!(!corner_stays(&k, &pin, &pocket, 0.3).unwrap());
    }

    /// A blind hole whose floor meets its side along the pocket's wall all the way round. Where that
    /// edge enters the pocket can't be told either, and it is an inside corner, so it stays one.
    #[test]
    fn an_inside_edge_along_the_pocket_s_wall_stays_a_corner() {
        let mut k = Kernel::default();
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let plate = create_box(&mut k, Point3::new(-5.0, -5.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let frame = Axis2Placement::from_stored(Point3::new(0.0, 0.0, 5.0), x, y);
        let hole = create_cylinder_on(&mut k, &frame, 1.0, 10.0).unwrap();
        let plate = boolean_difference(&mut k, plate, hole).unwrap();
        let pocket = Pocket {
            faces: Vec::new(),
            origin: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            sides: Sides::Round {
                radius: 1.0,
                floors: [None; 2],
            },
        };
        assert!(corner_stays(&k, &plate, &pocket, 0.3).unwrap());
    }

    /// Three square faces' offsets meet a wall off along each axis; three whose normals lie nearly
    /// in one plane meet far off, and in one plane nowhere.
    #[test]
    fn a_corner_s_tip_runs_off_as_its_normals_come_into_one_plane() {
        let at = Point3::new(1.0, 2.0, 3.0);
        let [x, y] = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        let tip = corner_tip(at, [x, y, Vec3::new(0.0, 0.0, 1.0)], 2.0);
        assert!(
            (tip - Point3::new(-1.0, 0.0, 1.0)).length() < 1e-12,
            "{tip:?}"
        );
        let between = |up: f64| Vec3::new(1.0, 1.0, up).unitize().unwrap();
        assert!((corner_tip(at, [x, y, between(1e-3)], 2.0) - at).length() > 100.0);
        let nowhere = corner_tip(at, [x, y, between(0.0)], 2.0);
        assert!(!(nowhere - at).length().is_finite(), "{nowhere:?}");
    }
}
