//! Whether a solid rebuilt from a triangle mesh still has that mesh's shape. Convert Mesh's Reconstruct fits
//! surfaces to a mesh and builds a solid on them; [`stray`] says where that solid and the mesh are farthest
//! apart, so a solid that left the shape is refused instead of handed over.
//!
//! Both surfaces are taken at the corners and the middles of their triangles, each measured to the nearest point
//! of the other, so a hole filled, a boss lost and a face bulging or left out are all found. A round is the one
//! place the two differ by design: a mesh's facets are chords of it. How far they may stand off goes by the
//! bends between the facets ([`chords`]), so a surface that bulges past what the mesh says is not excused by itself.

use std::collections::HashMap;

use cad_mesh::Mesh;
use cad_values::Vec3;

use crate::simplify::MeshDistance;
use crate::vec_geom::Vec3Geom as _;

/// How fine the solid's own mesh is made for [`stray`], as a part of the tolerance. A chord mesh stands off its
/// surface by up to that much, so [`stray`] adds it to what it allows.
pub const CHORD: f64 = 0.25;

/// The sharpest bend between two facets still taken for one round's (degrees): the eight sides of the coarsest
/// round a mesh is likely to hold bend 45.
const SMOOTH_BEND: f64 = 50.0;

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
/// mesh `source` it was fitted to, or the mesh off it, by more than `tolerance` and [`CHORD`] of it. `None`: nowhere,
/// so the two are one shape.
///
/// Between a round and the facets that stand for it, a point may be as far off as those facets are chords of it.
/// That holds for the points there alone, on either side: the middle of a facet, the round over it, and the strip a
/// flat end has between the round's rim and the polygon the mesh has for it. A corner of `source` is on the part
/// itself, so none of it is allowed there.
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
        .map(3, |i| match i {
            0 => tree(source, pieces, |_| true),
            1 => tree(made, pieces, |_| true),
            _ => tree(made, pieces, curved),
        })
        .ok_or(Stopped)?;
    let trees = trees.into_iter().collect::<Result<Vec<_>, _>>()?;
    let [on_source, on_made, on_round] = trees.as_slice() else {
        return Err(Stopped);
    };
    // the facets that stand for a round: bent against their neighbours, with a curved face of the solid within
    // that bend's reach
    let mut chord = chords(source, pieces)?;
    let stands_for_a_round = each(source.triangles.len(), pieces, |t| {
        let own = chord.get(t).copied().filter(|&c| c > 0.0)?;
        let (distance, _) = on_round.nearest(middle(source, t)?)?;
        (distance <= allowed + own).then_some(())
    })?;
    for (own, round) in chord.iter_mut().zip(&stands_for_a_round) {
        if round.is_none() {
            *own = 0.0;
        }
    }
    let facets = tree(source, pieces, |t| chord.get(t).is_some_and(|&c| c > 0.0))?;
    let between = |p: Vec3| {
        facets.nearest(p).is_some_and(|(to_facet, t)| {
            let reach = allowed + chord.get(t as usize).copied().unwrap_or(0.0);
            to_facet <= reach && on_round.nearest(p).is_some_and(|(d, _)| d <= reach)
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
    let found = [
        farthest(source.triangles.len(), pieces, |t| {
            off(middle(source, t)?, on_made, true)
        })?,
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
        farthest(made.triangles.len(), pieces, |t| {
            off(middle(made, t)?, on_source, true)
        })?,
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

/// The middle of the mesh's triangle `t`.
fn middle(mesh: &Mesh, t: usize) -> Option<Vec3> {
    let [a, b, c] = corners(mesh, t)?;
    Some((a + b + c) / 3.0)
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

/// How far a round may stand off each facet of its mesh, by the mesh alone: 0 where the facet bends against no
/// neighbour, or only by an edge of the part. Where two facets `h` wide bend by `b` along the side they share, the arc
/// through them turns at most `2 b` in either, and stands at most `h / 2 * tan(b / 2)` off its middle; `h` is the
/// narrower one's, since a wide plane running into a fillet is no part of its arc. Bends across a facet's sides add up
/// (a sphere's facet has three).
fn chords(mesh: &Mesh, pieces: &impl Pieces) -> Result<Vec<f64>, Stopped> {
    let (place, places) = joined(mesh, pieces)?;
    let at = |v: u32| {
        let p = place.get(v as usize).copied()?;
        Some((p, places.get(p as usize).copied()?))
    };
    // each facet's corners by place, its unit normal and twice its area; none for one with no area
    let facets = each(mesh.triangles.len(), pieces, |t| {
        let &[a, b, c] = mesh.triangles.get(t)?;
        let [(a, pa), (b, pb), (c, pc)] = [at(a)?, at(b)?, at(c)?];
        let across = (pb - pa).cross(pc - pa);
        let area = across.len();
        let whole = area > 0.0 && a != b && b != c && a != c;
        whole.then(|| ([a, b, c], across / area, area))
    })?;
    // every side stands with those of the same lower end, as its higher end and the facet it is of: a counting
    // sort, whose passes can stop on their way
    let sides_of = |f: &([u32; 3], Vec3, f64)| {
        let [a, b, c] = f.0;
        [(a, b), (b, c), (c, a)].map(|(a, b)| (a.min(b), a.max(b)))
    };
    let mut steps = Steps::of(pieces);
    let mut next = vec![0usize; places.len()];
    for f in facets.iter().flatten() {
        steps.take(1)?;
        for (low, _) in sides_of(f) {
            if let Some(n) = next.get_mut(low as usize) {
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
        for (low, high) in f.iter().flat_map(sides_of) {
            if let Some(n) = next.get_mut(low as usize) {
                if let Some(side) = sides.get_mut(*n) {
                    *side = (high, t);
                }
                *n += 1;
            }
        }
    }
    let smooth = crate::det::cos(SMOOTH_BEND.to_radians());
    let mut chord = vec![0.0; facets.len()];
    let mut start = 0;
    // (`next` is by now where each place's sides end)
    for (from, &end) in places.iter().zip(&next) {
        let Some(own) = sides.get_mut(start..end) else {
            continue;
        };
        start = end;
        steps.take(own.len())?;
        // the two of a shared side come to stand beside each other
        own.sort_unstable();
        for pair in own.windows(2) {
            let &[(high, s), (other_high, t)] = pair else {
                continue;
            };
            if high != other_high {
                continue;
            }
            let facet = |t: u32| facets.get(t as usize).and_then(Option::as_ref);
            let (Some((_, one, area)), Some((_, other, its))) = (facet(s), facet(t)) else {
                continue;
            };
            let Some(to) = places.get(high as usize) else {
                continue;
            };
            let cos = one.dot(*other);
            if cos < smooth {
                continue;
            }
            let wide = area.min(*its) / from.dist(*to);
            // tan(b / 2) is sin b / (1 + cos b): from cos b alone, two facets in one plane would seem to bend by its
            // rounding, some 1e-8
            let stands = 0.5 * wide * one.cross(*other).len() / (1.0 + cos);
            for t in [s, t] {
                if let Some(own) = chord.get_mut(t as usize) {
                    *own += stands;
                }
            }
        }
    }
    Ok(chord)
}

/// The place of each corner of the mesh, corners within [`JOIN`] of its diagonal being one, and where each place is.
fn joined(mesh: &Mesh, pieces: &impl Pieces) -> Result<(Vec<u32>, Vec<Vec3>), Stopped> {
    let mut steps = Steps::of(pieces);
    let (mut low, mut high) = (Vec3::ZERO, Vec3::ZERO);
    for (i, &p) in mesh.positions.iter().enumerate() {
        steps.take(1)?;
        (low, high) = if i == 0 {
            (p, p)
        } else {
            (low.min(p), high.max(p))
        };
    }
    let grid = (JOIN * low.dist(high)).max(f64::MIN_POSITIVE);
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
    Ok((place, places))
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
    /// segments, which are upright or level, with corners and normals of its own, as a solid's mesh has them.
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
                let out = Vec3::new(dz * c, dz * s, -dr) / dr.abs().max(dz.abs());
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
        // an arc turning 20 degrees in 100 mm stands 50 tan(5) off its chord's middle: the two facets along the bend
        let bent = chords(&strips(0.0), &InTurn).unwrap();
        let expected = 50.0 * (slope / 2.0).det_tan();
        for (t, chord) in bent.iter().enumerate() {
            let want = if t == 0 || t == 3 { expected } else { 0.0 };
            assert!((chord - want).abs() < 1e-9, "{bent:?} against {expected}");
        }
        assert_eq!(found(&strips(0.0), &strips(0.0)), None);
        // the slope's far end 1 mm higher stands cos(10) off the mesh's plane
        let lifted = found(&strips(0.0), &strips(1.0)).unwrap();
        assert!((lifted.distance - c).abs() < 1e-9, "{lifted:?} against {c}");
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
