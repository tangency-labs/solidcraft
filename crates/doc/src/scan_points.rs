//! Points of point clouds that construction geometry is built on ([`GeoRef::CloudPoint`], #32190):
//! where they are now, whether the clouds still have them, and when what is built on them is built
//! again. A point is known by its place in the cloud's file, so other points coming or going,
//! another order in the file, or another unit, up axis or placement of the cloud leave it found.

use std::hash::{Hash, Hasher};

use cad_values::Vec3;

use crate::construct::GeoRef;
use crate::feature_geometry::Geo;
use crate::ids::ObjectId;
use crate::walk::Walk;
use crate::{Document, Feature, PlaneRef};

/// Where each of `refs` that is a scan point is now, in the frame of `component`: `None` for one
/// its cloud no longer has, and for any other reference.
pub(crate) fn places(doc: &Document, component: u64, refs: &[&GeoRef]) -> Vec<Option<Vec3>> {
    let mut out = vec![None; refs.len()];
    let Some(inverse) = crate::mat_inverse(&doc.component_transform(component)) else { return out };
    for cloud in &doc.point_clouds {
        let (slots, at): (Vec<usize>, Vec<(Vec3, f64)>) = refs
            .iter()
            .enumerate()
            .filter_map(|(i, g)| match g {
                GeoRef::CloudPoint { cloud: id, at, within, .. } if *id == cloud.id => Some((i, (*at, *within))),
                _ => None,
            })
            .unzip();
        if at.is_empty() {
            continue;
        }
        for (slot, index) in slots.into_iter().zip(cloud.points_at(&at)) {
            if let Some(out) = out.get_mut(slot) {
                *out = index.and_then(|i| cloud.world_point(i)).map(|p| crate::apply_point(&inverse, p));
            }
        }
    }
    out
}

/// What to say of a plane whose clouds no longer have every point it was picked on; `None` when
/// they do.
pub(crate) fn lost_note(doc: &Document, component: u64, plane: &PlaneRef) -> Option<String> {
    let mut plane = plane.clone();
    let refs = plane.refs_mut();
    let refs: Vec<&GeoRef> = refs.into_iter().map(|g| &*g).filter(|g| matches!(g, GeoRef::CloudPoint { .. })).collect();
    let lost = places(doc, component, &refs).iter().filter(|at| at.is_none()).count();
    (lost > 0).then(|| {
        format!("{lost} of the {} scan points this plane was fitted to are no longer in their point cloud: the plane stays where it was; pick its points again to attach it", refs.len())
    })
}

/// A hash of the clouds a feature's scan points are in, as they are placed relative to the
/// feature: 0 without any.
pub(crate) fn clouds_digest(doc: &Document, f: &Feature) -> u64 {
    let ids = clouds_read(f);
    if ids.is_empty() {
        return 0;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let bits = |v: f64| v.to_bits();
    let number = |m: &crate::Mat| m.iter().flatten().copied().map(bits).collect::<Vec<_>>();
    number(&doc.component_transform(f.component)).hash(&mut h);
    for id in ids {
        match doc.point_clouds.iter().find(|c| c.id == id) {
            Some(c) => {
                (c.points.digest(), [c.origin.x, c.origin.y, c.origin.z].map(bits), number(&c.transform), &c.units, c.up.name()).hash(&mut h);
            }
            None => u8::MAX.hash(&mut h),
        }
    }
    h.finish() | 1
}

/// The clouds whose points a feature's planes are built on.
fn clouds_read(f: &Feature) -> Vec<ObjectId> {
    let mut ids = Vec::new();
    f.kind.walk_geometry(&mut |g| {
        if let Geo::Plane(plane) = g {
            clouds_of(&mut plane.clone(), &mut ids, 0);
        }
    });
    ids
}

fn clouds_of(plane: &mut PlaneRef, ids: &mut Vec<ObjectId>, depth: usize) {
    if depth > 64 {
        return;
    }
    for g in plane.refs_mut() {
        match g {
            GeoRef::CloudPoint { cloud, .. } if !ids.contains(cloud) => ids.push(*cloud),
            GeoRef::Plane { plane } => clouds_of(plane, ids, depth + 1),
            _ => {}
        }
    }
}

/// How well a best-fit plane fits: how many points it has, and the root mean square and the
/// largest of their distances from it (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub points: usize,
    pub rms: f64,
    pub largest: f64,
}

impl Document {
    /// How well the best-fit plane `feature` fits its points as they are in `st`; `None` for any
    /// other feature.
    pub fn plane_fit(&self, st: &crate::ModelState, feature: u64) -> crate::Result<Option<Fit>> {
        let Some(f) = self.feature(feature) else { return Ok(None) };
        let crate::FeatureKind::ConstructionPlane { plane } = &f.kind else { return Ok(None) };
        let PlaneRef::BestFit { points } = plane.support().unreversed().0 else { return Ok(None) };
        let (vals, _) = self.param_values();
        let st = crate::eval::construction_state(self, st, f.component)?;
        let ctx = crate::construct::Ctx { doc: self, vals: &vals, st: &st, depth: 0, component: f.component };
        let (_, rms, largest) = crate::construct::nearest_plane(&ctx, points)?;
        Ok(Some(Fit { points: points.len(), rms, largest }))
    }

    /// Save where the scan points of every plane built on `cloud` are now: the plane stays there if
    /// the cloud loses them or is deleted. For before a cloud changes, as the component of a plane
    /// may have moved, and after. A plane that lost one stays where it was, whatever its cloud does.
    pub fn settle_scan_points(&mut self, cloud: ObjectId) {
        let mut features = std::mem::take(&mut self.features);
        for f in &mut features {
            if !clouds_read(f).contains(&cloud) {
                continue;
            }
            let component = f.component;
            f.kind.walk_geometry_mut(&mut |g| {
                if let Geo::Plane(plane) = g {
                    self.settle_plane(component, plane);
                }
            });
        }
        self.features = features;
    }

    /// Fix the scan points of `kind`, a copy of a feature of `component` that is to stand
    /// elsewhere, where they are now: it no longer follows their cloud.
    pub fn fix_scan_points(&self, component: u64, kind: &mut crate::FeatureKind) {
        kind.walk_geometry_mut(&mut |g| {
            if let Geo::Plane(plane) = g {
                self.settle_plane(component, plane);
                for g in plane.refs_mut() {
                    if let GeoRef::CloudPoint { seen, .. } = g {
                        *g = GeoRef::Point { p: *seen };
                    }
                }
            }
        });
    }

    fn settle_plane(&self, component: u64, plane: &mut PlaneRef) {
        let mut picks: Vec<&mut GeoRef> = plane.refs_mut().into_iter().filter(|g| matches!(g, GeoRef::CloudPoint { .. })).collect();
        let now = places(self, component, &picks.iter().map(|g| &**g).collect::<Vec<_>>());
        if now.iter().any(Option::is_none) {
            return;
        }
        for (g, now) in picks.iter_mut().zip(now) {
            if let (GeoRef::CloudPoint { seen, .. }, Some(now)) = (&mut **g, now) {
                *seen = now;
            }
        }
    }
}
