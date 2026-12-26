//! The loops of a face whose UV trim curves are known to meet, and the boxes of those
//! curves (not upstream).
//!
//! A Boolean asks for a face's trim domain ([`super::p1::UvDomainFromTrim`]) after every
//! split of the face. A split writes to the loops it cuts and to no other, so a plate with
//! `n` holes had its `n` rims evaluated again for each hole. [`KeptLoops`] remembers what a
//! loop gave, for as long as the arenas show no write to any record the answer was read
//! from ([`Arena::unwritten_since`](crate::topology::Arena)): its loop use, its edge uses,
//! the edge uses that hold their trim curves, and its edges.
//!
//! Only a loop with nothing to mend is remembered: every edge use has its trim curve, and
//! each starts where the one before ends. `CreateUVTrimCurves` changes nothing on such a
//! loop, so passing over it leaves the B-rep as walking it would.

use crate::geom::extent2d::Extent2d;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::stamped::Origin;
use crate::topology::{Brep, EdgeId, EdgeuseId, LoopuseId, VertexuseId};

/// What the loops of one B-rep gave when they were last walked (see the module docs).
#[derive(Debug, Default)]
pub(crate) struct KeptLoops {
    /// The B-rep value the loops belong to.
    of: Option<Origin>,
    /// By loop use index.
    loops: Vec<Option<KeptLoop>>,
}

#[derive(Debug)]
struct KeptLoop {
    /// The write counts of the loop use, edge use and edge arenas when the loop was walked.
    marks: [u64; 3],
    /// Its edge uses, in walk order.
    uses: Vec<KeptUse>,
    /// The boxes of their trim curves, in the same order, once worked out.
    boxes: Option<Vec<Extent2d>>,
}

#[derive(Debug)]
struct KeptUse {
    edgeuse: EdgeuseId,
    edge: EdgeId,
    vertexuse: VertexuseId,
    /// The edge use whose trim curve `edgeuse` reads, when it holds none itself.
    mate: Option<EdgeuseId>,
}

impl KeptLoop {
    /// Whether nothing the loop was read from has been written since.
    fn stands(&self, b: &Brep, lu: LoopuseId) -> bool {
        let [loopuses, edgeuses, edges] = self.marks;
        b.loopuses().unwritten_since(lu, loopuses)
            && self.uses.iter().all(|u| {
                b.edgeuses().unwritten_since(u.edgeuse, edgeuses)
                    && b.edges().unwritten_since(u.edge, edges)
                    && u.mate.is_none_or(|mate| {
                        // (which edge use is the mate also depends on the edge's first one)
                        b.edgeuses().unwritten_since(mate, edgeuses)
                            && eu1::mate(b, u.edgeuse).is_ok_and(|now| now == Some(mate))
                    })
                    && has_vertex(b, u.vertexuse)
            })
    }
}

/// Whether the vertex use and its vertex exist. The walk reads no more of them, so a write
/// to either (a tolerance, a gap) does not matter.
fn has_vertex(b: &Brep, vu: VertexuseId) -> bool {
    b.vertexuses()
        .get(vu)
        .and_then(|vu| vu.vertex)
        .is_some_and(|v| b.vertices().get(v).is_some())
}

impl KeptLoops {
    fn get(&self, b: &Brep, lu: LoopuseId) -> Option<&KeptLoop> {
        if self.of.as_ref() != Some(b.origin()) {
            return None;
        }
        let kept = self.loops.get(lu.index() as usize)?.as_ref()?;
        kept.stands(b, lu).then_some(kept)
    }

    /// Whether the loop use `lu` of `b` is known to need no trim curve made or mended.
    pub(crate) fn holds(&self, b: &Brep, lu: LoopuseId) -> bool {
        self.get(b, lu).is_some()
    }

    /// The boxes of the trim curves of `lu`'s edge uses in walk order, if they are known.
    pub(crate) fn boxes(&self, b: &Brep, lu: LoopuseId) -> Option<impl Iterator<Item = &Extent2d>> {
        Some(self.get(b, lu)?.boxes.as_ref()?.iter())
    }

    /// Remembers that the loop of `lu`, just walked as `edgeuses`, needs no trim curve made
    /// or mended. A loop with a part missing is not remembered.
    pub(crate) fn keep(&mut self, b: &Brep, lu: LoopuseId, edgeuses: &[EdgeuseId]) {
        let kept_use = |&edgeuse: &EdgeuseId| {
            let record = b.edgeuses().get(edgeuse)?;
            let Ok((Some(_), Some(holder))) = eu1::uv_trim_curve(b, edgeuse) else {
                return None;
            };
            Some(KeptUse {
                edgeuse,
                edge: record.edge?,
                vertexuse: record.vertexuse?,
                mate: (holder != edgeuse).then_some(holder),
            })
        };
        let Some(uses) = edgeuses.iter().map(kept_use).collect::<Option<Vec<_>>>() else {
            return;
        };
        if self.of.as_ref() != Some(b.origin()) {
            self.of = Some(b.origin().clone());
            self.loops.clear();
        }
        let at = lu.index() as usize;
        if self.loops.len() <= at {
            self.loops.resize_with(b.loopuses().slot_count(), || None);
        }
        if let Some(slot) = self.loops.get_mut(at) {
            *slot = Some(KeptLoop {
                marks: [
                    b.loopuses().write_count(),
                    b.edgeuses().write_count(),
                    b.edges().write_count(),
                ],
                uses,
                boxes: None,
            });
        }
    }

    /// Remembers the boxes of the trim curves of `lu`'s edge uses, in walk order, if the
    /// loop is still as it was kept.
    pub(crate) fn set_boxes(&mut self, b: &Brep, lu: LoopuseId, boxes: Vec<Extent2d>) {
        if !self.holds(b, lu) {
            return;
        }
        if let Some(Some(kept)) = self.loops.get_mut(lu.index() as usize) {
            kept.boxes = Some(boxes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::kernel::Kernel;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::topology::face::p1::{
        calculate_uv_domain_from_uv_trim_curves, uv_domain_from_uv_trim_curves_keeping,
        UvDomainFromTrim,
    };
    use crate::topology::face::p4::upward_loopuses;
    use crate::topology::FaceId;

    /// A 6 x 2 x 1 plate with three holes of radius 0.5 through it, and one of the two faces
    /// they pass through.
    fn plate_with_three_holes(k: &mut Kernel) -> (Brep, FaceId) {
        let mut b = create_box(k, Point3::new(0.0, 0.0, 0.0), 6.0, 2.0, 1.0).unwrap();
        for x in [1.0, 3.0, 5.0] {
            let pin = create_cylinder(k, Point3::new(x, 1.0, -1.0), 0.5, 3.0).unwrap();
            b = boolean_difference(k, b, pin).unwrap();
        }
        let holed = |f: &FaceId| upward_loopuses(&b, *f, false, None).unwrap().len() == 4;
        let f = b.faces().ids().find(holed).unwrap();
        (b, f)
    }

    fn domain(k: &Kernel, b: &mut Brep, f: FaceId, kept: &mut KeptLoops) -> [u64; 4] {
        let mut out = UvDomainFromTrim {
            domain: Extent2d::new(),
            max_uv_loop_gap: 0.0,
            second_max_uv_loop_gap: 0.0,
        };
        uv_domain_from_uv_trim_curves_keeping(k, b, f, true, false, false, &mut out, Some(kept))
            .unwrap();
        bits(out.domain)
    }

    fn bits(d: Extent2d) -> [u64; 4] {
        let (u, v) = (d.u_interval(), d.v_interval());
        [u.min(), u.max(), v.min(), v.max()].map(f64::to_bits)
    }

    /// tangency-labs/solidcraft#35333: once a face's domain was worked out, every loop is
    /// known; a write to one loop's trim curve makes that loop alone unknown, and the next
    /// domain is the one the new curve gives.
    #[test]
    fn a_write_to_one_loop_leaves_the_others_known() {
        let mut k = Kernel::default();
        let (mut b, f) = plate_with_three_holes(&mut k);
        let loops = upward_loopuses(&b, f, false, None).unwrap();
        let mut kept = KeptLoops::default();
        let known = |kept: &KeptLoops, b: &Brep| -> Vec<bool> {
            loops
                .iter()
                .map(|&lu| kept.boxes(b, lu).is_some())
                .collect()
        };
        assert_eq!(known(&kept, &b), [false; 4]);
        let first = domain(&k, &mut b, f, &mut kept);
        assert_eq!(known(&kept, &b), [true; 4]);
        assert_eq!(domain(&k, &mut b, f, &mut kept), first);
        let plain = calculate_uv_domain_from_uv_trim_curves(&k, &mut b, f, true, false, false);
        assert_eq!(bits(plain.unwrap().domain), first);

        // the outer loop gets the trim curves of a plate moved by (10, 20) in the plane
        let moved = eu1::loopuse_edgeuses(&b, loops[0]).unwrap();
        for eu in moved {
            let holder = eu1::uv_trim_curve(&b, eu).unwrap().1.unwrap();
            let trim = b.edgeuse_mut(holder).unwrap().uv_trim_curve.as_mut();
            let by = Axis2Placement::new(Vec3::new(10.0, 20.0, 0.0), Vec3::X, Vec3::Y);
            trim.unwrap().transform(&k, &by, None).unwrap();
        }
        assert_eq!(known(&kept, &b), [false, true, true, true]);
        let second = domain(&k, &mut b, f, &mut kept);
        assert_ne!(second, first);
        assert_eq!(known(&kept, &b), [true; 4]);
        let plain = calculate_uv_domain_from_uv_trim_curves(&k, &mut b, f, true, false, false);
        assert_eq!(bits(plain.unwrap().domain), second);

        // a copy is another B-rep: nothing is known of it
        assert_eq!(
            known(&kept, &b.clone_standing_for_self().unwrap()),
            [false; 4]
        );
    }

    /// What is written, whether the loop stays known, and the write.
    type Write<'a> = (&'a str, bool, &'a dyn Fn(&mut Brep));

    /// Every record a loop is read from ends what is known of it when it is written, removed
    /// or replaced; a record it is not read from does not.
    #[test]
    fn every_record_of_a_loop_is_watched() {
        let mut k = Kernel::default();
        let (mut b, f) = plate_with_three_holes(&mut k);
        let lu = upward_loopuses(&b, f, false, None).unwrap()[1];
        let eu = eu1::loopuse_edgeuses(&b, lu).unwrap()[0];
        let holder = eu1::uv_trim_curve(&b, eu).unwrap().1.unwrap();
        let record = b.edgeuse(eu).unwrap();
        let (edge, vu) = (record.edge.unwrap(), record.vertexuse.unwrap());
        let vertex = b.vertexuse(vu).unwrap().vertex.unwrap();
        let mut kept = KeptLoops::default();
        let writes: [Write<'_>; 6] = [
            ("loop use", false, &|b| {
                b.loopuse_mut(lu).unwrap();
            }),
            ("edge use", false, &|b| {
                b.edgeuse_mut(eu).unwrap();
            }),
            ("trim", false, &|b| {
                b.edgeuse_mut(holder).unwrap();
            }),
            ("edge", false, &|b| {
                b.edge_mut(edge).unwrap();
            }),
            ("vertex", true, &|b| {
                b.vertex_mut(vertex).unwrap();
            }),
            ("face", true, &|b| {
                b.face_mut(f).unwrap();
            }),
        ];
        for (what, stays, write) in writes {
            domain(&k, &mut b, f, &mut kept);
            assert!(kept.holds(&b, lu), "{what}");
            write(&mut b);
            assert_eq!(kept.holds(&b, lu), stays, "{what}");
        }
        domain(&k, &mut b, f, &mut kept);
        b.remove_vertex_record(vertex).unwrap();
        assert!(!kept.holds(&b, lu));
    }
}
