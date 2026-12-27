//! The crossings of two blends at their corners, worked out beside each other ahead of the
//! corners' loop that takes them (not upstream).
//!
//! A corner's vertex where two or three blends meet is found on the curves in which the blends'
//! surfaces cross ([`FilletBrep::calc_fillet_int_fillet_with_context`],
//! [`FilletBrep::calc_fillet_int_2_fillets_with_context`]). Each crossing is worked out from the
//! two surfaces, a point both rails meet at, a direction and two tolerances, all standing before
//! the first corner's edges are made. The loop takes an answer only where it would ask for
//! exactly that one: the same start, direction and tolerances to the bit, and neither geometry
//! asked for writing since ([`FilletBrep::geom_mut`]). Any other crossing, and one that failed,
//! stopped on a knot line or noted something for the tries round this one, the loop works out
//! itself.
//!
//! A mitre whose two ends both stand already (a corner of two blends) is asked for by its edge
//! instead ([`FilletBrep::calc_edge_fillet_int_fillet_with_context_and_error_info`]), between
//! the two points; those are worked out here the same way.

use std::collections::BTreeMap;

use solidcore_kernel::{work_out_beside, works_alone, Beside};

use super::p1::{
    CornerLookup, FilletBrep, FilletCornerType, FilletEdgeType, FilletGeomId, FilletSolverId,
    FilletVertexType,
};
use super::p2::{self, SrfSrfOptions};
use super::p4::{srf_srf_intersection, SrfSrfCurves};
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::intersect::surface_intersector::p3::noting_knot_stops;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, Brep, EdgeId, VertexId};

/// The crossings worked out and not yet taken, by the pseudo edge each is the curve of.
#[derive(Debug, Default)]
pub(super) struct CrossingsAhead(BTreeMap<EdgeId, Crossing>);

#[derive(Debug)]
struct Crossing {
    geoms: [FilletGeomId; 2],
    key: Key,
    /// The 3D curve and its UV curve on each geometry's surface.
    curves: Beside<[Option<Curve>; 3]>,
}

impl CrossingsAhead {
    /// Lets go of the crossings on the surface of `g`.
    pub(super) fn forget(&mut self, g: FilletGeomId) {
        if !self.0.is_empty() {
            self.0.retain(|_, crossing| !crossing.geoms.contains(&g));
        }
    }
}

/// What a crossing is asked with besides its surfaces, bit for bit, and whether it is asked
/// between two points.
pub(super) type Key = ([u64; 8], bool);

/// The key of a crossing from `start` along `dir`.
pub(super) fn key(start: Point3, dir: Vec3, approx_tol: f64, ang_tol: f64) -> Key {
    let asked = [
        start.x, start.y, start.z, dir.x, dir.y, dir.z, approx_tol, ang_tol,
    ];
    (asked.map(f64::to_bits), false)
}

/// The key of a crossing between two points.
pub(super) fn key_between(ends: [Point3; 2], approx_tol: f64, ang_tol: f64) -> Key {
    let [start, end] = ends;
    (key(start, end, approx_tol, ang_tol).0, true)
}

/// One crossing the corners' loop will ask for.
struct Job {
    edge: EdgeId,
    geoms: [FilletGeomId; 2],
    start: VertexId,
    /// The other end, where it stands too.
    end: Option<VertexId>,
    dir: Vec3,
    tolerances: [f64; 2],
    key: Key,
    /// The loop asks with copies of the surfaces.
    copies: bool,
}

impl FilletBrep {
    /// Works out beside each other the crossings the corners' loop will ask for between blends
    /// `tolerances` gives the approximation and angle tolerance of. No result depends on it.
    pub(in crate::blend) fn work_out_crossings_ahead(
        &mut self,
        k: &mut Kernel,
        corners: CornerLookup<'_>,
        tolerances: &dyn Fn(FilletSolverId) -> Option<[f64; 2]>,
        target: &Brep,
    ) {
        self.crossings_ahead = CrossingsAhead::default();
        if works_alone(k) {
            return;
        }
        crate::profile::profile_scope!(k, "blend::geom::crossings_ahead");
        let mut tried = solidcore_kernel::attempts::begin("blend.crossings_ahead");
        // (a corner that cannot be read is the loop's to refuse)
        let Ok(jobs) = self.crossings_to_come(corners, tolerances, target) else {
            tried.none("a corner not read");
            return;
        };
        if jobs.len() < 2 {
            tried.none("fewer than two");
            return;
        }
        let pseudo = &*self;
        let (made, noted) = k.noting_apart(|k| {
            work_out_beside(k, jobs.len(), |wk, i| {
                let job = jobs.get(i)?;
                let (curves, stopped) = noting_knot_stops(|| pseudo.crossing(wk, job));
                curves.ok().flatten().filter(|_| !stopped)
            })
        });
        if noted {
            tried.none("noted");
            return;
        }
        for (job, curves) in jobs.iter().zip(made.into_iter().flatten()) {
            if curves.answer().is_some() {
                self.crossings_ahead.0.insert(
                    job.edge,
                    Crossing {
                        geoms: job.geoms,
                        key: job.key,
                        curves: curves.map(Option::unwrap_or_default),
                    },
                );
            }
        }
        tried.note("asked", &jobs.len());
        let between = jobs.iter().filter(|job| job.end.is_some()).count();
        tried.note("between", &between);
        tried.note("kept", &self.crossings_ahead.0.len());
        tried.built();
    }

    /// The crossing on pseudo edge `e` of the surfaces of `geoms`, asked with `key` ([`key`]),
    /// where it was worked out ahead; given once.
    pub(super) fn take_crossing(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        geoms: [FilletGeomId; 2],
        key: Key,
    ) -> Option<SrfSrfCurves> {
        let ahead = self.crossings_ahead.0.remove(&e)?;
        if ahead.geoms != geoms || ahead.key != key {
            return None;
        }
        let [curve_3d, uv_curve1, uv_curve2] = ahead.curves.take(k);
        Some(SrfSrfCurves {
            curve_3d,
            uv_curve1,
            uv_curve2,
        })
    }

    /// `job`'s crossing as the loop asks for it.
    fn crossing(&self, k: &Kernel, job: &Job) -> Result<Option<[Option<Curve>; 3]>> {
        let [g1, g2] = job.geoms;
        let (Some(first), Some(second)) = (
            self.geom(g1)?.fillet_surface(None)?,
            self.geom(g2)?.fillet_surface(None)?,
        ) else {
            return Ok(None);
        };
        let copies = if job.copies {
            Some((
                first.clone_for_evaluation()?,
                second.clone_for_evaluation()?,
            ))
        } else {
            None
        };
        let (first, second) = copies.as_ref().map_or((first, second), |(a, b)| (a, b));
        let [approx_tol, ang_tol] = job.tolerances;
        let mut dir = job.dir;
        if let Some(end) = job.end {
            // (the direction is both the start's and the end's, as the edge asks)
            let end_dir = dir.unitize_or_z();
            let curves = p2::srf_srf_intersection(
                k,
                Some(self.vertex_point(job.start)?),
                Some(self.vertex_point(end)?),
                Some(&mut dir),
                Some(end_dir),
                first,
                second,
                approx_tol,
                ang_tol,
                SrfSrfOptions::default(),
            )?;
            return Ok(Some([curves.curve_3d, curves.uv_curve1, curves.uv_curve2]));
        }
        let curves = srf_srf_intersection(
            k,
            self,
            Some(job.start),
            None,
            Some(&mut dir),
            None,
            first,
            second,
            approx_tol,
            ang_tol,
            true,
            None,
        )?;
        Ok(Some([curves.curve_3d, curves.uv_curve1, curves.uv_curve2]))
    }

    /// The crossings the corners' loop will ask for, as it asks for them.
    fn crossings_to_come(
        &self,
        corners: CornerLookup<'_>,
        tolerances: &dyn Fn(FilletSolverId) -> Option<[f64; 2]>,
        target: &Brep,
    ) -> Result<Vec<Job>> {
        let mut jobs: Vec<Job> = Vec::new();
        for (v, record) in self.fillet_vertices() {
            let copies = match record.fillet_vertex_type() {
                FilletVertexType::FilletXFillet => true,
                FilletVertexType::FilletX2Fillets => false,
                _ => continue,
            };
            let Some(corner) = record.fillet_corner().filter(|_| !record.is_processed()) else {
                continue;
            };
            let corner = corners.corner(corner)?;
            // (such a corner's vertex is not found on a crossing)
            let other_way = corner.corner_type() == FilletCornerType::NByTwo
                && !corner.is_bevel_corner()
                && !corner.is_closed_turn();
            let Some(centre) = corner.filleted_vertex().filter(|_| !(copies && other_way)) else {
                continue;
            };
            let centre = target.vertex(centre)?.point;
            for e in vertex::edges(self.brep(), v, None)? {
                if self.fillet_edge(e)?.fillet_edge_type() != FilletEdgeType::FilletXFillet {
                    continue;
                }
                if let Some(job) = self.crossing_to_come(e, v, centre, copies, tolerances)? {
                    if jobs.iter().all(|known| known.edge != e) {
                        jobs.push(job);
                    }
                }
                // (a vertex of two blends asks for its first crossing only)
                if copies {
                    break;
                }
            }
        }
        for e in self.brep().edges().ids() {
            if let Some(job) = self.crossing_between(e, corners, tolerances)? {
                jobs.push(job);
            }
        }
        Ok(jobs)
    }

    /// The crossing on pseudo edge `e` between its two ends, where both stand, the crossing is
    /// not made and both surfaces are. A chamfer corner's edges are lines the corner makes.
    fn crossing_between(
        &self,
        e: EdgeId,
        corners: CornerLookup<'_>,
        tolerances: &dyn Fn(FilletSolverId) -> Option<[f64; 2]>,
    ) -> Result<Option<Job>> {
        let Ok(record) = self.fillet_edge(e) else {
            return Ok(None); // a rail's edge
        };
        let (FilletEdgeType::FilletXFillet, Some(corner)) =
            (record.fillet_edge_type(), record.fillet_corner())
        else {
            return Ok(None);
        };
        if corners.corner(corner)?.chamfer_corner.is_some() {
            return Ok(None);
        }
        let Some(start) = edge::vertex(self.brep(), e)? else {
            return Ok(None);
        };
        if !self.fillet_vertex(start)?.is_processed() {
            return Ok(None);
        }
        let Some(other) = edge::other_vertex(self.brep(), e, Some(start))? else {
            return Ok(None);
        };
        let to = self.vertex_point(other)?;
        let Some(mut job) = self.crossing_to_come(e, other, to, false, tolerances)? else {
            return Ok(None);
        };
        if !self.fillet_vertex(other)?.is_processed() {
            return Ok(None);
        }
        let [approx_tol, ang_tol] = job.tolerances;
        job.key = key_between([self.vertex_point(job.start)?, to], approx_tol, ang_tol);
        job.end = Some(other);
        Ok(Some(job))
    }

    /// The crossing on pseudo edge `e`, from its end that is not `v` towards `centre`, where
    /// that end stands, the crossing is not made and both surfaces are.
    fn crossing_to_come(
        &self,
        e: EdgeId,
        v: VertexId,
        centre: Point3,
        copies: bool,
        tolerances: &dyn Fn(FilletSolverId) -> Option<[f64; 2]>,
    ) -> Result<Option<Job>> {
        let brep = self.brep();
        if edge::curve(brep, e)?.is_some() {
            return Ok(None);
        }
        let Some(start) = edge::other_vertex(brep, e, Some(v))? else {
            return Ok(None);
        };
        let Some(prim) = eu1::primary_edgeuse(brep, e)? else {
            return Ok(None);
        };
        let Some(mate) = eu1::mate(brep, prim)? else {
            return Ok(None);
        };
        let (Some(g1), Some(g2)) = (
            self.fillet_edgeuse(prim)?.fillet_geom(),
            self.fillet_edgeuse(mate)?.fillet_geom(),
        ) else {
            return Ok(None);
        };
        let of = |g: FilletGeomId| -> Result<Option<[f64; 2]>> {
            let geom = self.geom(g)?;
            Ok(if geom.fillet_surface(None)?.is_some() {
                geom.fillet_solver().and_then(tolerances)
            } else {
                None
            })
        };
        let (Some([approx1, ang1]), Some([approx2, ang2])) = (of(g1)?, of(g2)?) else {
            return Ok(None);
        };
        if !self.fillet_vertex(start)?.is_processed() {
            return Ok(None);
        }
        let at = self.vertex_point(start)?;
        let (dir, tolerances) = (centre - at, [approx1.min(approx2), ang1.min(ang2)]);
        Ok(Some(Job {
            edge: e,
            geoms: [g1, g2],
            start,
            end: None,
            dir,
            tolerances,
            key: key(at, dir, tolerances[0], tolerances[1]),
            copies,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_geom::p1::{FilletGeom, FilletGeomType};

    /// An answer goes with the surfaces it was made of: a geometry asked for writing, another
    /// start and another geometry each leave the crossing to the loop.
    #[test]
    fn a_crossing_ahead_is_taken_only_as_it_was_asked() {
        let k = Kernel::default();
        let mut brep = Brep::new();
        let a = brep.add_vertex(Vec3::ZERO).unwrap();
        let b = brep.add_vertex(Vec3::X).unwrap();
        let e = brep.add_edge(a, b).unwrap();
        let mut fb = FilletBrep::new();
        let geoms = [
            fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Default).unwrap()),
            fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Default).unwrap()),
        ];
        let asked = key(Vec3::ZERO, Vec3::X, 0.01, 0.1);
        let put = |fb: &mut FilletBrep| {
            let curves = solidcore_kernel::count_apart(&k, |_| Default::default());
            let crossing = Crossing {
                geoms,
                key: asked,
                curves,
            };
            fb.crossings_ahead.0.insert(e, crossing);
        };
        put(&mut fb);
        assert!(fb.take_crossing(&k, e, geoms, asked).is_some());
        assert!(fb.take_crossing(&k, e, geoms, asked).is_none());
        put(&mut fb);
        let elsewhere = key(Vec3::Y, Vec3::X, 0.01, 0.1);
        assert!(fb.take_crossing(&k, e, geoms, elsewhere).is_none());
        put(&mut fb);
        let between = key_between([Vec3::ZERO, Vec3::X], 0.01, 0.1);
        assert!(fb.take_crossing(&k, e, geoms, between).is_none());
        put(&mut fb);
        assert!(fb
            .take_crossing(&k, e, [geoms[1], geoms[0]], asked)
            .is_none());
        put(&mut fb);
        fb.geom_mut(geoms[1]).unwrap();
        assert!(fb.take_crossing(&k, e, geoms, asked).is_none());
    }
}
