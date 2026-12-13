//! Bounded native-face ray proofs over portable B-rep records.
//!
//! A hit needs a certified material witness before every possible different
//! identity. Unsupported and unresolved native faces remain possible blockers.
mod face;
use solidcore::eval::ray_tensor as tensor;

use solidcore_record::brep::Brep;
use std::borrow::Borrow;
use std::sync::OnceLock;
use tensor::{Interval as I, spend};

pub use face::{FaceError, FaceProof, PreparedFace};
pub use tensor::ProofError;

/// The most faces a [`Scene`] holds, the edited record's and its context's together.
pub const MAX_FACES: usize = 8_192;
/// The most context records a [`Scene`] holds beside the edited one.
pub const MAX_CONTEXT: usize = 64;

/// What a ray meets first in a [`Scene`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Front<Owner> {
    /// No face of the scene meets the ray in its interval.
    Miss,
    /// The depth encloses the nearest hit of the proven owner. This can cover
    /// several native patches and does not identify a single native hit point.
    Hit {
        /// The owner of the faces hit.
        owner: Owner,
        /// The enclosure of the hit's ray parameter.
        depth: [f64; 2],
    },
    /// The front native material has no qualified logical owner.
    Foreign {
        /// The enclosure of the hit's ray parameter.
        depth: [f64; 2],
    },
    /// The front material belongs to one of the retained context records.
    Occluded {
        /// The enclosure of the hit's ray parameter.
        depth: [f64; 2],
    },
    /// A face might be hit first but no proof settled which.
    Unresolved,
}

/// Why a [`Scene`] could not be prepared or a ray could not be answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontError {
    /// The ray's origin, direction or interval is not finite, or the interval is empty or
    /// starts behind the origin.
    InvalidRay,
    /// The owners do not match the edited record's faces one to one.
    InvalidOwnerMap,
    /// The scene has more faces or context records than its caps allow.
    GeometryBudget,
    /// A face's proof stopped ([`ProofError`] says why).
    Proof(ProofError),
}

impl From<ProofError> for FrontError {
    fn from(error: ProofError) -> Self {
        Self::Proof(error)
    }
}

type Result<T> = std::result::Result<T, FrontError>;

pub use tensor::ClipDepth;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target<Owner> {
    Owned(Owner),
    Foreign,
    Context,
}

struct Face<Owner> {
    record: usize,
    native: usize,
    target: Target<Owner>,
    bounds: Option<[I; 3]>,
    /// The face's chart and trim (`None`: none the proof reads) and the work
    /// preparing them spent, kept by the first ray that prepares the face.
    prepared: OnceLock<(Option<PreparedFace>, usize)>,
}

struct Candidate<'a, Owner> {
    face: &'a Face<Owner>,
    depth: I,
    possible: bool,
}

struct Ray {
    origin: [f64; 3],
    direction: [f64; 3],
    depth: I,
}

impl Ray {
    fn new(origin: [f64; 3], direction: [f64; 3], interval: [f64; 2]) -> Result<Self> {
        if origin.into_iter().chain(direction).chain(interval).any(|v| !v.is_finite())
            || direction.iter().all(|&d| d == 0.0)
            || interval[0] < 0.0
            || interval[0] >= interval[1]
        {
            return Err(FrontError::InvalidRay);
        }
        Ok(Self { origin, direction, depth: I { lo: interval[0], hi: interval[1] } })
    }

    fn band(&self, bounds: [I; 3]) -> Option<I> {
        tensor::ray_bounds(bounds, self.origin, self.direction, self.depth)
    }
}

/// Native identity and conservative world bounds, reusable across rays. Keep
/// each immutable record with its bounds, either borrowed or shared by `Arc`.
/// A face is prepared for proofs once, by the first ray that needs it.
pub struct Scene<Record, Owner> {
    records: Vec<Record>,
    faces: Vec<Face<Owner>>,
}

impl<Record: Borrow<Brep> + Clone, Owner: Copy + Eq> Scene<Record, Owner> {
    /// `owners` indexes the edited record's native faces. `None` still blocks
    /// a rear pick. Every opaque context record uses the same world frame.
    pub fn prepare(edited: Record, owners: &[Option<Owner>], context: &[Record], work: &mut usize) -> Result<Self> {
        if edited.borrow().faces.len() != owners.len() {
            return Err(FrontError::InvalidOwnerMap);
        }
        if context.len() > MAX_CONTEXT {
            return Err(FrontError::GeometryBudget);
        }
        let count = context
            .iter()
            .try_fold(edited.borrow().faces.len(), |sum, record| sum.checked_add(record.borrow().faces.len()))
            .ok_or(FrontError::GeometryBudget)?;
        if count > MAX_FACES {
            return Err(FrontError::GeometryBudget);
        }
        spend(work, count)?;
        let mut faces = Vec::new();
        faces.try_reserve_exact(count).map_err(|_| ProofError::Allocation)?;
        append(&mut faces, 0, edited.borrow(), |native| owners.get(native).copied().flatten().map_or(Target::Foreign, Target::Owned), work)?;
        for (index, record) in context.iter().enumerate() {
            append(&mut faces, index + 1, record.borrow(), |_| Target::Context, work)?;
        }
        let mut records = Vec::new();
        records.try_reserve_exact(1 + context.len()).map_err(|_| ProofError::Allocation)?;
        records.push(edited);
        records.extend(context.iter().cloned());
        Ok(Self { records, faces })
    }

    /// Query the forward interval of `origin + t * direction`. An incomplete
    /// search returns an error or an unresolved result, including depth ties.
    pub fn front(&self, origin: [f64; 3], direction: [f64; 3], ray_parameter: [f64; 2], work: &mut usize) -> Result<Front<Owner>> {
        let ray = Ray::new(origin, direction, ray_parameter)?;
        let mut candidates = Vec::new();
        candidates.try_reserve_exact(self.faces.len()).map_err(|_| ProofError::Allocation)?;
        for face in &self.faces {
            spend(work, 8)?;
            let depth = face.bounds.map_or(Some(ray.depth), |bounds| ray.band(bounds));
            if let Some(depth) = depth {
                candidates.push(Candidate { face, depth, possible: true });
            }
        }
        let sort_cost = usize::BITS - candidates.len().leading_zeros();
        spend(work, candidates.len() * (sort_cost as usize + 1))?;
        candidates.sort_unstable_by(|a, b| a.depth.lo.total_cmp(&b.depth.lo));
        choose(&self.records, &mut candidates, &ray, work)
    }
}

fn append<Owner>(faces: &mut Vec<Face<Owner>>, index: usize, record: &Brep, target: impl Fn(usize) -> Target<Owner>, work: &mut usize) -> Result<()> {
    for (native, face) in record.faces.iter().enumerate() {
        let bounds = qualified(face::world_bounds(face, work))?;
        faces.push(Face { record: index, native, target: target(native), bounds, prepared: OnceLock::new() });
    }
    Ok(())
}

fn qualified<T>(outcome: std::result::Result<T, FaceError>) -> Result<Option<T>> {
    match outcome {
        Ok(value) => Ok(Some(value)),
        Err(FaceError::Proof(error @ (ProofError::WorkExhausted | ProofError::Allocation | ProofError::InvalidRay))) => Err(error.into()),
        Err(_) => Ok(None),
    }
}

/// The face's preparation, made once per scene. It depends only on the record,
/// so a later ray is charged the work it cost and gets the same value. A ray
/// with less work left prepares again, to stop exactly where it always did.
fn prepared<'a, Owner>(record: &Brep, face: &'a Face<Owner>, work: &mut usize) -> Result<Option<&'a PreparedFace>> {
    if let Some((kept, cost)) = face.prepared.get().filter(|(_, cost)| *cost <= *work) {
        spend(work, *cost)?;
        return Ok(kept.as_ref());
    }
    let before = *work;
    #[cfg(test)]
    tests::PREPARES.with(|count| count.set(count.get() + 1));
    let fresh = qualified(PreparedFace::prepare(record, face.native, work))?;
    let cost = before.saturating_sub(*work);
    Ok(face.prepared.get_or_init(|| (fresh, cost)).0.as_ref())
}

fn choose<Record: Borrow<Brep>, Owner: Copy + Eq>(
    records: &[Record],
    candidates: &mut [Candidate<'_, Owner>],
    ray: &Ray,
    work: &mut usize,
) -> Result<Front<Owner>> {
    let mut best: Option<(Target<Owner>, f64)> = None;
    for candidate in candidates.iter_mut() {
        spend(work, 1)?;
        if best.is_some_and(|(_, upper)| upper < candidate.depth.lo) {
            break;
        }
        let record = records.get(candidate.face.record).ok_or(FrontError::InvalidOwnerMap)?.borrow();
        let Some(face) = prepared(record, candidate.face, work)? else { continue };
        let proof = qualified(face.prove(ray.origin, ray.direction, ray.depth.pair(), work))?;
        let witness = match proof {
            Some(FaceProof::Miss) => {
                candidate.possible = false;
                continue;
            }
            Some(FaceProof::Unique { depth: [lo, hi], .. }) => candidate.depth.intersect(I { lo, hi }),
            // Multiple proves existence even when no one depth enclosure was
            // returned. The surface's complete ray band remains valid for all.
            Some(FaceProof::Multiple) => Some(candidate.depth),
            Some(FaceProof::Unresolved) | None => None,
        };
        if let Some(depth) = witness {
            candidate.depth = depth;
            if best.is_none_or(|(_, old)| depth.hi < old) {
                best = Some((candidate.face.target, depth.hi));
            }
        }
    }

    spend(work, candidates.len())?;
    let Some((front, upper)) = best else {
        return Ok(if candidates.iter().any(|c| c.possible) { Front::Unresolved } else { Front::Miss });
    };
    let mut lower = upper;
    for candidate in candidates.iter().filter(|c| c.possible) {
        if candidate.face.target == front {
            lower = lower.min(candidate.depth.lo);
        } else if candidate.depth.lo <= upper {
            // Different native ownership or context can tie or win. Do not
            // resolve overlapping intervals by native order or owner number.
            return Ok(Front::Unresolved);
        }
    }
    let depth = [lower, upper];
    Ok(match front {
        Target::Owned(owner) => Front::Hit { owner, depth },
        Target::Foreign => Front::Foreign { depth },
        Target::Context => Front::Occluded { depth },
    })
}

#[cfg(test)]
mod tests {
    //! The scene's faces are prepared once (#28660). The old query is the same scene with its
    //! preparations cleared before every ray: each ray then prepares its candidates anew.
    use super::*;
    use crate::fixtures::fixture;
    use std::cell::Cell;

    thread_local! {
        /// `PreparedFace::prepare` calls the queries on this thread made.
        pub(super) static PREPARES: Cell<usize> = const { Cell::new(0) };
    }

    /// The viewport's budget for one ray (`face_pick`'s `RAY_WORK`).
    const WORK: usize = 8_000_000;
    /// An engraved block: 459 faces, planes and splines, whose text trims have 2,526 edge uses.
    const TEXT: &str = "rig_tapered_text_cut_over_block_edge";

    type Probe = ([f64; 3], [f64; 3], [f64; 2]);

    fn scene(name: &str) -> Scene<Brep, usize> {
        let record = fixture(name);
        let owners: Vec<_> = (0..record.faces.len()).map(|face| (face % 5 != 4).then_some(face / 2)).collect();
        Scene::prepare(record, &owners, &[], &mut { WORK }).unwrap()
    }

    /// The old query: no face prepared before the ray.
    fn uncached(scene: &mut Scene<Brep, usize>, (origin, direction, range): Probe, work: &mut usize) -> Result<Front<usize>> {
        for face in &mut scene.faces {
            face.prepared = OnceLock::new();
        }
        scene.front(origin, direction, range, work)
    }

    /// A grid of rays down each axis over the scene's box, its edges included, then seeded rays
    /// from outside the box through a point in it.
    fn rays(scene: &Scene<Brep, usize>, n: usize) -> Vec<Probe> {
        let boxes: Vec<[I; 3]> = scene.faces.iter().filter_map(|face| face.bounds).collect();
        let lo: [f64; 3] = std::array::from_fn(|a| boxes.iter().map(|b| b[a].lo).fold(f64::INFINITY, f64::min));
        let hi: [f64; 3] = std::array::from_fn(|a| boxes.iter().map(|b| b[a].hi).fold(f64::NEG_INFINITY, f64::max));
        let size = (0..3).map(|a| hi[a] - lo[a]).fold(1.0, f64::max);
        let at = |a: usize, k: usize| lo[a] + (hi[a] - lo[a]) * k as f64 / n as f64;
        let mut probes = Vec::new();
        for a in 0..3 {
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            for (i, j) in (0..=n).flat_map(|i| (0..=n).map(move |j| (i, j))) {
                let mut origin = [0.0; 3];
                (origin[a], origin[b], origin[c]) = (lo[a] - 1.0, at(b, i), at(c, j));
                let mut direction = [0.0; 3];
                direction[a] = 1.0;
                probes.push((origin, direction, [0.0, 3.0 * size]));
            }
        }
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1_u64 << 53) as f64
        };
        for _ in 0..4 * n {
            let target: [f64; 3] = std::array::from_fn(|a| lo[a] + (hi[a] - lo[a]) * next());
            let direction: [f64; 3] = std::array::from_fn(|_| next() - 0.5);
            probes.push((std::array::from_fn(|a| target[a] - 2.0 * size * direction[a]), direction, [0.0, 4.0 * size]));
        }
        probes
    }

    fn answer(outcome: &Result<Front<usize>>) -> String {
        // Debug prints each depth's shortest round-trip digits: equal strings are equal bits.
        format!("{outcome:?}")
    }

    #[test]
    fn prepared_faces_answer_every_ray_as_the_old_query() {
        for name in ["box_with_filleted_top", "plate_with_holes_touching_at_points", "smlib_coil_lower_half", TEXT] {
            let (mut old, new) = (scene(name), scene(name));
            let probes = rays(&new, 6);
            for pass in 0..2 {
                for &probe in &probes {
                    let (mut a, mut b) = (WORK, WORK);
                    let before = uncached(&mut old, probe, &mut a);
                    let after = new.front(probe.0, probe.1, probe.2, &mut b);
                    assert_eq!(answer(&before), answer(&after), "{name}, pass {pass}, {probe:?}");
                    assert_eq!(a, b, "{name}, pass {pass}, {probe:?}: the work left");
                }
            }
        }
    }

    #[test]
    fn every_short_budget_stops_where_the_old_query_stops() {
        for name in ["box_2x3x4", "box_with_filleted_top"] {
            let (mut old, new) = (scene(name), scene(name));
            for probe in rays(&new, 1) {
                let mut left = WORK;
                let full = answer(&uncached(&mut old, probe, &mut left));
                assert_eq!(full, answer(&new.front(probe.0, probe.1, probe.2, &mut { WORK })), "{name}, {probe:?}");
                // Budgets up to the ray's whole cost (every one below 5,000), with the scene's
                // faces prepared: a cached preparation meets less, as much and more work left.
                let need = WORK - left;
                for budget in (0..=need + 1).step_by((need / 5_000).max(1)).chain(need.saturating_sub(64)..=need + 1) {
                    let (mut a, mut b) = (budget, budget);
                    let before = uncached(&mut old, probe, &mut a);
                    let after = new.front(probe.0, probe.1, probe.2, &mut b);
                    assert_eq!(answer(&before), answer(&after), "{name}, budget {budget}, {probe:?}");
                    assert_eq!(a, b, "{name}, budget {budget}, {probe:?}: the work left");
                }
            }
        }
    }

    #[test]
    fn rays_on_one_scene_prepare_each_face_once() {
        let (mut old, new) = (scene(TEXT), scene(TEXT));
        let probes = rays(&new, 6);
        let prepares = |query: &mut dyn FnMut(Probe)| {
            PREPARES.with(|count| count.set(0));
            for _ in 0..4 {
                for &probe in &probes {
                    query(probe);
                }
            }
            PREPARES.with(Cell::get)
        };
        let before = prepares(&mut |probe| {
            let _ = uncached(&mut old, probe, &mut { WORK });
        });
        let after = prepares(&mut |probe| {
            let _ = new.front(probe.0, probe.1, probe.2, &mut { WORK });
        });
        let prepared = new.faces.iter().filter(|face| face.prepared.get().is_some()).count();
        println!("{TEXT}: {} rays x 4, PreparedFace::prepare {before} -> {after} ({prepared} faces of {})", probes.len(), new.faces.len());
        assert_eq!(after, prepared);
        assert!(after > 0 && before >= 4 * after, "{before} -> {after}");
    }

    #[test]
    #[ignore = "timing: cargo test --profile goldens -p solidcore-tess --lib ray::tests::bench -- --ignored --nocapture"]
    fn bench_rays_on_a_prepared_scene() {
        println!("| scene | faces | rays | old us/ray median (range) | new us/ray median (range) | old/new | prepares per ray old -> new |");
        for name in [TEXT, "smlib_coil_lower_half", "plate_with_holes_touching_at_points"] {
            let (mut old, new) = (scene(name), scene(name));
            let probes = rays(&new, 12);
            let per_ray = |seconds: f64| 1e6 * seconds / probes.len() as f64;
            let mut first = 0;
            let mut times = [Vec::new(), Vec::new()];
            for round in 0..9 {
                for side in [round % 2, 1 - round % 2] {
                    PREPARES.with(|count| count.set(0));
                    let start = std::time::Instant::now();
                    for &probe in &probes {
                        let outcome = if side == 0 { uncached(&mut old, probe, &mut { WORK }) } else { new.front(probe.0, probe.1, probe.2, &mut { WORK }) };
                        let _ = std::hint::black_box(outcome);
                    }
                    let elapsed = per_ray(start.elapsed().as_secs_f64());
                    if round == 0 && side == 1 {
                        first = PREPARES.with(Cell::get);
                        println!("{name}: first pass of the new query (faces prepared once): {elapsed:.1} us/ray");
                        continue;
                    }
                    times[side].push(elapsed);
                }
            }
            PREPARES.with(|count| count.set(0));
            for &probe in &probes {
                let _ = uncached(&mut old, probe, &mut { WORK });
            }
            let old_prepares = PREPARES.with(Cell::get);
            let [old_times, new_times] = times.map(|mut t| {
                t.sort_by(f64::total_cmp);
                (t[t.len() / 2], t[0], t[t.len() - 1])
            });
            println!(
                "| {name} | {} | {} | {:.1} ({:.1}-{:.1}) | {:.1} ({:.1}-{:.1}) | {:.2} | {:.2} -> 0 (first pass {:.2}) |",
                new.faces.len(),
                probes.len(),
                old_times.0,
                old_times.1,
                old_times.2,
                new_times.0,
                new_times.1,
                new_times.2,
                old_times.0 / new_times.0,
                old_prepares as f64 / probes.len() as f64,
                first as f64 / probes.len() as f64,
            );
        }
    }
}
