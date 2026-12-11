//! A 3D Brush stroke on model faces: each sample's hit lifted off its face by half the brush, so
//! the face does not hide the stroke, and the samples split where the stroke leaves the model.

use cad_values::{Plane, Vec3};
use solidcraft_math::Vec3Geom;

/// The largest coordinate a sketch keeps, in mm.
const MAX_COORD: f64 = 1e9;

/// Where the line of a sample's ray (`origin`, `direction`) meets a flat face's `plane`, with the
/// plane's unit normal: `None` for a ray along the plane or a point out of range.
pub fn plane_hit(plane: &Plane, origin: Vec3, direction: Vec3) -> Option<(Vec3, Vec3)> {
    let normal = plane.x.cross(plane.y).normalized()?;
    let along = direction.dot(normal);
    if !(along.abs() > 1e-12) {
        return None;
    }
    let point = origin + direction * ((plane.origin - origin).dot(normal) / along);
    in_range(point).then_some((point, normal))
}

/// Where a sample's ray meets the model: the point, the face's normal there, and which body
/// (any number that tells the bodies of one stroke apart).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceHit {
    pub point: Vec3,
    pub normal: Vec3,
    pub body: usize,
}

/// Each sample's hit lifted by `lift` mm along its normal toward the viewer (against the
/// sample's ray `direction`). The lifted points come in runs of samples that meet one body one
/// after another: a sample with no hit, or a move to another body, ends a run, so a stroke never
/// joins two faces across empty space. Faces that meet on one body stay one run.
pub fn lifted_runs(directions: &[Vec3], hits: &[Option<FaceHit>], lift: f64) -> Vec<Vec<Vec3>> {
    let mut runs = Vec::new();
    let mut run = Vec::new();
    let mut body = None;
    for (&direction, hit) in directions.iter().zip(hits) {
        let point = hit.and_then(|hit| lifted(hit.point, hit.normal, direction, lift));
        let same_body = hit.map(|hit| hit.body) == body;
        if (point.is_none() || !same_body) && !run.is_empty() {
            runs.push(std::mem::take(&mut run));
        }
        body = hit.map(|hit| hit.body);
        run.extend(point);
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

fn lifted(point: Vec3, normal: Vec3, direction: Vec3, lift: f64) -> Option<Vec3> {
    let normal = normal.normalized()?;
    let toward_eye = if normal.dot(direction) > 0.0 { normal * -1.0 } else { normal };
    let point = point + toward_eye * lift;
    in_range(point).then_some(point)
}

fn in_range(p: Vec3) -> bool {
    [p.x, p.y, p.z].iter().all(|c| c.is_finite() && c.abs() < MAX_COORD)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOWN: Vec3 = Vec3::new(0.0, 0.0, -1.0);

    fn on(body: usize, point: Vec3, normal: Vec3) -> Option<FaceHit> {
        Some(FaceHit { point, normal, body })
    }

    #[test]
    fn a_hit_is_lifted_toward_the_viewer_whichever_way_its_normal_points() {
        let up = on(0, Vec3::new(1.0, 2.0, 0.0), Vec3::new(0.0, 0.0, 3.0));
        let down = on(0, Vec3::new(1.0, 2.0, 0.0), Vec3::new(0.0, 0.0, -1.0));
        assert_eq!(lifted_runs(&[DOWN, DOWN], &[up, down], 0.5), vec![vec![Vec3::new(1.0, 2.0, 0.5), Vec3::new(1.0, 2.0, 0.5)]]);
    }

    #[test]
    fn a_sample_off_the_model_splits_the_stroke() {
        let hit = |x: f64| on(0, Vec3::new(x, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let hits = [None, hit(0.0), hit(1.0), None, None, hit(5.0), hit(6.0), None];
        let runs = lifted_runs(&[DOWN; 8], &hits, 1.0);
        let xs: Vec<Vec<f64>> = runs.iter().map(|run| run.iter().map(|p| p.x).collect()).collect();
        assert_eq!(xs, [vec![0.0, 1.0], vec![5.0, 6.0]]);
        assert!(runs.iter().flatten().all(|p| p.z == 1.0));
    }

    #[test]
    fn a_move_to_another_body_splits_the_stroke_but_another_face_of_one_body_does_not() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let side = Vec3::new(-1.0, 0.0, 1.0);
        let hits = [
            on(0, Vec3::new(0.0, 0.0, 0.0), up),
            on(0, Vec3::new(1.0, 0.0, 0.0), side),
            on(7, Vec3::new(5.0, 0.0, 0.0), up),
            on(7, Vec3::new(6.0, 0.0, 0.0), up),
        ];
        let runs = lifted_runs(&[DOWN; 4], &hits, 1.0);
        assert_eq!(runs.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
    }

    #[test]
    fn a_hit_with_no_normal_or_out_of_range_ends_a_run() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let hits = [
            on(0, Vec3::new(0.0, 0.0, 0.0), up),
            on(0, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)),
            on(0, Vec3::new(2e9, 0.0, 0.0), up),
            on(0, Vec3::new(f64::NAN, 0.0, 0.0), up),
            on(0, Vec3::new(3.0, 0.0, 0.0), up),
        ];
        assert_eq!(lifted_runs(&[DOWN; 5], &hits, 1.0).len(), 2);
        assert!(lifted_runs(&[], &[], 1.0).is_empty());
    }

    #[test]
    fn a_ray_meets_a_tilted_plane_on_its_line() {
        // The plane x = z through the origin, seen straight down from above (1, 0, 10).
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 1.0), y: Vec3::new(0.0, 1.0, 0.0) };
        let (point, normal) = plane_hit(&plane, Vec3::new(1.0, 0.0, 10.0), DOWN).unwrap();
        assert!((point.x - 1.0).abs() < 1e-12 && point.y.abs() < 1e-12 && (point.z - 1.0).abs() < 1e-12, "{point:?}");
        assert!((normal.len() - 1.0).abs() < 1e-12 && normal.y.abs() < 1e-12, "{normal:?}");
        // A ray along the plane, and a plane with no normal, meet nothing.
        assert!(plane_hit(&plane, Vec3::new(0.0, 0.0, 5.0), Vec3::new(1.0, 0.0, 1.0)).is_none());
        let flat = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(2.0, 0.0, 0.0) };
        assert!(plane_hit(&flat, Vec3::new(0.0, 0.0, 5.0), DOWN).is_none());
    }
}
