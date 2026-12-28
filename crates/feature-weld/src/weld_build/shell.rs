//! Which faces of two parts a butt weld lies between where a part's sides are round at the joint: the long
//! seam of a rolled shell or of two half shells (B6-2, B6-3), and the ring between tubes end to end whose own
//! long seams are open (B6-4). [`super::read_plate`] reads flat plates and whole tubes: of a half shell it
//! took one of the two seams at random and the middle of the round side for the way the weld faces, and a
//! rolled tube's end, open at the slit, for a straight one.
//!
//! A part's wall at the joint is walked over its edges from one of its sides to the other, so the two seams of
//! a half shell are told apart by where they were clicked, a side, an edge or a face in the gap alike.

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, FaceSurface, edge_circle, edge_middle, face_surface};

use super::hollow::Cut;
use super::{
    BuiltWeld, GROOVE_REACH, GrooveSide, Picked, Result, SMOOTH_JOIN, SQUARE_FACE, TOUCH, WeldNotice, WeldTask, build_any, cross, dot, from_axis,
    in_plain_words, lengths, named, picked, plate_across, two_largest, vadd, vscale, vsub, vunit,
};
use crate::weld::WeldSettings;
use crate::weld_tolerance::butt_gap_past;

type P3 = [f64; 3];
/// A point across the joint: how far towards the other part, and how high out of the side named first.
type P2 = [f64; 2];

/// Two edges run the same way: the cosine two edges of one seam are told by, as a slit's.
const PARALLEL: f64 = 1.0 - 1e-6;
/// A face that looks away from a side of its part is the other side: the cosine of 20°, as two ends of a
/// slit face each other.
const FACING: f64 = 0.939_692_620_785_908_4;
/// How near the edge nearest the other part another edge still counts as the root, as in [`super::waist`].
const ROOT: f64 = 0.05;

/// A click on one of the two parts (0 or 1), on its face or edge `index`.
pub(super) struct Click {
    pub part: usize,
    pub index: usize,
    pub edge: bool,
    pub at: P3,
}

/// The clicks in `groove` on the two parts `pair`.
pub(super) fn clicks(groove: &[Picked], pair: [usize; 2]) -> Vec<Click> {
    let click = |p: &Picked| Some(Click { part: pair.iter().position(|&i| i == p.part)?, index: p.index, edge: p.edge, at: p.at? });
    groove.iter().filter_map(click).collect()
}

/// The groove between two parts, read over their edges.
pub(super) struct Read {
    /// Each part's arrow side and other side, as [`super::groove_sides`] gives them.
    pub sides: [[Option<GrooveSide>; 2]; 2],
    /// How each part is cut.
    pub cuts: [Cut; 2],
    /// Whether the joint runs straight, not round an axis.
    pub straight: bool,
    /// Whether a hole or a notch interrupts a joint round an axis.
    pub broken: bool,
    /// Whether the two walls stand apart here, wherever else the parts touch (W815).
    pub open: bool,
}

/// The groove between `parts`, at the seam nearest the `clicks`. The arrow side is the one a groove cut from
/// one side opens to; else the side clicked, else the outside. `None` where no part is round at the joint, and
/// for whole tubes, read elsewhere.
pub(super) fn read(parts: [&Body; 2], clicks: &[Click]) -> Option<Read> {
    let round = |body: &Body| two_largest(body).into_iter().any(|f| is_cylinder(body, f));
    if !parts.iter().any(|b| round(b)) {
        return None;
    }
    let plates = parts.map(Plate::of);
    let joint = seam(&plates, clicks).or_else(|| ring(&plates))?;
    joint.read(&plates, clicks)
}

/// Whether a hole or a notch interrupts the joint round an axis between `parts` (B46-8).
pub(super) fn interrupted(parts: [&Body; 2]) -> bool {
    read(parts, &[]).is_some_and(|read| read.broken)
}

/// The butt weld `s` as a weld of each seam clicked, where its clicks lie on more than one straight seam
/// between two parts, one of them round there (both long seams of two half shells): an edge along a seam or a
/// face in its gap names it, any other click goes with them all. `None` for every other weld, and for clicks
/// on one seam.
pub(super) fn each_seam(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<WeldSettings>> {
    if s.weld_type != "butt" || s.picks.get("area").is_some_and(|area| !area.is_empty()) {
        return None;
    }
    let mut groove = picked(s, "groove", parts).ok()?;
    let clicked = groove.len();
    let round = |p: &Picked| two_largest(parts[p.part].1).into_iter().any(|f| is_cylinder(parts[p.part].1, f));
    if clicked < 2 || !groove.iter().any(round) {
        return None;
    }
    // (one part clicked, at both its seams: the other is the one across the gap)
    if let Some((part, index)) = plate_across(&groove, parts) {
        groove.push(Picked { part, index, at: None, edge: false });
    }
    let [a, b] = named(&[&groove])[..] else { return None };
    let joints = seams(&[a, b].map(|i| Plate::of(parts[i].1)));
    let names = |p: &Picked| {
        joints.iter().position(|joint| {
            let wall = &joint.walls[usize::from(p.part == b)];
            if p.edge { wall.edges.contains(&p.index) } else { wall.faces.contains(&p.index) }
        })
    };
    let at: Vec<Option<usize>> = groove.iter().take(clicked).map(names).collect();
    let mut found: Vec<usize> = Vec::new();
    for &seam in at.iter().flatten() {
        if !found.contains(&seam) {
            found.push(seam);
        }
    }
    if found.len() < 2 {
        return None;
    }
    let alone = |seam: usize| {
        let mut one = s.clone();
        let mut own = at.iter().map(|of| of.is_none_or(|of| of == seam));
        if let Some(picks) = one.picks.get_mut("groove") {
            // (`picked` passes over the fixed points)
            picks.retain(|p| p.point.is_some() || own.next().unwrap_or(true));
        }
        one
    };
    Some(found.into_iter().map(alone).collect())
}

/// The welds `seams` ([`each_seam`]) as one, each built whole: From/To and lengths are cut along all of them
/// at once ([`lengths`]), their numbers running on. One that does not build is told, beside the others.
pub(super) fn laid(seams: &[WeldSettings], parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Result<BuiltWeld> {
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let (mut length, mut refused) = (0.0, Vec::new());
    for one in seams {
        let got = match build_any(&lengths::whole_of(one), parts, task, curved) {
            Ok((got, _)) => got,
            Err(why) => {
                refused.push(why);
                continue;
            }
        };
        built.bodies.extend(got.bodies);
        for notice in got.notices {
            match notice {
                WeldNotice::PathLength { length: own } => length += own,
                notice if !built.notices.contains(&notice) => built.notices.push(notice),
                _ => {}
            }
        }
    }
    if built.bodies.is_empty()
        && let Some(why) = refused.first()
    {
        return Err(why.clone());
    }
    built.notices.extend(refused.iter().map(|why| WeldNotice::Curved(format!("a joint picked is not welded: {}", in_plain_words(why)))));
    if length > 0.0 {
        built.notices.push(WeldNotice::PathLength { length });
    }
    Ok(built)
}

/// The edge the bead of `s`, a weld of one seam ([`each_seam`]), runs along: its part, and that part's edge
/// between the groove and the side welded from.
pub(super) fn toe(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(usize, usize)> {
    let mut groove = picked(s, "groove", parts).ok()?;
    if let Some((part, index)) = plate_across(&groove, parts) {
        groove.push(Picked { part, index, at: None, edge: false });
    }
    let [a, b] = named(&[&groove])[..] else { return None };
    let read = read([parts[a].1, parts[b].1], &clicks(&groove, [a, b]))?;
    let (outer, faces) = read.sides[0][usize::from(s.side == "other" && !s.both_sides)].as_ref()?;
    let between = |fs: &[u32]| fs.contains(&(*outer as u32)) && fs.iter().any(|&f| faces.contains(&(f as usize)));
    Some((a, parts[a].1.edge_faces_and_points().iter().position(|(fs, _)| between(fs))?))
}

fn is_cylinder(body: &Body, face: usize) -> bool {
    matches!(face_surface(body, face), Some(FaceSurface::Cylinder { .. }))
}

fn arr(v: Vec3) -> P3 {
    [v.x, v.y, v.z]
}

/// How the joint runs: straight along a direction, or round an axis.
#[derive(Clone, Copy)]
enum Run {
    Straight(P3),
    Round { origin: P3, axis: P3 },
}

impl Run {
    /// How far apart two edges along the joint stand, `p` a point of the one and `q` of the other.
    fn apart(self, p: P3, q: P3) -> f64 {
        match self {
            Self::Straight(way) => {
                let v = vsub(q, p);
                let off = vsub(v, vscale(way, dot(v, way)));
                dot(off, off).sqrt()
            }
            Self::Round { origin, axis } => {
                let radius = |p: P3| {
                    let out = from_axis(origin, axis, p);
                    dot(out, out).sqrt()
                };
                let (along, out) = (dot(vsub(q, p), axis), radius(q) - radius(p));
                (along * along + out * out).sqrt()
            }
        }
    }

    /// The way out of the parts at `p`: `up`, or away from the axis.
    fn out(self, p: P3, up: P3) -> Option<P3> {
        match self {
            Self::Straight(_) => Some(up),
            Self::Round { origin, axis } => vunit(from_axis(origin, axis, p)),
        }
    }
}

/// A part's wall at the joint, from one of its sides to the other.
#[derive(Clone)]
struct Wall {
    sides: [usize; 2],
    /// The faces between them, in order.
    faces: Vec<usize>,
    /// The edges along the joint, from the one on the first side to the one on the other: one more than faces.
    edges: Vec<usize>,
}

impl Wall {
    fn turned(&self) -> Self {
        let mut wall = self.clone();
        wall.sides.reverse();
        wall.faces.reverse();
        wall.edges.reverse();
        wall
    }

    /// The edge on its first side.
    fn toe(&self) -> usize {
        self.edges.first().copied().unwrap_or_default()
    }
}

/// A part with its edges read, and its sides: its two largest faces and what runs on from them smoothly.
struct Plate<'a> {
    body: &'a Body,
    edges: Vec<(Vec<u32>, Vec<Vec3>)>,
    sides: Vec<usize>,
}

impl<'a> Plate<'a> {
    fn of(body: &'a Body) -> Self {
        let mut sides = two_largest(body);
        let on = solidcraft_kernel::tangent_face_chain_of_faces(body, &sides, solidcraft_geom::TANGENT_CHAIN).unwrap_or_default();
        for f in on {
            if !sides.contains(&f) {
                sides.push(f);
            }
        }
        Self { body, edges: body.edge_faces_and_points(), sides }
    }

    fn faces_of(&self, edge: usize) -> &[u32] {
        self.edges.get(edge).map_or(&[][..], |(fs, _)| fs.as_slice())
    }

    /// The edges of `face`.
    fn round(&self, face: usize) -> impl Iterator<Item = usize> + '_ {
        self.edges.iter().enumerate().filter(move |(_, (fs, _))| fs.contains(&(face as u32))).map(|(e, _)| e)
    }

    /// The face across `edge` from `face`; `None` for a seam of one face.
    fn across(&self, edge: usize, face: usize) -> Option<usize> {
        self.faces_of(edge).iter().map(|&f| f as usize).find(|&f| f != face)
    }

    fn middle(&self, edge: usize) -> Option<P3> {
        edge_middle(self.body, edge).ok().flatten().map(arr)
    }

    /// The normal of `face` at the middle of its `edge`.
    fn normal(&self, face: usize, edge: usize) -> Option<P3> {
        self.body.face_normal_at(face, self.middle(edge)?.into()).ok().flatten().map(arr)
    }

    /// The direction of a straight edge.
    fn line(&self, edge: usize) -> Option<P3> {
        let (_, points) = self.edges.get(edge)?;
        let p = arr(*points.first()?);
        let way = vunit(vsub(arr(*points.last()?), p))?;
        let straight = points.iter().all(|&v| {
            let w = vsub(arr(v), p);
            let off = vsub(w, vscale(way, dot(w, way)));
            dot(off, off) < 1e-10
        });
        straight.then_some(way)
    }

    /// Whether `edge` runs along the joint.
    fn runs(&self, edge: usize, run: Run) -> bool {
        match run {
            Run::Straight(way) => self.line(edge).is_some_and(|u| dot(u, way).abs() > PARALLEL),
            Run::Round { origin, axis } => edge_circle(self.body, edge).is_some_and(|c| {
                let off = from_axis(origin, axis, arr(c.center));
                dot(arr(c.axis.vec()), axis).abs() > PARALLEL && dot(off, off).sqrt() < TOUCH
            }),
        }
    }

    /// The wall from `side` over its edge `toe` to the part's other side. `None` where the part runs on
    /// smoothly there, or no other side follows (a solid bar).
    fn wall(&self, side: usize, toe: usize, run: Run) -> Option<Wall> {
        let up = self.normal(side, toe)?;
        // how a face looks at one of its edges, against the first side there
        let looks = |face: usize, edge: usize| Some(dot(self.normal(face, edge)?, run.out(self.middle(edge)?, up)?));
        let lead = looks(side, toe)?;
        let (mut face, mut edge) = (self.across(toe, side)?, toe);
        if looks(face, toe)? * lead > SMOOTH_JOIN {
            return None;
        }
        let mut wall = Wall { sides: [side; 2], faces: Vec::new(), edges: vec![toe] };
        while !wall.faces.contains(&face) {
            wall.faces.push(face);
            // the one edge along the joint across the face (a rim may be split: its arcs stand at one place)
            let at = self.middle(edge)?;
            let along = self.round(face).filter(|&e| self.runs(e, run)).filter_map(|e| Some((e, self.middle(e)?)));
            let mut on = along.filter(|&(_, p)| run.apart(at, p) > TOUCH);
            let (next, p) = on.next()?;
            if on.any(|(_, q)| run.apart(p, q) > TOUCH) {
                return None;
            }
            wall.edges.push(next);
            (face, edge) = (self.across(next, face)?, next);
            if looks(face, next)? * lead < -FACING {
                wall.sides[1] = face;
                return Some(wall);
            }
        }
        None
    }

    /// Its walls along the joints `run` gives for an edge of a side.
    fn walls(&self, run: impl Fn(usize) -> Option<Run>) -> Vec<Wall> {
        let mut walls: Vec<Wall> = Vec::new();
        for &side in &self.sides {
            for e in self.round(side) {
                // (each is met from both its sides)
                if walls.iter().any(|w| w.edges.contains(&e)) {
                    continue;
                }
                walls.extend(run(e).filter(|&run| self.runs(e, run)).and_then(|run| self.wall(side, e, run)));
            }
        }
        walls
    }

    /// Where the edge ends `edge` reach along `way`.
    fn reach(&self, edge: usize, way: P3) -> [f64; 2] {
        let ends = self.edges.get(edge).into_iter().flat_map(|(_, ps)| [ps.first(), ps.last()]).flatten();
        ends.map(|&p| dot(arr(p), way)).fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], t| [lo.min(t), hi.max(t)])
    }

    /// How wide the end of a tube is open at the rim that `toe` is an arc of, and whether that rim is one
    /// closed edge.
    fn opening(&self, toe: usize, run: Run) -> Option<(f64, bool)> {
        let at = self.middle(toe)?;
        let arcs = (0..self.edges.len()).filter(|&e| self.runs(e, run) && self.middle(e).is_some_and(|p| run.apart(at, p) < TOUCH));
        let circles: Vec<_> = arcs.filter_map(|e| edge_circle(self.body, e)).collect();
        let turn: f64 = circles.iter().map(|c| c.angle).sum();
        let whole = |angle: f64| angle > std::f64::consts::TAU - 1e-9;
        Some(((std::f64::consts::TAU - turn) * circles.first()?.radius, matches!(&circles[..], [c] if whole(c.angle))))
    }

    /// Whether the first side of `wall` runs all the way round elsewhere: what opens its rim is a hole or a
    /// notch there, not the slit of a rolled tube, nor is the part a piece of a shell.
    /// shortcut: told by a whole rim at the part's other end; upgrade for a branch whose far end is a saddle.
    fn round_beyond(&self, wall: &Wall, run: Run) -> bool {
        let arc = |e: usize| Some((self.middle(e)?, edge_circle(self.body, e)?.angle));
        let arcs: Vec<(P3, f64)> = self.round(wall.sides[0]).filter(|&e| self.runs(e, run)).filter_map(arc).collect();
        let turn = |at: P3| arcs.iter().filter(|(p, _)| run.apart(at, *p) < TOUCH).map(|(_, angle)| angle).sum::<f64>();
        arcs.iter().any(|&(at, _)| turn(at) > std::f64::consts::TAU - 1e-9)
    }
}

/// Two walls that face each other, turned alike.
struct Joint {
    run: Run,
    walls: [Wall; 2],
    /// Where each wall's edges stand across the joint, each part's own way towards the other one.
    corners: [Vec<P2>; 2],
    /// The first sides' normals at their toes.
    ups: [P3; 2],
    /// Whether a hole or a notch interrupts it.
    broken: bool,
}

/// `walls` as a joint, from the points `place` puts their edges at: the least distance between them, and the
/// joint. `None` where they lie side by side or one over the other, no butt joint.
fn facing(run: Run, walls: [Wall; 2], corners: [Vec<P2>; 2], ups: [P3; 2]) -> Option<(f64, Joint)> {
    let nose = |c: &[P2]| c.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
    let span = |c: &[P2]| c.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| [lo.min(p[1]), hi.max(p[1])]);
    let [a, b] = &corners;
    let ([la, ha], [lb, hb]) = (span(a), span(b));
    if nose(a) + nose(b) > TOUCH || ha.min(hb) - la.max(lb) <= TOUCH {
        return None;
    }
    let far = |p: &P2, q: &P2| ((p[0] + q[0]) * (p[0] + q[0]) + (p[1] - q[1]) * (p[1] - q[1])).sqrt();
    let gap = a.iter().flat_map(|p| b.iter().map(move |q| far(p, q))).fold(f64::INFINITY, f64::min);
    (gap <= GROOVE_REACH).then_some((gap, Joint { run, walls, corners, ups, broken: false }))
}

/// The straight seams between two parts, one of them round there.
fn seams(plates: &[Plate<'_>; 2]) -> Vec<Joint> {
    let [first, second] = plates.each_ref().map(|p| p.walls(|e| p.line(e).map(Run::Straight)));
    let nearest = |a: &Wall| second.iter().filter_map(|b| along(plates, a, b)).min_by(|x, y| x.0.total_cmp(&y.0));
    first.iter().filter_map(nearest).map(|(_, joint)| joint).collect()
}

/// The one of [`seams`] nearest the clicks; of two as near the upper.
fn seam(plates: &[Plate<'_>; 2], clicks: &[Click]) -> Option<Joint> {
    let mut best: Option<([f64; 2], Joint)> = None;
    for joint in seams(plates) {
        let off = |c: &Click| {
            let (Some(plate), Some(wall)) = (plates.get(c.part), joint.walls.get(c.part)) else { return 0.0 };
            wall.edges.iter().filter_map(|&e| plate.middle(e)).map(|p| joint.run.apart(c.at, p)).fold(f64::INFINITY, f64::min)
        };
        let away: f64 = clicks.iter().map(off).sum();
        let height = plates[0].middle(joint.walls[0].toe())?[2];
        if best.as_ref().is_none_or(|([least, high], _)| away < least - TOUCH || (away < least + TOUCH && height > high + TOUCH)) {
            best = Some(([away, height], joint));
        }
    }
    best.map(|(_, joint)| joint)
}

/// The walls `a` and `b` of the two parts as a straight joint, with the gap between them.
fn along(plates: &[Plate<'_>; 2], a: &Wall, b: &Wall) -> Option<(f64, Joint)> {
    let [pa, pb] = plates;
    let round = |p: &Plate<'_>, w: &Wall| w.sides.iter().any(|&f| is_cylinder(p.body, f));
    let way = pa.line(a.toe())?;
    if !(round(pa, a) || round(pb, b)) || dot(way, pb.line(b.toe())?).abs() < PARALLEL {
        return None;
    }
    let ([a0, a1], [b0, b1]) = (pa.reach(a.toe(), way), pb.reach(b.toe(), way));
    if a1.min(b1) - a0.max(b0) <= TOUCH {
        return None;
    }
    let ua = pa.normal(a.sides[0], a.toe())?;
    // (within 45°, as the groove builder takes a butt joint's sides: past it they make a corner)
    let turned = [b.clone(), b.turned()].into_iter().find_map(|w| {
        let n = pb.normal(w.sides[0], w.toe())?;
        (dot(ua, n) > std::f64::consts::FRAC_1_SQRT_2).then_some((w, n))
    });
    let (b, ub) = turned?;
    let up = vunit(vadd(ua, ub))?;
    let x = vunit(cross(way, up))?;
    let into = |p: &Plate<'_>, w: &Wall| p.body.edge_inward(w.toe(), w.sides[0]).ok().map(|v| dot(x, v));
    let on = if into(pa, a)? > 0.0 { -1.0 } else { 1.0 };
    if into(pb, &b)? * on <= 0.0 {
        return None;
    }
    let o = pa.middle(a.toe())?;
    let place = |p: &Plate<'_>, w: &Wall, on: f64| -> Option<Vec<P2>> {
        w.edges.iter().map(|&e| p.middle(e).map(|m| vsub(m, o)).map(|v| [on * dot(v, x), dot(v, up)])).collect()
    };
    let corners = [place(pa, a, on)?, place(pb, &b, -on)?];
    facing(Run::Straight(way), [a.clone(), b], corners, [ua, ub])
}

/// The ring between two tubes end to end, one of them open at its long seam by no more than a weld bridges,
/// or closed there with its rim in pieces, or a rim interrupted by a hole or a notch. `None` for two whole ones.
fn ring(plates: &[Plate<'_>; 2]) -> Option<Joint> {
    let [pa, pb] = plates;
    let (origin, axis) = pa.sides.iter().find_map(|&f| match face_surface(pa.body, f) {
        Some(FaceSurface::Cylinder { origin, axis, .. }) => Some((arr(origin), arr(axis.vec()))),
        _ => None,
    })?;
    let run = Run::Round { origin, axis };
    // each wall from the outside in
    let walls = plates.each_ref().map(|p| -> Vec<Wall> {
        let outside = |w: &Wall| Some(dot(p.normal(w.sides[0], w.toe())?, run.out(p.middle(w.toe())?, axis)?) > 0.0);
        p.walls(|_| Some(run)).into_iter().filter_map(|w| outside(&w).map(|out| if out { w } else { w.turned() })).collect()
    });
    let mut best: Option<(f64, Joint)> = None;
    for a in &walls[0] {
        for b in &walls[1] {
            let into = |p: &Plate<'_>, w: &Wall| p.body.edge_inward(w.toe(), w.sides[0]).ok().map(|v| dot(v, axis));
            let on = if into(pa, a)? > 0.0 { -1.0 } else { 1.0 };
            if into(pb, b)? * on <= 0.0 {
                continue;
            }
            let place = |p: &Plate<'_>, w: &Wall, on: f64| -> Option<Vec<P2>> {
                let at = |m: P3| {
                    let out = from_axis(origin, axis, m);
                    [on * dot(vsub(m, origin), axis), dot(out, out).sqrt()]
                };
                w.edges.iter().map(|&e| p.middle(e).map(at)).collect()
            };
            let corners = [place(pa, a, on)?, place(pb, b, -on)?];
            let ups = [pa.normal(a.sides[0], a.toe())?, pb.normal(b.sides[0], b.toe())?];
            if let Some(found) = facing(run, [a.clone(), b.clone()], corners, ups)
                && best.as_ref().is_none_or(|(gap, _)| found.0 < *gap)
            {
                best = Some(found);
            }
        }
    }
    let (_, mut joint) = best?;
    let (mut whole, mut broken) = (true, false);
    for ((p, wall), corners) in plates.iter().zip(&joint.walls).zip(&joint.corners) {
        let (open, one) = p.opening(wall.toe(), run)?;
        let thick = corners.first()?[1] - corners.last()?[1];
        if open > butt_gap_past(thick) {
            if !p.round_beyond(wall, run) {
                return None;
            }
            broken = true;
        }
        whole &= one;
    }
    joint.broken = broken;
    (!whole).then_some(joint)
}

impl Joint {
    /// Part `k`'s faces by their place in its wall: before its root (they open to its first side), the root, and
    /// past it. A flat face square to its part that comes nearest the other one is all root, however the two
    /// parts' round sides lean apart.
    fn levels(&self, plate: &Plate<'_>, k: usize) -> [Vec<usize>; 3] {
        let (corners, faces) = (&self.corners[k], &self.walls[k].faces);
        let nose = corners.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
        let near = |i: usize| corners.get(i).is_some_and(|p| p[0] >= nose - ROOT);
        let square = |i: usize| {
            let (Some(p), Some(q), Some(&f)) = (corners.get(i), corners.get(i + 1), faces.get(i)) else { return false };
            let Some(n) = plate.body.face_plane_normal(f).ok().flatten() else { return false };
            let (across, up) = (q[0] - p[0], q[1] - p[1]);
            let lean = across.abs() / (across * across + up * up).sqrt();
            let own = matches!(self.run, Run::Straight(_)) && dot(n.value, self.ups[k]).abs() < SQUARE_FACE;
            (near(i) || near(i + 1)) && (lean < SQUARE_FACE || own)
        };
        let root = (0..corners.len()).filter(|&i| near(i) || square(i) || (i > 0 && square(i - 1)));
        let (from, to) = root.fold((usize::MAX, 0), |(lo, hi), i| (lo.min(i), hi.max(i)));
        let mut out: [Vec<usize>; 3] = Default::default();
        for i in 0..faces.len() {
            let level = if i < from {
                0
            } else if i >= to {
                2
            } else {
                1
            };
            out[level].push(i);
        }
        out
    }

    /// How high part `k`'s faces at the places `among` reach.
    fn height(&self, k: usize, among: &[usize]) -> f64 {
        let levels = among.iter().flat_map(|&i| [i, i + 1]).filter_map(|i| self.corners[k].get(i)).map(|p| p[1]);
        let (lo, hi) = levels.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), l| (lo.min(l), hi.max(l)));
        (hi - lo).max(0.0)
    }

    /// The side (0 or 1) the clicks lie on: a side or an edge of it, or a face that opens to it.
    fn asked(&self, plates: &[Plate<'_>; 2], levels: &[[Vec<usize>; 3]; 2], clicks: &[Click]) -> Option<usize> {
        clicks.iter().find_map(|c| {
            let (plate, wall, levels) = (plates.get(c.part)?, self.walls.get(c.part)?, levels.get(c.part)?);
            let on = |f: usize| if c.edge { plate.faces_of(c.index).contains(&(f as u32)) } else { f == c.index };
            let opens = |level: usize| levels[level].iter().filter_map(|&i| wall.faces.get(i)).any(|&f| on(f));
            (0..2).find(|&k| on(wall.sides[k])).or_else(|| (0..2).find(|&k| opens(2 * k)))
        })
    }

    /// The outside of the parts: the side whose round face looks away from its axis.
    fn outside(&self, plates: &[Plate<'_>; 2]) -> usize {
        let away = |p: &Plate<'_>, wall: &Wall, k: usize| {
            let edge = if k == 0 { wall.edges.first() } else { wall.edges.last() };
            let Some(FaceSurface::Cylinder { origin, axis, .. }) = face_surface(p.body, wall.sides[k]) else { return None };
            let &edge = edge?;
            Some(dot(p.normal(wall.sides[k], edge)?, from_axis(arr(origin), arr(axis.vec()), p.middle(edge)?)) > 0.0)
        };
        let side = |p: &Plate<'_>, wall: &Wall| (0..2).find_map(|k| away(p, wall, k).map(|out| if out { k } else { 1 - k }));
        plates.iter().zip(&self.walls).find_map(|(p, wall)| side(p, wall)).unwrap_or(0)
    }

    fn read(&self, plates: &[Plate<'_>; 2], clicks: &[Click]) -> Option<Read> {
        let levels = [self.levels(&plates[0], 0), self.levels(&plates[1], 1)];
        let opens = |k: usize, level: usize| !levels[k][level].is_empty();
        // how wide the groove is at each of its sides
        let [a, b] = &self.corners;
        let mouth = [-a.first()?[0] - b.first()?[0], -a.last()?[0] - b.last()?[0]];
        let cut = (0..2).any(|k| opens(k, 0) || opens(k, 2));
        let double = (0..2).any(|k| opens(k, 0) && opens(k, 2));
        let arrow = if cut && !double {
            usize::from(mouth[1] > mouth[0])
        } else {
            self.asked(plates, &levels, clicks).unwrap_or_else(|| self.outside(plates))
        };
        // the levels that open to the arrow side and to the other one
        let (open, far) = (2 * arrow, 2 - 2 * arrow);
        let faces = |k: usize, among: &[usize]| -> Vec<usize> { among.iter().filter_map(|&i| self.walls[k].faces.get(i)).copied().collect() };
        let mut sides = [0, 1].map(|k| {
            let root = &levels[k][1];
            let from_arrow: Vec<usize> = levels[k][open].iter().chain(root).copied().collect();
            let from_other = if opens(k, far) { &levels[k][far] } else { root };
            let side = |on: usize, among: &[usize]| (!among.is_empty()).then(|| (self.walls[k].sides[on], faces(k, among)));
            [side(arrow, &from_arrow), side(1 - arrow, from_other)]
        });
        // (one root much higher than the other's is not crossed at a slant from the back: `groove_sides`)
        let heights = [0, 1].map(|k| self.height(k, &levels[k][1]));
        if !opens(0, far) && !opens(1, far) && heights[0].max(heights[1]) > 1.5 * heights[0].min(heights[1]) + 0.1 {
            sides[0][1] = None;
            sides[1][1] = None;
        }
        let cuts = [0, 1].map(|k| {
            let bent = |f: usize| match self.run {
                Run::Straight(_) => plates[k].body.planar_face(f).is_none(),
                Run::Round { .. } => !matches!(
                    face_surface(plates[k].body, f),
                    Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. })
                ),
            };
            let curved = faces(k, &levels[k][0]).into_iter().chain(faces(k, &levels[k][2])).any(bent);
            let all: Vec<usize> = (0..self.walls[k].faces.len()).collect();
            let broad = (opens(k, 0) || opens(k, 2)) && heights[k] > self.height(k, &all) / 3.0;
            (opens(k, open), opens(k, far), curved, broad)
        });
        let nose = |c: &[P2]| c.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
        let open = nose(a) + nose(b) < -TOUCH;
        Some(Read { sides, cuts, straight: matches!(self.run, Run::Straight(_)), broken: self.broken, open })
    }
}
