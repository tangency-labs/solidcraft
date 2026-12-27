//! The display plans of faces planned lately, for a body planned again after a change to a few of
//! its faces ([`crate::plan_reusing`]).
//!
//! A face's plan is a pure function of what the planner hands it: the surface, the boundary's
//! nodes in (u, v) and in space, the face's size and the body's rules. All of those numbers are
//! the key ([`key`]), compared bit for bit, so a face that changed at all (its trims, a node its
//! neighbour asked for on a shared edge, the tolerance) is planned, and a plan found is the one
//! planning would give. The shared edge nodes are in the key, so a face found meets a new one
//! beside it at the same points.
//!
//! A curved face small beside its body asks for a side that is a share of the body's extent, which
//! every change to the body moves in its last digits: such a face is planned again. Flat faces,
//! where a body with many holes spends its planning, and faces sized by their own radius are found.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use solidcore::Vec3;
use solidcore::eval::plan::EvalSurface;

use crate::mesher::{poles, seam, size};
use crate::{FacePlan, PlanStats};

/// 8-byte numbers one generation of a memo holds before the next begins: 16 MiB, two kept.
const MOST_NUMBERS: usize = 2 << 20;

type Plans = BTreeMap<Vec<u64>, Arc<(FacePlan, PlanStats)>>;

/// The plans of faces lately planned by [`crate::plan_reusing`], at most about 32 MiB of them, the
/// longest unused going first.
#[derive(Debug, Default)]
pub struct FaceMemo {
    kept: Mutex<Kept>,
    /// Faces looked for and not found, for the tests.
    #[cfg(test)]
    pub(crate) missed: std::sync::atomic::AtomicUsize,
}

#[derive(Debug, Default)]
struct Kept {
    /// The plans used since this generation began, and those of the one before not used since.
    recent: Plans,
    before: Plans,
    /// Numbers `recent` holds.
    numbers: usize,
}

impl Kept {
    fn keep(&mut self, key: Vec<u64>, made: Arc<(FacePlan, PlanStats)>) {
        let plan = &made.0;
        let numbers =
            key.len() + 2 * plan.uv.len() + 3 * plan.fixed.len() + 2 * plan.triangles.len();
        if numbers > MOST_NUMBERS / 4 {
            return;
        }
        if self.numbers + numbers > MOST_NUMBERS {
            self.before = std::mem::take(&mut self.recent);
            self.numbers = 0;
        }
        self.numbers += numbers;
        self.recent.insert(key, made);
    }
}

impl FaceMemo {
    /// An empty memo.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            kept: Mutex::new(Kept {
                recent: BTreeMap::new(),
                before: BTreeMap::new(),
                numbers: 0,
            }),
            #[cfg(test)]
            missed: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The plan kept under `key`, as it was made for the face it was made for.
    pub(crate) fn get(&self, key: &[u64]) -> Option<Arc<(FacePlan, PlanStats)>> {
        let mut kept = self.lock();
        if let Some(found) = kept.recent.get(key) {
            return Some(found.clone());
        }
        if let Some((key, found)) = kept.before.remove_entry(key) {
            kept.keep(key, found.clone());
            return Some(found);
        }
        #[cfg(test)]
        self.missed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        None
    }

    /// Keeps a face's plan under its key. One whose stats name the face (filled leniently, over the
    /// tolerance) is planned each time, so it is reported each time.
    pub(crate) fn keep(&self, key: Vec<u64>, plan: &FacePlan, stats: &PlanStats) {
        let counts = PlanStats {
            planar: stats.planar,
            structured: stats.structured,
            delaunay: stats.delaunay,
            ..PlanStats::default()
        };
        if *stats == counts {
            self.lock().keep(key, Arc::new((plan.clone(), counts)));
        }
    }
}

/// A list after its length, so no two inputs read alike.
fn list(key: &mut Vec<u64>, numbers: &[f64]) {
    key.push(numbers.len() as u64);
    key.extend(numbers.iter().map(|x| x.to_bits()));
}

fn points(key: &mut Vec<u64>, points: &[Vec3]) {
    key.push(points.len() as u64);
    key.extend(
        points
            .iter()
            .flat_map(|p| [p.x, p.y, p.z])
            .map(f64::to_bits),
    );
}

/// Everything the planner reads of one face for the display: its boundary `loops`, the nodes of its
/// edges straight in (u, v) (`lines`), its surface with the tolerance its poles are told within,
/// its pole `reach`, its `size` and the body's `rules` (their longest side is in the face's size
/// already, and read nowhere else), whether it is used `forward`, and whether it may still ask for
/// its sides to be split.
#[allow(clippy::too_many_arguments)] // the planner's own inputs of one face
pub(crate) fn key(
    loops: &[seam::Loop],
    lines: &[Vec<Vec3>],
    surface: &poles::Face,
    reach: f64,
    size: (f64, [f64; 2]),
    rules: &size::Rules,
    forward: bool,
    may_split: bool,
) -> Vec<u64> {
    let mut key = Vec::new();
    key.push(loops.len() as u64);
    for l in loops {
        points(&mut key, &l.pts);
        list(&mut key, l.uv.as_flattened());
    }
    key.push(lines.len() as u64);
    for line in lines {
        points(&mut key, line);
    }
    let (h, [su, sv]) = size;
    list(
        &mut key,
        &[surface.tolerance(), reach, h, su, sv, rules.tol],
    );
    list(
        &mut key,
        &rules.turn.map_or_else(Vec::new, |t| vec![t.angle, t.floor]),
    );
    key.extend([u64::from(forward), u64::from(may_split)]);
    match &**surface {
        EvalSurface::Plane { origin, du, dv } => {
            key.push(0);
            for v in [origin, du, dv] {
                list(&mut key, &[v.x, v.y, v.z]);
            }
        }
        EvalSurface::Nurbs {
            degree,
            knots,
            count,
            ctrl,
            closed,
        } => {
            key.push(1);
            key.extend(degree.iter().chain(count).map(|&n| n as u64));
            key.extend(closed.map(u64::from));
            for k in knots {
                list(&mut key, k);
            }
            list(&mut key, ctrl.as_flattened());
        }
        EvalSurface::Revolved {
            profile,
            origin,
            axis,
            transform,
            swap,
        } => {
            key.extend([2, profile.degree as u64, u64::from(*swap)]);
            list(&mut key, &profile.knots);
            list(&mut key, profile.ctrl.as_flattened());
            for v in [origin, axis] {
                list(&mut key, &[v.x, v.y, v.z]);
            }
            list(&mut key, transform.as_flattened());
        }
    }
    key
}
