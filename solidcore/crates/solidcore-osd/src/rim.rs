use super::{Mesh, bores::Circle};
use serde_json::{Value, json};
use solidcore_kernel::math::det;
use std::collections::{BTreeMap, BTreeSet};

type Edge = (usize, usize);
const EPS: f64 = 0.003;
fn key(a: usize, b: usize) -> Edge {
    (a.min(b), a.max(b))
}
fn edges(t: [usize; 3]) -> [Edge; 3] {
    [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
}
pub struct Rim {
    base: [f64; 3],
    height: f64,
    inward: bool,
    outer: f64,
    inner: f64,
}
impl Rim {
    pub fn features(&self, id: usize, name: &str) -> [Value; 2] {
        [
            json!({"id":id,"component":1,"name":if self.inward {"Inner rim profile"}else{"Rim profile"},"type":"sketch","suppressed":false,
          "plane":{"type":"custom","plane":{"origin":self.base,"x_dir":[1,0,0],"y_dir":[0,1,0]}},
          "sketch":{"points":[{"id":"origin","pos":[0,0],"fixed":true}],"curves":[
          {"id":"c1","type":"circle","c":0,"r":self.outer,"construction":false},
          {"id":"c2","type":"circle","c":0,"r":self.inner,"construction":false}],
          "constraints":[],"counters":{"c":2}}}),
            json!({"id":id+1,"component":1,"name":if self.inward {"Inner rim wall"}else{"Cylindrical rim"},"suppressed":false,"type":"extrude",
          "sketch":id,"profiles":{"type":"curves","loops":[["c1"]],"sides":[[{"curve":"c1","side":"inside"}]]},
          "extent":{"distance":self.height.to_string(),"direction":"positive","convention":"total_distance"},
          "operation":if self.inward {"cut"}else{"join"},"participants":[name]}),
        ]
    }
}
fn one_loop(mut links: BTreeMap<usize, usize>) -> bool {
    if links.len() < 8 {
        return false;
    }
    let start = *links.keys().next().unwrap_or(&0);
    let mut a = start;
    while let Some(b) = links.remove(&a) {
        if b == start {
            return links.is_empty();
        }
        a = b;
    }
    false
}
fn collar(mesh: &mut Mesh, lower: Circle, upper: Circle) -> Option<Rim> {
    let [x, y, lo] = lower.center;
    let hi = upper.center[2];
    let r = lower.radius;
    let pts: Vec<_> = mesh
        .points
        .iter()
        .map(|p| [f64::from(p[0]) - x, f64::from(p[1]) - y, f64::from(p[2])])
        .collect();
    let rad: Vec<_> = pts.iter().map(|p| det::hypot(p[0], p[1])).collect();
    let ts: Vec<_> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let mut owners: BTreeMap<Edge, Vec<usize>> = BTreeMap::new();
    let mut wall = BTreeSet::new();
    let mut vertices = BTreeSet::new();
    let mut min_dist = r;
    let mut area = 0.;
    let mut inward = None;
    for (i, &t) in ts.iter().enumerate() {
        for (a, b) in edges(t) {
            owners.entry(key(a, b)).or_default().push(i);
        }
        if !t
            .iter()
            .all(|&j| (rad[j] - r).abs() < EPS && pts[j][2] >= lo - EPS && pts[j][2] <= hi + EPS)
        {
            continue;
        }
        let [a, b, c] = t.map(|j| pts[j]);
        if a[2] == b[2] && b[2] == c[2] {
            continue;
        }
        let nx = (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]);
        let ny = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
        let radial = nx * a[0] + ny * a[1];
        if radial == 0. || inward.is_some_and(|side| side != (radial < 0.)) {
            return None;
        }
        inward = Some(radial < 0.);
        area += det::hypot(nx, ny) * 0.5;
        for (j, k) in edges(t) {
            let p = pts[j];
            let q = pts[k];
            let dx = q[0] - p[0];
            let dy = q[1] - p[1];
            let d = dx * dx + dy * dy;
            let u = if d > 0. {
                (-(p[0] * dx + p[1] * dy) / d).clamp(0., 1.)
            } else {
                0.
            };
            min_dist = min_dist.min(det::hypot(p[0] + u * dx, p[1] + u * dy));
        }
        wall.insert(i);
        vertices.extend(t);
    }
    if (area / (std::f64::consts::TAU * r * (hi - lo)) - 1.).abs() > 0.02 || min_dist < 0.98 * r {
        return None;
    }
    let inward = inward?;
    let inner = min_dist - 8. * EPS;
    if inner <= 0. {
        return None;
    }
    let mut loops = [BTreeMap::new(), BTreeMap::new()];
    let mut levels = [None, None];
    for &i in &wall {
        for (a, b) in edges(ts[i]) {
            let touching = owners.get(&key(a, b))?;
            if touching.len() != 2 {
                return None;
            }
            if let Some(&j) = touching.iter().find(|j| !wall.contains(j)) {
                let z = pts[a][2];
                let upper = (z - hi).abs() < EPS;
                let k = usize::from(upper);
                if !upper && (z - lo).abs() >= EPS {
                    return None;
                }
                let [p, q, s] = ts[j].map(|v| pts[v]);
                if [p, q, s].iter().any(|v| v[2] != z)
                    || (q[0] - p[0]) * (s[1] - p[1]) - (q[1] - p[1]) * (s[0] - p[0]) <= 0.
                {
                    return None;
                }
                if levels[k].is_some_and(|v| v != z) || loops[k].insert(a, b).is_some() {
                    return None;
                }
                levels[k] = Some(z);
            }
        }
    }
    if !loops.into_iter().all(one_loop) {
        return None;
    }
    let low = levels[0]?;
    let high = levels[1]?;
    // Require clearance through the entire added annulus, including any recess or marking.
    for (i, t) in ts.iter().enumerate() {
        if wall.contains(&i)
            || t.iter().all(|&j| pts[j][2] <= low)
            || t.iter().all(|&j| pts[j][2] >= high)
        {
            continue;
        }
        if t.iter().all(|&j| rad[j] < inner - EPS) {
            continue;
        }
        // A separating radial plane must put the entire triangle beyond the cut.
        // Checking vertex radii alone would miss chords intersecting the annulus.
        let outside = if inward {
            let sx = t.iter().map(|&j| pts[j][0]).sum::<f64>();
            let sy = t.iter().map(|&j| pts[j][1]).sum::<f64>();
            let length = det::hypot(sx, sy);
            length > 0.
                && t.iter()
                    .all(|&j| pts[j][0] * sx + pts[j][1] * sy > (r + EPS) * length)
        } else {
            false
        };
        if !outside {
            return None;
        }
    }
    // Move the intermediate mesh wall just inside the analytic outer surface so the
    // boolean has finite overlap even at the original OSD sample vertices.
    for j in vertices {
        let scale = (r - 3. * EPS) / rad[j];
        mesh.points[j][0] = (x + pts[j][0] * scale) as f32;
        mesh.points[j][1] = (y + pts[j][1] * scale) as f32;
    }
    Some(Rim {
        base: [x, y, low],
        height: high - low,
        outer: r,
        inward,
        inner,
    })
}
pub fn reconstruct(mesh: &mut Mesh, circles: &[Circle]) -> Vec<Rim> {
    let mut rims = Vec::new();
    let mut tries = 0;
    for &lo in circles
        .iter()
        .filter(|c| det::hypot(c.axis[0], c.axis[1]) < 1e-8)
    {
        if let Some(&hi) = circles
            .iter()
            .filter(|c| {
                det::hypot(c.axis[0], c.axis[1]) < 1e-8
                    && c.center[2] > lo.center[2] + EPS
                    && (c.radius - lo.radius).abs() < EPS
                    && det::hypot(c.center[0] - lo.center[0], c.center[1] - lo.center[1]) < EPS
            })
            .min_by(|a, b| a.center[2].total_cmp(&b.center[2]))
        {
            if tries >= 64 {
                break;
            }
            tries += 1;
            if let Some(rim) = collar(mesh, lo, hi) {
                rims.push(rim);
            }
        }
    }
    rims
}
