//! Arcs the file writes as their chords.
//!
//! Some exporters write the circle where a cylinder meets a plane across its axis as the straight
//! `LINE` between the edge's vertices (#14207: 254 edges of a file of ten parts, up to a whole
//! radius off their cylinders). The edge then lies farther off the cylinder than an edge's
//! tolerance may cover, so the cylinder's face was left out and the body came in open. The two
//! faces say what the edge is: a line across the axis lies on no cylinder, and the two surfaces
//! meet in one circle. Which of the circle's two arcs between the vertices it is follows from the
//! side of it the cylinder's face lies on ([`ways_round`]), so an arc past a half turn, or a half
//! turn itself, is no guess.
//!
//! An edge is read so only where its vertices lie far nearer the arc than the line lay to the
//! cylinder ([`Side::chord_slack`]), and only in an item with an edge past what a tolerance covers,
//! so a file whose chords are all covered (a curve drawn in short segments) reads as before. In such
//! an item every chord is read as its arc, the covered ones too: the same exporter wrote them the
//! same way, and one kept as a line lies up to a third of a millimetre off its cylinder and takes the
//! sliver between the two off the flat face's area, or adds it. Pinned by
//! `a_short_chord_beside_a_long_one_is_its_arc_too`.
//!
//! An edge is one curve wherever it is used, so the arcs are settled once for the item, from the
//! faces of all its shells ([`Builder::item_chord_arcs`]), and a face read on its own has them too
//! ([`super::read_faces_with`]). Pinned by `shells_that_share_an_edge_read_it_as_one_arc` and
//! `a_face_read_alone_has_the_arcs_of_its_item`.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::TAU;

use solidcore::math::det;
use solidcore_ops::cancel::is_cancelled;
use solidcore_ops::pcurve::SURFACE_GAP_MARGIN;
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve as BCurve, Frame};

use super::{Builder, MAX_NESTING, Mapped, angle_of, face_edge_uses, face_loops, face_use_count, shell_faces, v3};
use crate::assembly::MAX_TOLERANCE;
use crate::geom::{Curve, P3, Placement, Surface};
use crate::p21::{Entity, Param};
use crate::vec::Vec3Geom as _;

/// The farthest (mm) an arc's vertices and plane may lie off it, whatever accuracy the file states:
/// #14207's states 8 mm, within which a vertex is on any of its circles.
const MOST_SLACK: f64 = 0.01;

/// How many times nearer the arc its vertices and plane must lie than the line lay to the cylinder.
const NEARER: f64 = 10.0;

/// The heights of a curve that may lie anywhere: one of a kind that is not looked at, or a line that
/// leans across the cylinder, which stands for a curve the file does not give.
const UNBOUNDED: [f64; 2] = [f64::NEG_INFINITY, f64::INFINITY];

/// The entities that an edge's curve may stand under, as [`Builder::edge_geometry`] reads it.
const EDGE_WRAPPERS: &[&str] = &["SURFACE_CURVE", "SEAM_CURVE", "INTERSECTION_CURVE", "BOUNDED_SURFACE_CURVE", "TRIMMED_CURVE"];

/// The arc an edge written as a chord is: from its frame's x axis through `angle` counterclockwise
/// about the cylinder's axis.
#[derive(Clone, Debug)]
pub(super) struct ChordArc {
    frame: Frame,
    radius: f64,
    angle: f64,
    /// It runs from the EDGE_CURVE's start to its end.
    with_step: bool,
}

impl ChordArc {
    pub(super) fn mapped(&self) -> Mapped {
        let curve = BCurve::Circle { frame: self.frame.clone(), radius: self.radius };
        Mapped { curve, interval: [0.0, self.angle], with_step: self.with_step, sense_mismatch: false }
    }

    /// Its middle: of two arcs between the same vertices, only the same one has it there.
    fn middle(&self) -> Vec3 {
        let half = 0.5 * self.angle;
        let across = v3(self.frame.x_axis) * det::cos(half) + v3(self.frame.y_axis) * det::sin(half);
        v3(self.frame.origin) + across * self.radius
    }
}

/// The circle a chord's arc lies on.
struct Circle {
    centre: Vec3,
    axis: Vec3,
    radius: f64,
    /// How far the arc's vertices and its plane may lie off it ([`Side::chord_slack`]).
    slack: f64,
    /// The chord lies farther off the cylinder than an edge's tolerance may cover.
    past: bool,
    /// How many uses by faces on cylinders say so of its edge.
    walls: usize,
}

impl Circle {
    /// Whether the plane through `origin` with unit normal `normal` holds it: every point of it
    /// within `slack`. The farthest is as far as the centre and, on top, the radius times the
    /// normal's part in the circle's plane. The `rounding` is more than that of the products, each
    /// a few units in the last place of its terms.
    fn lies_on(&self, origin: Vec3, normal: Vec3) -> bool {
        let d = self.centre - origin;
        let terms = (d.x * normal.x).abs() + (d.y * normal.y).abs() + (d.z * normal.z).abs();
        let rounding = 8.0 * f64::EPSILON * (terms + self.radius);
        d.dot(normal).abs() + self.radius * normal.cross(self.axis).len() + rounding <= self.slack
    }
}

/// One use of an edge by a loop of a cylinder's face.
struct Side {
    edge: u64,
    /// The loop runs from the EDGE_CURVE's start to its end.
    along: bool,
    geometry: Option<u64>,
    line: bool,
    /// Its vertices as the loop runs: their heights along the axis, and their places across it.
    heights: [f64; 2],
    across: [Vec3; 2],
}

impl Side {
    /// How far the middle of the line between its vertices lies inside a cylinder of `radius`.
    fn gap(&self, radius: f64) -> f64 {
        let [a, b] = self.across;
        radius - (a + b).len() * 0.5
    }

    /// Where it is a line across the axis between two points of a cylinder of `radius`: how far
    /// those, and a plane that holds the arc, may lie off the arc it stands for. That is `most`,
    /// or a [`NEARER`]th of its [`gap`](Side::gap) where that is less, so an edge read as an arc
    /// lies nearer both its faces than the line did, whatever the file calls accurate. The arc is at
    /// the height of its first vertex ([`Wall::circles`]), so the second lies off it both across the
    /// axis and along it.
    fn chord_slack(&self, radius: f64, most: f64) -> Option<f64> {
        let ([a, b], [start, end]) = (self.across, self.heights);
        let slack = most.min(self.gap(radius) / NEARER);
        let near = |across: f64, up: f64| across * across + up * up <= slack * slack;
        (self.line && slack > 0.0 && near(a.len() - radius, 0.0) && near(b.len() - radius, end - start)).then_some(slack)
    }
}

/// A face on a cylinder: its surface, and the uses its loops make of their edges.
struct Wall {
    origin: Vec3,
    axis: Vec3,
    /// Across the axis, where its angles start.
    x: Vec3,
    radius: f64,
    /// The face's normal points away from the axis.
    outward: bool,
    sides: Vec<Side>,
    /// The most any slack of it may be: what the file calls accurate, up to [`MOST_SLACK`].
    most: f64,
}

/// A chord of a cylinder's face, and whether its arc may run counterclockwise about the axis, and
/// clockwise, as its loop runs.
struct Chord<'s> {
    side: &'s Side,
    slack: f64,
    /// The angles of its vertices about the axis, as its loop runs.
    angles: [f64; 2],
    ccw: bool,
    cw: bool,
}

impl Wall {
    /// The circle of each of its chords' arcs, by the edge.
    fn circles(&self) -> impl Iterator<Item = (u64, Circle)> {
        self.sides.iter().filter_map(|side| {
            let slack = side.chord_slack(self.radius, self.most)?;
            let [h, _] = side.heights;
            let past = SURFACE_GAP_MARGIN * side.gap(self.radius) > MAX_TOLERANCE;
            Some((side.edge, Circle { centre: self.origin + self.axis * h, axis: self.axis, radius: self.radius, slack, past, walls: 1 }))
        })
    }
}

/// A straight edge along the axis, as a loop of a cylinder's face uses it.
struct Ruling {
    /// The bits of its angle about the axis (which is not negative, so they order as it does), and
    /// its edge.
    key: (u64, u64),
    low: f64,
    high: f64,
    /// How far apart its ends lie across the axis.
    slack: f64,
    /// The face lies counterclockwise of it.
    face_ccw: bool,
}

/// A [`Ruling`]'s edge where it crosses a height: whether the face lies counterclockwise of it,
/// and clockwise. A seam has it on both sides.
#[derive(Default)]
struct Crossing {
    ccw: bool,
    cw: bool,
    slack: f64,
}

/// Settles which way round each of `chords` runs, for a face with these `rulings` whose vertices
/// lie from `low` to `high` along the axis of its cylinder of `radius`. `stops` are the heights
/// where it has a vertex, or where an edge of another kind may run.
///
/// A loop has the face on its left, seen from the normal's side, so an arc that runs
/// counterclockwise has it just above and not below where the normal points `outward`, and an arc
/// that runs clockwise just below and not above. Between two stops only the rulings cross the
/// heights, and the way a loop runs along one says on which side of it the face is. So just above
/// a chord and just below it, the next ruling from each of its ends, either way round, says
/// whether the face is there, and an arc that would need it otherwise is not the edge's. With
/// no ruling at that height the face is there all the way round, or nowhere.
///
/// Neither the face's lowest and highest vertex nor the shorter arc would do: an outline has steps
/// and windows, and long arcs on either. Pinned by
/// `a_chord_is_the_arc_beside_the_face_on_any_outline`. The rulings are put in order and pass by
/// once, so the work grows as sorting them does.
fn ways_round(chords: &mut [Chord], rulings: &[Ruling], mut stops: Vec<[f64; 2]>, [low, high]: [f64; 2], radius: f64, outward: bool) {
    stops.sort_by(|[a, _], [b, _]| a.total_cmp(b));
    stops.dedup_by(|[start, end], [_, last]| {
        let joined = *start <= *last;
        if joined {
            *last = last.max(*end);
        }
        joined
    });
    let clear = |from: f64, to: f64| {
        let next = stops.partition_point(|&[_, end]| end <= from);
        stops.get(next).is_none_or(|&[start, _]| start >= to)
    };
    // The heights to look at, lowest first: two slacks off each chord, and none within one slack of
    // it or of them.
    let mut looks = Vec::new();
    for (i, chord) in chords.iter().enumerate() {
        let ([h, _], slack) = (chord.side.heights, chord.slack);
        if clear(h + slack, h + 3.0 * slack) {
            looks.push((h + 2.0 * slack, i, true));
        }
        if clear(h - 3.0 * slack, h - slack) {
            looks.push((h - 2.0 * slack, i, false));
        }
    }
    looks.sort_by(|(a, ..), (b, ..)| a.total_cmp(b));
    let (mut starts, mut ends): (Vec<_>, Vec<_>) = (rulings.iter().collect(), rulings.iter().collect());
    starts.sort_by(|a, b| a.low.total_cmp(&b.low));
    ends.sort_by(|a, b| a.high.total_cmp(&b.high));
    let (mut starts, mut ends) = (starts.into_iter().peekable(), ends.into_iter().peekable());
    let mut crossings: BTreeMap<(u64, u64), Crossing> = BTreeMap::new();
    for (h, i, above) in looks {
        while let Some(r) = starts.next_if(|r| r.low < h) {
            let c = crossings.entry(r.key).or_default();
            (c.ccw, c.cw, c.slack) = (c.ccw || r.face_ccw, c.cw || !r.face_ccw, r.slack);
        }
        while let Some(r) = ends.next_if(|r| r.high < h) {
            crossings.remove(&r.key);
        }
        let Some(chord) = chords.get_mut(i) else { continue };
        let ([start, end], slack) = (chord.angles, chord.slack);
        let fits = |ccw: bool| {
            let wanted = above == (ccw == outward);
            [(start, ccw), (end, !ccw)].into_iter().all(|(angle, way)| {
                let there = if crossings.is_empty() { Some(low < h && h < high) } else { face_beside(&crossings, angle, way, slack, radius) };
                there.is_none_or(|there| there == wanted)
            })
        };
        (chord.ccw, chord.cw) = (chord.ccw && fits(true), chord.cw && fits(false));
    }
}

/// Whether the face lies just counterclockwise of `angle` (`ccw`), or just clockwise of it, at the
/// height `crossings` cross: on the near side of the next of them that way round. `None` where that
/// one leans by more than `slack`, or where another stands beside it, so either could be first.
fn face_beside(crossings: &BTreeMap<(u64, u64), Crossing>, angle: f64, ccw: bool, slack: f64, radius: f64) -> Option<bool> {
    /// The first of `order`, where the one after it is farther than `beside` round.
    fn first<'c>(mut order: impl Iterator<Item = (&'c (u64, u64), &'c Crossing)>, beside: f64) -> Option<&'c Crossing> {
        let (&(angle, _), crossing) = order.next()?;
        let apart = |other: u64| (f64::from_bits(other) - f64::from_bits(angle)).abs();
        order.next().is_none_or(|(&(next, _), _)| apart(next).min(TAU - apart(next)) > beside).then_some(crossing)
    }
    // Rulings from the chord's own end lean by up to a slack: they are not the next.
    let beside = 2.0 * slack / radius;
    let from = angle + if ccw { beside } else { TAU - beside };
    let from = if from < TAU { from } else { from - TAU };
    let from = (from.to_bits(), 0);
    let next = if ccw {
        first(crossings.range(from..).chain(crossings.range(..from)), beside)
    } else {
        first(crossings.range(..from).rev().chain(crossings.range(from..).rev()), beside)
    }?;
    (next.slack <= slack).then_some(if ccw { next.cw } else { next.ccw })
}

impl Builder<'_, '_> {
    /// The arcs of an item's edges that are written as their chords ([`Builder::chord_arcs`]), from
    /// the faces of all of its `shells`. A list that names more faces than the file has entities
    /// names some again and again: it gets none.
    pub(super) fn item_chord_arcs(&mut self, shells: &[u64]) -> HashMap<u64, ChordArc> {
        let mut faces = Vec::new();
        for &shell in shells {
            let Ok((listed, _)) = shell_faces(self.ex, shell) else { continue };
            if faces.len() + listed.len() > self.ex.entities.len() {
                return HashMap::new();
            }
            faces.extend(listed);
        }
        self.chord_arcs(&faces)
    }

    /// The arcs of the edges of `faces` (an item's) that are written as their chords; empty where
    /// a tolerance covers every chord. Every use of such an edge is by a face on a cylinder or by
    /// that of a plane across its axis, with one of each at least: two faces in most parts, more
    /// where two cells share it. An edge whose arc the faces do not settle, or settle differently,
    /// is left as written. Pinned by `an_edge_of_many_faces_is_its_arc_where_they_all_say_so`.
    ///
    /// Only the cylinders' faces are looked through, once, unless one has such an edge; and no
    /// face twice for being named twice, which a shell is refused for only when its faces are
    /// read. A cancelled read gets none.
    ///
    /// Nor do faces whose loops use more edges in all than two for each entity of the file. A
    /// loop writes an ORIENTED_EDGE for each of its uses, and a face takes a few bytes to name
    /// a loop of any length again, so only faces that share loops come to that, and the work grows
    /// no faster than the file. Pinned by
    /// `faces_that_share_a_long_loop_are_not_all_looked_through_for_chords`.
    ///
    /// The splines beside the chords have at most four control points gone through for each entity
    /// ([`Builder::span`]): an edge takes a few bytes to name a long spline again too. And of the
    /// other faces only a plane's surface is read, once for the face ([`Builder::face_plane`]).
    pub(super) fn chord_arcs(&mut self, faces: &[u64]) -> HashMap<u64, ChordArc> {
        let mut seen = HashSet::new();
        let faces: Vec<u64> = faces.iter().filter_map(|&f| super::face_entity(self.ex, f, 0).ok()).filter(|f| seen.insert(*f)).collect();
        let mut circles: HashMap<u64, Circle> = HashMap::new();
        let mut left = Some(2 * self.ex.entities.len());
        for &face in &faces {
            if is_cancelled() {
                return HashMap::new();
            }
            left = left.and_then(|left| left.checked_sub(self.ex.get(face).map_or(0, |e| face_use_count(self.ex, e))));
            if left.is_none() {
                return HashMap::new();
            }
            for (edge, circle) in self.wall(face).iter().flat_map(Wall::circles) {
                match circles.entry(edge) {
                    Entry::Occupied(mut first) => {
                        let first = first.get_mut();
                        (first.walls, first.past) = (first.walls + 1, first.past || circle.past);
                    }
                    Entry::Vacant(none) => {
                        none.insert(circle);
                    }
                }
            }
        }
        if !circles.values().any(|c| c.past) {
            return HashMap::new();
        }
        // How many uses each has, and how many of them are a plane's that holds its circle.
        let mut uses: HashMap<u64, [usize; 2]> = HashMap::new();
        for &face in &faces {
            if is_cancelled() {
                return HashMap::new();
            }
            let Some(e) = self.ex.get(face) else { continue };
            let plane = self.face_plane(e);
            for (edge, _) in face_edge_uses(self.ex, e).into_iter().flatten() {
                let Some(circle) = circles.get(&edge) else { continue };
                let flat = plane.is_some_and(|(origin, normal)| circle.lies_on(origin, normal));
                let [all, planes] = uses.entry(edge).or_default();
                (*all, *planes) = (*all + 1, *planes + usize::from(flat));
            }
        }
        circles.retain(|edge, c| uses.get(edge).is_some_and(|&[all, flat]| flat > 0 && flat + c.walls == all));
        let mut points = 4 * self.ex.entities.len();
        // The arc of each, and how many of its walls say that one.
        let mut arcs: HashMap<u64, (ChordArc, usize)> = HashMap::new();
        for &face in &faces {
            if is_cancelled() {
                return HashMap::new();
            }
            let Some(wall) = self.wall(face) else { continue };
            for (edge, arc) in self.wall_arcs(&wall, &circles, &mut points) {
                let Some(circle) = circles.get(&edge) else { continue };
                let middle = arc.middle();
                let (first, walls) = arcs.entry(edge).or_insert((arc, 0));
                *walls += usize::from(first.middle().dist(middle) <= circle.slack);
            }
        }
        arcs.retain(|edge, (_, walls)| circles.get(edge).is_some_and(|c| c.walls == *walls));
        if !arcs.keys().any(|edge| circles.get(edge).is_some_and(|c| c.past)) {
            return HashMap::new();
        }
        arcs.into_iter().map(|(edge, (arc, _))| (edge, arc)).collect()
    }

    fn face_surface(&mut self, face: &Entity) -> Option<std::sync::Arc<Surface>> {
        self.reader.surface(face.params().get(2)?.as_ref_id()?).ok()
    }

    /// The origin and the unit normal of the plane `face` lies on. A surface of another kind is told
    /// by its name and not read: a B-spline's has a net of control points to go through. Pinned by
    /// `a_faces_spline_surface_is_not_read_to_look_for_chords`.
    fn face_plane(&mut self, face: &Entity) -> Option<(Vec3, Vec3)> {
        if self.under(face.params().get(2), &["RECTANGULAR_TRIMMED_SURFACE", "SURFACE_REPLICA"]) != Some("PLANE") {
            return None;
        }
        let surface = self.face_surface(face)?;
        let (Surface::Plane { position }, _) = untrimmed(&surface)? else { return None };
        Some((v3(position.origin), v3(position.axis)))
    }

    /// ADVANCED_FACE or FACE_SURFACE `face`, where it lies on a cylinder and has a line across it:
    /// `None` for any other face, and for one whose loops do not all read or are too long to.
    fn wall(&mut self, face: u64) -> Option<Wall> {
        #[cfg(test)]
        {
            self.chord_faces += 1;
        }
        let e = self.ex.get(face)?;
        if self.under(e.params().get(2), &["RECTANGULAR_TRIMMED_SURFACE"]) != Some("CYLINDRICAL_SURFACE") {
            return None;
        }
        let surface = self.face_surface(e)?;
        let (Surface::Cylinder { position, radius }, turned) = untrimmed(&surface)? else { return None };
        let (origin, axis) = (v3(position.origin), v3(position.axis));
        // A bound of another kind would leave a part of the outline out.
        if face_loops(self.ex, e).count() != e.params().get(1)?.as_list()?.len() {
            return None;
        }
        let uses = face_edge_uses(self.ex, e)?;
        let sides: Option<Vec<Side>> = uses.into_iter().map(|(edge, along)| self.side(edge, along, origin, axis)).collect();
        let outward = e.params().get(3)?.as_bool()? != turned;
        let most = self.asm.stated.max(self.asm.tol).min(MOST_SLACK);
        let wall = Wall { origin, axis, x: v3(position.ref_direction), radius: *radius, outward, sides: sides?, most };
        let bounded = wall.circles().next().is_some();
        bounded.then_some(wall)
    }

    /// The arcs of `wall`'s chords whose `circles` a plane holds, where its outline settles them.
    /// `points` is how many control points of splines may still be gone through ([`Builder::span`]).
    fn wall_arcs(&mut self, wall: &Wall, circles: &HashMap<u64, Circle>, points: &mut usize) -> Vec<(u64, ChordArc)> {
        let Wall { origin, axis, radius, outward, .. } = *wall;
        let y = axis.cross(wall.x);
        let angle = |p: Vec3| angle_of(p.dot(wall.x), p.dot(y));
        let (mut chords, mut rulings, mut stops) = (Vec::new(), Vec::new(), Vec::new());
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        // The heights each curve lies between: edges may share one.
        let mut spans: HashMap<u64, [f64; 2]> = HashMap::new();
        for side in &wall.sides {
            let ([a, b], [start, end]) = (side.across, side.heights);
            (low, high) = (low.min(start).min(end), high.max(start).max(end));
            stops.extend([[start, start], [end, end]]);
            if let Some(circle) = circles.get(&side.edge) {
                chords.push(Chord { side, slack: circle.slack, angles: [angle(a), angle(b)], ccw: true, cw: true });
            } else if side.line && a.dist(b) <= wall.most {
                let up = start < end;
                let (foot, low, high) = if up { (a, start, end) } else { (b, end, start) };
                rulings.push(Ruling { key: (angle(foot).to_bits(), side.edge), low, high, slack: a.dist(b), face_ccw: up != outward });
            } else {
                let curve = side.geometry.filter(|_| !side.line).and_then(|id| self.bounded_curve(id));
                let span = curve.map(|(id, controls)| *spans.entry(id).or_insert_with(|| self.span(id, controls, origin, axis, points)));
                let [from, to] = span.unwrap_or(UNBOUNDED);
                stops.push([from.min(start).min(end), to.max(start).max(end)]);
            }
        }
        ways_round(&mut chords, &rulings, stops, [low, high], radius, outward);
        let settled = chords.into_iter().filter(|c| c.ccw != c.cw).map(|Chord { side, ccw, .. }| {
            // Counterclockwise from its frame's x axis, so from its end where it runs clockwise.
            let ([a, b], [h, _]) = (side.across, side.heights);
            let (from, to) = if ccw { (a, b) } else { (b, a) };
            let x = from * (1.0 / from.len());
            let (o, y) = (origin + axis * h, axis.cross(x));
            let frame = Frame { origin: [o.x, o.y, o.z], x_axis: [x.x, x.y, x.z], y_axis: [y.x, y.y, y.z] };
            let angle = angle_of(from.dot(to), from.cross(to).dot(axis));
            (side.edge, ChordArc { frame, radius, angle, with_step: ccw == side.along })
        });
        settled.collect()
    }

    /// Edge `edge` as a loop of a face on the cylinder about `axis` through `origin` uses it.
    fn side(&mut self, edge: u64, along: bool, origin: Vec3, axis: Vec3) -> Option<Side> {
        let p = self.ex.get(edge)?.params();
        let mut ends = [(0.0, Vec3::new(0.0, 0.0, 0.0)); 2];
        for (slot, i) in ends.iter_mut().zip([1, 2]) {
            let point = self.ex.get(p.get(i)?.as_ref_id()?)?.params().get(1)?.as_ref_id()?;
            let q = v3(self.reader.point(point).ok()?) - origin;
            let h = q.dot(axis);
            *slot = (h, q - axis * h);
        }
        let [(h0, a), (h1, b)] = ends;
        let (heights, across) = if along { ([h0, h1], [a, b]) } else { ([h1, h0], [b, a]) };
        Some(Side { edge, along, geometry: p.get(3).and_then(Param::as_ref_id), line: self.is_line(p.get(3)), heights, across })
    }

    /// The curve under an EDGE_CURVE's geometry `id` where [`Builder::span`] can bound it: a circle,
    /// an ellipse or a spline, or a replica of one. With it, how many control points reading it goes
    /// through, told without reading it: the length of its longest list, as a broken one may have
    /// more knots or weights than points.
    fn bounded_curve(&self, id: u64) -> Option<(u64, usize)> {
        let (id, _) = self.below(id, EDGE_WRAPPERS)?;
        let (_, shape) = self.below(id, &["CURVE_REPLICA"])?;
        let spline = ["B_SPLINE_CURVE_WITH_KNOTS", "BEZIER_CURVE", "UNIFORM_CURVE", "QUASI_UNIFORM_CURVE"];
        if shape.is_complex() || spline.contains(&shape.name()) {
            let lists = shape.records.iter().flat_map(|r| &r.params).filter_map(Param::as_list);
            return Some((id, lists.map(<[Param]>::len).max().unwrap_or(0)));
        }
        ["CIRCLE", "ELLIPSE"].contains(&shape.name()).then_some((id, 0))
    }

    /// Heights along `axis` from `origin` between which all of the curve `id` of
    /// [`Builder::bounded_curve`] lies: those of its whole circle or ellipse, or of its spline's
    /// control points. No bound for a curve that does not read, and none once the control points
    /// gone through come to `points`, so a chord beside the curve stays as written.
    ///
    /// Its `controls` are taken off `points` before it is read, so one that fails to read costs as
    /// much as another; it is not read again, and costs nothing more. Pinned by
    /// `splines_that_many_edges_share_are_not_gone_through_for_each` and
    /// `a_spline_that_does_not_read_is_gone_through_once_and_counted`.
    fn span(&mut self, id: u64, controls: usize, origin: Vec3, axis: Vec3, points: &mut usize) -> [f64; 2] {
        if *points == 0 || self.reader.curve_failed(id) {
            return UNBOUNDED;
        }
        *points = points.saturating_sub(controls);
        #[cfg(test)]
        {
            self.chord_points += controls;
        }
        self.edge_geometry(id, 0).map_or(UNBOUNDED, |curve| heights_of(&curve, origin, axis))
    }

    /// Whether an EDGE_CURVE's geometry is a LINE, written bare, as a surface curve's 3D curve or
    /// trimmed, as [`Builder::edge_geometry`] reads it.
    fn is_line(&self, geometry: Option<&Param>) -> bool {
        self.under(geometry, EDGE_WRAPPERS) == Some("LINE")
    }

    /// The name of the entity `reference` names, below `wrappers` that each name theirs first.
    fn under(&self, reference: Option<&Param>, wrappers: &[&str]) -> Option<&str> {
        Some(self.below(reference?.as_ref_id()?, wrappers)?.1.name())
    }

    /// The first entity from `id` down that is none of the `wrappers`, which each name theirs first.
    fn below(&self, mut id: u64, wrappers: &[&str]) -> Option<(u64, &Entity)> {
        for _ in 0..=MAX_NESTING {
            let e = self.ex.get(id)?;
            if e.is_complex() || !wrappers.contains(&e.name()) {
                return Some((id, e));
            }
            id = e.params().get(1)?.as_ref_id()?;
        }
        None
    }
}

/// The heights along the unit `axis` from `origin` between which `curve` lies, as [`Builder::span`]
/// says, with the rounding of working them out: each is moved outward by 8 units in the last place
/// of the terms it is summed from, more than the subtractions, products, sums and the root lose.
/// Pinned by `the_heights_of_a_curve_hold_their_own_rounding`.
fn heights_of(curve: &Curve, origin: Vec3, axis: Vec3) -> [f64; 2] {
    let terms = |v: Vec3| (v.x * axis.x).abs() + (v.y * axis.y).abs() + (v.z * axis.z).abs();
    // the height of a point, `half` of the curve to each side of it, and what is lost in both
    let about = |p: P3, half: f64, reach: f64| {
        let h = (v3(p) - origin).dot(axis);
        let out = half + 8.0 * f64::EPSILON * (terms(v3(p)) + terms(origin) + reach);
        [h - out, h + out]
    };
    let conic = |p: &Placement, [a, b]: [f64; 2]| {
        let (x, y) = (a * v3(p.ref_direction).dot(axis), b * v3(p.y()).dot(axis));
        about(p.origin, (x * x + y * y).sqrt(), a.abs() + b.abs())
    };
    match curve {
        Curve::Circle { position, radius } => conic(position, [*radius; 2]),
        Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => conic(position, [*semi_axis_1, *semi_axis_2]),
        Curve::BSpline(b) if b.weights.iter().flatten().all(|w| *w > 0.0) => {
            b.points.iter().map(|p| about(*p, 0.0, 0.0)).fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], [l, h]| [low.min(l), high.max(h)])
        }
        _ => UNBOUNDED,
    }
}

/// The surface under RECTANGULAR_TRIMMED_SURFACEs, and whether their senses turn its normal round:
/// each does where its two differ. `None` for one nested deeper than a reader goes.
fn untrimmed(surface: &Surface) -> Option<(&Surface, bool)> {
    let (mut surface, mut turned) = (surface, false);
    for _ in 0..=MAX_NESTING {
        let Surface::RectangularTrimmed { basis, u_sense, v_sense, .. } = surface else { return Some((surface, turned)) };
        surface = basis;
        turned ^= u_sense != v_sense;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heights hold the curve though each is worked out in rounded numbers. Along (0.6, 0.8, 0)
    /// the point (1, 1, 0) is at 1.4000000000000000222 in the numbers as stored, and the sum of its
    /// rounded products is 1.4 as stored, which lies below that; so also for a circle about it.
    #[test]
    fn the_heights_of_a_curve_hold_their_own_rounding() {
        let (origin, axis) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.6, 0.8, 0.0));
        let line = Curve::BSpline(Box::new(crate::geom::BSplineCurve {
            degree: 1,
            points: vec![[0.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            weights: None,
            knots: vec![0.0, 1.0],
            multiplicities: vec![2, 2],
            form: crate::geom::CurveForm::Unspecified,
            closed: crate::geom::Logical::False,
            self_intersect: crate::geom::Logical::False,
            knot_spec: crate::geom::KnotSpec::Unspecified,
        }));
        let position = Placement { origin: [1.0, 1.0, 0.0], axis: [0.0, 0.0, 1.0], ref_direction: [1.0, 0.0, 0.0] };
        for (curve, [low, high]) in [(line, [0.0, 1.4]), (Curve::Circle { position, radius: 1.0 }, [0.4, 2.4])] {
            let [from, to] = heights_of(&curve, origin, axis);
            assert!(from <= low && to > high, "{from:e} to {to:e} holds {low} to {high}");
            assert!(low - from < 1e-13 && to - high < 1e-13, "and no more than rounding: {from:e} to {to:e}");
        }
    }

    /// A line is an arc's chord where its ends lie ten times nearer the arc than its middle does, and
    /// no farther than the most it is given: over a quarter turn of radius 10 (2.93 mm off in the
    /// middle) that most, over 5 degrees (0.0095 mm off) a tenth of that. With an end farther off the
    /// cylinder, or along the axis, it is a line; so is one along the axis, and any other curve.
    #[test]
    fn a_chord_has_its_ends_ten_times_nearer_the_arc_than_its_middle() {
        let at = |t: f64, r: f64| Vec3::new(r * det::cos(t.to_radians()), r * det::sin(t.to_radians()), 0.0);
        let side = |turn: f64, off: f64, rise: f64| Side {
            edge: 1,
            along: true,
            geometry: None,
            line: true,
            heights: [3.0, 3.0 + rise],
            across: [at(0.0, 10.0), at(turn, 10.0 + off)],
        };
        let slack = |turn: f64, off: f64, rise: f64| side(turn, off, rise).chord_slack(10.0, MOST_SLACK);
        assert_eq!(slack(90.0, 0.0, 0.0), Some(MOST_SLACK));
        assert_eq!([slack(90.0, 0.009, 0.0), slack(90.0, 0.0, -0.009)], [Some(MOST_SLACK); 2]);
        assert_eq!([slack(90.0, 0.011, 0.0), slack(90.0, -0.011, 0.0), slack(90.0, 0.0, 0.011)], [None; 3]);
        let tenth = (1.0 - det::cos(2.5f64.to_radians())) * 10.0 / NEARER;
        assert!(slack(5.0, 0.0, 0.0).is_some_and(|s| (s - tenth).abs() < 1e-12), "{:?} vs {tenth}", slack(5.0, 0.0, 0.0));
        assert_eq!([slack(5.0, 0.002, 0.0), slack(5.0, 0.0, 0.002), slack(0.0, 0.0, 7.0)], [None; 3]);
        assert_eq!(Side { line: false, ..side(90.0, 0.0, 0.0) }.chord_slack(10.0, MOST_SLACK), None);
    }

    /// The end of a chord that is off its arc both across the axis and along it is as far off as
    /// both say together: 0.009 mm each way is 0.0127, past the 0.01 a chord's ends may be, though
    /// either alone is not; 0.007 each way is 0.0099.
    #[test]
    fn a_chords_end_is_as_far_off_its_arc_as_both_its_offsets_say() {
        let slack = |off: f64, rise: f64| {
            let across = [Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0 + off, 0.0)];
            Side { edge: 1, along: true, geometry: None, line: true, heights: [3.0, 3.0 + rise], across }.chord_slack(10.0, MOST_SLACK)
        };
        assert_eq!([slack(0.009, 0.0), slack(0.0, 0.009), slack(0.007, -0.007)], [Some(MOST_SLACK); 3]);
        assert_eq!([slack(0.009, 0.009), slack(0.009, -0.009), slack(-0.009, 0.009)], [None; 3]);
    }

    /// A plane holds an arc only when all of its circle lies within reach: a plane tilted between
    /// the frame's two axes is farther from the circle than along either axis (0.008 in each over
    /// a radius of 10 is 0.0800 along them and 0.1131 between them), and a tilt adds to the
    /// centre's own distance. The same circle within reach by both together is held.
    #[test]
    fn a_plane_holds_an_arc_only_with_its_whole_circle_in_reach() {
        let (centre, up) = (Vec3::new(3.0, -2.0, 7.0), Vec3::new(0.0, 0.0, 1.0));
        let within = |slack: f64| Circle { centre, axis: up, radius: 10.0, slack, past: true, walls: 1 };
        let between = Vec3::new(0.008, 0.008, (1.0f64 - 2.0 * 0.008 * 0.008).sqrt());
        let along = Vec3::new(0.006, 0.0, (1.0f64 - 0.006 * 0.006).sqrt());
        assert!(within(0.1).lies_on(centre, up));
        assert!(within(0.1132).lies_on(centre, between));
        assert!(!within(0.1).lies_on(centre, between), "0.1131 mm off between the axes");
        assert!(within(0.1).lies_on(centre - along * 0.03, along));
        assert!(!within(0.1).lies_on(centre - along * 0.06, along), "0.06 mm off at the centre and as much again at the rim");
    }
}
