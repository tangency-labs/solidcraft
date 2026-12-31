//! Whether a solid rebuilt from a triangle mesh still has that mesh's shape. Convert Mesh's Reconstruct fits
//! surfaces to a mesh and builds a solid on them; [`stray`] says where that solid and the mesh are farthest
//! apart, so a solid that left the shape is refused instead of handed over.
//!
//! Both surfaces are taken at the corners of their triangles, the middles of their sides and their own middles, each
//! measured to the nearest point of the other, so a hole filled, a boss lost and a face bulging or left out are all
//! found. These are samples and no proof: what differs only between them, by less than the triangles there bend, is
//! not seen. A round is the one
//! place the two differ by design: a mesh's facets are chords of it. How far they may stand off goes by the
//! bends between the facets ([`chords`]), so a surface that bulges past what the mesh says is not excused by itself.

use std::collections::HashMap;

use cad_mesh::Mesh;
use cad_values::Vec3;

use crate::simplify::{MeshDistance, closest_on_triangle};
use crate::vec_geom::Vec3Geom as _;

/// How fine the solid's own mesh is made for [`stray`], as a part of the tolerance. A chord mesh stands off its
/// surface by up to that much, so [`stray`] adds it to what it allows.
pub const CHORD: f64 = 0.25;

/// The sharpest bend between two facets still taken for one round's (degrees): the eight sides of the coarsest
/// round a mesh is likely to hold bend 45.
const SMOOTH_BEND: f64 = 50.0;
/// The sharpest bend between two facets on one curved face of the solid still taken for that round's (degrees). A kernel
/// may give a long narrow bore eight corners at its rims and only five in between, which bend by 72. It counts only
/// beside a gentler bend of the same face ([`Bends::coarse`]): the walls of a six-sided hole all bend by 60.
const COARSE_BEND: f64 = 80.0;
/// Facets that bend by this much at most, degrees, lie in one plane: a file rounds their corners.
const FLAT_BEND: f64 = 0.1;
/// The most facets at one corner that are compared with each other: more meet only at a cone's tip and in the middle of
/// a flat end, where comparing each with each would cost their number squared.
const MANY: usize = 64;
/// Two sides of a round's row whose directions differ by this much at most, degrees, are its two ends.
const ALONG: f64 = 10.0;
/// A facet that runs this many times as far as another it meets at a corner alone is of another part of the shape, a
/// wall beside a fillet's first row. Within one round a kernel's triangles are closer in size.
const UNEVEN: f64 = 1.5;

/// Corners closer than this part of the mesh's diagonal are one, as the fitter joins them: a file may write a
/// shared corner once for each facet, with the last digits rounded apart.
const JOIN: f64 = 1e-6;

/// How many triangles or corners one piece of the work takes, and how many steps a longer one takes between two asks
/// for the stop.
const PIECE: usize = 4096;

/// Where a solid and its mesh are farthest apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stray {
    /// How far the one is off the other there (mm).
    pub distance: f64,
    /// The point, on the one of the two that is off.
    pub at: Vec3,
}

/// The work was stopped before it had an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

/// The threads the caller gives the work, and its stop.
pub trait Pieces: Sync {
    /// `piece` for each index below `count`, in order; `None` once the work was stopped.
    fn map<R: Send>(&self, count: usize, piece: impl Fn(usize) -> R + Sync) -> Option<Vec<R>>;

    /// Whether the work is stopped; asked within a piece as well, on the thread that does it.
    fn stopped(&self) -> bool;
}

/// Asks for the stop once every [`PIECE`] steps of a piece of work that grows with the mesh.
struct Steps<'p, P> {
    pieces: &'p P,
    since: usize,
}

impl<'p, P: Pieces> Steps<'p, P> {
    fn of(pieces: &'p P) -> Self {
        Steps { pieces, since: 0 }
    }

    /// `steps` more; whether the work goes on.
    fn go_on(&mut self, steps: usize) -> bool {
        self.since = self.since.saturating_add(steps);
        if self.since < PIECE {
            return true;
        }
        self.since = 0;
        !self.pieces.stopped()
    }

    /// `steps` more.
    ///
    /// # Errors
    /// [`Stopped`]: the work was.
    fn take(&mut self, steps: usize) -> Result<(), Stopped> {
        if self.go_on(steps) {
            Ok(())
        } else {
            Err(Stopped)
        }
    }
}

/// Where the solid whose mesh is `made` (within [`CHORD`] of `tolerance`, with its normals and faces) is off the
/// mesh `source` it was fitted to, or the mesh off it, by more than `tolerance` and [`CHORD`] of it. `None`: at none
/// of the points taken, so the two are taken for one shape.
///
/// Between a round and the facets that stand for it, a point may be as far off as those facets are chords of it.
/// That holds for the points there alone, on either side: the middle of a facet, the round over it, and the strip a
/// flat end has between the round's rim and the polygon the mesh has for it. It holds across the facets, not past
/// where they end ([`Bends::hold`]): a round longer than its mesh is off, by as far as its rim is from the facets. A corner of `source` is on the
/// part itself, so none of it is allowed there.
///
/// A facet of uneven neighbours may bend little against each of them, so it is allowed as much as the others of its
/// round that are about as long ([`Bends::share`]): a mesh is made with one chord for a whole face.
///
/// # Errors
/// [`Stopped`]: `pieces` was.
pub fn stray(
    source: &Mesh,
    made: &Mesh,
    tolerance: f64,
    pieces: &impl Pieces,
) -> Result<Option<Stray>, Stopped> {
    let allowed = tolerance + CHORD * tolerance;
    let flat = flat_faces(made, pieces)?;
    let curved = |t: usize| {
        let face = made.tri_face.get(t).map(|&f| f as usize);
        face.and_then(|f| flat.get(f)) == Some(&false)
    };
    let trees = pieces
        .map(4, |i| match i {
            0 => tree(source, pieces, |_| true),
            1 => tree(made, pieces, |_| true),
            2 => tree(made, pieces, curved),
            _ => tree(made, pieces, |t| !curved(t)),
        })
        .ok_or(Stopped)?;
    let trees = trees.into_iter().collect::<Result<Vec<_>, _>>()?;
    let [on_source, on_made, on_round, on_even] = trees.as_slice() else {
        return Err(Stopped);
    };
    // The facets that stand for a round: bent against their neighbours, with a curved face of the solid within that
    // bend's reach; or with their corners on such a face, turned as it is there and not lying in a flat one, so that
    // the end of a cone is no part of its wall. The second kind have that face's number too.
    let mut bends = Bends::of(source, pieces)?;
    let [half_smooth, half_coarse] =
        [SMOOTH_BEND, COARSE_BEND].map(|b| crate::det::cos((b / 2.0).to_radians()));
    let flat_enough = crate::det::cos(FLAT_BEND.to_radians());
    let mut stands_for_a_round = each(source.triangles.len(), pieces, |t| {
        let coarse = bends.has_a_coarse_side(t as u32);
        let own = bends.chord.get(t).copied().filter(|&c| c > 0.0 || coarse)?;
        let at = middle(source, t)?;
        let (distance, on) = on_round.nearest(at)?;
        let along = |on: u32| {
            let normals = bends.facet(t as u32).zip(normal(made, on as usize));
            normals.map_or(0.0, |((_, own), its)| own.dot(its))
        };
        let on_it = || {
            let on_flat = |(d, f): (f64, u32)| d <= allowed && along(f) >= flat_enough;
            along(on) >= if coarse { half_coarse } else { half_smooth }
                && corners(source, t)
                    .is_some_and(|c| c.iter().all(|&c| on_round.measure(c) <= allowed))
                && !on_even.nearest(at).is_some_and(on_flat)
        };
        let own = if distance <= allowed + own { own } else { 0.0 };
        let face = on_it().then(|| made.tri_face.get(on as usize).copied());
        Some((own, face.flatten()))
    })?;
    bends.coarse(&mut stands_for_a_round, pieces)?;
    bends.share(source, &stands_for_a_round);
    let facets = tree(source, pieces, |t| {
        bends.chord.get(t).is_some_and(|&c| c > 0.0)
    })?;
    let between = |p: Vec3| {
        facets.nearest(p).is_some_and(|(to_facet, t)| {
            let reach = allowed + bends.chord.get(t as usize).copied().unwrap_or(0.0);
            to_facet <= reach
                && on_round.nearest(p).is_some_and(|(d, _)| d <= reach)
                && bends.hold(source, t, p, allowed)
        })
    };
    let off = |p: Vec3, other: &MeshDistance, round: bool| {
        let distance = other.measure(p);
        (distance > allowed && !(round && between(p))).then_some(Stray { distance, at: p })
    };
    let mut used = vec![false; source.positions.len()];
    let mut steps = Steps::of(pieces);
    for &v in source.triangles.iter().flatten() {
        steps.take(1)?;
        if let Some(u) = used.get_mut(v as usize) {
            *u = true;
        }
    }
    let within = |mesh: &Mesh, t: usize, other: &MeshDistance| {
        let points = within(mesh, t)?.into_iter().flatten();
        points.filter_map(|p| off(p, other, true)).reduce(farther)
    };
    let folds = Folds::of(&bends, pieces)?;
    let on_a_sheet = |t: usize, other: &MeshDistance| {
        let points = self::within(source, t)?.into_iter().flatten();
        let points = points.filter_map(|p| off(p, other, true));
        let points = points.filter(|s| !folds.cancel(&bends, t as u32, s.at));
        points.reduce(farther)
    };
    let found = [
        farthest(source.triangles.len(), pieces, |t| on_a_sheet(t, on_made))?,
        farthest(source.positions.len(), pieces, |v| {
            let at = source
                .positions
                .get(v)
                .filter(|_| used.get(v) == Some(&true));
            off(*at?, on_made, false)
        })?,
        farthest(made.positions.len(), pieces, |v| {
            off(*made.positions.get(v)?, on_source, true)
        })?,
        farthest(made.triangles.len(), pieces, |t| within(made, t, on_source))?,
    ];
    Ok(found.into_iter().flatten().reduce(farther))
}

/// The one farther off; the first of two as far, so the answer goes by the order of the points and not by the threads.
fn farther(a: Stray, b: Stray) -> Stray {
    if b.distance > a.distance { b } else { a }
}

/// The nearest points of `mesh`, of the triangles whose index `keep` accepts.
fn tree(
    mesh: &Mesh,
    pieces: &impl Pieces,
    keep: impl Fn(usize) -> bool,
) -> Result<MeshDistance, Stopped> {
    let mut steps = Steps::of(pieces);
    MeshDistance::of_while(mesh, keep, |n| steps.go_on(n)).ok_or(Stopped)
}

/// The farthest of what `of` finds for the indices below `count`.
fn farthest(
    count: usize,
    pieces: &impl Pieces,
    of: impl Fn(usize) -> Option<Stray> + Sync,
) -> Result<Option<Stray>, Stopped> {
    let parts = pieces.map(pieces_of(count), |i| {
        piece(i, count).filter_map(&of).reduce(farther)
    });
    Ok(parts.ok_or(Stopped)?.into_iter().flatten().reduce(farther))
}

/// `of` for each index below `count`, in order.
fn each<R: Send>(
    count: usize,
    pieces: &impl Pieces,
    of: impl Fn(usize) -> R + Sync,
) -> Result<Vec<R>, Stopped> {
    let parts = pieces.map(pieces_of(count), |i| {
        piece(i, count).map(&of).collect::<Vec<_>>()
    });
    Ok(parts.ok_or(Stopped)?.into_iter().flatten().collect())
}

/// How many pieces `count` triangles or corners make.
fn pieces_of(count: usize) -> usize {
    (0..count)
        .take_while(|&i| !piece(i, count).is_empty())
        .count()
}

/// The indices of piece `i` of `count`.
fn piece(i: usize, count: usize) -> std::ops::Range<usize> {
    let start = i.saturating_mul(PIECE);
    start..start.saturating_add(PIECE).min(count)
}

/// The corners of the mesh's triangle `t`.
fn corners(mesh: &Mesh, t: usize) -> Option<[Vec3; 3]> {
    let &[a, b, c] = mesh.triangles.get(t)?;
    let at = |i: u32| mesh.positions.get(i as usize).copied();
    Some([at(a)?, at(b)?, at(c)?])
}

/// The unit normal of the mesh's triangle `t`.
fn normal(mesh: &Mesh, t: usize) -> Option<Vec3> {
    let [a, b, c] = corners(mesh, t)?;
    let across = (b - a).cross(c - a);
    let area = across.len();
    (area > 0.0).then(|| across / area)
}

/// The middle of the mesh's triangle `t`.
fn middle(mesh: &Mesh, t: usize) -> Option<Vec3> {
    let [a, b, c] = corners(mesh, t)?;
    Some((a + b + c) / 3.0)
}

/// The points taken within the mesh's triangle `t`: its middle, and the middle of each side it runs up along x, y and
/// z in turn. The triangle on the other side runs down it, so a side is taken once. Two meshes that split the same four
/// corners along the other diagonal are farthest apart there: pinned by
/// `a_quad_split_the_other_way_is_measured_where_the_two_cross`.
fn within(mesh: &Mesh, t: usize) -> Option<[Option<Vec3>; 4]> {
    let [a, b, c] = corners(mesh, t)?;
    let side = |a: Vec3, b: Vec3| ([a.x, a.y, a.z] < [b.x, b.y, b.z]).then(|| (a + b) / 2.0);
    Some([Some((a + b + c) / 3.0), side(a, b), side(b, c), side(c, a)])
}

/// Whether each face of a solid's mesh is flat: one normal at every corner.
fn flat_faces(made: &Mesh, pieces: &impl Pieces) -> Result<Vec<bool>, Stopped> {
    let mut faces: Vec<(Option<Vec3>, bool)> = Vec::new();
    let mut steps = Steps::of(pieces);
    for (corners, &face) in made.triangles.iter().zip(&made.tri_face) {
        steps.take(1)?;
        let face = face as usize;
        if faces.len() <= face {
            faces.resize(face + 1, (None, true));
        }
        let Some((first, flat)) = faces.get_mut(face) else {
            continue;
        };
        for n in corners.iter().filter_map(|&i| made.normals.get(i as usize)) {
            *flat &= first.get_or_insert(*n).dot(*n) > 1.0 - 1e-12;
        }
    }
    Ok(faces.into_iter().map(|(_, flat)| flat).collect())
}

/// A facet's corners by place and its unit normal.
type Facet = ([u32; 3], Vec3);

/// The facets of a mesh, how they meet, and how far a round may stand off each.
struct Bends {
    /// None for a facet with no area.
    facets: Vec<Option<Facet>>,
    /// Every side as its other end and the facet it is of, under each of its two ends in turn.
    sides: Vec<(u32, u32)>,
    /// Where each place's `sides` end; they start where the last place's do.
    ends: Vec<usize>,
    /// How far a round may stand off each facet, by the mesh alone: 0 where the facet bends against no neighbour, or
    /// only by an edge of the part. Where two facets `h` wide bend by `b` along the side they share, the arc through them
    /// turns at most `2 b` in either, and stands at most `h / 2 * tan(b / 2)` off its middle; `h` is the narrower one's
    /// ([`Bends::wide`]), since a wide plane running into a fillet is no part of its arc. The wider one has what is left
    /// of the bend ([`Bends::left`]) where the narrower turns on past its other side. Bends across a facet's sides
    /// add up (a sphere's facet has three). It is no less than the bends at its corners say ([`Bends::at_corners`]),
    /// and the halves of one flat piece have the larger of theirs: pinned by
    /// `a_ball_with_a_short_last_row_is_the_shape_of_its_mesh`.
    chord: Vec<f64>,
    /// Points closer than this are one ([`JOIN`]).
    join: f64,
    /// Where the corners are, each place once.
    places: Vec<Vec3>,
}

impl Bends {
    /// Allows each facet what `rounds` says of it: its own chord and, where it lies on a face of the solid, the most any
    /// facet there is allowed that is at least about as long. A shorter one says nothing of it: the rows of a fillet are
    /// no sign that the shaft beside them is round along its length. Pinned by
    /// `the_facets_of_one_round_share_their_allowance` and `a_shaft_that_bulges_where_its_mesh_is_straight_is_found`.
    fn share(&mut self, mesh: &Mesh, rounds: &[Option<(f64, Option<u32>)>]) {
        let long = |t: usize| {
            corners(mesh, t).map_or(0.0, |[a, b, c]| a.dist(b).max(b.dist(c)).max(c.dist(a)))
        };
        let on_a_face = |(t, round): (usize, &Option<(f64, Option<u32>)>)| {
            round.and_then(|(_, face)| Some((face?, long(t), t)))
        };
        let mut own: Vec<_> = rounds.iter().enumerate().filter_map(on_a_face).collect();
        // the longest of each face first
        own.sort_unstable_by(|a, b| {
            let face = a.0.cmp(&b.0);
            face.then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2))
        });
        let chords = rounds.iter().map(|r| r.map_or(0.0, |(own, _)| own));
        let before = std::mem::replace(&mut self.chord, chords.collect());
        for face in own.chunk_by(|a, b| a.0 == b.0) {
            let mut longer = face.iter().peekable();
            let mut most: f64 = 0.0;
            for &(_, length, t) in face {
                while let Some(&(_, _, f)) = longer.next_if(|l| l.1 * UNEVEN >= length) {
                    most = most.max(before.get(f).copied().unwrap_or(0.0));
                }
                if let Some(chord) = self.chord.get_mut(t) {
                    *chord = chord.max(most);
                }
            }
        }
    }

    /// Facet `t` with those beside it in its plane.
    fn flat_piece(&self, t: u32) -> impl Iterator<Item = u32> + '_ {
        std::iter::once(t).chain(self.within_bend(t, FLAT_BEND))
    }

    /// Whether facet `t`, or one beside it in its plane, bends against another by more than [`SMOOTH_BEND`] and by
    /// [`COARSE_BEND`] at most.
    fn has_a_coarse_side(&self, t: u32) -> bool {
        let steep = |f: u32| {
            let mut beside = self.within_bend(f, COARSE_BEND);
            beside.any(|other| self.bend(f, other) > SMOOTH_BEND.to_radians())
        };
        self.flat_piece(t).any(steep)
    }

    /// Adds to the chord of each facet on a curved face of the solid what its bends past [`SMOOTH_BEND`] against others
    /// of that face say. They count only where a facet at one of its corners, on that face too, bends against it by
    /// less: a round's mesh is uneven, while every wall of a prism bends alike, and a prism is no round. Pinned by
    /// `a_long_bore_with_fewer_steps_between_its_rims_is_the_shape_of_its_mesh`.
    fn coarse(
        &mut self,
        rounds: &mut [Option<(f64, Option<u32>)>],
        pieces: &impl Pieces,
    ) -> Result<(), Stopped> {
        let face = |t: u32| {
            rounds
                .get(t as usize)
                .copied()
                .flatten()
                .and_then(|(_, f)| f)
        };
        let [flat, smooth, coarse] = [FLAT_BEND, SMOOTH_BEND, COARSE_BEND].map(f64::to_radians);
        let stands = |t: u32| {
            let own = face(t);
            let &([a, b, c], _) = self.facet(t).filter(|_| own.is_some())?;
            let around = [a, b, c].into_iter().map(|place| self.at(place));
            let around = around.filter(|sides| sides.len() <= 2 * MANY).flatten();
            let gentle = |&(_, f): &(u32, u32)| {
                let bend = self.bend(t, f);
                face(f) == own && bend > flat && bend <= smooth
            };
            let mut around = around;
            if !around.any(gentle) {
                return None;
            }
            let sides = [(a, b), (b, c), (c, a)]
                .into_iter()
                .filter_map(|(from, to)| {
                    let other = self.beside(t, from, to).filter(|&f| face(f) == own)?;
                    let bend = self.bend(t, other);
                    let wide = self.wide(t, from, to).min(self.wide(other, from, to));
                    (bend > smooth && bend <= coarse)
                        .then(|| 0.5 * wide * crate::det::tan(bend / 2.0))
                });
            Some(sides.sum::<f64>())
        };
        let more = each(rounds.len(), pieces, |t| {
            let (own, _) = rounds.get(t).copied().flatten()?;
            let beside = self
                .flat_piece(t as u32)
                .filter(|&f| face(f) == face(t as u32));
            let most = beside.filter_map(stands).fold(0.0, f64::max);
            (most > 0.0).then_some(own + most)
        })?;
        for ((more, round), chord) in more.into_iter().zip(rounds).zip(&mut self.chord) {
            if let (Some(more), Some((own, _))) = (more, round.as_mut()) {
                *own = more;
                *chord = chord.max(more);
            }
        }
        Ok(())
    }

    /// The sides at `place`.
    fn at(&self, place: u32) -> &[(u32, u32)] {
        let end = |i: usize| self.ends.get(i).copied();
        let start = (place as usize).checked_sub(1).map_or(Some(0), end);
        let own = start.zip(end(place as usize));
        own.and_then(|(from, to)| self.sides.get(from..to))
            .unwrap_or(&[])
    }

    fn facet(&self, t: u32) -> Option<&Facet> {
        self.facets.get(t as usize)?.as_ref()
    }

    /// The facet beside `t` over its side between the places `from` and `to`; the sides are sorted by now.
    fn beside(&self, t: u32, from: u32, to: u32) -> Option<u32> {
        let own = self.at(from);
        let first = own.partition_point(|&(end, _)| end < to);
        let mut both = own.iter().skip(first).take_while(|&&(end, _)| end == to);
        both.find(|&&(_, f)| f != t).map(|&(_, f)| f)
    }

    /// The facets beside `t` over its three sides that bend against it by `bend` degrees at most.
    fn within_bend(&self, t: u32, bend: f64) -> impl Iterator<Item = u32> + '_ {
        let least = crate::det::cos(bend.to_radians());
        let sides = self
            .facet(t)
            .map(|&([a, b, c], normal)| [(a, b, normal), (b, c, normal), (c, a, normal)]);
        let sides = sides.into_iter().flatten();
        sides.filter_map(move |(from, to, normal)| {
            let other = self.beside(t, from, to)?;
            (normal.dot(self.facet(other)?.1) >= least).then_some(other)
        })
    }

    /// The corners of facet `t` and of those that lie in its plane beside it: a round's mesh splits each flat piece of
    /// its wall into halves, and the round stands off both alike.
    fn piece(&self, t: u32) -> impl Iterator<Item = [u32; 3]> + '_ {
        let all = std::iter::once(t).chain(self.within_bend(t, FLAT_BEND));
        all.filter_map(|t| self.facet(t).map(|f| f.0))
    }

    /// How far facet `t` runs from its side between the places `from` and `to`, with what lies in its plane across its
    /// other two sides: a cone's wall is split into halves as wide as its two ends are, and the round stands off both by
    /// what it stands off the wide end. Pinned by `a_cone_of_few_sides_is_the_shape_of_its_round`.
    fn wide(&self, t: u32, from: u32, to: u32) -> f64 {
        let at = |i: u32| self.places.get(i as usize).copied();
        let (Some(start), Some(end), Some(&(own, _))) = (at(from), at(to), self.facet(t)) else {
            return 0.0;
        };
        let along = end - start;
        let off = |i: u32| at(i).map_or(0.0, |p| along.cross(p - start).len() / along.len());
        let over = self
            .piece(t)
            .filter(|f| *f == own || !(f.contains(&from) && f.contains(&to)));
        over.flatten().fold(0.0, |wide: f64, i| wide.max(off(i)))
    }

    /// The bend between two facets, in radians.
    fn bend(&self, s: u32, t: u32) -> f64 {
        let normals = self.facet(s).zip(self.facet(t));
        normals.map_or(0.0, |((_, one), (_, other))| {
            crate::det::atan2(one.cross(*other).len(), one.dot(*other))
        })
    }

    /// The part of the bend between facet `f` and a wider one, over the side from `from` to `to`, that the wider one
    /// turns by; none where `f` ends the round. An arc's facets turn as far as they are wide, and two of them bend by
    /// half of what both turn. So `f`'s bend against the next one, on its far side, says how far `f` turns by itself:
    /// where a shaft runs into a fillet in even rows, that is all of the bend, and the shaft is straight. Pinned by
    /// `a_shaft_that_bulges_where_its_mesh_is_straight_is_found`.
    fn left(&self, f: u32, from: u32, to: u32, wide: f64) -> Option<f64> {
        let at = |i: u32| self.places.get(i as usize).copied();
        let along = |x: u32, y: u32| Some(at(y)? - at(x)?);
        let over = along(from, to)?;
        let least = crate::det::cos(ALONG.to_radians());
        let own = std::iter::once(f).chain(self.within_bend(f, FLAT_BEND));
        let sides = own.filter_map(|t| self.facet(t).map(|&([a, b, c], _)| (t, [a, b, c])));
        let sides = sides.flat_map(|(t, [a, b, c])| [(t, a, b), (t, b, c), (t, c, a)]);
        let next = sides
            .filter(|&(_, x, y)| (x, y) != (from, to) && (x, y) != (to, from))
            .find_map(|(t, x, y)| {
                let side = along(x, y)?;
                let beside = side.dot(over).abs() >= least * side.len() * over.len();
                let next = beside.then(|| self.beside(t, x, y)).flatten()?;
                let bend = self.bend(f, next);
                let round = bend > FLAT_BEND.to_radians() && bend <= SMOOTH_BEND.to_radians();
                round.then(|| (bend, self.wide(next, x, y)))
            });
        let (bend, next) = next?;
        let turns = bend * wide / (wide + next);
        Some((self.bend(f, self.beside(f, from, to)?) - turns).max(0.0))
    }

    /// What the bends of facet `t` against the facets it meets at a corner allow, the most any of them does. A kernel
    /// meshes a round with triangles of all shapes: two that span one step of it side by side may have a third between
    /// them, so each side turns but a part of the way, while the round stands off the longest side by the whole step.
    /// Pinned by `a_round_of_uneven_triangles_is_the_shape_of_its_mesh`, and that a flat end is no part of a round by
    /// `a_cone_of_few_sides_is_the_shape_of_its_round`.
    fn at_corners(&self, t: u32) -> f64 {
        let Some(&(own, normal)) = self.facet(t) else {
            return 0.0;
        };
        let runs = |corners: [u32; 3], along: Vec3| {
            let at = |i: u32| self.places.get(i as usize).map(|p| p.dot(along));
            let (low, high) = corners
                .into_iter()
                .filter_map(at)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), d| {
                    (low.min(d), high.max(d))
                });
            high - low
        };
        let [flat, smooth] = [FLAT_BEND, SMOOTH_BEND].map(|b| crate::det::cos(b.to_radians()));
        // What lies in one plane with others has its sides to go by: the triangles of a cone's flat end meet the walls
        // beside their own at a corner too, and would be taken for a part of the round there.
        let alone = |t: u32| self.within_bend(t, FLAT_BEND).next().is_none();
        if !alone(t) {
            return 0.0;
        }
        let around = own.iter().map(|&place| self.at(place));
        let around = around
            .filter(|sides| sides.len() <= 2 * MANY)
            .flat_map(|sides| sides.iter().map(|&(_, f)| f));
        let stands = around.filter_map(|f| {
            let &(others, other) = self.facet(f)?;
            let cos = normal.dot(other);
            if cos < smooth || cos >= flat || !alone(f) {
                return None;
            }
            // (the two bend about the line their planes meet in)
            let axis = normal.cross(other);
            let sin = axis.len();
            let [own, its] = [
                runs(own, axis.cross(normal) / sin),
                runs(others, axis.cross(other) / sin),
            ];
            (own <= UNEVEN * its).then(|| 0.5 * own.min(its) * sin / (1.0 + cos))
        });
        stands.fold(0.0, f64::max)
    }

    /// Whether `p`, nearest facet `t` of `mesh` among those of rounds, stands over the facets as a round between their
    /// corners does: off each facet it is nearest to by `allowed` and that facet's chord at most. Past a side where the
    /// round ends, that holds it to the plane it ends at, on the far side from `t`: the arc of a rim lies in the plane of
    /// its flat end, whichever way the wall leans. Pinned by `a_round_longer_than_its_mesh_is_off_by_what_it_is_longer`
    /// and `a_cone_of_few_sides_is_the_shape_of_its_round`.
    fn hold(&self, mesh: &Mesh, t: u32, p: Vec3, allowed: f64) -> bool {
        let facet = |t: u32| self.facet(t);
        let reach = |t: u32| allowed + self.chord.get(t as usize).copied().unwrap_or(0.0);
        let (Some(&([a, b, c], normal)), Some(at)) = (facet(t), corners(mesh, t as usize)) else {
            return false;
        };
        let [pa, pb, pc] = at;
        let near = closest_on_triangle(p, pa, pb, pc);
        let by = p - near;
        let beside = |other: u32| {
            facet(other).is_none_or(|(_, normal)| {
                // how far `t` runs from the other facet's plane, on the side it is on
                let runs = at.iter().map(|&c| normal.dot(c - near));
                let runs = runs.fold(0.0, |far: f64, d| if d.abs() > far.abs() { d } else { far });
                let past = if runs > 0.0 {
                    -normal.dot(by)
                } else {
                    normal.dot(by)
                };
                past <= reach(other)
            })
        };
        let sides = [(a, b, pa, pb), (b, c, pb, pc), (c, a, pc, pa)];
        normal.dot(by).abs() <= reach(t)
            && sides.into_iter().all(|(from, to, start, end)| {
                let along = end - start;
                let on_side = along.cross(near - start).len() <= self.join * along.len();
                let at_start = near.dist(start) <= self.join;
                let mut own = self.at(from).iter();
                own.all(|&(other_end, f)| !(at_start || on_side && other_end == to) || beside(f))
            })
    }

    fn of(mesh: &Mesh, pieces: &impl Pieces) -> Result<Bends, Stopped> {
        let (place, places, join) = joined(mesh, pieces)?;
        let at = |v: u32| {
            let p = place.get(v as usize).copied()?;
            Some((p, places.get(p as usize).copied()?))
        };
        let facets = each(mesh.triangles.len(), pieces, |t| {
            let &[a, b, c] = mesh.triangles.get(t)?;
            let [(a, pa), (b, pb), (c, pc)] = [at(a)?, at(b)?, at(c)?];
            let across = (pb - pa).cross(pc - pa);
            let area = across.len();
            let whole = area > 0.0 && a != b && b != c && a != c;
            whole.then(|| ([a, b, c], across / area))
        })?;
        // a counting sort, whose passes can stop on their way
        let sides_of = |f: &Facet| {
            let [a, b, c] = f.0;
            [(a, b), (b, a), (b, c), (c, b), (c, a), (a, c)]
        };
        let mut steps = Steps::of(pieces);
        let mut next = vec![0usize; places.len()];
        for f in facets.iter().flatten() {
            steps.take(1)?;
            for (from, _) in sides_of(f) {
                if let Some(n) = next.get_mut(from as usize) {
                    *n += 1;
                }
            }
        }
        let mut count = 0;
        for n in &mut next {
            steps.take(1)?;
            (*n, count) = (count, count + *n);
        }
        let mut sides = vec![(0u32, 0u32); count];
        for (t, f) in (0u32..).zip(&facets) {
            steps.take(1)?;
            for (from, to) in f.iter().flat_map(sides_of) {
                if let Some(n) = next.get_mut(from as usize) {
                    if let Some(side) = sides.get_mut(*n) {
                        *side = (to, t);
                    }
                    *n += 1;
                }
            }
        }
        let smooth = crate::det::cos(SMOOTH_BEND.to_radians());
        let mut chord = vec![0.0; facets.len()];
        let mut start = 0;
        // (`next` is by now where each place's sides end)
        for &end in &next {
            if let Some(own) = sides.get_mut(start..end) {
                steps.take(own.len())?;
                // the two of a shared side come to stand beside each other
                own.sort_unstable();
            }
            start = end;
        }
        let mut bends = Bends {
            facets,
            sides,
            ends: next,
            chord: Vec::new(),
            join,
            places,
        };
        for i in 0..bends.places.len() as u32 {
            let own = bends.at(i);
            steps.take(own.len())?;
            for pair in own.windows(2) {
                let &[(to, s), (other, t)] = pair else {
                    continue;
                };
                // (a side stands under both its ends: once is enough)
                if to != other || to < i {
                    continue;
                }
                let (Some((_, one)), Some((_, other))) = (bends.facet(s), bends.facet(t)) else {
                    continue;
                };
                let cos = one.dot(*other);
                if cos < smooth {
                    continue;
                }
                let [one_wide, other_wide] = [s, t].map(|t| bends.wide(t, i, to));
                // tan(b / 2) is sin b / (1 + cos b): from cos b alone, two facets in one plane would seem to bend by its
                // rounding, some 1e-8
                let half = one.cross(*other).len() / (1.0 + cos);
                let both = 0.5 * one_wide.min(other_wide) * half;
                for (t, own, f, its) in [(s, one_wide, t, other_wide), (t, other_wide, s, one_wide)]
                {
                    let left = (own > its).then(|| bends.left(f, i, to, its)).flatten();
                    // twice what an arc that turns by `left` at its end stands off its chord, as `both` is twice it
                    // where the two are as wide
                    let stands =
                        left.map_or(both, |left| both.min(own * crate::det::tan(left / 2.0)));
                    if let Some(chord) = chord.get_mut(t as usize) {
                        *chord += stands;
                    }
                }
            }
        }
        let chord = each(chord.len(), pieces, |t| {
            let own = chord.get(t).copied().unwrap_or(0.0);
            own.max(bends.at_corners(t as u32))
        })?;
        bends.chord = each(chord.len(), pieces, |t| {
            let of = |t: usize| chord.get(t).copied().unwrap_or(0.0);
            let halves = bends.within_bend(t as u32, FLAT_BEND);
            halves.fold(of(t), |most, half| most.max(of(half as usize)))
        })?;
        Ok(bends)
    }
}

/// The facets of a mesh that lie folded over each other in one plane.
struct Folds {
    /// The piece each facet is of: the facets that hang together in the plane of one folded over.
    piece: Vec<Option<u32>>,
    pieces: Vec<Vec<u32>>,
}

impl Folds {
    fn of(bends: &Bends, pieces: &impl Pieces) -> Result<Folds, Stopped> {
        // a facet turned right over against the one beside it
        let back = -crate::det::cos(FLAT_BEND.to_radians());
        let over = each(bends.facets.len(), pieces, |t| {
            let &([a, b, c], normal) = bends.facet(t as u32)?;
            let mut sides = [(a, b), (b, c), (c, a)].into_iter();
            let folded = sides.any(|(from, to)| {
                let other = bends.beside(t as u32, from, to);
                let other = other.and_then(|f| bends.facet(f));
                other.is_some_and(|f| normal.dot(f.1) <= back)
            });
            folded.then_some(t as u32)
        })?;
        let mut folds = Folds {
            piece: vec![None; bends.facets.len()],
            pieces: Vec::new(),
        };
        let mut steps = Steps::of(pieces);
        for first in over.into_iter().flatten() {
            if folds.piece.get(first as usize) != Some(&None) {
                continue;
            }
            let Some(&([on, ..], normal)) = bends.facet(first) else {
                continue;
            };
            let Some(&on) = bends.places.get(on as usize) else {
                continue;
            };
            let in_plane = |f: &Facet| {
                let mut at = f.0.iter().filter_map(|&i| bends.places.get(i as usize));
                at.all(|&p| normal.dot(p - on).abs() <= bends.join)
            };
            let number = folds.pieces.len() as u32;
            let (mut found, mut next) = (vec![first], 0);
            if let Some(of) = folds.piece.get_mut(first as usize) {
                *of = Some(number);
            }
            while let Some(&t) = found.get(next) {
                next += 1;
                steps.take(1)?;
                let Some(&([a, b, c], _)) = bends.facet(t) else {
                    continue;
                };
                for (from, to) in [(a, b), (b, c), (c, a)] {
                    let own = bends.at(from);
                    let start = own.partition_point(|&(end, _)| end < to);
                    for &(_, f) in own.iter().skip(start).take_while(|&&(end, _)| end == to) {
                        if let Some(of @ None) = folds.piece.get_mut(f as usize)
                            && bends.facet(f).is_some_and(in_plane)
                        {
                            *of = Some(number);
                            found.push(f);
                        }
                    }
                }
            }
            folds.pieces.push(found);
        }
        Ok(folds)
    }

    /// Whether the facets over `p`, a point of facet `t`, lie as often one way up as the other. The two sheets enclose
    /// nothing between them, so there is no surface of the part at `p`: a flat end whose triangles run over the bore in
    /// it and back again leaves the bore open. Pinned by `a_flat_end_folded_over_its_bore_is_the_shape_of_its_part`.
    fn cancel(&self, bends: &Bends, t: u32, p: Vec3) -> bool {
        let own = self.piece.get(t as usize).copied().flatten();
        let own = own.and_then(|piece| self.pieces.get(piece as usize));
        let (Some(own), Some((_, normal))) = (own, bends.facet(t)) else {
            return false;
        };
        // seen along the axis the plane leans to the most
        let (x, y, z) = (normal.x.abs(), normal.y.abs(), normal.z.abs());
        let seen = |p: Vec3| {
            if x >= y && x >= z {
                (p.y, p.z)
            } else if y >= z {
                (p.z, p.x)
            } else {
                (p.x, p.y)
            }
        };
        let (px, py) = seen(p);
        let sides = own.iter().filter_map(|&t| bends.facet(t).map(|f| f.0));
        let sides = sides.flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)]);
        // how often the facets' sides run round `p`: a side two facets share is run along both ways, and counts for none
        let turns: i64 = sides
            .filter_map(|(from, to)| {
                let at = |i: u32| bends.places.get(i as usize).map(|&p| seen(p));
                let up = to > from;
                let ((ax, ay), (bx, by)) = (at(from.min(to))?, at(from.max(to))?);
                if (ay <= py) == (by <= py) {
                    return Some(0);
                }
                let right = ((bx - ax) * (py - ay) - (px - ax) * (by - ay) > 0.0) == (by > ay);
                Some(match (right, (by > ay) == up) {
                    (false, _) => 0,
                    (true, true) => 1,
                    (true, false) => -1,
                })
            })
            .sum();
        turns == 0
    }
}

/// The place of each corner of the mesh, corners within [`JOIN`] of its diagonal being one, where each place is, and
/// that distance. The diagonal is of the corners the triangles have, as the fitter's is: a file may hold a point no
/// triangle uses, however far off. Pinned by `a_point_no_triangle_uses_changes_nothing`.
fn joined(mesh: &Mesh, pieces: &impl Pieces) -> Result<(Vec<u32>, Vec<Vec3>, f64), Stopped> {
    let mut steps = Steps::of(pieces);
    let mut ends: Option<(Vec3, Vec3)> = None;
    for &v in mesh.triangles.iter().flatten() {
        steps.take(1)?;
        if let Some(&p) = mesh.positions.get(v as usize) {
            let (low, high) = ends.unwrap_or((p, p));
            ends = Some((low.min(p), high.max(p)));
        }
    }
    let diagonal = ends.map_or(0.0, |(low, high)| low.dist(high));
    let grid = (JOIN * diagonal).max(f64::MIN_POSITIVE);
    let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
    let mut places: Vec<Vec3> = Vec::new();
    let place = mesh
        .positions
        .iter()
        .map(|&p| {
            steps.take(1)?;
            let cell = [p.x, p.y, p.z].map(|c| (c / grid + 0.5).floor() as i64);
            Ok(*ids.entry(cell).or_insert_with(|| {
                places.push(p);
                // a mesh numbers its corners in u32, so there are no more places than that
                (places.len() - 1) as u32
            }))
        })
        .collect::<Result<_, Stopped>>()?;
    Ok((place, places, grid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath as _;
    use std::f64::consts::TAU;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// One piece after another, on this thread.
    struct InTurn;
    impl Pieces for InTurn {
        fn map<R: Send>(&self, count: usize, piece: impl Fn(usize) -> R + Sync) -> Option<Vec<R>> {
            Some((0..count).map(piece).collect())
        }

        fn stopped(&self) -> bool {
            false
        }
    }

    /// [`InTurn`], stopped once it was asked for a step or for the stop this many times.
    struct StopsAfter(AtomicUsize);
    impl Pieces for StopsAfter {
        fn map<R: Send>(&self, count: usize, piece: impl Fn(usize) -> R + Sync) -> Option<Vec<R>> {
            (!self.stopped())
                .then(|| InTurn.map(count, piece))
                .flatten()
        }

        fn stopped(&self) -> bool {
            let left = self.0.load(Ordering::Relaxed);
            self.0.store(left.saturating_sub(1), Ordering::Relaxed);
            left == 0
        }
    }

    fn stopped_after(source: &Mesh, made: &Mesh, asks: usize) -> Result<Option<Stray>, Stopped> {
        stray(source, made, TOLERANCE, &StopsAfter(AtomicUsize::new(asks)))
    }

    /// The closed outline `[radius, height]` turned about the z axis in `sides` steps: a face for each of its
    /// segments, with corners and normals of its own, as a solid's mesh has them.
    fn turned(outline: &[[f64; 2]], sides: u32) -> Mesh {
        let mut mesh = Mesh::default();
        let ends = outline.iter().zip(outline.iter().cycle().skip(1));
        for (face, (&[r0, z0], &[r1, z1])) in (0u32..).zip(ends) {
            if r0 == 0.0 && r1 == 0.0 {
                continue;
            }
            let first = mesh.positions.len() as u32;
            let (dr, dz) = (r1 - r0, z1 - z0);
            for i in 0..sides {
                let (s, c) = (TAU * f64::from(i) / f64::from(sides)).det_sin_cos();
                mesh.positions.push(Vec3::new(r0 * c, r0 * s, z0));
                mesh.positions.push(Vec3::new(r1 * c, r1 * s, z1));
                // the outline runs with the part on its left
                let out = Vec3::new(dz * c, dz * s, -dr) / (dr * dr + dz * dz).sqrt();
                mesh.normals.extend([out; 2]);
            }
            for i in 0..sides {
                let (a, b) = (first + 2 * i, first + 2 * ((i + 1) % sides));
                let halves = [(r0, [a, b, b + 1]), (r1, [a, b + 1, a + 1])];
                for (_, t) in halves.into_iter().filter(|(r, _)| *r > 0.0) {
                    mesh.triangles.push(t);
                    mesh.tri_face.push(face);
                }
            }
        }
        mesh
    }

    fn pin(radius: f64, height: f64, sides: u32) -> Mesh {
        let outline = [[0.0, 0.0], [radius, 0.0], [radius, height], [0.0, height]];
        turned(&outline, sides)
    }

    /// `part` with `other` beside it, its faces numbered after the part's.
    fn with(mut part: Mesh, other: &Mesh, by: Vec3) -> Mesh {
        let first = part.positions.len() as u32;
        let faces = part.tri_face.iter().max().map_or(0, |f| f + 1);
        part.positions
            .extend(other.positions.iter().map(|&p| p + by));
        part.normals.extend(&other.normals);
        let moved = other.triangles.iter().map(|t| t.map(|v| v + first));
        part.triangles.extend(moved);
        part.tri_face
            .extend(other.tri_face.iter().map(|f| f + faces));
        part
    }

    const TOLERANCE: f64 = 0.01;
    fn found(source: &Mesh, made: &Mesh) -> Option<Stray> {
        stray(source, made, TOLERANCE, &InTurn).unwrap()
    }

    /// (#36372) A mesh of few sides is the shape of its round however short the round is. Every facet of an eight-sided
    /// pin 1 mm long has its middle nearer a flat end (0.33 mm) than the round it stands for (0.67 mm), so which face is
    /// nearest does not say what a facet stands for; the round being within the reach of the facet's bends does.
    #[test]
    fn a_short_pin_of_few_sides_is_the_shape_of_its_round() {
        for (height, sides) in [(1.0, 8), (0.2, 8), (1.0, 12), (20.0, 8)] {
            let (source, round) = (pin(10.0, height, sides), pin(10.0, height, 256));
            assert_eq!(found(&source, &round), None, "{sides} sides, {height} high");
        }
        // 2 mm larger is past what the bends can say
        let larger = found(&pin(10.0, 1.0, 8), &pin(12.0, 1.0, 256)).unwrap();
        assert!(larger.distance > 2.0, "{larger:?}");
    }

    /// (#36372) What a flat end may differ by is the strip between its rim and the mesh's polygon, not the whole end: a
    /// boss 1 mm high in the middle of an eight-sided pin's end is found, though the facets it stands on touch the rim.
    #[test]
    fn a_boss_on_the_end_of_a_coarse_pin_is_found() {
        let boss = pin(0.5, 1.0, 64);
        let made = with(pin(10.0, 20.0, 256), &boss, Vec3::new(4.0, 0.5, 20.0));
        let far = found(&pin(10.0, 20.0, 8), &made).unwrap();
        assert!((far.distance - 1.0).abs() < 1e-9, "{far:?}");
        assert!((far.at.z - 21.0).abs() < 1e-9, "{far:?}");
    }

    /// (#36372) The end of a thin tube of few sides has facets whose middle lies in the bore of the round tube: the
    /// bore's round runs outside the mesh's polygon. They belong to the flat end, which bends against nothing, and are
    /// off by what the bore's own facets are.
    #[test]
    fn a_thin_tube_of_few_sides_is_the_shape_of_its_round() {
        let tube = |inner: f64, sides| {
            let outline = [[inner, 0.0], [10.0, 0.0], [10.0, 20.0], [inner, 20.0]];
            turned(&outline, sides)
        };
        assert_eq!(found(&tube(9.0, 8), &tube(9.0, 256)), None);
        // a bore 1 mm wider is another shape: the mesh's corners are not on it
        let wider = found(&tube(8.0, 8), &tube(9.0, 256)).unwrap();
        assert!(wider.distance > 1.0 - 1e-3, "{wider:?}");
    }

    /// (#36372) What a round stands off its facets by says nothing of where it ends. The ends of a thin round tube 1 mm
    /// longer than its eight-sided mesh lie as near the wall and its facets as the round itself does (1.59 mm here), and
    /// every corner of the mesh is on the tube: they are 1 mm off all the same, at either end.
    #[test]
    fn a_round_longer_than_its_mesh_is_off_by_what_it_is_longer() {
        let tube = |from: f64, to: f64, sides| {
            let outline = [[9.0, from], [10.0, from], [10.0, to], [9.0, to]];
            turned(&outline, sides)
        };
        assert_eq!(found(&tube(0.0, 20.0, 8), &tube(0.0, 20.0, 256)), None);
        for (from, to, end) in [(0.0, 21.0, 21.0), (-1.0, 20.0, -1.0), (0.0, 20.02, 20.02)] {
            let far = found(&tube(0.0, 20.0, 8), &tube(from, to, 256)).unwrap();
            let longer = (from.abs() + to - 20.0).abs();
            assert!((far.at.z - end).abs() < 1e-9, "{far:?}");
            assert!(
                far.distance >= longer - 1e-9 && far.distance < longer + 0.8,
                "{far:?}"
            );
        }
    }

    /// (#36372) The rim of a cone lies in the plane of its flat end and not square to the facets, which lean: a cone of
    /// few sides, widening or narrowing, a hollow one too, is the shape of its round, and one 0.5 mm longer is not.
    #[test]
    fn a_cone_of_few_sides_is_the_shape_of_its_round() {
        for outline in [
            vec![[0.0, 0.0], [5.0, 0.0], [15.0, 10.0], [0.0, 10.0]],
            vec![[0.0, 0.0], [15.0, 0.0], [5.0, 10.0], [0.0, 10.0]],
            vec![[4.0, 0.0], [5.0, 0.0], [15.0, 10.0], [14.0, 10.0]],
        ] {
            let (source, round) = (turned(&outline, 8), turned(&outline, 256));
            assert_eq!(found(&source, &round), None, "{outline:?}");
            // both walls run on along their own slope
            let mut longer = outline.clone();
            let slope = (outline[2][0] - outline[1][0]) / 10.0;
            longer[2] = [outline[2][0] + 0.5 * slope, 10.5];
            longer[3] = [
                if outline[3][0] > 0.0 {
                    outline[3][0] + 0.5 * slope
                } else {
                    0.0
                },
                10.5,
            ];
            // the two flat ends are 0.5 mm apart, so the farthest point may be on either
            let far = found(&source, &turned(&longer, 256)).unwrap();
            let ends = [10.0, 10.5].map(|end| (far.at.z - end).abs() < 1e-9);
            assert!(
                far.distance >= 0.5 - 1e-9 && ends.contains(&true),
                "{far:?}"
            );
        }
    }

    /// (#36372) Two meshes of the same four corners, not in one plane, split along either diagonal: the middles of
    /// their triangles are 0.012 mm apart, within what is allowed, and the diagonals 0.018 mm where they cross.
    #[test]
    fn a_quad_split_the_other_way_is_measured_where_the_two_cross() {
        let quad = |lift: f64, triangles: [[u32; 3]; 2]| Mesh {
            positions: [
                [0.0, 0.0, 0.0],
                [10.0, 0.0, lift],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, lift],
            ]
            .map(|[x, y, z]| Vec3::new(x, y, z))
            .to_vec(),
            triangles: triangles.to_vec(),
            tri_face: vec![0, 1],
            ..Mesh::default()
        };
        let (one, other) = ([[0, 1, 2], [0, 2, 3]], [[0, 1, 3], [1, 2, 3]]);
        let far = found(&quad(0.018, one), &quad(0.018, other)).unwrap();
        assert!((far.distance - 0.018).abs() < 1e-6, "{far:?}");
        assert_eq!(found(&quad(0.018, one), &quad(0.018, one)), None);
        assert_eq!(found(&quad(0.012, one), &quad(0.012, other)), None);
    }

    /// (#36372) A point the file holds and no triangle uses is no part of the shape: 100 km off, it made the grid that
    /// joins the corners 100 mm wide, every facet of the pin fell onto one place, and the round pin was refused.
    #[test]
    fn a_point_no_triangle_uses_changes_nothing() {
        let mut source = pin(10.0, 20.0, 8);
        source.positions.push(Vec3::new(1e8, 0.0, 0.0));
        source.normals.push(Vec3::ZERO);
        assert_eq!(found(&source, &pin(10.0, 20.0, 256)), None);
    }

    /// (#36372) A file may write a shared corner once for each facet, rounded apart in the last digits: the facets
    /// still bend against each other, as the fitter sees them.
    #[test]
    fn corners_rounded_apart_still_join_their_facets() {
        let whole = pin(10.0, 20.0, 8);
        let mut source = Mesh::default();
        for (i, t) in (0u32..).zip(&whole.triangles) {
            let nudge = f64::from(i % 3) * 1e-7;
            let at = t.map(|v| whole.positions[v as usize] + Vec3::new(nudge, -nudge, nudge));
            source.positions.extend(at);
            source.triangles.push([3 * i, 3 * i + 1, 3 * i + 2]);
        }
        assert_eq!(found(&source, &pin(10.0, 20.0, 256)), None);
    }

    /// (#36372) The allowance is for rounds: two wide planes meeting at a shallow angle bend as a round's facets do, but
    /// the solid has no curved face there, so each is held to the tolerance.
    #[test]
    fn a_wide_plane_beside_a_shallow_slope_is_held_to_the_tolerance() {
        // two strips 100 wide and 10 long, bending by 10 degrees along the edge x = 0, and a square step at the end
        let slope = 10.0f64.to_radians();
        let (s, c) = slope.det_sin_cos();
        let strips = |lift: f64| {
            let far = [100.0 * c, -100.0 * s];
            let step = [far[0] - 10.0 * s, far[1] - 10.0 * c];
            let mut mesh = Mesh::default();
            for [x, z] in [[-100.0, 0.0], [0.0, 0.0], [far[0], far[1] + lift], step] {
                mesh.positions
                    .extend([Vec3::new(x, 0.0, z), Vec3::new(x, 10.0, z)]);
            }
            for i in [0u32, 2, 4] {
                mesh.triangles
                    .extend([[i, i + 2, i + 3], [i, i + 3, i + 1]]);
                mesh.tri_face.extend([i / 2; 2]);
            }
            mesh
        };
        // an arc turning 20 degrees in 100 mm stands 50 tan(5) off its chord's middle: both halves of the two strips
        let bent = Bends::of(&strips(0.0), &InTurn).unwrap().chord;
        let expected = 50.0 * (slope / 2.0).det_tan();
        for (t, chord) in bent.iter().enumerate() {
            let want = if t < 4 { expected } else { 0.0 };
            assert!((chord - want).abs() < 1e-9, "{bent:?} against {expected}");
        }
        assert_eq!(found(&strips(0.0), &strips(0.0)), None);
        // the slope's far end 1 mm higher stands cos(10) off the mesh's plane
        let lifted = found(&strips(0.0), &strips(1.0)).unwrap();
        assert!((lifted.distance - c).abs() < 1e-9, "{lifted:?} against {c}");
    }

    /// `facets` as a mesh whose triangles share no corner, as an STL file holds them.
    fn soup(facets: &[[Vec3; 3]]) -> Mesh {
        let mut mesh = Mesh::default();
        for (t, facet) in (0u32..).zip(facets) {
            mesh.positions.extend(facet);
            mesh.triangles.push([3 * t, 3 * t + 1, 3 * t + 2]);
        }
        mesh
    }

    /// `sides` corners about the z axis at `z`, the first a part `start` of a step round.
    fn ring(sides: usize, radius: f64, z: f64, start: f64) -> Vec<Vec3> {
        let turn = |i: usize| (i as f64 + start) * TAU / sides as f64;
        let at = (0..sides).map(|i| turn(i).det_sin_cos());
        at.map(|(s, c)| Vec3::new(radius * c, radius * s, z))
            .collect()
    }

    /// The wall between two rings of as many corners, facing out, or in for a hole.
    fn wall(low: &[Vec3], high: &[Vec3], hole: bool) -> Vec<[Vec3; 3]> {
        let n = low.len();
        let quads = (0..n).map(|i| (i, (i + 1) % n));
        let facets =
            quads.flat_map(|(i, j)| [[low[i], low[j], high[j]], [low[i], high[j], high[i]]]);
        let turn = |[a, b, c]: [Vec3; 3]| if hole { [a, c, b] } else { [a, b, c] };
        facets.map(turn).collect()
    }

    /// (#36372) What differs by just over the tolerance is found, however much the facets there are allowed: the corners
    /// of a mesh are on the part itself. A round 1.1 times the reach too large is refused, and one 0.9 times is taken. The
    /// farthest point is a corner, or the middle of a facet that the round stands off by `stands` as it is.
    fn is_held(off: impl Fn(f64) -> Option<Stray>, tolerance: f64, stands: f64) {
        let reach = tolerance + CHORD * tolerance;
        assert_eq!(off(0.9 * reach), None);
        let over = off(1.1 * reach).unwrap();
        assert!(
            over.distance > reach && over.distance < 1.2 * reach + stands,
            "{over:?}"
        );
    }

    /// (#36372) A cone whose rims have eight steps and 24, joined facet by facet: a wide one lies
    /// in one plane with a narrow one beside it, and bends by a third of its own step against the next. The round
    /// stands off its rim side by `4.42 (1 - cos 22.5)` = 0.336 mm all the same, which other wide facets of the wall say.
    #[test]
    fn the_facets_of_one_round_share_their_allowance() {
        let (low, high) = (ring(24, 8.0, 0.0, 0.0), ring(8, 4.42, 12.0, 0.0));
        let mut facets = Vec::new();
        let steps = |t: usize, n: usize| (t as f64) / (n as f64);
        let (mut i, mut j) = (0, 0);
        while i < 24 || j < 8 {
            // the rim whose next corner comes first goes on
            let on_low = j == 8 || i < 24 && steps(i + 1, 24) <= steps(j + 1, 8);
            let (a, b) = (low[i % 24], high[j % 8]);
            if on_low {
                facets.push([a, low[(i + 1) % 24], b]);
                i += 1;
            } else {
                facets.push([a, high[(j + 1) % 8], b]);
                j += 1;
            }
        }
        for k in 1..23 {
            facets.push([low[0], low[k + 1], low[k]]);
        }
        for k in 1..7 {
            facets.push([high[0], high[k], high[k + 1]]);
        }
        let source = soup(&facets);
        let cone = |top: f64| turned(&[[0.0, 0.0], [8.0, 0.0], [top, 12.0], [0.0, 12.0]], 256);
        assert_eq!(found(&source, &cone(4.42)), None);
        assert!(
            found(&source, &cone(5.0)).is_some(),
            "a wider top is another shape"
        );
    }

    /// (#36372) A straight shaft of 64 steps, radius 19.4294 and 10.1488 long, with its edge rounded in two rows of 45
    /// degrees. Its first two rows also lie on a torus, by any three circles about one axis: `r = c + sqrt(S^2 - u^2)`
    /// about the middle of the shaft with `c` 0.0559 and `S` 20.0270, which bulges `c + S - 19.4294` = 0.6535 mm past a
    /// shaft that is straight, 0.6719 mm off the middles of its facets. The next row turns as far as the first, so the
    /// first turns by all of its bend, and none is left for the shaft: the bulge is found at a wider tolerance too.
    #[test]
    fn a_shaft_that_bulges_where_its_mesh_is_straight_is_found() {
        let source = turned(
            &[
                [0.0, 0.0],
                [19.4294, 0.0],
                [19.4294, 10.1488],
                [17.3434, 15.185],
                [12.3072, 17.271],
                [0.0, 17.271],
            ],
            64,
        );
        let rows = (0..=60).map(|i| {
            let z = 15.185 * f64::from(i) / 60.0;
            let u = z - 5.0744;
            [0.0559 + (20.0270f64 * 20.0270 - u * u).sqrt(), z]
        });
        let outline: Vec<_> = std::iter::once([0.0, 0.0])
            .chain(rows)
            .chain([[12.3072, 17.271], [0.0, 17.271]])
            .collect();
        let bulged = turned(&outline, 128);
        for tolerance in [0.05, 0.1, 0.4] {
            let off = stray(&source, &bulged, tolerance, &InTurn).unwrap();
            let off = off.unwrap_or_else(|| panic!("taken at {tolerance}"));
            assert!(
                (off.distance - 0.672).abs() < 0.005,
                "{off:?} at {tolerance}"
            );
        }
    }

    /// (#36372) A ball cut by two planes, 24 steps round, rings at latitudes 45, 60 and 65.4 degrees. The ball stands
    /// 0.1723 mm off the middles of the wide row, whose halves lie in one plane; the half on the lower ring bends
    /// against the narrow row nowhere, and by its own sides alone would allow 0.1707.
    #[test]
    fn a_ball_with_a_short_last_row_is_the_shape_of_its_mesh() {
        let ball = |radius: f64, latitudes: &[f64], sides: u32| {
            let rings = latitudes.iter().map(|latitude| {
                let (up, out) = latitude.to_radians().det_sin_cos();
                [radius * out, radius * up]
            });
            let rings: Vec<_> = rings.collect();
            let ends = [rings[rings.len() - 1][1], rings[0][1]].map(|z| [0.0, z]);
            turned(&[rings, ends.to_vec()].concat(), sides)
        };
        let source = ball(14.71, &[45.0, 60.0, 65.4], 24);
        let rows: Vec<f64> = (0..=68).map(|i| 45.0 + 0.3 * f64::from(i)).collect();
        is_held(
            |by| stray(&source, &ball(14.71 + by, &rows, 240), 0.05, &InTurn).unwrap(),
            0.05,
            0.1723,
        );
        assert_eq!(
            stray(&source, &ball(14.71, &rows, 240), 0.05, &InTurn),
            Ok(None)
        );
    }

    /// (#36372) A pin of radius 7 in eight steps whose triangles are of all shapes, as a kernel meshes a round: each ring
    /// starts at another part of a step than the one below. The round stands 0.533 mm off the middle of a ring's side,
    /// more than the bends over some facets' own sides allow; it is the shape of its mesh.
    #[test]
    fn a_round_of_uneven_triangles_is_the_shape_of_its_mesh() {
        let rings = [(0.0, 0.0), (7.4, -0.57), (18.9, -0.95), (20.0, -1.57)];
        let rings = rings.map(|(z, start)| ring(8, 7.0, z, start));
        let walls = rings
            .windows(2)
            .flat_map(|pair| wall(&pair[0], &pair[1], false));
        let mut facets: Vec<_> = walls.collect();
        for i in 1..7 {
            facets.push([rings[0][0], rings[0][i + 1], rings[0][i]]);
            facets.push([rings[3][0], rings[3][i], rings[3][i + 1]]);
        }
        let source = soup(&facets);
        assert_eq!(found(&source, &pin(7.0, 20.0, 256)), None);
        is_held(
            |by| found(&source, &pin(7.0 + by, 20.0, 256)),
            TOLERANCE,
            0.0,
        );
    }

    /// (#36372) A bore of radius 2.2 with eight corners at each rim, and only five on the rings between them, as
    /// SolidCraft saves a long narrow one at a chord of 0.4 mm. Its walls bend by up to 72 degrees against each other, and
    /// the round stands 0.42 mm off them. It is the shape of its mesh; a six-sided bore, whose walls all bend by 60, is not.
    #[test]
    fn a_long_bore_with_fewer_steps_between_its_rims_is_the_shape_of_its_mesh() {
        let bore = |rings: [(f64, usize); 4]| {
            let rings = rings.map(|(z, steps)| ring(steps, 2.2, z, 0.0));
            let mut facets = Vec::new();
            for pair in rings.windows(2) {
                let (low, high) = (&pair[0], &pair[1]);
                let (n, m) = (low.len(), high.len());
                let (mut i, mut j) = (0, 0);
                while i < n || j < m {
                    let (a, b) = (low[i % n], high[j % m]);
                    if j == m || i < n && (i + 1) * m <= (j + 1) * n {
                        i += 1;
                        facets.push([a, b, low[i % n]]);
                    } else {
                        j += 1;
                        facets.push([a, b, high[j % m]]);
                    }
                }
            }
            soup(&facets)
        };
        // the wall alone: its outline runs down, with the part outside
        let round = |radius: f64| {
            let mut made = turned(&[[radius, 20.0], [radius, 0.0]], 256);
            let wall = made.tri_face.iter().take_while(|&&f| f == 0).count();
            made.triangles.truncate(wall);
            made.tri_face.truncate(wall);
            made
        };
        let uneven = bore([(0.0, 8), (2.0, 5), (18.0, 5), (20.0, 8)]);
        assert_eq!(found(&uneven, &round(2.2)), None);
        assert!(
            found(&uneven, &round(2.25)).is_some(),
            "a wider bore is another shape"
        );
        let six_sided = bore([(0.0, 6), (2.0, 6), (18.0, 6), (20.0, 6)]);
        let far = found(&six_sided, &round(2.2)).unwrap();
        assert!(
            (far.distance - 2.2 * (1.0 - (TAU / 12.0).det_cos())).abs() < 1e-3,
            "{far:?}"
        );
    }

    /// (#36372, #39246) A three-sided nut whose flat ends are filled from the corners outside and the bore's inside in
    /// turn: near the middle of each side the triangles run over the bore and back. The two sheets cancel, so the nut is
    /// the shape of its mesh, while the same nut without its bore is not.
    #[test]
    fn a_flat_end_folded_over_its_bore_is_the_shape_of_its_part() {
        let flat = |outer: &[Vec3], inner: &[Vec3], up: bool| {
            let (n, m) = (outer.len(), inner.len());
            let (mut i, mut j) = (0, 0);
            let mut facets = Vec::new();
            while i < n || j < m {
                if j < m && (i == n || (j + 1) * n <= (i + 1) * m) {
                    facets.push([outer[i % n], inner[(j + 1) % m], inner[j]]);
                    j += 1;
                } else {
                    facets.push([outer[i], outer[(i + 1) % n], inner[j % m]]);
                    i += 1;
                }
            }
            let turn = |[a, b, c]: [Vec3; 3]| if up { [a, b, c] } else { [a, c, b] };
            facets.into_iter().map(turn).collect::<Vec<_>>()
        };
        let [low, high] = [0.0, 8.0].map(|z| ring(3, 10.0, z, 0.0));
        let [bore, top] = [0.0, 8.0].map(|z| ring(24, 4.0, z, 0.0));
        let ends = [flat(&low, &bore, false), flat(&high, &top, true)].concat();
        let sides = [wall(&low, &high, false), wall(&bore, &top, true)].concat();
        let source = soup(&[sides, ends.clone()].concat());
        // the triangles do run over the bore: one has its middle 3.37 from the axis
        let from_axis = ends.iter().map(|[a, b, c]| {
            let middle = (*a + *b + *c) / 3.0;
            Vec3::new(middle.x, middle.y, 0.0).len()
        });
        let nearest = from_axis.fold(f64::INFINITY, f64::min);
        assert!((nearest - 3.37).abs() < 0.01, "{nearest}");

        // the solid's own mesh, with a normal for each face: its flat ends run straight from the bore out
        let solid = |faces: &[Vec<[Vec3; 3]>]| {
            let mut made = soup(&faces.concat());
            for (face, facets) in (0u32..).zip(faces) {
                made.tri_face.extend(facets.iter().map(|_| face));
            }
            let normal = |(p, corner): (&Vec3, usize)| match made.tri_face[corner / 3] {
                0 => Vec3::new(-p.x / 4.0, -p.y / 4.0, 0.0),
                face => Vec3::new(0.0, 0.0, f64::from(face)),
            };
            made.normals = made.positions.iter().zip(0..).map(normal).collect();
            made
        };
        let around = |z: f64| -> Vec<Vec3> {
            let third = TAU / 3.0;
            let at = (0..96).map(|i| f64::from(i) * TAU / 96.0);
            let at = at.map(|turn| {
                let (s, c) = turn.det_sin_cos();
                let (_, lean) = (turn - third * (turn / third).floor() - third / 2.0).det_sin_cos();
                Vec3::new(5.0 * c / lean, 5.0 * s / lean, z)
            });
            at.collect()
        };
        let nut = |radius: f64| {
            let [rim, over] = [0.0, 8.0].map(|z| ring(96, radius, z, 0.0));
            solid(&[
                wall(&rim, &over, true),
                wall(&around(0.0), &around(8.0), false),
                wall(&around(0.0), &rim, false),
                wall(&around(8.0), &over, false),
            ])
        };
        let off = |made: &Mesh| stray(&source, made, 0.05, &InTurn).unwrap();
        assert_eq!(off(&nut(4.0)), None);
        is_held(|by| off(&nut(4.0 + by)), 0.05, 0.0);
        let [below, above] = [0.0, 8.0].map(|z| [Vec3::new(0.0, 0.0, z)]);
        let filled = solid(&[
            Vec::new(),
            wall(&low, &high, false),
            flat(&low, &below, false),
            flat(&high, &above, true),
        ]);
        assert!(off(&filled).is_some_and(|stray| stray.distance > 2.0));
    }

    /// Stopped work gives no answer, wherever it stops: a solid must not pass because its measurement was cut short.
    #[test]
    fn a_stopped_measurement_is_no_answer() {
        let (source, made) = (pin(10.0, 20.0, 8), pin(12.0, 20.0, 64));
        let after = |calls: usize| stopped_after(&source, &made, calls);
        let calls = (0..100).find(|&n| after(n).is_ok()).unwrap();
        assert!(
            calls >= 6,
            "the trees, the bends, the facets and four sets of points: {calls}"
        );
        assert!((0..calls).all(|n| after(n) == Err(Stopped)));
    }

    /// (#36372) A long step asks for the stop on its way, not only the next one before it starts: over two stepped
    /// cones of 20,000 triangles the trees, the joining of the corners and the bends ask some 260 times, and an answer
    /// to any of them ends the work.
    #[test]
    fn a_long_step_asks_for_the_stop_on_its_way() {
        let steps = (0..50u32).flat_map(|i| {
            let (r, z) = (f64::from(50 - i), f64::from(i));
            [[r, z], [r, z + 1.0]]
        });
        let outline: Vec<[f64; 2]> = std::iter::once([0.0, 0.0])
            .chain(steps)
            .chain(std::iter::once([0.0, 50.0]))
            .collect();
        let cone = turned(&outline, 100);
        assert!(cone.triangles.len() > 19_000, "{}", cone.triangles.len());
        let all = StopsAfter(AtomicUsize::new(usize::MAX));
        assert_eq!(stray(&cone, &cone, TOLERANCE, &all), Ok(None));
        let asks = usize::MAX - all.0.load(Ordering::Relaxed);
        assert!(asks > 200, "asked {asks} times");
        for n in (0..asks).step_by(29) {
            assert_eq!(stopped_after(&cone, &cone, n), Err(Stopped), "ask {n}");
        }
    }
}
