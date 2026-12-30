//! What Reduce Mesh costs in shape (#19309): how far the reduced mesh strays from the mesh it was
//! made from, how much volume it gains or loses, and the reduction that keeps within a largest
//! distance.
//!
//! The distance is read both ways, from points of each mesh (its corners, and points inside its
//! larger triangles) to the nearest point of the other. It is the largest of those, not a proven
//! bound over the whole surface.

use solidcraft_geom::compare::{TriangleTree, mesh_samples, mesh_spacing};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{self as kernel, Body};

/// Points of each mesh the distance is read from, about. A mesh with more corners is read from
/// all of them.
const POINTS: usize = 200_000;

/// Points measured at once, and by one thread at a time.
const AT_ONCE: usize = 1 << 18;
const PER_THREAD: usize = 4096;

/// Reductions tried at most to come as near to the count asked for as the largest distance allows,
/// and how near the counts must be for the next one not to be worth its time.
const TRIES: usize = 12;
const NEAR_ENOUGH: f64 = 1.03;

/// A volume that changes by more than this share is said, whatever was asked.
const SAID_VOLUME_CHANGE: f64 = 0.01;

/// Why a reduction within a largest distance gave no mesh.
#[derive(Debug)]
pub enum Refused {
    /// No mesh with fewer triangles was found that stays within the distance.
    NoneWithin,
    Kernel(kernel::KernelError),
}

impl From<kernel::KernelError> for Refused {
    fn from(e: kernel::KernelError) -> Self {
        Refused::Kernel(e)
    }
}

/// A reduced mesh: the body, its triangles, the zero-area triangles left out of it, and its
/// largest distance from the source.
pub struct Reduced {
    pub body: Body,
    pub count: usize,
    pub removed_degenerate: usize,
    pub distance: f64,
    /// Fewer triangles would have strayed too far.
    pub limited: bool,
}

fn stopped() -> bool {
    kernel::stop_token().is_some_and(|token| token.is_cancelled()) || kernel::watch::cancelled() || crate::progress::cancelled()
}

fn mesh_of(positions: &[Vec3], triangles: &[[u32; 3]]) -> Mesh {
    Mesh { positions: positions.to_vec(), triangles: triangles.to_vec(), ..Mesh::default() }
}

/// The largest distance from the sampled points of `from` to `to`; `None` when `to` has no triangle
/// or the work is stopped.
fn one_way(from: &Mesh, to: &TriangleTree) -> Option<f64> {
    // Points about a five-hundredth of the mesh's size apart: the kinks of a reduced surface lie
    // at its corners, which are all read, so the points between them only guard its larger faces.
    let mut bounds = Aabb3::EMPTY;
    from.positions.iter().for_each(|p| bounds.add(*p));
    let spacing = mesh_spacing(from, bounds.size().len() / 500.0, POINTS, &stopped)?;
    let mut far = 0.0f64;
    mesh_samples(from, spacing, AT_ONCE, &stopped, &mut |samples| {
        let parts: Vec<&[solidcraft_geom::compare::Sample]> = samples.chunks(PER_THREAD).collect();
        let read = kernel::map_on_threads(&parts, 16, |part| part.iter().try_fold(0.0f64, |far, s| to.nearest(s.point).map(|(d, _)| far.max(d))));
        for part in read {
            far = far.max(part.flatten()?);
        }
        Some(())
    })?;
    Some(far)
}

/// A mesh the distance of others from it is read against.
pub struct Source {
    mesh: Mesh,
    tree: TriangleTree,
}

impl Source {
    pub fn new(positions: &[Vec3], triangles: &[[u32; 3]]) -> Self {
        let mesh = mesh_of(positions, triangles);
        Source { tree: TriangleTree::new(&mesh), mesh }
    }

    /// How far the surfaces of this mesh and `other` stray from each other at most, read both
    /// ways; `None` when either has no triangle, or once the work is stopped.
    pub fn strays(&self, other: (&[Vec3], &[[u32; 3]])) -> Option<f64> {
        let other = mesh_of(other.0, other.1);
        let there = one_way(&other, &self.tree)?;
        let back = one_way(&self.mesh, &TriangleTree::new(&other))?;
        Some(there.max(back))
    }
}

/// How much larger (or, below 0, smaller) the volume of `reduced` is, as a share of the source's:
/// `None` unless both are closed meshes that hold a volume.
pub fn volume_change(source: &Body, reduced: &Body) -> Option<f64> {
    if !source.is_closed_mesh() || !reduced.is_closed_mesh() {
        return None;
    }
    let of = |b: &Body| b.triangle_mesh().and_then(|(p, t)| cad_geom::mass::closed_surface_volume(p, t)).map(|(volume, _)| volume);
    let (was, is) = (of(source)?, of(reduced)?);
    Some((is - was) / was.abs()).filter(|share| share.is_finite())
}

/// What a reduction whose volume changed noticeably says about it.
pub fn volume_note(source: &Body, reduced: &Body) -> Option<String> {
    let share = volume_change(source, reduced).filter(|share| share.abs() > SAID_VOLUME_CHANGE)?;
    let way = if share > 0.0 { "larger" } else { "smaller" };
    Some(format!("the volume is {:.1} % {way} than the original's: keep more triangles, or set a largest distance", share.abs() * 100.0))
}

/// `source` reduced to `target` triangles, or to as few more as keep it within `most` (mm) of the
/// source. `reduce` makes a reduction to a count.
pub fn reduce_within(
    (positions, triangles): (&[Vec3], &[[u32; 3]]),
    target: usize,
    most: f64,
    reduce: impl Fn(usize) -> kernel::Result<(Body, usize, usize)>,
) -> Result<Reduced, Refused> {
    let source = Source::new(positions, triangles);
    let original = triangles.len();
    // `few` triangles are too few (once tried), `best` keeps within the distance.
    let (mut few, mut best) = (0usize, None::<Reduced>);
    let mut count = target;
    for _ in 0..TRIES {
        let (body, made, removed_degenerate) = reduce(count)?;
        let distance = if made < original { body.triangle_mesh().and_then(|m| source.strays(m)) } else { None };
        if stopped() {
            return Err(kernel::KernelError::Stopped("mesh reduction: cancelled".into()).into());
        }
        match distance {
            Some(d) if d <= most => {
                if made < best.as_ref().map_or(original, |b| b.count) {
                    best = Some(Reduced { body, count: made, removed_degenerate, distance: d, limited: count != target });
                }
                if count == target {
                    break;
                }
                // The reducer may stop above the count: every count up to there gives this mesh.
                few = few.max(if made > count { count } else { few });
            }
            _ => few = few.max(count).max(made.min(original)),
        }
        let many = best.as_ref().map_or(original, |b| b.count);
        if many <= few + 1 || many as f64 <= few as f64 * NEAR_ENOUGH {
            break;
        }
        // The distance of a curved surface from its facets goes down as their number goes up, so
        // the last one tells about how many are needed; a guess outside what is left to try is
        // halved instead, by ratio.
        let (low, high) = (few as f64 * NEAR_ENOUGH.sqrt(), many as f64 / NEAR_ENOUGH.sqrt());
        let guess = distance.map(|d| made as f64 * d / most).filter(|guess| *guess > low && *guess < high);
        count = (guess.unwrap_or_else(|| (few as f64 * many as f64).sqrt()) as usize).clamp(few + 1, many - 1);
    }
    best.ok_or(Refused::NoneWithin)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of `n` × `n` squares over 10 × 10 mm, bent to a parabola of the given height.
    fn sheet(n: u32, height: f64) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let at = |i: u32| f64::from(i) / f64::from(n);
        let points = (0..=n).flat_map(|j| (0..=n).map(move |i| (i, j))).map(|(i, j)| {
            let x = at(i);
            Vec3::new(10.0 * x, 10.0 * at(j), 4.0 * height * x * (1.0 - x))
        });
        let corner = |i: u32, j: u32| j * (n + 1) + i;
        let triangles = (0..n).flat_map(|j| (0..n).map(move |i| (i, j))).flat_map(|(i, j)| {
            let [a, b, c, d] = [corner(i, j), corner(i + 1, j), corner(i + 1, j + 1), corner(i, j + 1)];
            [[a, b, c], [a, c, d]]
        });
        (points.collect(), triangles.collect())
    }

    #[test]
    fn the_distance_is_read_both_ways() {
        let (fine, flat) = (sheet(40, 1.0), sheet(1, 0.0));
        // The top of the bend is 1 mm above the flat sheet, and the flat sheet's middle lies
        // closer than that to the bend's sides, never 0.
        let source = Source::new(&fine.0, &fine.1);
        let d = source.strays((&flat.0, &flat.1)).unwrap();
        assert!((d - 1.0).abs() < 1e-9, "{d}");
        // A sheet is nowhere off itself, to the rounding of the nearest points.
        let same = source.strays((&fine.0, &fine.1)).unwrap();
        assert!(same.abs() < 1e-9, "{same}");
        // The other way round it is the same.
        let back = Source::new(&flat.0, &flat.1).strays((&fine.0, &fine.1)).unwrap();
        assert!((back - d).abs() < 1e-9, "{back}");
    }

    #[test]
    fn hostile_meshes_give_no_distance() {
        let source = Source::new(&[Vec3::new(f64::NAN, 0.0, 0.0); 3], &[[0, 1, 2], [7, 8, 9]]);
        let (points, triangles) = sheet(2, 1.0);
        assert!(source.strays((&points, &triangles)).is_none());
        assert!(Source::new(&points, &triangles).strays((&[], &[])).is_none_or(|d| d.is_finite()));
    }
}
