//! A schematic helical hatch drawn on the triangles of round walls, as a cosmetic thread is
//! marked: which of many walls a cylinder lies on ([`WallIndex`]), the strokes one triangle of
//! a wall carries ([`HelixHatch`]), and the strokes of a whole body ([`hatch_mesh`]). The walls
//! themselves can be laid out along the hatch, for a picture that repeats with the strokes
//! ([`cover_mesh`]).

use std::collections::HashMap;

use cad_mesh::Mesh;

use crate::cylinder::{on_turn_about, quarter_radials, station};
use crate::det::DetMath;
use crate::vector::{add, cross, dot, length_squared, scaled, sub};

/// A round wall: a cylinder of `radius` about the unit `axis` through `point`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    /// A point on the axis.
    pub point: [f64; 3],
    /// The axis' unit direction.
    pub axis: [f64; 3],
    /// The distance of the wall from its axis.
    pub radius: f64,
}

/// Two axes this close to parallel (the cosine between them) are one direction.
const PARALLEL: f64 = 1.0 - 1e-6;
/// More than the sine of the angle [`PARALLEL`] allows, `sqrt(2e-6)`.
const TURN: f64 = 1.5e-3;
/// A direction no grid of walls is square to, so walls side by side have keys apart. It is a hair
/// shorter than a unit (0.9999), so keys are never farther apart than the points they are of.
const ACROSS: [f64; 3] = [0.537_6, 0.731_3, 0.419_5];

impl Wall {
    /// How far a cylinder's axis and radius may be from this wall's and still be it.
    fn tolerance(&self) -> f64 {
        (self.radius * 1e-6).max(1e-7)
    }

    /// Whether the cylinder `other` is this wall: about the same axis line, either way along it,
    /// with the same radius.
    #[must_use]
    pub fn is(&self, other: &Wall) -> bool {
        let off = sub(other.point, self.point);
        let across = sub(off, scaled(self.axis, dot(off, self.axis)));
        let tolerance = self.tolerance();
        dot(other.axis, self.axis).abs() > PARALLEL
            && length_squared(across) < tolerance * tolerance
            && (other.radius - self.radius).abs() < tolerance
    }

    /// Where the wall's axis line lies along [`ACROSS`]: its point nearest the origin, measured
    /// along that direction. It doesn't depend on which point of the line names it, or which way
    /// along it the axis points.
    fn key(&self) -> f64 {
        dot(
            sub(self.point, scaled(self.axis, dot(self.point, self.axis))),
            ACROSS,
        )
    }
}

/// Walls in the order of their keys, so the ones a cylinder lies on are found without trying
/// every wall: a plate's thousand holes are looked up among a few neighbours each.
#[derive(Clone, Debug, Default)]
pub struct WallIndex {
    /// Each wall with its key and its place in the list the index was made of, by key.
    keyed: Vec<(f64, usize, Wall)>,
    /// The largest of the walls' tolerances.
    tolerance: f64,
}

impl WallIndex {
    /// An index of `walls`, which it names by their places in that order.
    #[must_use]
    pub fn new(walls: impl IntoIterator<Item = Wall>) -> WallIndex {
        let mut keyed: Vec<_> = walls
            .into_iter()
            .enumerate()
            .map(|(i, w)| (w.key(), i, w))
            .collect();
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let tolerance = keyed
            .iter()
            .map(|(_, _, w)| w.tolerance())
            .fold(0.0, f64::max);
        WallIndex { keyed, tolerance }
    }

    /// The walls `cylinder` lies on ([`Wall::is`]), by their places in the list.
    ///
    /// Only walls with a key near the cylinder's are tried. With `P` and `Q` the projections
    /// square to the two axes, the keys differ by at most `|P a - Q b|` for the points `a` and
    /// `b`, which is `|Q (a - b) + (P - Q) a|`: under the tolerance, plus the sine of the angle
    /// between the axes times `|a|`. No wall that passes is left out.
    pub fn on<'a>(&'a self, cylinder: &'a Wall) -> impl Iterator<Item = usize> + 'a {
        let key = cylinder.key();
        let reach = self.tolerance + TURN * length_squared(cylinder.point).sqrt();
        let from = self.keyed.partition_point(|(k, ..)| *k < key - reach);
        self.keyed
            .iter()
            .skip(from)
            .take_while(move |(k, ..)| *k <= key + reach)
            .filter(move |(_, _, w)| w.is(cylinder))
            .map(|(_, i, _)| *i)
    }
}

/// The strokes of a helical hatch on one wall, taken a triangle at a time. A stroke rises
/// `turns` × `spacing` a turn: right-handed for a positive `turns`, left-handed for a negative
/// one, whichever way the axis points. With a whole number of `turns` there are as many strokes
/// side by side, `spacing` apart along the axis.
#[derive(Clone, Debug)]
pub struct HelixHatch {
    wall: Wall,
    /// Where round the wall angles are measured from, and a quarter turn on from it.
    radial: [f64; 3],
    tangent: [f64; 3],
    /// Whether the triangles to mark face the axis (a bore) or away from it (a shaft).
    inside: bool,
    /// The marked part, measured along the axis from the wall's point.
    start: f64,
    end: f64,
    spacing: f64,
    turns: f64,
    /// The strokes of the triangle drawn last, by band (rising) and place in the output: one that
    /// runs on straight into the next triangle is made longer, not drawn as two.
    last: Vec<(i64, usize)>,
    /// Those of the triangle before it, while one is drawn.
    before: Vec<(i64, usize)>,
    /// The last triangle's corners with their heights and angles: neighbours in a mesh share two
    /// corners, and the angle is most of a triangle's work.
    corners: [Corner; 3],
}

/// A corner, its height along the axis from the wall's point, and its angle round it.
type Corner = ([f64; 3], f64, f64);

/// A point of a marked wall and its phase on the hatch: a whole number on a stroke, rising by one
/// from each stroke to the next.
pub type Phased = ([f64; 3], f64);

/// The most strokes one hatch may have along its wall: more is no hatch but a mistake.
pub const MAX_BANDS: f64 = 65_536.0;

impl HelixHatch {
    /// `None` when a number is not finite, the marked part is empty, or `spacing` would give more
    /// than [`MAX_BANDS`] strokes along it.
    #[must_use]
    pub fn new(
        wall: Wall,
        inside: bool,
        [start, end]: [f64; 2],
        spacing: f64,
        turns: f64,
    ) -> Option<HelixHatch> {
        let [radial, tangent, ..] = quarter_radials(wall.axis, 1.0);
        let finite = wall
            .point
            .iter()
            .chain(&wall.axis)
            .chain(&radial)
            .chain([&wall.radius, &start, &end, &spacing, &turns])
            .all(|v| v.is_finite());
        (finite
            && end > start
            && spacing > 0.0
            && (end - start) / spacing + turns.abs() <= MAX_BANDS)
            .then_some(HelixHatch {
                wall,
                radial,
                tangent,
                inside,
                start,
                end,
                spacing,
                turns,
                last: Vec::new(),
                before: Vec::new(),
                corners: [([f64::NAN; 3], 0.0, 0.0); 3],
            })
    }

    /// Adds the strokes on `triangle` (counter-clockwise seen from outside the body) to `out`,
    /// which holds this hatch's earlier ones. A triangle facing the other way carries none.
    pub fn draw(&mut self, triangle: [[f64; 3]; 3], out: &mut Vec<[[f64; 3]; 2]>) {
        std::mem::swap(&mut self.last, &mut self.before);
        self.last.clear();
        let [a, b, c] = triangle;
        if !self.faces(triangle) {
            return;
        }
        let Some(phases) = self.phases(triangle) else {
            return;
        };
        // A long face can reach far past the marked part. The corners' angles are within a whole
        // turn either way, so a stroke in the marked part has a phase within `turns` of it.
        let turns = self.turns.abs();
        let least = phases.into_iter().fold(f64::INFINITY, f64::min);
        let most = phases.into_iter().fold(f64::NEG_INFINITY, f64::max);
        let from = least.max(-turns).ceil();
        let to = most
            .min((self.end - self.start) / self.spacing + turns)
            .floor();
        let [pa, pb, pc] = phases;
        let near = self.wall.radius * 1e-7;
        let mut before = self.before.iter().peekable();
        for band in from as i64..=to as i64 {
            let level = band as f64;
            let mut ends = [(a, pa, b, pb), (b, pb, c, pc), (c, pc, a, pa)]
                .into_iter()
                .filter(|(_, p, _, q)| (*p <= level) != (*q <= level))
                .map(|(v, p, w, q)| add(v, scaled(sub(w, v), (level - p) / (q - p))));
            let (Some(p), Some(q)) = (ends.next(), ends.next()) else {
                continue;
            };
            let Some(stroke) = self.trimmed(p, q) else {
                continue;
            };
            while before.next_if(|(b, _)| *b < band).is_some() {}
            let joined = before
                .next_if(|(b, _)| *b == band)
                .map(|(_, at)| *at)
                .filter(|at| {
                    out.get_mut(*at)
                        .is_some_and(|earlier| lengthen(earlier, stroke, near))
                });
            let at = joined.unwrap_or_else(|| {
                out.push(stroke);
                out.len() - 1
            });
            self.last.push((band, at));
        }
    }

    /// Whether `triangle` faces the way the marked wall does: to the axis in a bore, away from it
    /// on a shaft.
    fn faces(&self, [a, b, c]: [[f64; 3]; 3]) -> bool {
        let centre = sub(scaled(add(add(a, b), c), 1.0 / 3.0), self.wall.point);
        let radial = sub(centre, scaled(self.wall.axis, dot(centre, self.wall.axis)));
        (dot(cross(sub(b, a), sub(c, a)), radial) < 0.0) == self.inside
    }

    /// Adds the part of `triangle` between the ends of the marked part to `out`, as triangles whose
    /// corners say their phase. Phases are less a whole number a triangle, so they stay small. A
    /// triangle facing the other way adds none.
    pub fn cover(&mut self, triangle: [[f64; 3]; 3], out: &mut Vec<[Phased; 3]>) {
        if !self.faces(triangle) {
            return;
        }
        let Some(phases) = self.phases(triangle) else {
            return;
        };
        let least = phases.into_iter().fold(f64::INFINITY, f64::min).floor();
        let [a, b, c] = triangle;
        let [pa, pb, pc] = phases.map(|p| p - least);
        let height = |p: [f64; 3]| station(p, self.wall.point, self.wall.axis);
        let above = kept(&[(a, pa), (b, pb), (c, pc)], |p| height(p) - self.start);
        let within = kept(&above, |p| self.end - height(p));
        if let [first, rest @ ..] = within.as_slice() {
            out.extend(rest.windows(2).filter_map(|w| match w {
                [p, q] => Some([*first, *p, *q]),
                _ => None,
            }));
        }
    }

    /// Where a triangle's corners lie on the hatch: the height along the axis past the start in
    /// units of `spacing`, less `turns` times the part of a turn round the axis. The points where
    /// this is one whole number make one stroke. The angles are taken on the turn about the first
    /// corner's, so a triangle across the seam at the half turn keeps its phases together, and
    /// with a whole number of `turns` a stroke goes on across the seam. `None` when a corner is
    /// on the axis or a number is not finite.
    fn phases(&mut self, triangle: [[f64; 3]; 3]) -> Option<[f64; 3]> {
        let [a, b, c] = triangle;
        let corners = [self.corner(a)?, self.corner(b)?, self.corner(c)?];
        self.corners = corners;
        let near = corners[0].2;
        let phases = corners.map(|(_, h, angle)| {
            let turn = on_turn_about(angle, near) / std::f64::consts::TAU;
            (h - self.start) / self.spacing - self.turns * turn
        });
        phases.iter().all(|p| p.is_finite()).then_some(phases)
    }

    fn corner(&self, p: [f64; 3]) -> Option<Corner> {
        if let Some(known) = self.corners.iter().find(|(q, ..)| *q == p) {
            return Some(*known);
        }
        let v = sub(p, self.wall.point);
        let h = dot(v, self.wall.axis);
        let off = sub(v, scaled(self.wall.axis, h));
        // On the axis (or not a number): no angle.
        let across = length_squared(off);
        (across > 0.0 && across.is_finite()).then(|| {
            let angle = dot(off, self.tangent).det_atan2(dot(off, self.radial));
            (p, h, angle)
        })
    }

    /// The part of the stroke from `p` to `q` between the ends of the marked part.
    fn trimmed(&self, p: [f64; 3], q: [f64; 3]) -> Option<[[f64; 3]; 2]> {
        let h = station(p, self.wall.point, self.wall.axis);
        let rise = dot(sub(q, p), self.wall.axis);
        if rise.abs() < 1e-12 {
            return (h >= self.start && h <= self.end).then_some([p, q]);
        }
        let (s, t) = ((self.start - h) / rise, (self.end - h) / rise);
        let (from, to) = (s.min(t).max(0.0), s.max(t).min(1.0));
        let at = |k: f64| add(p, scaled(sub(q, p), k));
        (to > from).then(|| [at(from), at(to)])
    }
}

/// The part of a convex polygon where `inside` is not negative, for an `inside` linear in the point.
fn kept(polygon: &[Phased], inside: impl Fn([f64; 3]) -> f64) -> Vec<Phased> {
    let mut out = Vec::with_capacity(polygon.len() + 1);
    for (i, (p, s)) in polygon.iter().enumerate() {
        let Some((q, t)) = polygon.get((i + 1) % polygon.len()) else {
            continue;
        };
        let (from, to) = (inside(*p), inside(*q));
        if from >= 0.0 {
            out.push((*p, *s));
        }
        if (from < 0.0) != (to < 0.0) {
            let k = from / (from - to);
            out.push((add(*p, scaled(sub(*q, *p), k)), s + (t - s) * k));
        }
    }
    out
}

/// Makes `earlier` run on over `next` when they meet end to end in one straight line, as the
/// strokes on the two triangles of a flat facet do (within the distance `near`). Whether it did.
fn lengthen(earlier: &mut [[f64; 3]; 2], next: [[f64; 3]; 2], near: f64) -> bool {
    let close = |a: [f64; 3], b: [f64; 3]| length_squared(sub(a, b)) < near * near;
    let ([a, b], [c, d]) = (*earlier, next);
    let (from, joint, to) = if close(b, c) {
        (a, b, d)
    } else if close(b, d) {
        (a, b, c)
    } else if close(a, c) {
        (b, a, d)
    } else if close(a, d) {
        (b, a, c)
    } else {
        return false;
    };
    let (whole, part) = (sub(to, from), sub(joint, from));
    let long = length_squared(whole);
    // The joint lies on the line between the outer ends, and between them.
    let straight = length_squared(cross(whole, part)) <= near * near * long
        && (0.0..=long).contains(&dot(whole, part));
    if straight {
        *earlier = [from, to];
    }
    straight
}

/// The strokes of `hatches` on the triangles of `mesh`, at most `most` of them, in one pass:
/// each triangle is given only to the hatches whose wall its face lies on. `cylinder` says which
/// cylinder a face of the mesh lies on, and is asked once a face. Each stroke comes with the place
/// of its hatch in `hatches`.
#[must_use]
pub fn hatch_mesh(
    mesh: &Mesh,
    hatches: &mut [HelixHatch],
    cylinder: impl FnMut(u32) -> Option<Wall>,
    most: usize,
) -> Vec<(usize, [[f64; 3]; 2])> {
    let mut out = Vec::new();
    let mut of = Vec::new();
    each_on_a_wall(mesh, hatches, cylinder, |i, hatch, triangle| {
        hatch.draw(triangle, &mut out);
        of.resize(out.len(), i);
        out.len() < most
    });
    out.truncate(most);
    of.into_iter().zip(out).collect()
}

/// The marked walls of `mesh` as triangles that say their corners' phases ([`HelixHatch::cover`]),
/// at most `most` of them, each with the place of its hatch in `hatches`. `cylinder` as for
/// [`hatch_mesh`].
#[must_use]
pub fn cover_mesh(
    mesh: &Mesh,
    hatches: &mut [HelixHatch],
    cylinder: impl FnMut(u32) -> Option<Wall>,
    most: usize,
) -> Vec<(usize, [Phased; 3])> {
    let mut out = Vec::new();
    let mut of = Vec::new();
    each_on_a_wall(mesh, hatches, cylinder, |i, hatch, triangle| {
        hatch.cover(triangle, &mut out);
        of.resize(out.len(), i);
        out.len() < most
    });
    out.truncate(most);
    of.into_iter().zip(out).collect()
}

/// Gives each triangle of `mesh` to the hatches whose wall its face lies on, with their places in
/// `hatches`, until `visit` says to stop.
fn each_on_a_wall(
    mesh: &Mesh,
    hatches: &mut [HelixHatch],
    mut cylinder: impl FnMut(u32) -> Option<Wall>,
    mut visit: impl FnMut(usize, &mut HelixHatch, [[f64; 3]; 3]) -> bool,
) {
    let walls = WallIndex::new(hatches.iter().map(|h| h.wall));
    let mut on_face: HashMap<u32, Vec<usize>> = HashMap::new();
    for (tri, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let on = on_face.entry(*face).or_insert_with(|| {
            cylinder(*face)
                .map(|w| walls.on(&w).collect())
                .unwrap_or_default()
        });
        if on.is_empty() {
            continue;
        }
        let Some(corners) = mesh.tri(tri) else {
            continue;
        };
        for i in on.iter() {
            if let Some(hatch) = hatches.get_mut(*i)
                && !visit(*i, hatch, corners.map(Into::into))
            {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    fn wall(x: f64, y: f64, radius: f64) -> Wall {
        Wall {
            point: [x, y, 0.0],
            axis: Z,
            radius,
        }
    }

    /// The wall round z of radius 2 between the heights 0 and `h`, in `facets` flat facets of two
    /// triangles each, facing out or in.
    fn facets(facets: u32, h: f64, inside: bool) -> Vec<[[f64; 3]; 3]> {
        let at = |k: u32, z: f64| {
            let a = std::f64::consts::TAU * f64::from(k % facets) / f64::from(facets);
            [2.0 * a.det_cos(), 2.0 * a.det_sin(), z]
        };
        (0..facets)
            .flat_map(|k| {
                let (a, b, c, d) = (at(k, 0.0), at(k + 1, 0.0), at(k + 1, h), at(k, h));
                [[a, b, c], [a, c, d]]
            })
            .map(|[a, b, c]| if inside { [a, c, b] } else { [a, b, c] })
            .collect()
    }

    fn length(strokes: &[[[f64; 3]; 2]]) -> f64 {
        strokes
            .iter()
            .map(|[a, b]| length_squared(sub(*a, *b)).sqrt())
            .sum()
    }

    #[test]
    fn a_cylinder_is_found_on_its_own_walls_only() {
        // a plate of 40 x 40 holes; one more wall about the first hole's axis with another radius,
        // and the first hole's own wall again (two threads on one wall)
        let mut walls: Vec<Wall> = (0..1600)
            .map(|i| wall(f64::from(i % 40) * 10.0, f64::from(i / 40) * 10.0, 2.5))
            .collect();
        walls.push(wall(0.0, 0.0, 4.0));
        walls.push(wall(0.0, 0.0, 2.5));
        let index = WallIndex::new(walls.clone());
        // the face names its axis by another point and the other way along
        for (i, w) in walls.iter().enumerate() {
            let face = Wall {
                point: [w.point[0], w.point[1], -7.5],
                axis: [0.0, 0.0, -1.0],
                radius: w.radius,
            };
            let mut found: Vec<usize> = index.on(&face).collect();
            found.sort_unstable();
            let want = if [0, 1601].contains(&i) {
                vec![0, 1601]
            } else {
                vec![i]
            };
            assert_eq!(found, want);
        }
        // off by more than the tolerance (2.5e-6), in place or in radius: none
        assert_eq!(index.on(&wall(1e-5, 0.0, 2.5)).count(), 0);
        assert_eq!(index.on(&wall(0.0, 0.0, 2.50001)).count(), 0);
        assert_eq!(index.on(&wall(f64::NAN, 0.0, 2.5)).count(), 0);
        assert_eq!(WallIndex::default().on(&wall(0.0, 0.0, 1.0)).count(), 0);
    }

    /// The index finds exactly what trying every wall finds, for walls every way round and faces
    /// whose axes are off by as much as [`Wall::is`] allows.
    /// A cylinder a hair under the tolerance away, square to its axis and along the direction the
    /// keys are measured in: the farthest apart two keys of one wall can be.
    #[test]
    fn the_index_finds_a_wall_at_the_edge_of_the_tolerance() {
        let length = length_squared(ACROSS).sqrt();
        let across = scaled(ACROSS, 1.0 / length);
        let axis = cross(across, Z);
        let axis = scaled(axis, 1.0 / length_squared(axis).sqrt());
        let at = |point: [f64; 3]| Wall {
            point,
            axis,
            radius: 1.0,
        };
        let (here, there) = (at([0.0; 3]), at(scaled(across, 9.9999e-7)));
        assert!(here.is(&there) && there.is(&here));
        assert_eq!(WallIndex::new([there]).on(&here).count(), 1);
        assert_eq!(WallIndex::new([here]).on(&there).count(), 1);
    }

    #[test]
    fn the_index_finds_what_trying_every_wall_finds() {
        let mut found = 0;
        let walls: Vec<Wall> = (0..300u32)
            .map(|i| {
                let t = f64::from(i);
                let v = [
                    (t * 1.7).det_sin(),
                    (t * 2.3).det_cos(),
                    (t * 0.9).det_sin(),
                ];
                Wall {
                    point: [t % 17.0 * 9.0, t % 11.0 * 13.0, t % 5.0 * 21.0],
                    axis: scaled(v, 1.0 / length_squared(v).sqrt()),
                    radius: 1.0 + t % 3.0,
                }
            })
            .collect();
        let index = WallIndex::new(walls.iter().copied());
        for w in &walls {
            for lean in [0.0, 1.0e-3, 1.4e-3, 2.0e-3] {
                let side = quarter_radials(w.axis, 1.0)[1];
                let v = add(w.axis, scaled(side, lean));
                let face = Wall {
                    point: add(w.point, scaled(w.axis, 40.0)),
                    axis: scaled(v, 1.0 / length_squared(v).sqrt()),
                    radius: w.radius,
                };
                let mut got: Vec<usize> = index.on(&face).collect();
                got.sort_unstable();
                let every: Vec<usize> = (0..walls.len()).filter(|i| walls[*i].is(&face)).collect();
                assert_eq!(got, every, "{w:?} leaning {lean}");
                found += got.len();
            }
        }
        assert!(found >= 900, "{found}");
    }

    #[test]
    fn phases_rise_with_the_turn_for_a_right_hand_and_stay_together_across_the_seam() {
        let hatch = |axis: [f64; 3], start: f64, turns: f64| {
            let w = Wall {
                axis,
                ..wall(0.0, 0.0, 2.0)
            };
            let mut hatch = HelixHatch::new(w, false, [start, start + 9.0], 0.5, turns).unwrap();
            // measured from x
            (hatch.radial, hatch.tangent) = ([1.0, 0.0, 0.0], cross(axis, [1.0, 0.0, 0.0]));
            hatch
        };
        let at = |turn: f64, h: f64| {
            let a = std::f64::consts::TAU * turn;
            [2.0 * a.det_cos(), 2.0 * a.det_sin(), h]
        };
        // from height 1 in steps of 0.5: a quarter turn anticlockwise seen from +z takes a quarter
        // of `turns` off the phase, so the stroke through a point rises there for a right hand (3)
        // and falls for a left hand (-3); a step up adds 2
        for turns in [3.0, -3.0] {
            let corners = [at(0.0, 1.0), at(0.25, 1.0), at(0.0, 2.0)];
            let got = hatch(Z, 1.0, turns).phases(corners).unwrap();
            let want = [0.0, -turns / 4.0, 2.0];
            assert!(
                got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12),
                "{turns}: {got:?}"
            );
        }
        // the hand does not depend on which way the axis points: about -z, heights measured down
        // from -1, every phase is the negative of the one about +z, so the strokes (whole
        // numbers) are the same helices
        let corners = [at(0.1, 1.3), at(0.35, 1.1), at(-0.2, 2.4)];
        let up = hatch(Z, 1.0, 3.0).phases(corners).unwrap();
        let down = hatch([0.0, 0.0, -1.0], -1.0, 3.0).phases(corners).unwrap();
        assert!(
            up.iter().zip(down).all(|(u, d)| (u + d).abs() < 1e-12),
            "{up:?} {down:?}"
        );
        // a triangle across the half turn: the corners keep together, not a whole turn apart
        let seam = [at(0.49, 1.0), at(0.51, 1.0), at(0.5, 1.5)];
        let seam = hatch(Z, 1.0, 1.0).phases(seam).unwrap();
        assert!(
            (seam[1] - seam[0] + 0.02).abs() < 1e-9 && (seam[2] - seam[0] - 0.99).abs() < 1e-9,
            "{seam:?}"
        );
        // corners remembered from the last triangle give the phases of ones worked out
        let mut kept = hatch(Z, 1.0, 1.0);
        for [a, b, c] in facets(7, 3.0, false) {
            let fresh = hatch(Z, 1.0, 1.0).phases([a, b, c]);
            assert_eq!(kept.phases([a, b, c]), fresh);
        }
        // a corner on the axis or a number not finite: none
        assert!(
            kept.phases([[0.0; 3], at(0.0, 1.0), at(0.1, 1.0)])
                .is_none()
        );
        assert!(
            kept.phases([at(0.0, f64::NAN), at(0.0, 1.0), at(0.1, 1.0)])
                .is_none()
        );
    }

    /// One stroke a facet and turn, not one a triangle, and their length is the helix's: on `n`
    /// flat facets of a wall of radius 2, a turn is `2 n · 2 sin(π/n)` round and the lead up.
    #[test]
    fn strokes_are_whole_across_a_flat_facet_and_as_long_as_the_helix() {
        for (inside, turns) in [(false, 1.0), (true, 1.0), (false, -1.0), (false, 3.0)] {
            let mut hatch =
                HelixHatch::new(wall(0.0, 0.0, 2.0), inside, [1.0, 9.0], 0.5, turns).unwrap();
            let mut out = Vec::new();
            for t in facets(32, 10.0, inside) {
                hatch.draw(t, &mut out);
            }
            // 8 mm of strokes half a millimetre apart: the pattern rises 0.5 · turns a turn, so
            // each of the |turns| strokes winds 16 / |turns| times: 16 turns in all, of 32 facets
            let round = 32.0 * 4.0 * (std::f64::consts::PI / 32.0).det_sin();
            let lead = 0.5 * turns;
            let want = 16.0 / turns.abs() * turns.abs() * (round * round + lead * lead).sqrt();
            assert!(
                (length(&out) - want).abs() < 1e-6 * want,
                "{} for {want}",
                length(&out)
            );
            // 16 turns of 32 facets, and at most one more part of a facet at each stroke's ends
            let most = 512 + 2 * turns.abs() as usize;
            assert!(
                (512..=most).contains(&out.len()),
                "{turns}: {} strokes",
                out.len()
            );
            for [a, b] in &out {
                assert!(a[2] >= 1.0 - 1e-9 && a[2] <= 9.0 + 1e-9);
                let turn = a[0] * b[1] - a[1] * b[0];
                assert_eq!(turn * (b[2] - a[2]) > 0.0, turns > 0.0);
            }
            // facing the other way: nothing
            let mut none = Vec::new();
            for t in facets(32, 10.0, !inside) {
                hatch.draw(t, &mut none);
            }
            assert!(none.is_empty());
        }
    }

    /// The marked part of a wall, and no more, is laid out along the hatch: on `n` flat facets of
    /// radius 2 it is `n · 4 sin(π/n)` round and as high as the marked part, and each corner's phase
    /// is its height in strokes less its part of a turn, but for a whole number.
    #[test]
    fn a_wall_is_covered_between_its_ends_and_says_its_phases() {
        for (inside, turns) in [(false, 1.0), (true, 1.0), (false, -1.0), (false, 3.0)] {
            let mut hatch =
                HelixHatch::new(wall(0.0, 0.0, 2.0), inside, [1.0, 9.0], 0.5, turns).unwrap();
            let [x, y, ..] = quarter_radials(Z, 1.0);
            let mut out = Vec::new();
            for t in facets(32, 10.0, inside) {
                hatch.cover(t, &mut out);
            }
            let area: f64 = out
                .iter()
                .map(|[(a, _), (b, _), (c, _)]| {
                    0.5 * length_squared(cross(sub(*b, *a), sub(*c, *a))).sqrt()
                })
                .sum();
            let want = 32.0 * 4.0 * (std::f64::consts::PI / 32.0).det_sin() * 8.0;
            assert!((area - want).abs() < 1e-9 * want, "{area} for {want}");
            for (p, phase) in out.iter().flatten() {
                assert!(p[2] >= 1.0 - 1e-9 && p[2] <= 9.0 + 1e-9);
                let turn = dot(*p, y).det_atan2(dot(*p, x)) / std::f64::consts::TAU;
                let off = phase - ((p[2] - 1.0) / 0.5 - turns * turn);
                // (between a facet's sides the angle isn't quite linear)
                assert!((off - off.round()).abs() < 1e-3, "{turns}: {off}");
            }
            let mut none = Vec::new();
            for t in facets(32, 10.0, !inside) {
                hatch.cover(t, &mut none);
            }
            hatch.cover([[f64::NAN, 0.0, 0.0]; 3], &mut none);
            assert!(none.is_empty());
        }
    }

    /// A wall in one facet row over a very long thread gets every stroke of it.
    #[test]
    fn a_long_wall_gets_every_stroke() {
        let mut hatch =
            HelixHatch::new(wall(0.0, 0.0, 2.0), false, [0.0, 1000.0], 0.5, 1.0).unwrap();
        let mut out = Vec::new();
        for t in facets(16, 1000.0, false) {
            hatch.draw(t, &mut out);
        }
        assert!(
            (2000 * 16..=2000 * 16 + 2).contains(&out.len()),
            "{}",
            out.len()
        );
    }

    #[test]
    fn numbers_that_make_no_hatch_are_refused() {
        let w = wall(0.0, 0.0, 2.0);
        let ok = |w: Wall, span: [f64; 2], spacing: f64, turns: f64| {
            HelixHatch::new(w, false, span, spacing, turns).is_some()
        };
        assert!(ok(w, [0.0, 1.0], 0.5, 1.0));
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!ok(wall(bad, 0.0, 2.0), [0.0, 1.0], 0.5, 1.0));
            assert!(!ok(
                Wall {
                    axis: [bad, 0.0, 0.0],
                    ..w
                },
                [0.0, 1.0],
                0.5,
                1.0
            ));
            assert!(!ok(w, [bad, 1.0], 0.5, 1.0) && !ok(w, [0.0, bad], 0.5, 1.0));
            assert!(!ok(w, [0.0, 1.0], bad, 1.0) && !ok(w, [0.0, 1.0], 0.5, bad));
        }
        assert!(!ok(w, [1.0, 1.0], 0.5, 1.0) && !ok(w, [0.0, 1.0], 0.0, 1.0));
        assert!(!ok(
            Wall {
                axis: [0.0; 3],
                ..w
            },
            [0.0, 1.0],
            0.5,
            1.0
        ));
        assert!(!ok(w, [0.0, 1.0], 1e-12, 1.0), "too many strokes");
        // corners on the axis or not finite: no strokes, no panic
        let mut hatch = HelixHatch::new(w, false, [0.0, 1.0], 0.5, 1.0).unwrap();
        let mut out = Vec::new();
        hatch.draw([[0.0; 3]; 3], &mut out);
        hatch.draw(
            [[f64::NAN, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 1.0]],
            &mut out,
        );
        hatch.draw(
            [[f64::INFINITY, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 1.0]],
            &mut out,
        );
        assert!(out.is_empty());
    }

    /// Two walls of one mesh and a face on no wall: each hatch draws on its own wall only, two on
    /// one wall both draw, each stroke names its hatch, each face is asked about once, and the
    /// limit holds.
    #[test]
    fn a_mesh_is_hatched_wall_by_wall() {
        let mut mesh = Mesh::default();
        for (face, x) in [(0, 0.0), (1, 10.0), (2, 20.0)] {
            for tri in facets(12, 3.0, false) {
                let first = u32::try_from(mesh.positions.len()).unwrap();
                mesh.positions
                    .extend(tri.map(|[px, y, z]| cad_values::Vec3::from([px + x, y, z])));
                mesh.push_triangle([first, first + 1, first + 2], face);
            }
        }
        let hatches = || {
            [(0.0, 1.0), (10.0, 1.0), (10.0, -1.0)].map(|(x, turns)| {
                HelixHatch::new(wall(x, 0.0, 2.0), false, [0.0, 3.0], 0.5, turns).unwrap()
            })
        };
        let mut asked = Vec::new();
        let mut draw = |most: usize| {
            let on = |face: u32| {
                asked.push(face);
                (face < 2).then(|| wall(f64::from(face) * 10.0, 0.0, 2.0))
            };
            hatch_mesh(&mesh, &mut hatches(), on, most)
        };
        let all = draw(usize::MAX);
        // (the last one may still miss its facet's second half)
        let some = draw(7);
        assert_eq!((some.len(), &some[..6]), (7, &all[..6]));
        assert!(draw(0).is_empty());
        assert_eq!(asked[..3], [0, 1, 2]);
        let near = |x: f64| {
            let own = all.iter().filter(|(_, [a, _])| (a[0] - x).abs() < 3.0);
            length(&own.map(|(_, stroke)| *stroke).collect::<Vec<_>>())
        };
        assert!(near(0.0) > 60.0, "{}", near(0.0));
        assert!((near(10.0) - 2.0 * near(0.0)).abs() < 1e-9);
        assert_eq!(near(20.0), 0.0);
        for (hatch, x) in [(0, 0.0), (1, 10.0), (2, 10.0)] {
            let own = all.iter().filter(|(i, _)| *i == hatch).map(|(_, s)| *s);
            let own: Vec<_> = own.collect();
            assert!((length(&own) - near(0.0)).abs() < 1e-9, "hatch {hatch}");
            assert!(own.iter().flatten().all(|p| (p[0] - x).abs() < 3.0));
        }
        let cover = |most: usize| {
            let on = |face: u32| (face < 2).then(|| wall(f64::from(face) * 10.0, 0.0, 2.0));
            cover_mesh(&mesh, &mut hatches(), on, most)
        };
        let all = cover(usize::MAX);
        assert!(all.len() > 7);
        assert_eq!(cover(7), all[..7]);
        assert!(cover(0).is_empty());
    }
}
