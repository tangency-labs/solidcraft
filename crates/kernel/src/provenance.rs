//! Sweep face origins and composition of a tool's origins into an operation's history.

use solidcraft_geom::prelude::*;

use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_values::{Plane, Region2, Seg2, Vec2, Vec3};

use crate::Result;
use crate::body::Body;
use crate::history::{FaceOrigin, History};

/// The profile segments of the loops, in [`FaceOrigin::Profile`] order (outer, then holes).
fn segments(regions: &[Region2]) -> Vec<Seg2> {
    crate::numbered::profile_loops(regions).flat_map(|l| l.segs.iter().copied()).collect()
}

/// The segment nearest the 2D points (by mean distance).
fn nearest_segment(segs: &[Seg2], pts: &[Vec2]) -> Option<usize> {
    let dist = |s: &Seg2, q: Vec2| {
        let t = s.closest_param(q);
        s.point_at(t).dist(q)
    };
    (0..segs.len()).min_by(|a, b| {
        let m = |i: usize| segs.get(i).map(|s| pts.iter().map(|q| dist(s, *q)).sum::<f64>()).unwrap_or(f64::INFINITY);
        m(*a).total_cmp(&m(*b))
    })
}

/// Origins of any swept tool's faces (sweep, loft, pipe; extrude and revolve too) from where
/// they start: the face lying in the profile's plane is the start cap, a face with an edge in
/// that plane sweeps the profile segment under the edge, and the rest are end caps. That holds
/// for a tool whose every wall runs the whole path; one swept piece by piece along its path
/// (the kernel's sweep along lines and arcs, mitred at each corner) has walls starting further on,
/// which only the tool's own history names ([`sweep_origins`]).
pub fn swept_origins(tool: &Body, plane: &Plane, regions: &[Region2]) -> Result<Vec<FaceOrigin>> {
    let size = tool.size().max(1e-9);
    let faces = tool.faces((size * 1e-3).max(1e-3))?;
    let segs = segments(regions);
    let flat = |p: Vec3| plane.height(p).abs() <= size * 1e-6;
    let mut out = Vec::with_capacity(faces.len());
    for (fi, f) in faces.iter().enumerate() {
        if f.plane_normal.is_some() && flat(f.centroid) {
            out.push(FaceOrigin::Cap { end: false });
            continue;
        }
        // Its edges in the profile's plane, as 2D points.
        let pts: Vec<Vec2> = tool
            .face_edge_polylines(fi)
            .into_iter()
            .filter(|e| e.len() >= 2 && e.iter().all(|p| flat(*p)))
            .flat_map(|e| e.windows(2).map(|w| plane.to_local((w[0] + w[1]) * 0.5)).collect::<Vec<_>>())
            .collect();
        match (pts.is_empty(), nearest_segment(&segs, &pts)) {
            (false, Some(k)) => out.push(FaceOrigin::Profile { segment: k }),
            _ => out.push(FaceOrigin::Cap { end: true }),
        }
    }
    Ok(out)
}

/// Origins of a [`crate::sweep_path`] tool's faces: the ones the sweep recorded as it built them
/// ([`Body::history`]: the start and end caps, each wall from the profile segment it sweeps,
/// along every piece of the path), the first of each face's; a face the tool names no origin
/// for (or a tool without a history) found as [`swept_origins`] does.
pub fn sweep_origins(tool: &Body, plane: &Plane, regions: &[Region2]) -> Result<Vec<FaceOrigin>> {
    let recorded: Vec<Option<FaceOrigin>> = match tool.history() {
        Some(h) if h.faces.len() == tool.face_count() => h.faces.iter().map(|f| f.origins.first().copied()).collect(),
        _ => vec![None; tool.face_count()],
    };
    if recorded.iter().all(Option::is_some) {
        return Ok(recorded.into_iter().flatten().collect());
    }
    let found = swept_origins(tool, plane, regions)?;
    Ok(recorded.into_iter().zip(found).map(|(r, f)| r.unwrap_or(f)).collect())
}

/// Replace origins on operand `operand` (a tool made by the operation) with that tool's own
/// origins (`tool[k]` for its face k): a result face from the tool's side face k comes from the
/// profile segment that swept it.
pub fn compose(prov: &mut History, operand: usize, tool: &[FaceOrigin]) {
    for fp in &mut prov.faces {
        for o in &mut fp.origins {
            if let FaceOrigin::Face { operand: op, face } = *o
                && op == operand
                && let Some(t) = tool.get(face)
            {
                *o = *t;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_geom::prelude::*;
    use solidcraft_math::det::DetMath;
    use solidcraft_values::{Loop2, Plane, Region2, Vec2, Vec3};

    use super::{FaceOrigin, compose, sweep_origins, swept_origins};
    use crate::{BoolOp, boolean, box_solid};

    fn face_at(b: &crate::Body, p: Vec3) -> usize {
        let m = b.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap();
        let mut best = (f64::INFINITY, 0);
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            let [a, b, c] = m.tri(t).unwrap();
            let d = solidcraft_math::simplify::closest_on_triangle(p, a, b, c).dist(p);
            if d < best.0 {
                best = (d, *f as usize);
            }
        }
        best.1
    }

    /// `swept_origins` on its own (not through `sweep_origins`' recorded history): a tool with a
    /// start cap in the profile's plane, an end cap, planar walls and a curved wall. The start
    /// cap is the planar face whose centroid lies in the profile's plane; each wall is the
    /// profile segment under its edges in that plane (sampled at the tool's size × 1e-3); the
    /// face with no edge there is the end cap.
    #[test]
    fn swept_origins_names_the_caps_and_each_planar_and_curved_wall() {
        let plane = Plane::named("XY").unwrap();
        // A 40 × 30 rectangle (segments 0: bottom, 1: right, 2: top, 3: left) round a hole.
        let rect = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 30.0), Vec2::new(0.0, 30.0)]);
        let region = Region2 { outer: rect, holes: vec![Loop2::circle(Vec2::new(20.0, 15.0), 5.0).reversed()] };
        let tool = crate::extrude(&plane, std::slice::from_ref(&region), 0.0, 10.0).unwrap().remove(0);
        let o = swept_origins(&tool, &plane, std::slice::from_ref(&region)).unwrap();
        assert_eq!(o.len(), tool.face_count());
        // The caps: the start one in the profile's plane, the end one with no edge there.
        assert_eq!(o[face_at(&tool, Vec3::new(5.0, 5.0, 0.0))], FaceOrigin::Cap { end: false });
        assert_eq!(o[face_at(&tool, Vec3::new(5.0, 5.0, 10.0))], FaceOrigin::Cap { end: true });
        // Each planar wall from the rectangle side it sweeps.
        for (at, segment) in [((20.0, 0.0), 0), ((40.0, 15.0), 1), ((20.0, 30.0), 2), ((0.0, 15.0), 3)] {
            assert_eq!(o[face_at(&tool, Vec3::new(at.0, at.1, 5.0))], FaceOrigin::Profile { segment }, "wall at {at:?}");
        }
        // The curved wall from the hole's circle (its segments follow the rectangle's).
        let curved = face_at(&tool, Vec3::new(25.0, 15.0, 5.0));
        assert!(matches!(o[curved], FaceOrigin::Profile { segment: 4 | 5 }), "{:?}", o[curved]);
        // Nothing else: one start cap, one end cap, every other face a wall.
        assert_eq!(o.iter().filter(|x| **x == FaceOrigin::Cap { end: false }).count(), 1, "{o:?}");
        assert_eq!(o.iter().filter(|x| **x == FaceOrigin::Cap { end: true }).count(), 1, "{o:?}");
    }

    #[test]
    fn compose_carries_a_joined_tools_profile_origin() {
        let plane = Plane::named("XY").unwrap();
        let rect = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 30.0), Vec2::new(0.0, 30.0)]);
        let region = Region2 { outer: rect, holes: vec![Loop2::circle(Vec2::new(20.0, 15.0), 5.0).reversed()] };
        let tool = crate::extrude(&plane, std::slice::from_ref(&region), 0.0, 10.0).unwrap().remove(0);
        let origins = swept_origins(&tool, &plane, std::slice::from_ref(&region)).unwrap();
        let base = box_solid(Vec3::new(-10.0, -10.0, -5.0), Vec3::new(60.0, 50.0, 0.0)).unwrap();
        let joined = boolean(&base, &tool, BoolOp::Union).unwrap().unwrap();
        let mut history = joined.history().unwrap().clone();
        compose(&mut history, 1, &origins);
        let right = face_at(&joined, Vec3::new(40.0, 15.0, 5.0));
        assert_eq!(history.faces[right].origins, vec![FaceOrigin::Profile { segment: 1 }]);

        let bottom = Vec3::new(0.0, 0.0, -5.0);
        let base_origin = FaceOrigin::Face { operand: 0, face: face_at(&base, bottom) };
        assert_eq!(history.faces[face_at(&joined, bottom)].origins, vec![base_origin]);
    }

    #[test]
    fn sweep_origins_names_the_walls_and_caps_along_a_path() {
        let plane = Plane::named("XY").unwrap();
        // A sweep along a 3D path: each wall from the segment it starts on.
        let path: Vec<Vec3> = (0..=20).map(|i| Vec3::new(0.0, 0.0, i as f64) + Vec3::new((i as f64 * 0.2).det_sin() * 10.0, 0.0, 0.0)).collect();
        let sq = Loop2::polygon(&[Vec2::new(-2.0, -2.0), Vec2::new(2.0, -2.0), Vec2::new(2.0, 2.0), Vec2::new(-2.0, 2.0)]);
        let sr = Region2 { outer: sq, holes: vec![] };
        let sw = crate::sweep_path(&plane, &sr, &path).unwrap();
        let so = sweep_origins(&sw, &plane, std::slice::from_ref(&sr)).unwrap();
        let walls: std::collections::BTreeSet<_> =
            so.iter().filter_map(|o| if let FaceOrigin::Profile { segment } = o { Some(*segment) } else { None }).collect();
        assert_eq!(walls.len(), 4, "{so:?}");
        // The first ring of walls agrees with what their start edges say.
        let geo = swept_origins(&sw, &plane, std::slice::from_ref(&sr)).unwrap();
        for i in 0..4 {
            assert_eq!(so[i], geo[i], "wall {i}");
        }
        assert_eq!(so.iter().filter(|o| **o == FaceOrigin::Cap { end: false }).count(), 1);
        assert_eq!(so.iter().filter(|o| **o == FaceOrigin::Cap { end: true }).count(), 1);
    }
}
