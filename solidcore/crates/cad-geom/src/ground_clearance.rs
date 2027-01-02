//! Exact ground-plane construction from resting contact boxes and signed clearance above that
//! plane, plus Euclidean distance for symmetry checks.

/// Ground plane fitted to resting contact bodies, oriented with `normal` pointing toward `up`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundPlane {
    /// A contact point lying on the ground plane.
    pub origin: [f64; 3],
    /// Unit normal pointing up away from the ground.
    pub normal: [f64; 3],
    /// Pitch angle between the ground plane and the nominal `up`/`forward` frame, in degrees.
    pub deck_angle_deg: f64,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn normalize(v: [f64; 3]) -> Option<[f64; 3]> {
    let len = dot(v, v).sqrt();
    if !len.is_finite() || len <= 1e-12 {
        return None;
    }
    Some([v[0] / len, v[1] / len, v[2] / len])
}

fn box_corners(min: [f64; 3], max: [f64; 3]) -> [[f64; 3]; 8] {
    [
        [min[0], min[1], min[2]],
        [max[0], min[1], min[2]],
        [min[0], max[1], min[2]],
        [max[0], max[1], min[2]],
        [min[0], min[1], max[2]],
        [max[0], min[1], max[2]],
        [min[0], max[1], max[2]],
        [max[0], max[1], max[2]],
    ]
}

/// Euclidean distance between two 3D points.
#[must_use]
pub fn point_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

/// Fit the ground plane passing through the lowest contact points of `contact_boxes`
/// (`(bbox_min, bbox_max, centroid)` per contact body) along `up`, computing the pitch deck angle
/// relative to `forward`.
pub fn fit_ground_plane(
    contact_boxes: &[([f64; 3], [f64; 3], [f64; 3])],
    up: [f64; 3],
    forward: [f64; 3],
) -> Result<GroundPlane, &'static str> {
    if contact_boxes.len() < 2 {
        return Err("need at least 2 contact bodies");
    }
    let up = normalize(up).ok_or("`up` must be non-zero")?;
    let fwd = normalize(forward).ok_or("`forward` must be non-zero")?;

    let mut pts = Vec::with_capacity(contact_boxes.len());
    for &(min, max, com) in contact_boxes {
        let low = box_corners(min, max)
            .into_iter()
            .map(|c| dot(c, up))
            .fold(f64::INFINITY, f64::min);
        let shift = low - dot(com, up);
        pts.push([
            com[0] + up[0] * shift,
            com[1] + up[1] * shift,
            com[2] + up[2] * shift,
        ]);
    }
    let p0 = pts[0];
    let p1 = pts[1];
    let mut normal = if pts.len() >= 3 {
        let mut found = None;
        for &p2 in &pts[2..] {
            if let Some(unit) = normalize(cross(sub(p1, p0), sub(p2, p0))) {
                found = Some(unit);
                break;
            }
        }
        match found {
            Some(n) => n,
            None => {
                let d = sub(p1, p0);
                let side = normalize(cross(up, d))
                    .or_else(|| normalize(cross(up, fwd)))
                    .ok_or("contact points are degenerate")?;
                normalize(cross(d, side)).ok_or("contact points are degenerate")?
            }
        }
    } else {
        let d = sub(p1, p0);
        let side = normalize(cross(up, d))
            .or_else(|| normalize(cross(up, fwd)))
            .ok_or("contact points coincide")?;
        normalize(cross(d, side)).ok_or("contact points coincide")?
    };
    if dot(normal, up) < 0.0 {
        normal = [-normal[0], -normal[1], -normal[2]];
    }
    let deck_angle_deg = crate::det::atan2(dot(normal, fwd), dot(normal, up)).to_degrees();
    Ok(GroundPlane {
        origin: p0,
        normal,
        deck_angle_deg,
    })
}

/// Minimum signed distance from the 8 corners of an axis-aligned box to `plane`.
#[must_use]
pub fn box_clearance(min: [f64; 3], max: [f64; 3], plane: &GroundPlane) -> f64 {
    box_corners(min, max)
        .into_iter()
        .map(|c| dot(sub(c, plane.origin), plane.normal))
        .fold(f64::INFINITY, f64::min)
}
