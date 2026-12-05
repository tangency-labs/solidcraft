//! Deterministic low chase rig for the authored optical chicane.
//! Validates sampled pose sightlines; not continuous motion or optical transport.

use serde_json::Value;
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::ProductScene;
use solidcraft_viewport::Camera;
use std::error::Error;

type R<T> = Result<T, Box<dyn Error>>;
type Bounds = ([f64; 3], [f64; 3]);

fn xyz(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn point(v: &Value) -> R<Vec3> {
    let [x, y, z] = serde_json::from_value::<[f64; 3]>(v.clone())?;
    if [x, y, z].into_iter().all(f64::is_finite) {
        Ok(Vec3::new(x, y, z))
    } else {
        Err("nonfinite chase position/direction".into())
    }
}

fn bounds(points: impl IntoIterator<Item = Vec3>) -> Bounds {
    points.into_iter().fold(
        ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
        |(lo, hi), p| {
            let p = xyz(p);
            (
                std::array::from_fn(|i| lo[i].min(p[i])),
                std::array::from_fn(|i| hi[i].max(p[i])),
            )
        },
    )
}

fn overlaps(a: Bounds, b: Bounds) -> bool {
    (0..3).all(|k| a.0[k] <= b.1[k] + 1e-8 && b.0[k] <= a.1[k] + 1e-8)
}

struct Facet {
    points: [Vec3; 3],
    bounds: Bounds,
}

impl Facet {
    fn blocks(&self, eye: Vec3, ray: Vec3, bbox: Bounds) -> bool {
        if !overlaps(self.bounds, bbox) {
            return false;
        }
        let [a, b, c] = self.points;
        let (u, v) = (b - a, c - a);
        let h = ray.cross(v);
        let det = u.dot(h);
        let n = u.cross(v);
        let eps = 1e-10 * n.len();
        if det.abs() <= eps {
            // A coincident segment is not cleared by the ray determinant.
            return n.len() > 0.
                && n.dot(eye - a).abs() <= eps
                && n.dot(eye + ray - a).abs() <= eps;
        }
        let p = eye - a;
        let x = p.dot(h) / det;
        if !(-1e-9..=1. + 1e-9).contains(&x) {
            return false;
        }
        let q = p.cross(u);
        let y = ray.dot(q) / det;
        let t = v.dot(q) / det;
        y >= -1e-9 && x + y <= 1. + 1e-9 && (-1e-9..=1. + 1e-9).contains(&t)
    }
}

fn clear(near: &[Facet], eye: Vec3, end: Vec3) -> bool {
    let bbox = bounds([eye, end]);
    !near.iter().any(|t| t.blocks(eye, end - eye, bbox))
}

fn normalized_xy(p: Vec3) -> R<Vec3> {
    Vec3::new(p.x, p.y, 0.)
        .normalized()
        .ok_or_else(|| "chase needs a horizontal heading".into())
}

fn pose(eye: Vec3, target: Vec3, floor: f64) -> R<Camera> {
    let delta = eye - target;
    let distance = delta.len();
    if eye.z < floor + 40. || distance < 1. || !distance.is_finite() {
        return Err("chase eye is below the safety floor or has no baseline".into());
    }
    let camera = Camera {
        target,
        distance,
        yaw: (-delta.x).atan2(-delta.y),
        pitch: (delta.z / distance).asin(),
        fov: 0.78,
        roll: 0.0,
        ..Default::default()
    };
    if (camera.eye() - eye).len() > 1e-7 {
        return Err("chase camera basis does not recover the rig eye".into());
    }
    Ok(camera)
}

fn roof_clear(near: &[Facet], eye: Vec3, car: Vec3, right: Vec3) -> bool {
    let roof = car + Vec3::new(0., 0., 21.);
    [-9., 0., 9.]
        .into_iter()
        .filter(|&x| clear(near, eye, roof + right * x))
        .count()
        >= 2
}

// Car roof is below the look-ahead target but must remain inside a 16:9
// landscape safe area instead of merely having an unobstructed ray.
fn roof_framed(camera: &Camera, car: Vec3, side: Vec3) -> bool {
    let (right, up, back) = camera.basis();
    let center = car + Vec3::new(0., 0., 21.);
    let eye = camera.eye();
    let tangent = (camera.fov * 0.5).tan() * 0.92;
    [-9., 0., 9.].into_iter().all(|x| {
        let q = center + side * x - eye;
        let z = -q.dot(back);
        z > 0. && q.dot(up).abs() <= z * tangent && q.dot(right).abs() <= z * tangent * (16. / 9.)
    })
}

/// Chicane shot keyframes indexed into the actual vehicle signal. The rig
/// keeps one trailing/side offset for the whole shot to avoid switching
/// shoulders around obstacles. Only the horizontal heading is smoothed;
/// vehicle motion and banking stay in the underlying authored signal.
pub(super) fn chase(
    v: &Value,
    shift: Vec3,
    floor: f64,
    obstacles: &ProductScene,
) -> R<Vec<(usize, Camera)>> {
    if !xyz(shift).into_iter().all(f64::is_finite) || !floor.is_finite() {
        return Err("invalid world transform for chase".into());
    }
    let frames = v["frames"].as_array().ok_or("missing vehicle frames")?;
    let ids: Vec<_> = frames
        .iter()
        .enumerate()
        .filter_map(|(i, f)| (f["phase"] == "optical_chicane").then_some(i))
        .collect();
    if ids.len() < 3 || ids.windows(2).any(|p| p[1] != p[0] + 1) {
        return Err("chase needs one contiguous optical chicane".into());
    }
    let samples: Vec<_> = ids
        .iter()
        .map(|&i| -> R<_> {
            let car = point(&frames[i]["position_mm"])? + shift;
            let first = i.saturating_sub(3);
            let last = (i + 3).min(frames.len() - 1);
            let mut sum = Vec3::new(0., 0., 0.);
            for (j, f) in frames.iter().enumerate().take(last + 1).skip(first) {
                sum += point(&f["forward"])? * (4 - j.abs_diff(i)) as f64;
            }
            let forward = normalized_xy(sum)?;
            let right = Vec3::new(forward.y, -forward.x, 0.);
            Ok((car, forward, right))
        })
        .collect::<R<_>>()?;
    let mut region = bounds(samples.iter().map(|s| s.0));
    for k in 0..3 {
        region.0[k] -= 300.;
        region.1[k] += 300.;
    }
    let mut near = Vec::new();
    for m in &obstacles.meshes {
        if m.name.starts_with("Car ") || m.name.contains("| Car ") {
            continue;
        }
        // Keep only geometry in the union of possible rig poses.
        for tri in &m.mesh.triangles {
            let [a, b, c] = tri.map(|i| m.mesh.positions.get(i as usize));
            let (Some(a), Some(b), Some(c)) = (a, b, c) else {
                return Err("invalid obstacle face index in chase".into());
            };
            let points = [*a, *b, *c];
            if points
                .into_iter()
                .any(|p| !xyz(p).into_iter().all(f64::is_finite))
            {
                return Err("nonfinite obstacle face in chase".into());
            }
            let bbox = bounds(points);
            if overlaps(bbox, region) {
                near.push(Facet {
                    points,
                    bounds: bbox,
                });
            }
        }
    }
    let candidates = [
        (113., 43., 62.),
        (115., -43., 64.),
        (128., 24., 67.),
        (128., -24., 67.),
        (123., 62., 83.),
        (123., -62., 83.),
        (143., 0., 91.),
        (112., 0., 78.),
        (167., 33., 100.),
        (167., -33., 100.),
        (160., 74., 100.),
        (160., -74., 100.),
        (161., 0., 114.),
        (187., 0., 125.),
        (185., 92., 132.),
        (185., -92., 132.),
    ];
    for (tail, side, lift) in candidates {
        let eyes: Vec<_> = samples
            .iter()
            .map(|&(car, f, r)| car - f * tail + r * side + Vec3::new(0., 0., lift))
            .collect();
        if !samples
            .iter()
            .zip(&eyes)
            .all(|(&(car, _, right), &eye)| roof_clear(&near, eye, car, right))
        {
            continue;
        }
        let clear_between = eyes.windows(2).zip(samples.windows(2)).all(|(eye, car)| {
            clear(&near, eye[0], eye[1])
                && roof_clear(
                    &near,
                    (eye[0] + eye[1]) * 0.5,
                    (car[0].0 + car[1].0) * 0.5,
                    (car[0].2 + car[1].2) * 0.5,
                )
        });
        if !clear_between {
            continue;
        }
        let mut output = Vec::with_capacity(ids.len());
        for ((&i, &(car, f, side)), &eye) in ids.iter().zip(&samples).zip(&eyes) {
            let target = car + f * 38. + Vec3::new(0., 0., 17.);
            let camera = pose(eye, target, floor)?;
            if !roof_framed(&camera, car, side) {
                break;
            }
            output.push((i, camera));
        }
        if output.len() == ids.len() {
            return Ok(output);
        }
    }
    Err("no coherent low chase rig has clear sampled sightlines".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rig_recovers_optical_keys_and_a_level_camera() {
        let frames: Vec<_> = (0..12)
            .map(|i| {
                json!({
                    "phase": if (2..10).contains(&i) {"optical_chicane"} else {"other"},
                    "position_mm": [i*15, (i*i)/10, 30], "forward": [1.,0.07,0.],
                })
            })
            .collect();
        let out = chase(
            &json!({"frames":frames}),
            Vec3::new(-90., 0., -50.),
            -47.,
            &ProductScene {
                meshes: Vec::new(),
                bounds: solidcraft_geom::Aabb3::EMPTY,
            },
        )
        .unwrap();
        assert_eq!(
            out.iter().map(|p| p.0).collect::<Vec<_>>(),
            (2..10).collect::<Vec<_>>()
        );
        for (_, cam) in out {
            assert!(cam.eye().z > 12. && cam.roll == 0. && cam.distance < 200.);
            let (r, u, b) = cam.basis();
            assert!(r.cross(u).dot(b) > 0.99999);
        }
    }
}
