//! A gap one plane closes, cutting the walls that cross it: a boss, pad or spot face taken off a
//! plate with a hole through it. The plate's top extends across the gap, the hole's wall ends on
//! it, and nothing else moves.
//!
//! Every face beside the gap but those on the closing plane is a wall: a cylinder or cone whose
//! rulings run on to the plane, or a flat face. A wall keeps its surface and gets only shorter
//! (a boss, whose hole started higher) or longer (a spot face, whose hole started lower): its
//! corners slide along its own straight edges to the plane, and its stretch along the gap gives
//! way to the plane's section of it (a circle, an exact conic where the plane leans, a line on a
//! flat wall). A wall that cannot reach the plane that way, or that would end before it, leaves
//! the selection refused, and so does a face that is not beside the gap and passes through the
//! part of the plane that closes it: a hole from below that ends inside the boss. The geometry is the kernel's ([`solidcore_ops::rim_cut`]); this chooses
//! the plane and rebuilds the loops.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_ops::cap::is_face_on_plane;
use solidcore_ops::rim_cut::{Rim, RoundWall, heights, lookouts, slides_along};
use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Curve, Surface};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::assembly::reverse;
use solidcraft_kernel_services::brep::form;

use super::{arr, checked_locally, fail, hold_end_vertices, on_plane, stopped, surface_kind};
use crate::assemble::{AFace, AUse, Assembly, Finish};
use crate::body::Body;
use crate::history::{Change, FaceOrigin, FaceProv, faces_of};
use crate::offset::{Surf, surf_of};
use crate::{KernelError, Result};

/// The points taken along each edge: steps of a turn at most a fifth of a radian.
const SAMPLES: u32 = 32;

/// Every how many of those points a face is followed from to the closing plane.
const FOLLOWED: usize = 8;

/// The most halvings on the way there: each takes about half the distance, so these are far more
/// than it takes to come from a body's size to its tolerance.
const HALVINGS: usize = 64;

/// What closing the gap by one plane came to.
pub(super) enum Closed {
    /// The body with the gap closed.
    Healed(Box<Body>),
    /// The gap has a plane to close it, but a hole's wall does not go on to it: why, in words.
    Refused(KernelError),
    /// The selection is not that shape.
    Not,
}

/// Why a plane does not close the gap.
enum Miss {
    /// The gap is not one this closes.
    Shape,
    /// It is, but for a wall that does not reach the plane.
    Wall(String),
}

/// A plane `n · x = d`, `n` out of the material.
type Plane = (Vec3, f64);

/// A face beside the gap that the closing plane cuts.
enum Wall {
    Flat(Plane),
    Round(RoundWall),
}

/// One stretch of a wall's loop along the gap, and the edge that takes its place.
struct Cut {
    face: usize,
    lp: usize,
    /// The positions in the loop it replaces, in order.
    uses: Vec<usize>,
    /// The vertices it runs from and to in the wall's loop (one and the same for a whole rim).
    ends: (u32, u32),
    /// The round wall's new rim; `None` for a line.
    rim: Option<Rim>,
}

/// One edge of a loop on the closing plane: a kept use of a face on it, or a cut's edge.
enum Side {
    Kept(usize, AUse),
    Cut(usize),
}

/// How one plane closes the gap.
struct Plan {
    plane: Plane,
    /// The faces on the plane, the first of which takes the others in.
    members: Vec<usize>,
    /// Where each corner that leaves the gap goes.
    moved: BTreeMap<u32, Vec3>,
    /// The walls, each with whether it gets longer.
    walls: BTreeMap<usize, bool>,
    cuts: Vec<Cut>,
    /// The loops on the plane, the outer one first.
    loops: Vec<Vec<Side>>,
}

/// The gap a selection leaves, as the plans read it.
struct Gap<'a> {
    body: &'a Body,
    rec: &'a Brep,
    del: &'a BTreeSet<usize>,
    asm: Assembly,
    /// The faces of each edge.
    edge_faces: Vec<Vec<usize>>,
    /// The kept faces at each vertex, and the edges there between kept faces alone.
    faces_at: BTreeMap<u32, BTreeSet<usize>>,
    kept_at: BTreeMap<u32, BTreeSet<u32>>,
    /// The kept faces with an edge on a deleted one.
    beside: BTreeSet<usize>,
    /// Points of the deleted faces.
    deleted: Vec<Vec3>,
    /// How near a point must be to a plane or an edge to lie on it.
    tol: f64,
}

/// Close the gap of the deleted `faces` by the one plane beside it whose extension the other
/// neighbours reach.
pub(super) fn heal(body: &Body, faces: &[usize]) -> Result<Closed> {
    // One deleted face between a plane and a round wall is a round or a chamfer: the heals
    // before this one have settled it.
    let del: BTreeSet<usize> = faces.iter().copied().collect();
    if del.len() < 2 {
        return Ok(Closed::Not);
    }
    let rec = crate::native::brep_record(body)?;
    let Some(gap) = Gap::new(body, &rec, &del)? else { return Ok(Closed::Not) };
    let mut plans = Vec::new();
    let mut why = None;
    for (members, plane) in gap.planes() {
        match gap.plan(members, plane) {
            Ok(plan) => plans.push(plan),
            Err(Miss::Wall(m)) => why = why.or(Some(m)),
            Err(Miss::Shape) => {}
        }
    }
    let plan = match (plans.pop(), plans.is_empty()) {
        (Some(plan), true) => plan,
        // Two planes would each close it: neither is the answer.
        (Some(_), false) => return Ok(Closed::Not),
        (None, _) => return Ok(why.map_or(Closed::Not, |m| Closed::Refused(fail(m)))),
    };
    let cavities = match gap.left_loose(&plan)? {
        Ok(cavities) => cavities,
        Err(why) => return Ok(Closed::Refused(why)),
    };
    let healed = gap.build(&plan, &cavities)?;
    match checked_locally(body, &healed) {
        Ok(None) => Ok(match gap.passes_through(&plan, &healed)? {
            Some(why) => Closed::Refused(why),
            None => Closed::Healed(Box::new(healed)),
        }),
        Err(e) if stopped() || matches!(e, KernelError::Internal(_)) => Err(e),
        Ok(Some(_)) | Err(_) => Ok(Closed::Not),
    }
}

impl<'a> Gap<'a> {
    /// `None` where a deleted face's edge joins more than two faces, or a face has no point.
    fn new(body: &'a Body, rec: &'a Brep, del: &'a BTreeSet<usize>) -> Result<Option<Self>> {
        if del.iter().any(|f| *f >= rec.faces.len()) {
            return Ok(None);
        }
        let asm = Assembly::keeping_vertex_loops(rec)?;
        let edge_faces: Vec<Vec<usize>> = rec.edges.iter().map(faces_of).collect();
        let mut faces_at: BTreeMap<u32, BTreeSet<usize>> = BTreeMap::new();
        let mut kept_at: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        let mut beside = BTreeSet::new();
        let mut deleted = Vec::new();
        for (i, (edge, faces)) in rec.edges.iter().zip(&edge_faces).enumerate() {
            let Ok(e) = u32::try_from(i) else { return Ok(None) };
            let gone = faces.iter().filter(|f| del.contains(f)).count();
            if gone > 0 {
                if faces.len() > 2 {
                    return Ok(None);
                }
                let Some(points) = samples(&asm, e) else { return Ok(None) };
                deleted.extend(points);
            }
            let kept = faces.iter().filter(|f| !del.contains(f));
            for v in edge.vertices {
                faces_at.entry(v).or_default().extend(kept.clone());
                if gone == 0 {
                    kept_at.entry(v).or_default().insert(e);
                }
            }
            if gone > 0 {
                beside.extend(kept);
            }
        }
        for f in del {
            let Ok(p) = crate::surface_untrim::face_point(body, *f) else { return Ok(None) };
            deleted.push(p);
        }
        let tol = body.size().max(1e-9) * 1e-6;
        Ok(Some(Self { body, rec, del, asm, edge_faces, faces_at, kept_at, beside, deleted, tol }))
    }

    fn gone(&self, f: usize) -> bool {
        self.del.contains(&f)
    }

    /// Whether edge `e` is between a deleted face and a kept one.
    fn on_gap(&self, e: u32) -> bool {
        self.edge_faces.get(e as usize).is_some_and(|fs| fs.iter().any(|f| self.gone(*f)) && fs.iter().any(|f| !self.gone(*f)))
    }

    /// The planes beside the gap, each with the faces on it: the deleted faces all lie to one
    /// side of a plane that closes over them.
    fn planes(&self) -> Vec<(Vec<usize>, Plane)> {
        let mut out: Vec<(Vec<usize>, Plane)> = Vec::new();
        for f in &self.beside {
            let Some(Surf::Plane { n, d }) = surf_of(self.rec, *f) else { continue };
            let corners: Vec<[f64; 3]> = self.corners(*f).into_iter().map(arr).collect();
            let same = |(m, k): &Plane| is_face_on_plane(arr(n), &corners, arr(*m), *k, self.tol);
            if let Some((members, _)) = out.iter_mut().find(|(_, plane)| same(plane)) {
                members.push(*f);
            } else {
                out.push((vec![*f], (n, d)));
            }
        }
        out.retain(|(_, plane)| self.side(plane).is_some());
        out
    }

    /// The side of `plane` the deleted faces lie on, 1 for its outward side; `None` where they
    /// lie on both sides of it or on it.
    fn side(&self, plane: &Plane) -> Option<f64> {
        let (lo, hi) = reach(&self.deleted, plane)?;
        match (lo < -self.tol, hi > self.tol) {
            (false, true) => Some(1.0),
            (true, false) => Some(-1.0),
            _ => None,
        }
    }

    /// The corners of face `f`.
    fn corners(&self, f: usize) -> Vec<Vec3> {
        let edges = crate::offset::face_edges(self.rec, f);
        edges.iter().filter_map(|e| self.rec.edges.get(*e as usize)).flat_map(|e| e.vertices).filter_map(|v| self.asm.point(v)).collect()
    }

    /// Face `f`'s loops, as the assembly has them.
    fn loops(&self, f: usize) -> Option<&Vec<Vec<AUse>>> {
        self.asm.faces.get(f)?.as_ref().map(|f| &f.loops)
    }

    /// How `plane`, with the faces `members` on it, closes the gap.
    fn plan(&self, members: Vec<usize>, plane: Plane) -> std::result::Result<Plan, Miss> {
        let side = self.side(&plane).ok_or(Miss::Shape)?;
        if self.encloses_another_shell(&plane, side) || (members.len() > 1 && self.body.regularization_protected) {
            return Err(Miss::Shape);
        }
        let mut walls: BTreeMap<usize, Wall> = BTreeMap::new();
        for f in self.beside.iter().filter(|f| !members.contains(f)) {
            let round = || self.rec.faces.get(*f).and_then(|face| RoundWall::of(&face.surface));
            let wall = match surf_of(self.rec, *f) {
                Some(Surf::Plane { n, d }) => Wall::Flat((n, d)),
                Some(Surf::Cylinder { .. } | Surf::Cone { .. }) => Wall::Round(round().ok_or(Miss::Shape)?),
                _ => return Err(Miss::Shape),
            };
            if self.asm.vertex_loops().contains_key(f) {
                return Err(Miss::Shape);
            }
            walls.insert(*f, wall);
        }
        // Every stretch of a wall along the gap, the flat walls first: only where they are met
        // is a hole's wall that falls short worth naming.
        let mut order: Vec<(&usize, &Wall)> = walls.iter().collect();
        order.sort_by_key(|(_, w)| matches!(w, Wall::Round(_)));
        let mut cuts: Vec<Cut> = Vec::new();
        for (f, wall) in &order {
            for (lp, l) in self.loops(**f).ok_or(Miss::Shape)?.iter().enumerate() {
                for uses in stretches(l, |e| self.on_gap(e)) {
                    let (first, last) = (uses.first().and_then(|k| l.get(*k)), uses.last().and_then(|k| l.get(*k)));
                    let (Some(first), Some(last)) = (first, last) else { return Err(Miss::Shape) };
                    let (Some((a, _)), Some((_, b))) = (self.asm.ends(first), self.asm.ends(last)) else { return Err(Miss::Shape) };
                    if matches!(wall, Wall::Flat(_)) && uses.len() == l.len() {
                        return Err(Miss::Shape);
                    }
                    cuts.push(Cut { face: **f, lp, uses, ends: (a, b), rim: None });
                }
            }
        }
        // A round or chamfer between the plane and a round wall is not this heal's: along each
        // round wall lies a deleted face that is flat or does not come down to the plane.
        let closing = members.first().copied().ok_or(Miss::Shape)?;
        for (f, wall) in &order {
            let Wall::Round(w) = wall else { continue };
            if self.crosses_the_gap(**f, &members) {
                continue;
            }
            let rim = cuts.iter().find(|c| c.face == **f && c.ends.0 == c.ends.1).and_then(|c| self.asm.point(c.ends.0));
            let beside = rim.is_some_and(|p| w.foot(arr(p), (arr(plane.0), plane.1), self.tol).is_none());
            return Err(if beside { self.runs_beside(**f, closing) } else { Miss::Shape });
        }
        let moved = self.moves(&plane, &walls, &cuts, closing)?;
        let mut longer = BTreeMap::new();
        for (f, wall) in &order {
            longer.insert(**f, self.reaches(**f, wall, &plane, &cuts, &moved, closing)?);
        }
        for cut in &mut cuts {
            let start = moved.get(&cut.ends.0).copied().or_else(|| self.asm.point(cut.ends.0)).ok_or(Miss::Shape)?;
            let end = moved.get(&cut.ends.1).copied().or_else(|| self.asm.point(cut.ends.1)).ok_or(Miss::Shape)?;
            match walls.get(&cut.face) {
                Some(Wall::Round(w)) => {
                    let run: Vec<[f64; 3]> = self.run(cut).ok_or(Miss::Shape)?.into_iter().map(arr).collect();
                    let turn = w.turn(&run, self.tol).ok_or(Miss::Shape)?;
                    let plane = (arr(plane.0), plane.1);
                    cut.rim = Some(w.rim(plane, arr(start), turn, self.asm.tolerance).ok_or(Miss::Shape)?);
                }
                _ if start.dist(end) <= self.tol => return Err(Miss::Shape),
                _ => {}
            }
        }
        let loops = self.close(&members, &cuts).ok_or(Miss::Shape)?;
        // Without a round wall, or a loop of cuts alone (a square hole's), the planar heal's
        // refusal stands.
        let through = |l: &Vec<Side>| l.iter().all(|s| matches!(s, Side::Cut(_)));
        if !(cuts.iter().any(|c| c.rim.is_some()) || loops.iter().any(through)) {
            return Err(Miss::Shape);
        }
        Ok(Plan { plane, members, moved, walls: longer, cuts, loops })
    }

    /// Whether a shell with no deleted face has a corner among the deleted faces: a cavity inside
    /// a boss would be left outside the body.
    fn encloses_another_shell(&self, plane: &Plane, side: f64) -> bool {
        let shell = |f: usize| self.asm.faces.get(f).and_then(Option::as_ref).map(|f| f.shell);
        let gone: BTreeSet<Option<usize>> = self.del.iter().map(|f| shell(*f)).collect();
        let mut bounds = Aabb3::EMPTY;
        for p in &self.deleted {
            bounds.add(*p);
        }
        let among = |p: &Vec3| {
            let height = reach(&[*p], plane).map_or(0.0, |(h, _)| h);
            height * side > self.tol && bounds.contains(*p)
        };
        (0..self.rec.faces.len()).filter(|f| !gone.contains(&shell(*f))).any(|f| self.corners(f).iter().any(among))
    }

    /// The faces at each vertex among the kept ones: at the ends of their edges, and where a face
    /// touches another at a point.
    fn touching(&self) -> BTreeMap<u32, BTreeSet<usize>> {
        let mut at = self.faces_at.clone();
        for (f, loops) in self.asm.vertex_loops().iter().filter(|(f, _)| !self.gone(**f)) {
            for (_, v) in loops {
                at.entry(*v).or_default().insert(*f);
            }
        }
        at
    }

    /// The groups of faces of the closing face's shell that hung on the deleted faces alone, each
    /// touching them at points: a ball-shaped cavity under a pocket, whose top touches the
    /// pocket's floor. With the floor gone each is a cavity of its own. The inner error where one
    /// is not that: a cavity in a boss that touches its top would be left outside the body, and a
    /// piece of material that hung on the boss would be left loose.
    fn left_loose(&self, plan: &Plan) -> Result<std::result::Result<Vec<BTreeSet<usize>>, KernelError>> {
        let shell = |f: usize| self.asm.faces.get(f).and_then(Option::as_ref).map(|f| f.shell);
        let first = plan.members.first().copied().ok_or_else(|| fail("face"))?;
        let at = self.touching();
        let mut vertices: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        for (v, faces) in &at {
            for f in faces {
                vertices.entry(*f).or_default().push(*v);
            }
        }
        let spread = |mut open: Vec<usize>| {
            let mut found: BTreeSet<usize> = open.iter().copied().collect();
            while let Some(f) = open.pop() {
                for g in vertices.get(&f).into_iter().flatten().filter_map(|v| at.get(v)).flatten() {
                    if found.insert(*g) {
                        open.push(*g);
                    }
                }
            }
            found
        };
        // The closing plane joins its own faces and every wall.
        let mut joined = spread(plan.members.iter().chain(plan.walls.keys()).copied().collect());
        let mut loose = Vec::new();
        for f in (0..self.rec.faces.len()).filter(|f| !self.gone(*f) && shell(*f) == shell(first)) {
            if joined.contains(&f) {
                continue;
            }
            let group = spread(vec![f]);
            joined.extend(&group);
            // Over the closing plane of a boss there is no material left for a cavity.
            let points: Vec<Vec3> = group.iter().filter_map(|g| vertices.get(g)).flatten().filter_map(|v| self.asm.point(*v)).collect();
            let bossed = self.side(&plan.plane).is_some_and(|side| side > 0.0);
            let over = bossed && reach(&points, &plan.plane).is_none_or(|(_, hi)| hi > self.tol);
            if over || !self.is_cavity(&group)? {
                return Ok(Err(fail(format!(
                    "face {f} ({}) touches the faces taken off at a point and nothing else holds it, so it would be left on its own. Delete it first, with the faces it leads to",
                    surface_kind(self.rec, f)
                ))));
            }
            loose.push(group);
        }
        Ok(Ok(loose))
    }

    /// Whether the closed `faces` bound a void: turned to face the other way, they enclose a
    /// volume.
    fn is_cavity(&self, faces: &BTreeSet<usize>) -> Result<bool> {
        let mut asm = self.asm.clone();
        for (f, slot) in asm.faces.iter_mut().enumerate() {
            match slot {
                Some(face) if faces.contains(&f) => {
                    face.natural_out = !face.natural_out;
                    for l in &mut face.loops {
                        reverse(l);
                    }
                }
                _ => *slot = None,
            }
        }
        Ok(Body::from_record(asm.finish()?.record)?.validated_volume()? > 0.0)
    }

    /// Why `healed` is refused where a kept face that is not beside the gap passes through the new
    /// part of the closing face, or lies on it: a hole from below that ends inside the boss, or
    /// just at the plate's top. The face would stand out of the plate, with no opening for it.
    /// (A cavity that lies wholly in the boss is refused by [`Self::encloses_another_shell`].)
    fn passes_through(&self, plan: &Plan, healed: &Body) -> Result<Option<KernelError>> {
        let first = plan.members.first().copied().ok_or_else(|| fail("face"))?;
        let from = FaceOrigin::Face { operand: 0, face: first };
        let closing = healed.history().and_then(|h| h.faces.iter().position(|f| f.origins.contains(&from))).ok_or_else(|| fail("face"))?;
        let rim: Vec<usize> = healed.record().edges.iter().enumerate().filter(|(_, e)| faces_of(e).contains(&closing)).map(|(i, _)| i).collect();
        // The new part of the closing face lies among the deleted faces.
        let mut gap = Aabb3::EMPTY;
        for p in &self.deleted {
            gap.add(*p);
        }
        let gap = gap.inflated(self.tol);
        let kept: Vec<usize> =
            (0..self.rec.faces.len()).filter(|f| !(self.gone(*f) || plan.members.contains(f) || plan.walls.contains_key(f))).collect();
        let bulges = self.bulges(&kept, &gap, &plan.plane)?;
        for f in kept {
            let Some(points) = self.rim_points(f) else { continue };
            let bulge = bulges.get(&f).map_or(&[][..], Vec::as_slice);
            let mut held = Aabb3::EMPTY;
            for p in &points {
                held.add(*p);
            }
            if bulge.is_empty() && !held.meets(&gap) {
                continue;
            }
            for x in self.on_the_plane(f, &points, bulge, &plan.plane)? {
                let near = |faces: &[usize], edges: &[usize]| healed.closest_to_point(faces, edges, arr(x)).map(|c| c.map(|c| c.distance));
                // Clear of the closing face's rim, where the faces beside it end.
                if near(&[closing], &[])?.is_some_and(|d| d <= self.tol) && near(&[], &rim)?.is_none_or(|d| d > 10.0 * self.tol) {
                    return Ok(Some(fail(format!(
                        "face {f} ({}) ends among the faces taken off, past the plane of face {first}, which would close the gap. Delete it first, with the faces it leads to",
                        surface_kind(self.rec, f)
                    ))));
                }
            }
        }
        Ok(None)
    }

    /// Points inside each curved one of `faces` that comes near the box `gap`, over and under
    /// `plane` as far as the face goes there: a dome or a ball can go past the plane with every
    /// edge it has on one side of it, or on it. (A flat face goes no further than its edges.)
    fn bulges(&self, faces: &[usize], gap: &Aabb3, plane: &Plane) -> Result<BTreeMap<usize, Vec<Vec3>>> {
        let curved = faces.iter().copied().filter(|f| !matches!(surf_of(self.rec, *f), Some(Surf::Plane { .. })));
        let centre = arr(gap.min.lerp(gap.max, 0.5));
        let half = 0.5 * gap.min.dist(gap.max);
        let pairs: Vec<(usize, [f64; 3])> = curved.map(|f| (f, centre)).collect();
        let mut out: BTreeMap<usize, Vec<Vec3>> = BTreeMap::new();
        if pairs.is_empty() {
            return Ok(out);
        }
        let nearest = self.body.closest_on_faces(&pairs)?;
        for ((f, _), c) in pairs.iter().zip(nearest) {
            if let Some(c) = c.filter(|c| c.distance <= half) {
                out.insert(*f, vec![Vec3::from(c.to)]);
            }
        }
        if out.is_empty() {
            return Ok(out);
        }
        let from = lookouts(arr(gap.min), arr(gap.max), arr(plane.0));
        let looks: Vec<(usize, [f64; 3])> = out.keys().flat_map(|f| from.map(|p| (*f, p))).collect();
        for ((f, _), c) in looks.iter().zip(self.body.closest_on_faces(&looks)?) {
            if let (Some(points), Some(c)) = (out.get_mut(f), c) {
                points.push(Vec3::from(c.to));
            }
        }
        Ok(out)
    }

    /// The points along the edges of face `f`; `None` where one cannot be read.
    fn rim_points(&self, f: usize) -> Option<Vec<Vec3>> {
        let mut out = Vec::new();
        for e in crate::offset::face_edges(self.rec, f) {
            out.extend(samples(&self.asm, e)?);
        }
        Some(out)
    }

    /// Points of face `f`, with `points` along its edges and `bulge` inside it, on `plane`: those
    /// of its edges that lie on it, one inside the face where all its edges do, and where it goes
    /// to both sides, points where it passes through. Each of these is found from a point over
    /// the plane and the nearest one under it by halving: the middle of the two is dropped on the
    /// face, and takes the place of the one on its side.
    fn on_the_plane(&self, f: usize, points: &[Vec3], bulge: &[Vec3], plane: &Plane) -> Result<Vec<Vec3>> {
        let height = |p: Vec3| reach(&[p], plane).map_or(0.0, |(h, _)| h);
        let above = |p: &Vec3| height(*p) > self.tol;
        let beneath = |p: &Vec3| height(*p) < -self.tol;
        let mut out: Vec<Vec3> = points.iter().copied().filter(|p| !above(p) && !beneath(p)).step_by(FOLLOWED).collect();
        if !points.is_empty() && !points.iter().any(|p| above(p) || beneath(p)) {
            out.push(crate::surface_untrim::face_point(self.body, f)?);
        }
        let starts = bulge.iter().filter(|p| above(p)).chain(points.iter().filter(|p| above(p)).step_by(FOLLOWED));
        let under: Vec<Vec3> = bulge.iter().chain(points).copied().filter(|p| beneath(p)).collect();
        for start in starts {
            let Some(end) = under.iter().min_by(|a, b| a.dist(*start).total_cmp(&b.dist(*start))) else { break };
            let (mut above, mut below) = (*start, *end);
            for _ in 0..HALVINGS {
                let Some(on) = self.body.closest_to_point(&[f], &[], arr((above + below) * 0.5))? else { break };
                let x = Vec3::from(on.to);
                let h = height(x);
                if h.abs() <= 0.5 * self.tol {
                    out.push(x);
                    break;
                }
                if h > 0.0 { above = x } else { below = x }
            }
        }
        Ok(out)
    }

    /// Whether, along round wall `f`, a deleted face is flat or has no edge on the closing plane.
    fn crosses_the_gap(&self, f: usize, members: &[usize]) -> bool {
        let meets = |g: usize| self.edge_faces.iter().any(|fs| fs.contains(&g) && fs.iter().any(|m| members.contains(m)));
        self.edge_faces
            .iter()
            .filter(|fs| fs.contains(&f))
            .flatten()
            .filter(|g| self.gone(**g))
            .any(|g| matches!(surf_of(self.rec, *g), Some(Surf::Plane { .. })) || !meets(*g))
    }

    /// The points of `cut`'s old edges, along the wall's loop.
    fn run(&self, cut: &Cut) -> Option<Vec<Vec3>> {
        let l = self.loops(cut.face)?.get(cut.lp)?;
        let mut out = Vec::new();
        for k in &cut.uses {
            let u = l.get(*k)?;
            let mut points = samples(&self.asm, u.edge)?;
            if !u.forward {
                points.reverse();
            }
            out.extend(points);
        }
        Some(out)
    }

    /// Whether wall `f` is a hole or pin the gap goes right round, the only wall worth naming in
    /// a refusal.
    fn goes_round(&self, f: usize, walls: &BTreeMap<usize, Wall>, cuts: &[Cut]) -> bool {
        matches!(walls.get(&f), Some(Wall::Round(_))) && cuts.iter().any(|c| c.face == f && c.ends.0 == c.ends.1)
    }

    fn ends_before(&self, f: usize, closing: usize) -> Miss {
        Miss::Wall(format!(
            "face {f} ({}) ends before the plane of face {closing}, which would close the gap, so nothing of it is left there. Select it too, with the faces it leads to",
            surface_kind(self.rec, f)
        ))
    }

    fn runs_beside(&self, f: usize, closing: usize) -> Miss {
        Miss::Wall(format!(
            "face {f} ({}) runs beside the plane of face {closing}, which would close the gap, and never reaches it. Select it too, with the faces it leads to",
            surface_kind(self.rec, f)
        ))
    }

    /// Where each corner of the walls on the gap goes: along the wall's own rulings, and along
    /// the one kept edge that ends there, to the plane.
    fn moves(&self, plane: &Plane, walls: &BTreeMap<usize, Wall>, cuts: &[Cut], closing: usize) -> std::result::Result<BTreeMap<u32, Vec3>, Miss> {
        let at = (arr(plane.0), plane.1);
        let mut moved = BTreeMap::new();
        let mut corners: BTreeSet<u32> = BTreeSet::new();
        for cut in cuts {
            let l = self.loops(cut.face).and_then(|l| l.get(cut.lp)).ok_or(Miss::Shape)?;
            for u in cut.uses.iter().filter_map(|k| l.get(*k)) {
                let (a, b) = self.asm.ends(u).ok_or(Miss::Shape)?;
                corners.extend([a, b]);
            }
        }
        let leaves = |v: u32| corners.contains(&v) && self.asm.point(v).is_some_and(|p| !on_plane(p, *plane, self.tol));
        for v in corners.iter().copied().filter(|v| leaves(*v)) {
            let p = self.asm.point(v).ok_or(Miss::Shape)?;
            let here: Vec<(usize, &Wall)> =
                self.faces_at.get(&v).into_iter().flatten().map(|f| walls.get(f).map(|w| (*f, w))).collect::<Option<_>>().ok_or(Miss::Shape)?;
            // The kept edge that ends here, and its far end.
            let kept: Vec<u32> = self.kept_at.get(&v).into_iter().flatten().copied().collect();
            let far = match kept.as_slice() {
                [] => None,
                [e] => {
                    let edge = self.asm.edges.get(*e as usize).ok_or(Miss::Shape)?;
                    let [a, b] = edge.vertices;
                    let far = if a == v { b } else { a };
                    if !matches!(edge.curve, Curve::Line { .. }) || far == v {
                        return Err(Miss::Shape);
                    }
                    Some((far, self.asm.point(far).ok_or(Miss::Shape)?))
                }
                _ => return Err(Miss::Shape),
            };
            let named = here.iter().map(|(f, _)| *f).find(|f| self.goes_round(*f, walls, cuts));
            let mut to: Option<Vec3> = None;
            for (_, wall) in &here {
                let Wall::Round(w) = wall else { continue };
                let foot = w.foot(arr(p), at, self.tol).map(Vec3::from).ok_or_else(|| named.map_or(Miss::Shape, |f| self.runs_beside(f, closing)))?;
                if to.is_some_and(|t| t.dist(foot) > self.tol) {
                    return Err(Miss::Shape);
                }
                to = to.or(Some(foot));
            }
            // An edge with both ends on the gap has none left to hold.
            if far.is_some_and(|(far, _)| leaves(far)) {
                return Err(Miss::Shape);
            }
            let far = far.map(|(_, p)| p);
            let to = match (to, far) {
                (Some(to), _) => to,
                (None, Some(far)) => {
                    let hits = solidcore_ops::cap::line_planes_points(arr(p), arr(far), &[at], self.tol);
                    hits.first().map(|(_, x)| Vec3::from(*x)).ok_or(Miss::Shape)?
                }
                (None, None) => return Err(Miss::Shape),
            };
            if here.iter().any(|(_, w)| matches!(w, Wall::Flat(q) if !on_plane(to, *q, self.tol))) {
                return Err(Miss::Shape);
            }
            if far.is_some_and(|far| !slides_along(arr(far), arr(p), arr(to), self.tol)) {
                return Err(named.map_or(Miss::Shape, |f| self.ends_before(f, closing)));
            }
            moved.insert(v, to);
        }
        Ok(moved)
    }

    /// Whether wall `f`, ending on `plane`, gets longer. An error where its kept edges do not all
    /// lie to one side of the plane, or a rim with no edge up to it ends before the plane.
    fn reaches(
        &self,
        f: usize,
        wall: &Wall,
        plane: &Plane,
        cuts: &[Cut],
        moved: &BTreeMap<u32, Vec3>,
        closing: usize,
    ) -> std::result::Result<bool, Miss> {
        let round = matches!(wall, Wall::Round(_)) && cuts.iter().any(|c| c.face == f && c.ends.0 == c.ends.1);
        let short = || if round { self.ends_before(f, closing) } else { Miss::Shape };
        let mut kept: Vec<Vec3> = Vec::new();
        for u in self.loops(f).ok_or(Miss::Shape)?.iter().flatten().filter(|u| !self.on_gap(u.edge)) {
            let (a, b) = self.asm.ends(u).ok_or(Miss::Shape)?;
            if moved.contains_key(&a) || moved.contains_key(&b) {
                // The straight edge that slides: what is left of it lies between its far end and
                // the plane.
                kept.extend([a, b].iter().filter(|v| !moved.contains_key(v)).filter_map(|v| self.asm.point(*v)));
            } else {
                kept.extend(samples(&self.asm, u.edge).ok_or(Miss::Shape)?);
            }
        }
        let (lo, hi) = reach(&kept, plane).ok_or(Miss::Shape)?;
        // Which side of the plane the wall stays on.
        let below = match (lo < -self.tol, hi > self.tol) {
            (true, false) => true,
            (false, true) => false,
            (true, true) => return Err(short()),
            (false, false) => return Err(Miss::Shape),
        };
        let mut longer = false;
        for cut in cuts.iter().filter(|c| c.face == f) {
            let (from, to) = reach(&self.run(cut).ok_or(Miss::Shape)?, plane).ok_or(Miss::Shape)?;
            longer |= if below { from < -self.tol } else { to > self.tol };
            let loose = !self.kept_at.contains_key(&cut.ends.0);
            if loose && (if below { from <= hi + self.tol } else { to >= lo - self.tol }) {
                return Err(short());
            }
        }
        Ok(longer)
    }

    /// The loops on the closing plane: the kept edges of its faces and the cuts (run the other
    /// way, the wall's outside being the hole), joined end to end. `None` unless they join up
    /// round exactly one outer loop.
    fn close(&self, members: &[usize], cuts: &[Cut]) -> Option<Vec<Vec<Side>>> {
        let mut outer: Vec<Vec<Side>> = Vec::new();
        let mut holes: Vec<Vec<Side>> = Vec::new();
        // The open edges by the vertex they start at, with where they end and whether they were
        // on a face's outer loop.
        let mut open: BTreeMap<u32, (u32, bool, Side)> = BTreeMap::new();
        for f in members {
            for (i, l) in self.loops(*f)?.iter().enumerate() {
                if l.iter().any(|u| self.on_gap(u.edge)) {
                    for u in l.iter().filter(|u| !self.on_gap(u.edge)) {
                        let (a, b) = self.asm.ends(u)?;
                        if open.insert(a, (b, i == 0, Side::Kept(*f, u.clone()))).is_some() {
                            return None;
                        }
                    }
                } else {
                    let whole = l.iter().map(|u| Side::Kept(*f, u.clone())).collect();
                    if i == 0 { outer.push(whole) } else { holes.push(whole) }
                }
            }
        }
        for (i, c) in cuts.iter().enumerate() {
            if open.insert(c.ends.1, (c.ends.0, false, Side::Cut(i))).is_some() {
                return None;
            }
        }
        while let Some((start, (mut end, mut is_outer, side))) = open.pop_first() {
            let mut l = vec![side];
            while end != start {
                let (next, on_outer, side) = open.remove(&end)?;
                l.push(side);
                is_outer |= on_outer;
                end = next;
            }
            if is_outer { outer.push(l) } else { holes.push(l) }
        }
        if outer.len() != 1 {
            return None;
        }
        outer.extend(holes);
        Some(outer)
    }

    /// The body `plan` makes, each of `cavities` ([`Self::left_loose`]) in a shell of its own.
    fn build(&self, plan: &Plan, cavities: &[BTreeSet<usize>]) -> Result<Body> {
        let mut asm = self.asm.clone();
        self.part_cavities(&mut asm, cavities)?;
        let mut at: BTreeMap<u32, u32> = BTreeMap::new();
        for (v, p) in &plan.moved {
            at.insert(*v, asm.vertex(*p)?);
        }
        let to = |v: u32| at.get(&v).copied().unwrap_or(v);
        // The kept straight edges with a corner that moves.
        let mut slid: BTreeMap<u32, u32> = BTreeMap::new();
        for e in plan.moved.keys().filter_map(|v| self.kept_at.get(v)).flatten() {
            let [a, b] = self.asm.edges.get(*e as usize).ok_or_else(|| fail("edge"))?.vertices;
            let new = asm.line(to(a), to(b))?;
            asm.piece(new, *e);
            slid.insert(*e, new);
        }
        // Each cut's edge, as the wall's loop runs along it.
        let mut made: Vec<AUse> = Vec::new();
        for cut in &plan.cuts {
            let (a, b) = (to(cut.ends.0), to(cut.ends.1));
            let (edge, forward) = match &cut.rim {
                None => (asm.line(a, b)?, true),
                Some(rim) => {
                    let (a, b) = if rim.forward { (a, b) } else { (b, a) };
                    (asm.edge(rim.curve.clone(), rim.interval, a, b)?, rim.forward)
                }
            };
            made.push(AUse { edge, forward, given: None });
        }
        hold_end_vertices(&mut asm);
        // The kept circles that go on a longer wall's own form: every pcurve of theirs is new.
        let mut relabelled: BTreeSet<u32> = BTreeSet::new();
        let mut rebuilt: Vec<(usize, AFace)> = Vec::new();
        for (f, longer) in &plan.walls {
            let mut face = self.asm.faces.get(*f).and_then(Option::as_ref).ok_or_else(|| fail("face"))?.clone();
            for (lp, l) in face.loops.iter_mut().enumerate() {
                let mut out = Vec::new();
                for (k, u) in l.iter().enumerate() {
                    if let Some(i) = plan.cuts.iter().position(|c| c.face == *f && c.lp == lp && c.uses.first() == Some(&k)) {
                        out.extend(made.get(i).cloned());
                    } else if let Some(new) = slid.get(&u.edge) {
                        out.push(AUse { edge: *new, forward: u.forward, given: None });
                    } else if !self.on_gap(u.edge) {
                        out.push(u.clone());
                    }
                }
                *l = out;
            }
            let round = plan.cuts.iter().any(|c| c.face == *f && c.rim.is_some());
            if round {
                self.put_on_form(&mut asm, *f, &mut face, *longer, &mut relabelled)?;
            } else {
                face.domain = None;
            }
            rebuilt.push((*f, face));
        }
        // The closing face: the plane's first face, with the others' edges and vertex loops.
        let first = plan.members.first().copied().ok_or_else(|| fail("face"))?;
        let mut face = self.asm.faces.get(first).and_then(Option::as_ref).ok_or_else(|| fail("face"))?.clone();
        face.domain = None;
        face.loops = plan
            .loops
            .iter()
            .map(|l| {
                l.iter()
                    .filter_map(|s| match s {
                        Side::Kept(f, u) => Some(AUse { given: u.given.clone().filter(|_| *f == first), ..u.clone() }),
                        Side::Cut(i) => made.get(*i).map(|u| AUse { edge: u.edge, forward: !u.forward, given: None }),
                    })
                    .collect()
            })
            .collect();
        rebuilt.push((first, face));
        for f in self.del.iter().chain(plan.members.iter().skip(1)) {
            if let Some(slot) = asm.faces.get_mut(*f) {
                *slot = None;
            }
        }
        for f in plan.members.iter().skip(1) {
            asm.move_vertex_loops(*f, first);
        }
        for (f, face) in rebuilt {
            if let Some(slot) = asm.faces.get_mut(f) {
                *slot = Some(face);
            }
        }
        for u in asm.faces.iter_mut().flatten().flat_map(|f| f.loops.iter_mut().flatten()) {
            if relabelled.contains(&u.edge) {
                u.given = None;
            }
        }
        let history = asm.faces.iter().enumerate().filter(|(_, f)| f.is_some()).map(|(f, _)| self.origin(plan, f, first)).collect();
        let finished = asm.finish()?;
        crate::assemble::body_with_history(finished, &asm, self.body, history)
    }

    /// Give each of `cavities` a shell of its own in the material round it, without the points
    /// where it touched the deleted faces.
    fn part_cavities(&self, asm: &mut Assembly, cavities: &[BTreeSet<usize>]) -> Result<()> {
        if cavities.is_empty() {
            return Ok(());
        }
        let edges = self.rec.edges.iter().zip(&self.edge_faces).filter(|(_, fs)| fs.iter().any(|f| self.gone(*f)));
        let loops = self.asm.vertex_loops().iter().filter(|(f, _)| self.gone(**f));
        let touched: BTreeSet<u32> = edges.flat_map(|(e, _)| e.vertices).chain(loops.flat_map(|(_, l)| l.iter().map(|(_, v)| *v))).collect();
        for faces in cavities {
            let beside = faces.first().and_then(|f| self.asm.faces.get(*f)).and_then(Option::as_ref).map(|f| f.shell);
            let shell = beside.and_then(|s| asm.cavity(s)).ok_or_else(|| fail("the material round a cavity"))?;
            for f in faces {
                if let Some(face) = asm.faces.get_mut(*f).and_then(Option::as_mut) {
                    face.shell = shell;
                }
                asm.drop_vertex_loops(*f, |v| touched.contains(&v));
            }
        }
        Ok(())
    }

    /// Where face `f` of the result comes from.
    fn origin(&self, plan: &Plan, f: usize, first: usize) -> FaceProv {
        if f != first {
            let change = if plan.walls.contains_key(&f) { Change::Modified } else { Change::Kept };
            return crate::record::from_face(0, f, change);
        }
        let mut prov = crate::record::from_face(0, f, Change::Modified);
        for g in plan.members.iter().skip(1) {
            prov.origins.extend(crate::record::from_face(0, *g, Change::Modified).origins);
        }
        prov
    }

    /// Give round wall `f`, its loops already cut, a form over its new boundary. One that only
    /// gets shorter keeps the form it has, and its kept edges their pcurves. One that gets longer
    /// goes past its old form, so it takes a new one with its kept circles on it. A new rim that
    /// has no closed form there (a leaning plane's) brings a pcurve proved within its tolerance.
    fn put_on_form(&self, asm: &mut Assembly, f: usize, face: &mut AFace, longer: bool, relabelled: &mut BTreeSet<u32>) -> Result<()> {
        let no_form = || fail(format!("face {f} ({}): no form over its new boundary", surface_kind(self.rec, f)));
        let conic =
            |asm: &Assembly, u: &AUse| asm.edges.get(u.edge as usize).is_some_and(|e| !matches!(e.curve, Curve::Line { .. } | Curve::Circle { .. }));
        let new = |asm: &Assembly, u: &AUse| asm.edges.get(u.edge as usize).is_some_and(|e| e.source.is_none());
        let leans = face.loops.iter().flatten().any(|u| new(asm, u) && conic(asm, u));
        let old = face.domain.take();
        if !longer && (face.nurbs.is_some() || !leans) {
            let (Some(nurbs), Some(domain)) = (face.nurbs.clone(), old) else { return Ok(()) };
            for u in face.loops.iter_mut().flatten() {
                let line = asm.edges.get(u.edge as usize).is_some_and(|e| matches!(e.curve, Curve::Line { .. }));
                if line || !new(asm, u) {
                    continue;
                }
                formed(asm, u.edge, &face.surface);
                u.given = proved(asm, u.edge, &nurbs, domain)?.map(Into::into);
            }
            return Ok(());
        }
        // The loops are seen from outside: on its label's own form the face faces as its surface
        // does, whichever way its old form ran.
        face.natural_out = crate::offset::record_face_sense(self.rec, f).ok_or_else(no_form)?;
        face.nurbs = None;
        for u in face.loops.iter_mut().flatten() {
            u.given = None;
            let circle = asm.edges.get(u.edge as usize).is_some_and(|e| matches!(e.curve, Curve::Circle { .. }));
            if circle && formed(asm, u.edge, &face.surface) {
                relabelled.insert(u.edge);
            }
        }
        if !face.loops.iter().flatten().any(|u| conic(asm, u)) {
            // Lines and circles alone: finishing the assembly makes the form.
            return Ok(());
        }
        let mut loops = face.loops.clone();
        if !face.natural_out {
            for l in &mut loops {
                reverse(l);
            }
        }
        let boundary: Vec<Vec<(&Curve, [f64; 2], bool)>> = loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|u| {
                        let e = asm.edges.get(u.edge as usize)?;
                        let on = solidcore_ops::label::curve_interval(&e.curve, e.nurbs.as_deref(), e.interval).unwrap_or(e.interval);
                        Some((&e.curve, on, u.forward))
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(no_form)?;
        let reach = loops.iter().flatten().filter_map(|u| asm.edges.get(u.edge as usize)).map(|e| e.tolerance).fold(asm.tolerance, f64::max);
        let extent = solidcore_ops::eval_surface::extent(&face.surface, &boundary, reach).ok().flatten().ok_or_else(no_form)?;
        let (nurbs, domain) = form::surface(&face.surface, extent).ok_or_else(no_form)?;
        for u in face.loops.iter_mut().flatten() {
            if conic(asm, u) {
                u.given = proved(asm, u.edge, &nurbs, domain)?.map(Into::into);
            }
        }
        face.nurbs = Some(nurbs.into());
        face.domain = Some(domain);
        Ok(())
    }
}

/// Put circle `e` of the assembly on the quarter grid of `surface`'s frame, with its own form;
/// whether it is a circle that has one.
fn formed(asm: &mut Assembly, e: u32, surface: &Surface) -> bool {
    let tol = asm.tolerance;
    let Some(edge) = asm.edges.get_mut(e as usize) else { return false };
    let Some(frame) = form::frame_of(surface) else { return false };
    let on = solidcore_ops::label::curve_interval(&edge.curve, edge.nurbs.as_deref(), edge.interval).unwrap_or(edge.interval);
    let Some((label, _, Some((nurbs, interval)))) = form::edge(&edge.curve, on, [&frame], tol) else { return false };
    edge.curve = label;
    edge.nurbs = Some(nurbs.into());
    edge.interval = interval;
    true
}

/// The pcurve of edge `e` on the form `nurbs`, every point of it proved within the edge's own
/// tolerance; `None` where that is not proved (finishing then takes a closed form or refuses).
fn proved(asm: &Assembly, e: u32, nurbs: &Surface, domain: [[f64; 2]; 2]) -> Result<Option<solidcore_record::brep::Curve2>> {
    let edge = asm.edges.get(e as usize).ok_or_else(|| fail("edge"))?;
    solidcore_ops::cone_gap::proved_pcurve(nurbs, domain, edge.nurbs.as_deref().unwrap_or(&edge.curve), edge.interval, edge.tolerance)
        .map_err(|e| fail(e.to_string()))
}

/// Points along edge `e` of the assembly, from its start to its end.
fn samples(asm: &Assembly, e: u32) -> Option<Vec<Vec3>> {
    let edge = asm.edges.get(e as usize)?;
    let curve = solidcore_ops::eval_curve::ExactCurve::read(edge.nurbs.as_deref().unwrap_or(&edge.curve)).ok()?;
    let [t0, t1] = edge.interval;
    (0..=SAMPLES).map(|i| curve.point(t0 + (t1 - t0) * f64::from(i) / f64::from(SAMPLES))).collect()
}

/// The least and most height of `points` over `plane`; `None` without points.
fn reach(points: &[Vec3], (n, d): &Plane) -> Option<(f64, f64)> {
    let points: Vec<[f64; 3]> = points.iter().map(|p| arr(*p)).collect();
    heights(&points, (arr(*n), *d)).map(|[lo, hi]| (lo, hi))
}

/// The runs of `l`'s uses on gap edges (`on_gap`), each in loop order: one of all of them where
/// the whole loop is on the gap.
fn stretches(l: &[AUse], on_gap: impl Fn(u32) -> bool) -> Vec<Vec<usize>> {
    let m = l.len();
    let gap: Vec<bool> = l.iter().map(|u| on_gap(u.edge)).collect();
    let is = |k: usize| gap.get(k % m).copied().unwrap_or(false);
    if m == 0 || !gap.contains(&true) {
        return Vec::new();
    }
    let Some(start) = (0..m).find(|k| !is(*k)) else { return vec![(0..m).collect()] };
    let mut out: Vec<Vec<usize>> = Vec::new();
    for k in start + 1..=start + m {
        if !is(k) {
            continue;
        }
        match out.last_mut() {
            Some(run) if is(k - 1) => run.push(k % m),
            _ => out.push(vec![k % m]),
        }
    }
    out
}
