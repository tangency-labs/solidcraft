//! Temporary, for CI runs of #37808 and never to be merged: the lines
//! [`crate::probe37808`] prints of the proto vertices.

use super::{
    curve_of, exactly_placed, find_position_from_pcs, max3, ClassObject, Kernel, Point3,
    PointClassification, ProtoBrep, ProtoTopologyManager, ProtoVertex, ProtoVertexId, Result,
    VertexDefId, VertexDefinition, EXACT_TOL_FACTOR, VD_TOL_FACTOR,
};
use crate::geom::tol::vertex_tol_covering_gap;
use crate::probe37808::{at, farthest_held, hold, line, near, on, uses, Rule};
use crate::topology::brep::validation::GROWTH_PAST_RATIO;

/// The entity behind the handle `o`.
fn object<O: ClassObject>(brep: &impl ProtoBrep<O>, o: Option<O>) -> String {
    let Some(o) = o else {
        return "nothing".to_owned();
    };
    brep.topology_entity(o).map_or_else(
        || format!("{:?}", o.class_kind()),
        |(_, e)| format!("{e:?}"),
    )
}

/// The point of `pc`'s object at its parameters.
fn object_point<O: ClassObject>(
    k: &Kernel,
    brep: &impl ProtoBrep<O>,
    pc: &PointClassification<O>,
) -> String {
    pc.find_obj_point_3d(k, brep)
        .map_or_else(|_| "not set".to_owned(), at)
}

impl<O: ClassObject> ProtoTopologyManager<O> {
    /// Notes where each definition of `pv` lies as a crossing it was given.
    pub(super) fn probe_hold(&self, pv: ProtoVertexId) {
        let Some(p) = self.proto_vertex(pv) else {
            return;
        };
        for &vd in p.vertex_definitions() {
            if let Some(v) = self.vertex_def(vd) {
                hold(vd.index(), v.position());
            }
        }
    }

    /// Whether the rule in force lets a crossing at `new_pos`, which `vd` covers under the
    /// `ceiling`, reuse `vd`.
    pub(super) fn probe_rule_reuses(
        &self,
        k: &Kernel,
        vd: VertexDefId,
        new_pos: Point3,
        ceiling: f64,
    ) -> Result<bool> {
        if uses(Rule::New) {
            return Ok(true);
        }
        let Some(v) = self.vertex_def(vd) else {
            return Ok(false);
        };
        let covering = vertex_tol_covering_gap(new_pos.distance(v.position()), v.position());
        if covering < self.result_wide_vertex_limit() {
            return Ok(true);
        }
        if uses(Rule::Old) {
            return Ok(false);
        }
        let spread = vertex_tol_covering_gap(farthest_held(vd.index(), new_pos), new_pos);
        let reaches = self.growth_reaches_another(
            k,
            v.position(),
            v.tolerance(k),
            v.position(),
            covering,
            v.proto_vertex(),
            &[vd],
        )?;
        if near(new_pos) {
            line(format!(
                "  SPREAD vd{}: covering every crossing it was given from the new one {spread:.9e} (ceiling {ceiling:.3e}), growth_reaches_another {reaches}",
                vd.index()
            ));
        }
        Ok(spread < ceiling && !reaches)
    }

    /// The point `pc1`, `pc2` about to be added at `pv`, and how far it is from each definition
    /// there on the same objects, with what would let that one be reused. `false`, printing
    /// nothing, away from the run's places.
    pub(super) fn probe_add(
        &self,
        k: &Kernel,
        brep: &impl ProtoBrep<O>,
        pv: ProtoVertexId,
        pc1: &PointClassification<O>,
        pc2: &PointClassification<O>,
    ) -> bool {
        let (mut copy1, mut copy2) = (*pc1, *pc2);
        let found = find_position_from_pcs(k, brep, &mut copy1, &mut copy2);
        let pv_at = self
            .proto_vertex(pv)
            .map_or(Point3::UNDEF, ProtoVertex::position);
        let new_pos = found.as_ref().map_or(pv_at, |f| f.position);
        if !near(new_pos) && !near(pv_at) {
            return false;
        }
        line(format!(
            "ADD pv{} at {}: {} point {} / {} point {}; new position {} (found: {})",
            pv.index(),
            at(pv_at),
            object(brep, pc1.object()),
            object_point(k, brep, &copy1),
            object(brep, pc2.object()),
            object_point(k, brep, &copy2),
            at(new_pos),
            found.is_ok()
        ));
        let matching = self
            .matching_vertex_definitions(pv, pc1.object(), pc2.object())
            .unwrap_or_default();
        if matching.is_empty() {
            line(format!(
                "  pv{}: no definition on these objects",
                pv.index()
            ));
            return true;
        }
        let exact = exactly_placed(brep, pc1.object()) && exactly_placed(brep, pc2.object());
        let factor = if exact {
            EXACT_TOL_FACTOR
        } else {
            VD_TOL_FACTOR
        };
        let new_tol = max3(pc1.tolerance(), pc2.tolerance(), self.raw_tolerance());
        let limit = self.result_wide_vertex_limit();
        let ceiling = GROWTH_PAST_RATIO * limit;
        for vd in matching {
            let Some(v) = self.vertex_def(vd) else {
                continue;
            };
            let dist = new_pos.distance(v.position());
            let reach = factor * (v.tolerance(k) + new_tol);
            let covering = vertex_tol_covering_gap(dist, v.position());
            line(format!(
                "  match vd{} at {}: dist {dist:.9e}, covering {covering:.9e}; within_combine {} (reach {reach:.3e}), under ratio limit {} ({limit:.3e}), under_ceiling {} ({ceiling:.3e})",
                vd.index(),
                at(v.position()),
                dist <= reach,
                covering < limit,
                covering < ceiling
            ));
        }
        let band = self.is_same_edge_face_crossing(k, brep, pv, pc1, pc2);
        line(format!(
            "  is_same_edge_face_crossing {band:?} (asked only when no match is near enough); a fixed vertex takes the first match"
        ));
        true
    }

    /// What adding a point at `pv` gave.
    pub(super) fn probe_added(&self, pv: ProtoVertexId, made: &Result<(VertexDefId, bool)>) {
        match made {
            Ok((vd, created)) => {
                let place = self
                    .vertex_def(*vd)
                    .map_or(Point3::UNDEF, VertexDefinition::position);
                line(format!(
                    "  -> pv{} {} vd{} at {}",
                    pv.index(),
                    if *created { "NEW" } else { "REUSED" },
                    vd.index(),
                    at(place)
                ));
            }
            Err(e) => line(format!("  -> pv{} error {e}", pv.index())),
        }
    }

    /// The proto vertex `pv` at `stage`: where it is, its definitions, and every end of an
    /// intersection curve attached to it.
    pub(crate) fn probe_proto_vertex(
        &self,
        k: &Kernel,
        brep: &impl ProtoBrep<O>,
        pv: ProtoVertexId,
        stage: &str,
    ) {
        if !on() {
            return;
        }
        let Some(p) = self.proto_vertex(pv) else {
            return;
        };
        let centre = p.position();
        if !near(centre) {
            return;
        }
        let id = pv.index();
        line(format!(
            "PV {stage}: pv{id} at {} tolerance {:.9e}, {} definitions, {} proto edges, absorbed_unbounded {}",
            at(centre),
            p.tolerance(k),
            p.vertex_definitions().len(),
            p.proto_edges().len(),
            p.absorbed_unbounded()
        ));
        for &vd in p.vertex_definitions() {
            let Some(v) = self.vertex_def(vd) else {
                continue;
            };
            line(format!(
                "  {stage}: pv{id} vd{} at {} tolerance {:.9e}: {} point {} / {} point {}",
                vd.index(),
                at(v.position()),
                v.tolerance(k),
                object(brep, v.src_topo(1)),
                object_point(k, brep, v.brep_point_classif(1)),
                object(brep, v.src_topo(2)),
                object_point(k, brep, v.brep_point_classif(2))
            ));
        }
        let mut pes = p.proto_edges().to_vec();
        pes.sort_unstable();
        pes.dedup();
        for pe in pes {
            let Some(e) = self.proto_edge(pe) else {
                continue;
            };
            let ends = [
                (e.start_proto_vertex() == Some(pv), "start"),
                (e.end_proto_vertex() == Some(pv), "end"),
            ];
            for &ed in e.edge_definitions() {
                let Some(d) = self.edge_def(ed) else {
                    continue;
                };
                let Ok(curve) = curve_of(brep, d.xsect_curve_3d()) else {
                    line(format!("  {stage}: pv{id} pe{} has no curve", pe.index()));
                    continue;
                };
                let interval = d.xsect_interval();
                for ((attached, which), t) in ends.iter().zip([interval.min(), interval.max()]) {
                    if !attached {
                        continue;
                    }
                    let end = curve.evaluate_point(k, t).unwrap_or(Point3::UNDEF);
                    line(format!(
                        "  {stage}: pv{id} pe{} ed{} {which} of the curve of {} / {} at {}, {:.9e} from the proto vertex",
                        pe.index(),
                        ed.index(),
                        object(brep, d.src_topo(1)),
                        object(brep, d.src_topo(2)),
                        at(end),
                        end.distance(centre)
                    ));
                }
            }
        }
    }

    /// The pair `vd1`, `vd2` of one proto vertex, and which of them may be dropped.
    pub(super) fn probe_pair(
        &self,
        k: &Kernel,
        vd1: VertexDefId,
        vd2: VertexDefId,
        factor: f64,
        which: u64,
    ) {
        if !on() {
            return;
        }
        let (Some(a), Some(b)) = (self.vertex_def(vd1), self.vertex_def(vd2)) else {
            return;
        };
        if !near(a.position()) {
            return;
        }
        let dist = a.position().distance(b.position());
        line(format!(
            "  PAIR vd{} vd{}: which {which}, dist {dist:.9e}, covering {:.9e}, combine reach {:.3e}",
            vd1.index(),
            vd2.index(),
            vertex_tol_covering_gap(dist, a.position()),
            factor * (a.tolerance(k) + b.tolerance(k))
        ));
    }

    /// The point `found` that recentring `keep` over `drop` found, and each condition on it.
    pub(super) fn probe_recentred(
        &self,
        k: &Kernel,
        brep: &impl ProtoBrep<O>,
        [keep, drop]: [VertexDefId; 2],
        found: Point3,
        [reach, ceiling]: [f64; 2],
        pv_after: Point3,
        ok_pos: bool,
    ) {
        let Some(v) = self.vertex_def(keep) else {
            return;
        };
        let Some(pv) = v.proto_vertex() else {
            return;
        };
        if !near(found) && !near(v.position()) {
            return;
        }
        let limit = self.wide_vertex_limit();
        let fits = self.attached_ends_fit_within_limit(k, brep, pv, pv_after, limit);
        let reaches = self.growth_reaches_another(
            k,
            v.position(),
            v.tolerance(k),
            found,
            reach.max(v.tolerance(k)),
            Some(pv),
            &[keep, drop],
        );
        line(format!(
            "  RECENTRE vd{} over vd{}: found {}, reach {reach:.9e}, covering {:.9e} (ceiling {ceiling:.3e}), proto vertex would go to {}, attached_ends_fit_within_limit {fits:?}, ok_pos {ok_pos}, growth_reaches_another {reaches:?}",
            keep.index(),
            drop.index(),
            at(found),
            vertex_tol_covering_gap(reach, found),
            at(pv_after)
        ));
    }

    /// What recentring `keep` over `drop` answered.
    pub(super) fn probe_recentre_answer(
        &self,
        keep: VertexDefId,
        drop: VertexDefId,
        answer: &Result<bool>,
    ) {
        let place = self
            .vertex_def(keep)
            .map_or(Point3::UNDEF, VertexDefinition::position);
        if near(place) {
            line(format!(
                "  RECENTRE vd{} over vd{} -> {answer:?}, vd{} now at {}",
                keep.index(),
                drop.index(),
                keep.index(),
                at(place)
            ));
        }
    }
}
