//! The point a cut places each inner loop of a face by, kept from one split of the face to the
//! next (not upstream, tangency-labs/solidcraft#35333).
//!
//! Every edge that splits a face asks of each other inner loop which side it lies on, by one
//! point of its first edge. A pattern of `n` holes splits its plate for every rim, so each of
//! the `n` rims had its point worked out `n` times. [`LoopSamples`] remembers the point and
//! tolerance for as long as the loop starts at the same edge use and neither that edge use nor
//! its edge was written ([`Arena::unwritten_since`](crate::topology::Arena)). So it is always
//! the point that working it out again would give. Off with
//! [`Kernel::memoize_curve_caches`](crate::kernel::Kernel).

use crate::kernel::Kernel;
use crate::math::Point3;
use crate::topology::stamped::Origin;
use crate::topology::{Brep, EdgeId, EdgeuseId, LoopId};

/// Faces with fewer loops than this keep nothing: on them, looking a point up costs about what
/// working it out does.
const FEWEST_LOOPS: usize = 8;

/// The sample points of one B-rep's loops (see the module docs).
#[derive(Default)]
pub(super) struct LoopSamples {
    /// The B-rep value the loops belong to; `None` where nothing is to be kept.
    of: Option<Origin>,
    /// By loop index.
    loops: Vec<Option<LoopSample>>,
}

#[derive(Clone, Copy)]
struct LoopSample {
    /// The edge use the loop starts at, and its edge.
    edgeuse: EdgeuseId,
    edge: EdgeId,
    /// The write counts of the edge use and edge arenas when the point was worked out.
    marks: [u64; 2],
    point: Point3,
    tolerance: f64,
}

impl LoopSamples {
    /// The samples kept for `b`, whose face with `loops` loops is split, taken out of the
    /// kernel until [`Self::put_back`]. An error on the way loses them, which costs time only.
    pub(super) fn take(k: &Kernel, b: &Brep, loops: usize) -> Self {
        if loops < FEWEST_LOOPS || !k.memoize_curve_caches {
            return Self::default();
        }
        let kept = k.caches.loop_samples_memo.borrow_mut().take();
        kept.and_then(|kept| kept.downcast::<Self>().ok())
            .filter(|kept| kept.of.as_ref() == Some(b.origin()))
            .map_or_else(
                || Self {
                    of: Some(b.origin().clone()),
                    loops: Vec::new(),
                },
                |kept| *kept,
            )
    }

    /// Gives the samples back to the kernel for the next split.
    pub(super) fn put_back(self, k: &Kernel) {
        if self.of.is_some() {
            *k.caches.loop_samples_memo.borrow_mut() = Some(Box::new(self));
        }
    }

    /// The point and tolerance of `loop_`, whose loop use starts at `edgeuse` now, if known.
    pub(super) fn get(&self, b: &Brep, loop_: LoopId, edgeuse: EdgeuseId) -> Option<(Point3, f64)> {
        let sample = self.loops.get(loop_.index() as usize)?.as_ref()?;
        let [edgeuses, edges] = sample.marks;
        (sample.edgeuse == edgeuse
            && b.edgeuses().unwritten_since(edgeuse, edgeuses)
            && b.edges().unwritten_since(sample.edge, edges))
        .then_some((sample.point, sample.tolerance))
    }

    /// Remembers the point and tolerance of `loop_`, just worked out on `edge`, the edge of the
    /// edge use the loop starts at.
    pub(super) fn keep(
        &mut self,
        b: &Brep,
        loop_: LoopId,
        (edgeuse, edge): (EdgeuseId, EdgeId),
        (point, tolerance): (Point3, f64),
    ) {
        if self.of.is_none() {
            return;
        }
        let at = loop_.index() as usize;
        if self.loops.len() <= at {
            self.loops.resize(b.loops().slot_count(), None);
        }
        if let Some(slot) = self.loops.get_mut(at) {
            *slot = Some(LoopSample {
                edgeuse,
                edge,
                marks: [b.edgeuses().write_count(), b.edges().write_count()],
                point,
                tolerance,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::{boolean_difference, combine_disjoint_breps};
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    /// A 1 thick plate cut by `n` x `n` pins at once, and the points worked out for it.
    fn holed(k: &mut Kernel, n: u32) -> (Brep, u64) {
        let side = f64::from(n);
        let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), side, side, 1.0).unwrap();
        let mut pins = Vec::new();
        for i in 0..n {
            for j in 0..n {
                let at = Point3::new(f64::from(i) + 0.5, f64::from(j) + 0.5, -1.0);
                pins.push(create_cylinder(k, at, 0.3, 3.0).unwrap());
            }
        }
        let tool = combine_disjoint_breps(k, pins).unwrap();
        k.work_counters.reset();
        let b = boolean_difference(k, plate, tool).unwrap();
        (b, k.work_counters.loop_samples())
    }

    /// Every record of the skeleton and its geometry, printed: floats print so that they read
    /// back the same.
    fn records(b: &Brep) -> [String; 7] {
        [
            format!("{:?}", b.faces()),
            format!("{:?}", b.loops()),
            format!("{:?}", b.edges()),
            format!("{:?}", b.vertices()),
            format!("{:?}", b.faceuses()),
            format!("{:?}", b.loopuses()),
            format!("{:?}", b.edgeuses()),
        ]
    }

    /// tangency-labs/solidcraft#35333: the rims of the holes made so far are not measured again
    /// for each new rim, and the body is the one that measuring them again gives.
    #[test]
    fn a_rim_is_not_measured_again_for_every_later_rim() {
        for n in [4, 7] {
            let rims = u64::from(2 * n * n);
            let (kept, few) = holed(&mut Kernel::default(), n);
            let mut plain = Kernel {
                memoize_curve_caches: false,
                ..Kernel::default()
            };
            let (scanned, many) = holed(&mut plain, n);
            println!("{n} x {n} holes: {few} points kept, {many} otherwise");
            // (a face with fewer than 8 loops keeps nothing: up to 28 points on each side)
            assert!(few <= 2 * rims + 56, "{few} points for {rims} rims");
            assert!(many >= rims * (rims / 2 - 1) / 2, "{many}");
            assert_eq!(records(&kept), records(&scanned));
        }
    }

    /// A sample is known until its edge or edge use is written, the loop starts elsewhere, or
    /// the B-rep is copied.
    #[test]
    fn a_sample_is_known_until_what_it_was_read_from_is_written() {
        let mut k = Kernel::default();
        let (mut b, _) = holed(&mut k, 3);
        let f = b
            .faces()
            .ids()
            .max_by_key(|&f| b.face(f).unwrap().loops.len());
        let loops = b.face(f.unwrap()).unwrap().loops.clone();
        let starts = |b: &Brep, l: LoopId| {
            let eu = crate::topology::loopuse::loop_edgeuses(b, l).unwrap()[0];
            (eu, b.edgeuse(eu).unwrap().edge.unwrap())
        };
        let (l, other) = (loops[1], loops[2]);
        let (at, elsewhere) = (starts(&b, l), starts(&b, other));
        let sample = (Point3::new(1.0, 2.0, 3.0), 1e-5);

        let k = Kernel::default();
        let mut samples = LoopSamples::take(&k, &b, FEWEST_LOOPS);
        let known = |samples: &LoopSamples, b: &Brep| samples.get(b, l, at.0);
        assert_eq!(known(&samples, &b), None);
        samples.keep(&b, l, at, sample);
        assert_eq!(known(&samples, &b), Some(sample));
        assert_eq!(samples.get(&b, l, elsewhere.0), None);
        assert_eq!(samples.get(&b, other, elsewhere.0), None);

        b.edge_mut(elsewhere.1).unwrap().tolerance *= 2.0;
        assert_eq!(known(&samples, &b), Some(sample));
        b.edge_mut(at.1).unwrap().tolerance *= 2.0;
        assert_eq!(known(&samples, &b), None);
        samples.keep(&b, l, at, sample);
        b.edgeuse_mut(at.0).unwrap();
        assert_eq!(known(&samples, &b), None);

        samples.keep(&b, l, at, sample);
        samples.put_back(&k);
        let copy = b.clone_standing_for_self().unwrap();
        let samples = LoopSamples::take(&k, &b, FEWEST_LOOPS);
        assert_eq!(known(&samples, &b), Some(sample));
        samples.put_back(&k);
        assert_eq!(
            known(&LoopSamples::take(&k, &copy, FEWEST_LOOPS), &copy),
            None
        );
        assert!(LoopSamples::take(&k, &b, FEWEST_LOOPS - 1).of.is_none());
    }
}
