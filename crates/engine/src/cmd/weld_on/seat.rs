//! Where the parts of a weld-on part stand: on the flat face clicked, a stud or a pin on a round one too, a nut on the hole
//! it covers, and which places of a row, a grid or a circle are left out, each with why.

use cad_geom::point_layout::{self, RoundSide, level, towards};
use cad_geom::prelude::*;
use cad_values::Vec3;
use solidcraft_doc::weld_on::Layout;
use solidcraft_doc::weld_stud::{StudProcess, StudRefusal, proposed_collar};
use solidcraft_doc::{ModelBody, ModelState};
use solidcraft_kernel::{BoolOp, FaceSurface, PointClass};

use super::{LeftOut, Made, Seat, Solid, WeldKind, What};
use crate::params::bad;
use crate::{Result, Session};

const CMD: &str = "weld.part.place (Weld-on Parts)";
/// Two points or sizes are the same within this, mm.
const TOUCH: f64 = 1e-3;
/// How far over the face another part is looked for, from and to, mm.
const OVER: [f64; 2] = [0.05, 0.55];
/// How far inside a circle, and a quarter of that under its face, a point is free when the circle is a hole's, mm.
/// (a quarter: the wall of a countersink, up to about 150 degrees wide, is not met there)
const INSET: f64 = 0.02;

type Told<T> = std::result::Result<T, String>;

fn told(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// What a part needs where it stands, mm.
struct Foot {
    /// The circle inside its foot, and the one round it: diameters.
    cover: f64,
    round: f64,
    /// How far its foot and the weld collar its source gives reach from the middle.
    reach: f64,
    /// Width and depth of what lies under the face, in the hole.
    sink: Option<[f64; 2]>,
    /// What lies in the hole is a nut's collar: it is built in any plate, also where there is no hole for it or a narrower one.
    collar: bool,
    /// The width of what may come up through a nut: its thread or bore.
    through: f64,
    /// It goes over a hole.
    over_hole: bool,
    /// How far the weld of a part that may stand on a round face reaches from the middle, and how high at least.
    on_round: Option<[f64; 2]>,
}

impl Foot {
    fn of(k: &WeldKind, m: &Made) -> Self {
        let (cover, round, sink) = match &m.solid {
            Solid::Turned { outline, .. } => {
                let sink = outline.iter().filter(|p| p[1] < -TOUCH).fold([0.0_f64; 2], |s, p| [s[0].max(2.0 * p[0]), s[1].max(-p[1])]);
                (m.foot, m.foot, Some(sink).filter(|s| s[0] > 0.0))
            }
            Solid::Prism { sides, af, flange, pilot, .. } => {
                let corners = point_layout::across_corners(*af, *sides);
                flange.map_or((*af, corners, *pilot), |f| (f[0], corners.max(f[0]), *pilot))
            }
            Solid::Oval { flange: [long, wide, _], .. } => (*wide, *long, None),
            Solid::Tab(tab) if tab.disc.is_some() => (m.foot, m.foot, None),
            // (its flat foot, which does not lie even about the place it is welded at)
            Solid::Tab(tab) => {
                let [short, far] = [-tab.foot[0], tab.foot[1]].map(|reach| 2.0 * reach);
                let (short, far) = (short.min(far), short.max(far));
                (tab.wide.min(short), point_layout::diagonal(tab.wide, far), None)
            }
            // (about its thread, which may lie near one end)
            Solid::Slab(slab) => {
                let [long, wide, _] = slab.size;
                let off = 2.0 * slab.middle.abs();
                (wide.min(long - off), point_layout::diagonal(long + off, wide), slab.pilot)
            }
        };
        let bore = match &m.solid {
            Solid::Prism { bore, .. } if k.what == What::Nut => m.thread.map_or(*bore, |(d, _)| bore.max(d)),
            Solid::Turned { bore: Some([bore, _]), .. } | Solid::Oval { bore, .. } if k.what == What::Nut => *bore,
            Solid::Slab(slab) if k.what == What::Nut => slab.bore,
            // (a closed nut's screw comes up through the sheet)
            Solid::Turned { .. } if k.what == What::Nut => m.thread.map_or(0.0, |(d, _)| d),
            _ => 0.0,
        };
        // (the weld of the others is built on flat faces only)
        let round_too = matches!(k.what, What::Stud | What::Pin) && matches!(m.solid, Solid::Turned { .. }) && sink.is_none();
        let on_round = round_too.then(|| {
            let by = |process| proposed_collar(m.foot, process);
            let usual = by(if k.processes.contains(&"783") { StudProcess::DrawnArc } else { StudProcess::ShortCycle });
            let low = if k.processes.contains(&"786") { by(StudProcess::TipIgnition).height } else { usual.height };
            m.collar.map_or([usual.outer / 2.0, low], |c| [c[0] / 2.0, c[1]])
        });
        Self {
            cover,
            round,
            reach: m.collar.map_or(round, |c| round.max(c[0])) / 2.0,
            collar: sink.is_some() && k.what == What::Nut,
            sink,
            through: bore,
            // (a corner nut's thread is in its other leg)
            over_hole: (k.what == What::Nut && !matches!(m.solid, Solid::Tab(_))) || sink.is_some(),
            on_round,
        }
    }

    /// The hole of `flat` the part goes on when it is put at `p`: the nearest its foot lies over the edge of.
    fn hole<'f>(&self, flat: &'f Flat, p: Vec3) -> Option<&'f Hole> {
        let near = flat.holes.iter().filter(|h| self.over_hole && p.dist(h.middle) < self.cover / 2.0 + h.radius);
        near.min_by(|a, b| p.dist(a.middle).total_cmp(&p.dist(b.middle)))
    }
}

/// How far the foot of a part of kind `k`, made as `m`, reaches from its middle: a [`Seat`]'s `beside` lies up to 1 mm past it.
pub(super) fn half(k: &WeldKind, m: &Made) -> f64 {
    Foot::of(k, m).round / 2.0
}

/// A hole that opens in a flat face.
struct Hole {
    middle: Vec3,
    radius: f64,
    /// Its wall goes straight down from the face: no countersink.
    straight: bool,
    edges: Vec<usize>,
    /// A point on its rim.
    rim: Vec3,
}

/// A flat face parts stand on, or a round one.
struct Flat<'a> {
    part: &'a ModelBody,
    /// The face, a round one in all its pieces.
    pieces: Vec<usize>,
    /// The round face's shape; `on` and `up` are then of no use.
    round: Option<RoundSide>,
    /// A point of its plane, and the way out of the material.
    on: Vec3,
    up: Vec3,
    rim: Vec<usize>,
    holes: Vec<Hole>,
    /// The other bodies that rise from this level.
    above: Vec<&'a ModelBody>,
}

impl<'a> Flat<'a> {
    /// Face `face` of `part`; `None` for one that is not flat.
    fn read(world: &'a ModelState, part: &'a ModelBody, face: usize) -> Told<Option<Self>> {
        let body = &part.body;
        let (Some(n), Some(plane)) = (body.face_plane_normal(face).map_err(told)?, body.planar_face(face)) else { return Ok(None) };
        let (on, up) = (plane.origin, Vec3::from(n.value));
        let rim = body.rim_edges(&[face]).map_err(told)?;
        let holes = holes(part, face, up, &rim)?;
        let rises = |b: &&ModelBody| {
            b.name != part.name
                && !b.body.is_mesh()
                && b.body.exact_bounds().is_ok_and(|bb| {
                    let [low, high] = cad_geom::vec_geom::span_along(bb.min, bb.max, on, up);
                    low < OVER[1] && high > OVER[0]
                })
        };
        let above = world.bodies.iter().filter(rises).collect();
        Ok(Some(Self { part, pieces: vec![face], round: None, on, up, rim, holes, above }))
    }

    /// The round face `face` of `part`, clicked at `q`; `None` for one that is no cylinder.
    fn read_round(world: &'a ModelState, part: &'a ModelBody, face: usize, q: Vec3) -> Told<Option<Self>> {
        let body = &part.body;
        let Some(FaceSurface::Cylinder { origin, axis, radius }) = solidcraft_kernel::face_surface(body, face) else { return Ok(None) };
        let pieces = solidcraft_kernel::with_same_surface(body, &[face]);
        // (on the cylinder, whichever side of it is the material)
        let Some(at) = RoundSide::new(origin, axis.vec(), radius, q, Vec3::ZERO).and_then(|side| side.lay(q)) else { return Ok(None) };
        let Some((_, n)) = piece_at(part, &pieces, at)? else { return Ok(None) };
        let round = RoundSide::new(origin, axis.vec(), radius, at, n);
        let rim = body.rim_edges(&pieces).map_err(told)?;
        let above = world.bodies.iter().filter(|b| b.name != part.name && !b.body.is_mesh()).collect();
        Ok(round.map(|round| Self { part, pieces, round: Some(round), on: at, up: n, rim, holes: Vec::new(), above }))
    }

    /// `p` laid square onto the face.
    fn lay(&self, p: Vec3) -> Vec3 {
        match &self.round {
            Some(round) => round.lay(p).unwrap_or(p),
            None => p - self.up * level(self.on, self.up, p),
        }
    }

    /// The way out of the material at `p`.
    fn up(&self, p: Vec3) -> Vec3 {
        self.round.and_then(|round| round.up(p)).unwrap_or(self.up)
    }
}

/// Of the `pieces` of a face of `part` the one that holds the point `p`, and the way out of the material there.
fn piece_at(part: &ModelBody, pieces: &[usize], p: Vec3) -> Told<Option<(usize, Vec3)>> {
    for &piece in pieces {
        if let Some(n) = part.body.face_normal_at(piece, p).map_err(told)? {
            return Ok(Some((piece, n)));
        }
    }
    Ok(None)
}

/// The round holes that open in the flat face `face` of `part`, whose edges are `rim` and which looks along `up`. A
/// whole circle of its rim is one only if it is free just inside it and in its middle, just under the face: the foot of
/// a boss or a tube, and the outer edge of a round plate, have metal there.
fn holes(part: &ModelBody, face: usize, up: Vec3, rim: &[usize]) -> Told<Vec<Hole>> {
    let body = &part.body;
    let topology = body.topology();
    let mut found: Vec<(Hole, f64)> = Vec::new();
    for &e in rim {
        let Some(c) = solidcraft_kernel::edge_circle(body, e) else { continue };
        let wall = topology.edge_faces(e).into_iter().find(|f| *f != face);
        let straight = wall.is_some_and(|f| matches!(solidcraft_kernel::face_surface(body, f), Some(FaceSurface::Cylinder { .. })));
        match found.iter_mut().find(|(h, _)| h.middle.dist(c.center) < TOUCH && (h.radius - c.radius).abs() < TOUCH) {
            Some((hole, angle)) => {
                hole.edges.push(e);
                hole.straight &= straight;
                *angle += c.angle;
            }
            None => found.push((Hole { middle: c.center, radius: c.radius, straight, edges: vec![e], rim: c.start }, c.angle)),
        }
    }
    let inset = INSET.max(20.0 * body.tolerance());
    let free = |p: Vec3| -> Told<bool> { Ok(body.classify_point(p - up * (inset / 4.0)).map_err(told)? == PointClass::Outside) };
    let mut out = Vec::new();
    for (hole, angle) in found {
        // (an arc is the end of a slot or a rounded corner)
        let whole = angle > std::f64::consts::TAU - TOUCH && hole.radius > 2.0 * inset;
        if whole && free(hole.middle)? && free(towards(hole.rim, hole.middle, inset))? {
            out.push(hole);
        }
    }
    Ok(out)
}

/// The faces read so far, each once.
struct Flats<'a> {
    world: &'a ModelState,
    read: Vec<Flat<'a>>,
}

impl<'a> Flats<'a> {
    fn find(&mut self, part: &'a ModelBody, face: usize) -> Told<Option<usize>> {
        if let Some(i) = self.read.iter().position(|f| f.round.is_none() && f.pieces.contains(&face) && f.part.name == part.name) {
            return Ok(Some(i));
        }
        let Some(flat) = Flat::read(self.world, part, face)? else { return Ok(None) };
        self.read.push(flat);
        Ok(Some(self.read.len() - 1))
    }

    /// The round face of the first of `walls`, the faces clicked at `q`, that is a cylinder and free there, and the place on
    /// it. `None` where there is none, or `foot` is not for a round face; an error where it curves too much for the foot.
    fn on_round(&mut self, q: Vec3, walls: &[(&'a ModelBody, usize)], foot: &Foot) -> Told<Option<Told<(usize, Vec3)>>> {
        let Some(weld) = foot.on_round else { return Ok(None) };
        for &(b, face) in walls {
            let i = match self.read.iter().position(|f| f.round.is_some() && f.pieces.contains(&face) && f.part.name == b.name) {
                Some(i) => i,
                None => {
                    let Some(side) = Flat::read_round(self.world, b, face, q)? else { continue };
                    self.read.push(side);
                    self.read.len() - 1
                }
            };
            let Some(round) = self.read[i].round else { continue };
            let at = self.read[i].lay(q);
            // (a tube in a sleeve: the sleeve is there)
            let over = at + self.read[i].up(at) * OVER[0];
            if self.read[i].above.iter().any(|o| matches!(o.body.classify_point(over), Ok(PointClass::Inside))) {
                continue;
            }
            return Ok(Some(if round.holds(foot.round / 2.0, weld) { Ok((i, at)) } else { Err(told(StudRefusal::FaceTooTight)) }));
        }
        Ok(None)
    }

    /// The face the click `q` names for `foot` and the place on it: the middle of the hole whose rim, wall or mouth was
    /// clicked, at its end nearest the click, else the click itself. A round face's place, unless a `circle` of parts goes
    /// about the hole whose wall it is.
    fn click(&mut self, q: Vec3, foot: &Foot, circle: bool) -> Told<(usize, Vec3)> {
        const NONE: &str = "place it on a flat face, or on the edge of a round hole in one";
        let world = self.world;
        let tol = |b: &ModelBody| b.display_tol().max(TOUCH);
        let holds = |b: &&ModelBody| !b.body.is_mesh() && b.body.exact_bounds().is_ok_and(|bb| bb.inflated(tol(b)).contains(q));
        let near: Vec<&'a ModelBody> = world.bodies.iter().filter(holds).collect();
        let mut flat: Vec<(bool, f64, &'a ModelBody, usize)> = Vec::new();
        let mut other: Vec<(&'a ModelBody, usize)> = Vec::new();
        for &b in &near {
            for (face, off) in b.body.faces_within(q, tol(b)).map_err(told)? {
                let Some(n) = b.body.face_plane_normal(face).map_err(told)? else {
                    other.push((b, face));
                    continue;
                };
                // (where two parts lie on each other, the one whose face is free)
                let over = q + Vec3::from(n.value) * OVER[0];
                let covered = near.iter().any(|o| o.name != b.name && matches!(o.body.classify_point(over), Ok(PointClass::Inside)));
                flat.push((covered, off, b, face));
            }
        }
        if let Some(&(.., b, face)) = flat.iter().min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))) {
            let i = self.find(b, face)?.ok_or(NONE)?;
            let on = &self.read[i];
            let hole = on.holes.iter().find(|h| q.dist(h.middle) <= h.radius + tol(b));
            return Ok((i, hole.map_or_else(|| on.lay(q), |h| h.middle)));
        }
        let round = self.on_round(q, &other, foot)?;
        if let Some(Ok(place)) = &round
            && !circle
        {
            return Ok(*place);
        }
        // a hole's wall, or a point in a hole's mouth, where no face is near
        let mouth = other.is_empty();
        if mouth {
            other = near.iter().filter_map(|&b| b.body.nearest_face(q).map(|(_, face)| (b, face))).collect();
        }
        let mut best: Option<(f64, usize, Vec3)> = None;
        for (b, wall) in other {
            let topology = b.body.topology();
            let edges = solidcraft_kernel::face_edge_indices(&b.body, wall);
            let mut faces: Vec<usize> = edges.iter().flat_map(|&e| topology.edge_faces(e)).collect();
            faces.sort_unstable();
            faces.dedup();
            for face in faces {
                let Some(i) = self.find(b, face)? else { continue };
                for h in &self.read[i].holes {
                    let off = q.dist(h.middle);
                    let named = if mouth { off <= h.radius + tol(b) } else { h.edges.iter().any(|e| edges.contains(e)) };
                    if named && best.is_none_or(|(d, ..)| off < d) {
                        best = Some((off, i, h.middle));
                    }
                }
            }
        }
        best.map(|(_, i, middle)| Ok((i, middle))).or(round).unwrap_or_else(|| Err(NONE.into()))
    }
}

/// The part with `foot` put at `p` on `flat`: its middle and its seat. `taken`: the places before it on this face, by
/// their number.
///
/// # Errors
/// Why it cannot stand there.
fn stand(foot: &Foot, flat: &Flat, p: Vec3, taken: &[(usize, Vec3)]) -> Told<(Vec3, Seat)> {
    let body = &flat.part.body;
    let hole = foot.hole(flat, p);
    let at = hole.map_or(p, |h| h.middle);
    match (hole, foot.sink) {
        (Some(h), _) if 2.0 * h.radius > foot.cover - TOUCH => {
            return Err(format!("the hole is {:.2} mm wide, and the part covers only {:.2} mm", 2.0 * h.radius, foot.cover));
        }
        (Some(h), _) if !h.straight => return Err("the hole is countersunk on this side: place it on the other side".into()),
        (Some(h), Some([wide, deep])) if !foot.collar => {
            if 2.0 * h.radius < wide - TOUCH {
                return Err(format!("the hole is {:.2} mm wide, and the part needs one of {wide:.2} mm", 2.0 * h.radius));
            }
            let floor = body.face_hits_by_ray(at.into(), (-flat.up).into()).map_err(told)?;
            if let Some(hit) = floor.first().filter(|hit| hit.distance < deep - TOUCH) {
                return Err(format!("the hole is {:.2} mm deep, and the part needs {deep:.2} mm", hit.distance));
            }
        }
        (Some(_), _) => {}
        (None, Some([wide, _])) if !foot.collar => return Err(format!("the part needs a hole of {wide:.2} mm there")),
        (None, _) => {
            if let Some(h) = flat.holes.iter().find(|h| p.dist(h.middle) < h.radius) {
                return Err(format!("there is a hole of {:.2} mm", 2.0 * h.radius));
            }
            let off = body.closest_to_point(&flat.pieces, &[], at.into()).map_err(told)?;
            if off.is_none_or(|c| c.distance > TOUCH) {
                return Err("it is off the face".into());
            }
        }
    }
    let others: Vec<usize> = flat.rim.iter().copied().filter(|e| hole.is_none_or(|h| !h.edges.contains(e))).collect();
    let edge = body.closest_to_point(&[], &others, at.into()).map_err(told)?;
    if let Some(edge) = edge.filter(|edge| edge.distance < foot.reach - TOUCH) {
        return Err(format!("an edge of the face is {:.2} mm from its middle, and it needs {:.2} mm", edge.distance, foot.reach));
    }
    if let Some((n, _)) = taken.iter().find(|(_, t)| at.dist(*t) < foot.cover - TOUCH) {
        return Err(format!("it would stand in the part at place {n}"));
    }
    if let Some(name) = in_the_way(foot, flat, at, hole.is_some())? {
        return Err(format!("{name} is there"));
    }
    // half way from the foot to the next edge, close by the foot: nothing but the face lies before that edge
    let half = foot.round / 2.0;
    let beside = edge.map_or(at, |edge| flat.lay(towards(at, edge.to.into(), half + ((edge.distance - half) / 2.0).clamp(0.0, 1.0))));
    let face = match (&flat.round, flat.pieces.as_slice()) {
        (None, [face, ..]) => *face,
        _ => piece_at(flat.part, &flat.pieces, beside)?.ok_or("it is off the face")?.0,
    };
    Ok((at, Seat { at: hole.map_or(at, |h| h.rim), body: flat.part.name.clone(), face, beside }))
}

/// The name of another part that stands where the foot would, at `at`. A bolt that comes up through a nut's hole is
/// not in its way.
fn in_the_way(foot: &Foot, flat: &Flat, at: Vec3, on_hole: bool) -> Told<Option<String>> {
    let near = |b: &&&ModelBody| b.body.exact_bounds().is_ok_and(|bb| bb.inflated(foot.round / 2.0 + OVER[1]).contains(at));
    let near: Vec<&&ModelBody> = flat.above.iter().filter(near).collect();
    if near.is_empty() {
        return Ok(None);
    }
    let (high, up) = (OVER[1] - OVER[0], flat.up(at));
    let mut disc = solidcraft_kernel::cylinder(at + up * OVER[0], up, foot.round / 2.0 - INSET, high).map_err(told)?;
    let core = foot.through / 2.0 + OVER[0];
    if on_hole && foot.through > 0.0 && core < foot.round / 2.0 - INSET {
        let core = solidcraft_kernel::cylinder(at, up, core, 2.0 * OVER[1]).map_err(told)?;
        disc = solidcraft_kernel::boolean(&disc, &core, BoolOp::Cut).map_err(told)?.unwrap_or(disc);
    }
    for b in near {
        if solidcraft_kernel::boolean(&disc, &b.body, BoolOp::Intersect).map_err(told)?.is_some() {
            return Ok(Some(b.name.clone()));
        }
    }
    Ok(None)
}

/// The places `layout` sets out from the click `p` on `flat`: a row or a grid from where the first part stands, a
/// circle about the click or the middle of the hole clicked. On a round face a row runs along it, or round it where the
/// direction asked for does.
fn set_out(foot: &Foot, flat: &Flat, p: Vec3, layout: &Layout) -> Told<Vec<Vec3>> {
    layout.validate()?;
    if let Some(round) = &flat.round {
        let (along, count, pitch) = match layout {
            Layout::Row(row) => (row.along, [row.count as usize, 1], [row.pitch, 0.0]),
            Layout::Grid(grid) => (grid.along, grid.count.map(|n| n as usize), grid.pitch),
            Layout::Circle(_) => return Err("a circle of parts goes on a flat face: set them out as a row or a grid on this one".into()),
        };
        let lengthwise = || point_layout::longest(&[[Vec3::ZERO, round.axis()]]);
        let along = along.map(Vec3::from).or_else(lengthwise).filter(|along| point_layout::axes(flat.up(p), Some(*along)).is_some());
        let along = along.ok_or("the direction points out of the face: pick one along it")?;
        return round.grid(p, along, count, pitch).ok_or_else(|| "the layout gives no place".into());
    }
    let axes = |along: Option<[f64; 3]>| {
        let longest = || {
            let lines: Vec<[Vec3; 2]> = flat.rim.iter().filter_map(|&e| flat.part.body.edge_line(e)).map(|l| [l.start, l.end]).collect();
            point_layout::longest(&lines)
        };
        point_layout::axes(flat.up, along.map(Vec3::from).or_else(longest)).ok_or("the direction points out of the face: pick one along it")
    };
    let first = || foot.hole(flat, p).map_or(p, |h| h.middle);
    let places = match layout {
        Layout::Row(row) => point_layout::grid(first(), axes(row.along)?, [row.count as usize, 1], [row.pitch, 0.0]),
        Layout::Grid(grid) => point_layout::grid(first(), axes(grid.along)?, grid.count.map(|n| n as usize), grid.pitch),
        Layout::Circle(circle) => point_layout::circle(p, axes(None)?, circle.diameter / 2.0, circle.count as usize, circle.start_deg.unwrap_or(0.0)),
    };
    places.ok_or_else(|| "the layout gives no place".into())
}

/// Where the parts of kind `k`, made as `m`, stand for the clicks `at`, set out by `layout` from its one click. A nut
/// or a screw under its head goes on the hole its foot lies over. Places that cannot be are left out, each told by its
/// number in the order asked for; a hole clicked twice (both halves of its rim) is one place, not told.
///
/// # Errors
/// No place left, with why the first is not; a layout without exactly one click; a click on no flat face with a layout.
pub(crate) fn seats(s: &Session, k: &WeldKind, m: &Made, at: &[Vec3], layout: Option<&Layout>) -> Result<(Vec<Seat>, Vec<LeftOut>)> {
    let world = s.world_state()?;
    let refuse = |why: String| bad(CMD, s.weld_text(&why));
    let foot = Foot::of(k, m);
    let mut flats = Flats { world: &world, read: Vec::new() };
    let asked: Vec<Told<(usize, Vec3)>> = match (layout, at) {
        (None, _) => at.iter().map(|q| flats.click(*q, &foot, false)).collect(),
        (Some(layout), [q]) => {
            let (i, p) = flats.click(*q, &foot, matches!(layout, Layout::Circle(_))).map_err(refuse)?;
            set_out(&foot, &flats.read[i], p, layout).map_err(refuse)?.into_iter().map(|p| Ok((i, p))).collect()
        }
        (Some(_), _) => return Err(refuse("a row, a grid or a circle starts from exactly one place".into())),
    };
    let (mut seats, mut left_out) = (Vec::new(), Vec::new());
    // the places taken and the holes clicked, by face
    let mut taken: Vec<Vec<(usize, Vec3)>> = flats.read.iter().map(|_| Vec::new()).collect();
    let mut holes: Vec<(usize, Vec3)> = Vec::new();
    for (place, asked) in (1..).zip(asked) {
        let stood = asked.and_then(|(i, p)| {
            let flat = &flats.read[i];
            if let Some(h) = foot.hole(flat, p).filter(|_| layout.is_none()) {
                if holes.iter().any(|(on, middle)| *on == i && middle.dist(h.middle) < TOUCH) {
                    return Ok(None);
                }
                holes.push((i, h.middle));
            }
            let (middle, seat) = stand(&foot, flat, p, &taken[i])?;
            taken[i].push((place, middle));
            Ok(Some(seat))
        });
        match stood {
            Ok(seat) => seats.extend(seat),
            Err(why) => left_out.push(LeftOut { place, why: s.weld_text(&why) }),
        }
    }
    if seats.is_empty() {
        let why = left_out.first().map_or("give a place on a flat face", |l| l.why.as_str());
        return Err(bad(CMD, why));
    }
    Ok((seats, left_out))
}

/// One place a part would be put at, for the preview at the pointer.
pub(super) struct Hovered {
    pub at: Vec3,
    /// The way out of the material there.
    pub up: Vec3,
    /// It can stand there.
    pub fits: bool,
}

/// The preview's places, the middle they are set out from, and the points of the face's two nearest edges with how far they are.
pub(super) struct Hover {
    pub places: Vec<Hovered>,
    pub at: Vec3,
    pub edges: Vec<(Vec3, f64)>,
}

/// The most places of a layout the preview looks at.
// shortcut: a larger grid shows its first 200, raise it when each no longer asks the body three times
const PREVIEWED: usize = 200;

/// What [`seats`] would do with a click at `q` on `face` of `body`, after the clicks `picked`. A face the part does not go on
/// gives one place that does not fit; `None` only where there is no such face.
pub(super) fn hover(
    world: &ModelState,
    (k, m): (&WeldKind, &Made),
    (body, face): (&str, usize),
    q: Vec3,
    picked: &[Vec3],
    layout: Option<&Layout>,
) -> Option<Hover> {
    let part = world.body(body)?;
    let foot = Foot::of(k, m);
    let mut flats = Flats { world, read: Vec::new() };
    let Ok((i, p)) = flats.click(q, &foot, matches!(layout, Some(Layout::Circle(_)))) else {
        let up = part.body.face_normal_at(face, q).ok().flatten()?;
        return Some(Hover { places: vec![Hovered { at: q, up, fits: false }], at: q, edges: Vec::new() });
    };
    let middle = |flat: &Flat, p: Vec3| foot.hole(flat, p).map_or(p, |h| h.middle);
    let mut taken: Vec<(usize, Vec3)> = Vec::new();
    for (n, other) in (1..).zip(picked) {
        if let Ok((on, p)) = flats.click(*other, &foot, false)
            && on == i
        {
            taken.push((n, middle(&flats.read[i], p)));
        }
    }
    let flat = &flats.read[i];
    let set = layout.map(|layout| set_out(&foot, flat, p, layout));
    let refused = matches!(set, Some(Err(_)));
    let asked = set.and_then(Told::ok).unwrap_or_else(|| vec![p]);
    let mut places = Vec::new();
    for (n, p) in (picked.len() + 1..).zip(asked.into_iter().take(PREVIEWED)) {
        let stood = if refused { None } else { stand(&foot, flat, p, &taken).ok() };
        taken.extend(stood.iter().map(|(at, _)| (n, *at)));
        let at = middle(flat, p);
        places.push(Hovered { at, up: flat.up(at), fits: stood.is_some() });
    }
    let at = middle(flat, p);
    Some(Hover { places, at, edges: nearest_edges(flat, at) })
}

/// The point of the edge of `flat` nearest `at`, and of the nearest one that lies another way, each with its distance. The
/// rims of its holes are no edges to measure from.
fn nearest_edges(flat: &Flat, at: Vec3) -> Vec<(Vec3, f64)> {
    let outer = flat.rim.iter().filter(|e| !flat.holes.iter().any(|h| h.edges.contains(e)));
    let near = |e: &usize| flat.part.body.closest_to_point(&[], &[*e], at.into()).ok().flatten();
    let mut all: Vec<(Vec3, f64)> = outer.filter_map(near).filter(|c| c.distance > TOUCH).map(|c| (c.to.into(), c.distance)).collect();
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    let way = |to: Vec3| towards(at, to, 1.0) - at;
    let Some(&first) = all.first() else { return all };
    // (the next piece of the same edge lies the same way, the edge across from it the opposite one: two ways are two from 30 degrees on)
    let other = |to: Vec3| way(to).dist(way(first.0)) > 0.5 && way(to).dist(-way(first.0)) > 0.5;
    let second = all.iter().find(|(to, _)| other(*to)).copied();
    [Some(first), second].into_iter().flatten().collect()
}

/// What the user should know of `seats`: a nut on a face without a hole has nothing to screw through, and one whose collar is wider than
/// its hole stands with it in the plate.
pub(crate) fn notes(s: &Session, k: &WeldKind, m: &Made, seats: &[Seat]) -> Vec<String> {
    let Some(world) = s.world_state().ok().filter(|_| k.what == What::Nut) else { return Vec::new() };
    // the diameter of the hole under it; 0: none
    let hole = |seat: &Seat| -> Option<f64> {
        let body = &world.body(&seat.body)?.body;
        let rim = body.rim_edges(&[seat.face]).unwrap_or_default();
        let edge = body.closest_to_point(&[], &rim, seat.at.into()).ok().flatten().filter(|edge| edge.distance <= TOUCH);
        let on = |e: &usize| solidcraft_kernel::edge_circle(body, *e).filter(|c| (c.center.dist(seat.at) - c.radius).abs() < TOUCH);
        Some(edge.map_or(0.0, |_| rim.iter().find_map(on).map_or(f64::INFINITY, |c| 2.0 * c.radius)))
    };
    let holes: Vec<f64> = seats.iter().filter_map(hole).collect();
    let mut notes = match (holes.iter().filter(|wide| **wide == 0.0).count(), seats.len()) {
        (0, _) => Vec::new(),
        (_, 1) => vec!["There is no hole under the nut: drill one for its screw.".to_owned()],
        (n, all) => vec![format!("There is no hole under {n} of the {all} nuts: drill one for each screw.")],
    };
    if let Some([wide, _]) = Foot::of(k, m).sink
        && holes.iter().any(|hole| *hole > 0.0 && *hole < wide - TOUCH)
    {
        notes.push(format!("The nut's collar is {wide:.2} mm wide and does not fit its hole: it stands in the plate."));
    }
    notes
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use solidcraft_doc::weld_on::{Circle, Row};

    use super::super::kind;
    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) {
        s.execute(id, &p).unwrap();
    }

    /// A plate 100 x 60 x 8, its top at z = 0, with holes of 11 at x = -30 and x = 30.
    fn plate() -> Session {
        let mut s = Session::default();
        let plate = json!({"length": 100, "width": 60, "height": 8, "corner": [-50, -30, -8], "operation": "new", "body_name": "Plate"});
        run(&mut s, "solid.box", plate);
        for x in [-30, 30] {
            run(&mut s, "solid.hole", json!({"position": [x, 0, 0], "diameter": 11}));
        }
        s
    }

    fn made(solid: Solid, thread: Option<(f64, f64)>, foot: f64) -> Made {
        Made { solid, thread, thread_from_to: [0.0; 2], inside: thread.is_some(), collar: None, foot, len: None, detail: Default::default() }
    }

    /// The hexagon nut M8 of DIN 929: 14 across flats, 14 / cos 30 = 16.166 across corners, its pilot 10.5 x 0.5.
    fn nut(pilot: bool) -> Made {
        let pilot = pilot.then_some([10.5, 0.5]);
        made(Solid::Prism { sides: 6, af: 14.0, h: 6.5, bore: 6.65, flange: None, pilot }, Some((8.0, 1.25)), 14.0)
    }

    /// A stud with a round foot of 9.
    fn stud() -> Made {
        made(Solid::Turned { outline: vec![[0.0, 0.0], [4.5, 0.0], [4.5, 20.0], [0.0, 20.0]], bore: None }, None, 9.0)
    }

    fn at(x: f64, y: f64) -> Vec3 {
        Vec3::new(x, y, 0.0)
    }

    /// Of the kind of a nut or a stud, whichever `m` is.
    fn seat(s: &Session, m: &Made, at: &[Vec3], layout: Option<&Layout>) -> Result<(Vec<Seat>, Vec<LeftOut>)> {
        seats(s, of(m), m, at, layout)
    }

    fn of(m: &Made) -> &'static WeldKind {
        kind(if m.thread.is_some() { "nut_hexagon" } else { "stud_pt" }).unwrap()
    }

    fn refused(s: &Session, m: &Made, q: Vec3, word: &str) {
        let why = seat(s, m, &[q], None).unwrap_err().to_string();
        assert!(why.contains(word), "{why}");
    }

    fn row(count: u32) -> Layout {
        Layout::Row(Row { count, pitch: 20.0, along: None })
    }

    /// The left hole clicked on both sides of its rim is one place; a click 6 beside the middle of the right one, less
    /// than 7 + 5.5, goes to its middle; so do a sketch point in the hole's middle and its wall. The seat is on the rim,
    /// 5.5 from the middle. The left edge of the plate is nearest, 20 away: beside is 16.166 / 2 + 1 = 9.083 that way.
    #[test]
    fn weld_on_a_nut_goes_on_the_hole_it_covers_w906() {
        let s = plate();
        let (seats, left) = seat(&s, &nut(true), &[at(-24.5, 0.0), at(-35.5, 0.0), at(36.0, 0.0)], None).unwrap();
        assert!(left.is_empty() && seats.len() == 2);
        for (seat, x) in seats.iter().zip([-30.0, 30.0]) {
            assert!((seat.at.dist(at(x, 0.0)) - 5.5).abs() < 1e-6, "{}", seat.at);
        }
        assert!(seats[0].beside.dist(at(-39.083, 0.0)) < 1e-3, "{}", seats[0].beside);
        assert!(notes(&s, of(&nut(true)), &nut(true), &seats).is_empty());
        for q in [at(-30.0, 0.0), Vec3::new(-24.5, 0.0, -1.0)] {
            let (seats, _) = seat(&s, &nut(true), &[q], None).unwrap();
            assert!((seats[0].at.dist(at(-30.0, 0.0)) - 5.5).abs() < 1e-6, "{}", seats[0].at);
        }
    }

    /// With its pilot of 10.5 or without, it is placed on the bare plate, and told; on a hole of 9 with its pilot in the plate, which is told
    /// too. A hole of 15 is wider than the 14 the nut covers. A hole only 0.3 deep takes it as well.
    #[test]
    fn weld_on_a_nut_without_its_hole_w906() {
        let mut s = plate();
        for nut in [nut(true), nut(false)] {
            let (seats, _) = seat(&s, &nut, &[at(0.0, 18.0)], None).unwrap();
            assert!(seats[0].at.dist(at(0.0, 18.0)) < 1e-9);
            assert_eq!(notes(&s, of(&nut), &nut, &seats).len(), 1);
        }
        run(&mut s, "solid.hole", json!({"position": [40, 18, 0], "diameter": 9}));
        let (seats, _) = seat(&s, &nut(true), &[at(40.0, 18.0)], None).unwrap();
        let told = notes(&s, of(&nut(true)), &nut(true), &seats);
        assert!(matches!(told.as_slice(), [one] if one.contains("10.50 mm")), "{told:?}");
        run(&mut s, "solid.hole", json!({"position": [0, 0, 0], "diameter": 15}));
        refused(&s, &nut(false), at(7.5, 0.0), "15.00 mm");
        run(&mut s, "solid.cylinder", json!({"base": [0, -18, -0.3], "radius": 5.5, "height": 1, "operation": "cut"}));
        assert!(seat(&s, &nut(true), &[at(5.5, -18.0)], None).is_ok());
    }

    /// Along the plate's long side, 20 apart from x = -40: the sixth would stand at 60, past the edge at 50. From x = -10
    /// the third is over the hole at 30. A block over (0, 20) keeps the third of the first row out as well.
    #[test]
    fn weld_on_a_row_leaves_out_what_cannot_stand_w906() {
        let mut s = plate();
        let (seats, left) = seat(&s, &stud(), &[at(-40.0, 20.0)], Some(&row(6))).unwrap();
        assert_eq!((seats.len(), left.len(), left[0].place), (5, 1, 6));
        assert!(seats[4].at.dist(at(40.0, 20.0)) < 1e-9 && left[0].why.contains("off the face"));
        let (seats, left) = seat(&s, &stud(), &[at(-10.0, 0.0)], Some(&row(3))).unwrap();
        assert_eq!((seats.len(), left[0].place), (2, 3));
        assert!(left[0].why.contains("11.00 mm"), "{}", left[0].why);
        run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 10, "corner": [-3, 17, 0], "operation": "new", "body_name": "Block"}));
        let (_, left) = seat(&s, &stud(), &[at(-40.0, 20.0)], Some(&row(6))).unwrap();
        assert_eq!(left.iter().map(|l| l.place).collect::<Vec<_>>(), [3, 6]);
        assert!(left[0].why.contains("Block"), "{}", left[0].why);
        assert!(seat(&s, &stud(), &[at(0.0, -20.0), at(20.0, -20.0)], Some(&row(2))).is_err());
    }

    /// A direction straight out of the face (what a hole's edge gives a script as its axis) is refused in words.
    #[test]
    fn weld_on_a_row_takes_no_direction_out_of_the_face_w912b() {
        let out = Layout::Row(Row { count: 2, pitch: 20.0, along: Some([0.0, 0.0, 1.0]) });
        let why = seat(&plate(), &stud(), &[at(-40.0, 20.0)], Some(&out)).unwrap_err().to_string();
        assert!(why.contains("points out of the face"), "{why}");
    }

    /// Four on a circle of 24 about the hole of 11 clicked: 12 from its middle, 6.5 from its edge, over the foot's 4.5.
    /// Two studs 8 apart stand in each other (foot 9), one 3 from the plate's edge has no room for its 4.5.
    #[test]
    fn weld_on_a_circle_goes_round_the_hole_w906() {
        let s = plate();
        let circle = Layout::Circle(Circle { count: 4, diameter: 24.0, start_deg: Some(45.0) });
        let (seats, left) = seat(&s, &stud(), &[at(-24.5, 0.0)], Some(&circle)).unwrap();
        assert!(left.is_empty() && seats.len() == 4);
        assert!(seats.iter().all(|seat| (seat.at.dist(at(-30.0, 0.0)) - 12.0).abs() < 1e-6));
        let (seats, left) = seat(&s, &stud(), &[at(0.0, 0.0), at(8.0, 0.0)], None).unwrap();
        assert_eq!((seats.len(), left[0].place), (1, 2));
        refused(&s, &stud(), at(47.0, 20.0), "3.00 mm");
        refused(&s, &stud(), at(-24.5, 0.0), "11.00 mm");
        refused(&s, &stud(), Vec3::new(0.0, 0.0, 40.0), "flat face");
    }

    /// On a tube of 100 along x, 10 thick: a circle of studs is refused, a nut too, and a stud on a bar of 10: its weld, 1.15 x 9 / 2
    /// = 5.175 from its middle, is wider than 5 / sqrt 2 = 3.54. Inside, the wall rises 40 - sqrt(1600 - 4.5^2) = 0.254 over the
    /// foot, less than the 0.05 x 9 = 0.45 of the lowest weld: it stands there.
    #[test]
    fn weld_on_a_round_face_takes_studs_only_w979zzk() {
        let mut s = Session::default();
        let tube = json!({"base": [-100, 0, 0], "axis": "X", "radius": 50, "height": 200, "operation": "new", "body_name": "Tube"});
        run(&mut s, "solid.cylinder", tube);
        run(&mut s, "solid.cylinder", json!({"base": [-100, 0, 0], "axis": "X", "radius": 40, "height": 200, "operation": "cut"}));
        let bar = json!({"base": [-100, 200, 0], "axis": "X", "radius": 5, "height": 200, "operation": "new", "body_name": "Bar"});
        run(&mut s, "solid.cylinder", bar);
        refused(&s, &nut(false), at(0.0, 50.0), "flat face");
        refused(&s, &stud(), at(0.0, 205.0), "too wide");
        let circle = Layout::Circle(Circle { count: 4, diameter: 24.0, start_deg: None });
        assert!(seat(&s, &stud(), &[at(0.0, 50.0)], Some(&circle)).unwrap_err().to_string().contains("a row or a grid"));
        let (seats, _) = seat(&s, &stud(), &[at(0.0, 40.0)], None).unwrap();
        assert!(seats[0].at.dist(at(0.0, 40.0)) < 1e-9 && seats[0].body == "Tube");
        // (3 from the tube's end the foot of 4.5 has no room)
        refused(&s, &stud(), at(97.0, 50.0), "3.00 mm");
    }

    /// A tube standing on the plate, 10 outside and 6 inside, is no hole of 10: the nut clicked 11 from its middle is not
    /// drawn onto it. Its edge is 6 away, and the nut needs 8.08.
    #[test]
    fn weld_on_a_tube_on_the_plate_is_no_hole_w906() {
        let mut s = plate();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 5, "height": 10, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 3, "height": 11, "operation": "cut"}));
        refused(&s, &nut(false), at(0.0, 11.0), "6.00 mm");
        let (seats, _) = seat(&s, &nut(false), &[at(0.0, 18.0)], None).unwrap();
        assert!(seats[0].at.dist(at(0.0, 18.0)) < 1e-9);
    }

    fn hovered(s: &Session, m: &Made, body: &str, q: Vec3, picked: &[Vec3], layout: Option<&Layout>) -> Option<Hover> {
        let world = s.world_state().unwrap();
        let part = world.body(body)?;
        let face = part.body.faces_within(q, 0.01).unwrap().first()?.0;
        hover(&world, (of(m), m), (body, face), q, picked, layout)
    }

    /// Off the plate there is nothing. At (40, 18) the stud of 9 stands, 10 from the plate's right edge and 12 from its upper one;
    /// 3 from the edge its foot hangs over. A place clicked 5 beside it takes its room (foot 9), as in the command.
    #[test]
    fn weld_on_the_preview_is_red_where_the_foot_hangs_over() {
        let s = plate();
        assert!(hovered(&s, &stud(), "Plate", at(60.0, 0.0), &[], None).is_none());
        assert!(hovered(&s, &stud(), "No such body", at(0.0, 0.0), &[], None).is_none());
        let there = hovered(&s, &stud(), "Plate", at(40.0, 18.0), &[], None).unwrap();
        assert!(there.places.len() == 1 && there.places[0].fits && there.places[0].up.dist(Vec3::Z) < 1e-9);
        let far: Vec<f64> = there.edges.iter().map(|e| e.1).collect();
        assert!(far.len() == 2 && (far[0] - 10.0).abs() < 1e-6 && (far[1] - 12.0).abs() < 1e-6, "{far:?}");
        assert!(!hovered(&s, &stud(), "Plate", at(47.0, 20.0), &[], None).unwrap().places[0].fits);
        assert!(!hovered(&s, &stud(), "Plate", at(0.0, 18.0), &[at(5.0, 18.0)], None).unwrap().places[0].fits);
        // a nut is drawn to the hole it covers
        let nut = hovered(&s, &nut(true), "Plate", at(-23.0, 0.0), &[], None).unwrap();
        assert!(nut.places[0].fits && nut.at.dist(at(-30.0, 0.0)) < 1e-6);
    }

    /// The preview's places are the command's: five of six fit, the sixth hangs past the edge.
    #[test]
    fn weld_on_the_preview_shows_a_whole_row() {
        let s = plate();
        let there = hovered(&s, &stud(), "Plate", at(-40.0, 20.0), &[], Some(&row(6))).unwrap();
        assert_eq!(there.places.iter().map(|p| p.fits).collect::<Vec<_>>(), [true, true, true, true, true, false]);
    }
}
