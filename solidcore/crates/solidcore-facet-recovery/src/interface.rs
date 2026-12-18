use crate::{Mesh, repair, solid};
use i_overlay::{core::fill_rule::FillRule, float::simplify::SimplifyShape};
use i_overlay::{core::overlay_rule::OverlayRule, float::single::SingleFloatOverlay};
use std::collections::BTreeMap;

type Color = Option<[u8; 3]>;
type Tri = [usize; 3];
type Shapes = Vec<Vec<Vec<[f64; 2]>>>;

// Project the oriented boundary strictly above (or below) the cut. Its winding
// gives the material cross section on that side, including holes and islands.
fn section(parts: &[solid::Part], k: usize, h: f64, above: bool) -> Shapes {
    let (u, v) = ((k + 1) % 3, (k + 2) % 3);
    let inside = |z: f64| if above { z > h } else { z < h };
    let mut contours = Vec::new();
    for part in parts {
        for t in part.mesh.indices.as_chunks::<3>().0 {
            let p = [t[0], t[1], t[2]].map(|i| part.mesh.points[i].map(f64::from));
            let mut contour = Vec::new();
            for j in 0..3 {
                let (a, b) = (p[j], p[(j + 1) % 3]);
                if inside(a[k]) {
                    contour.push([a[u], a[v]]);
                }
                if inside(a[k]) != inside(b[k]) {
                    let t = (h - a[k]) / (b[k] - a[k]);
                    contour.push([a[u] + t * (b[u] - a[u]), a[v] + t * (b[v] - a[v])]);
                }
            }
            if contour.len() >= 3 {
                contours.push(contour);
            }
        }
    }
    contours.simplify_shape(if above {
        FillRule::Positive
    } else {
        FillRule::Negative
    })
}

fn push(out: &mut Mesh, p: [[f32; 3]; 3], color: Color) {
    let ids = p.map(|v| out.vertex(v));
    out.indices.extend(ids);
    out.colors.push(color);
}

pub fn recover(source: &Mesh) -> Option<Vec<solid::Part>> {
    recover_on_planes(source).or_else(|| {
        let mut aligned = Mesh::default();
        for (tri, &color) in source.indices.as_chunks::<3>().0.iter().zip(&source.colors) {
            let t = [tri[0], tri[1], tri[2]].map(|i| {
                aligned.vertex(
                    source.points[i].map(|v| ((f64::from(v) * 10000.).round() / 10000.) as f32),
                )
            });
            if t[0] != t[1] && t[1] != t[2] && t[2] != t[0] {
                aligned.indices.extend(t);
                aligned.colors.push(color);
            }
        }
        recover_on_planes(&aligned)
    })
}
fn recover_on_planes(source: &Mesh) -> Option<Vec<solid::Part>> {
    let mut groups = BTreeMap::<(usize, u32, Color), Vec<Tri>>::new();
    let mut out = Mesh::default();
    for (t, &color) in source.indices.as_chunks::<3>().0.iter().zip(&source.colors) {
        let t = [t[0], t[1], t[2]];
        let p = t.map(|i| source.points[i]);
        if let Some(k) = (0..3).find(|&k| p[0][k] == p[1][k] && p[0][k] == p[2][k]) {
            let (i, j) = ((k + 1) % 3, (k + 2) % 3);
            let area = (f64::from(p[1][i]) - f64::from(p[0][i]))
                * (f64::from(p[2][j]) - f64::from(p[0][j]))
                - (f64::from(p[1][j]) - f64::from(p[0][j]))
                    * (f64::from(p[2][i]) - f64::from(p[0][i]));
            if area != 0. {
                groups
                    .entry((k, p[0][k].to_bits(), color))
                    .or_default()
                    .push(t);
            }
        } else {
            push(&mut out, p, color);
        }
    }
    let mut interfaces = Vec::new();
    for ((k, h, color), tris) in groups {
        if tris.len() < 3 {
            for tri in tris {
                push(&mut out, tri.map(|i| source.points[i]), color);
            }
            continue;
        }
        let (u, v) = ((k + 1) % 3, (k + 2) % 3);
        let polygons: Vec<_> = tris
            .iter()
            .map(|t| {
                t.map(|i| {
                    [
                        f64::from(source.points[i][u]),
                        f64::from(source.points[i][v]),
                    ]
                })
                .to_vec()
            })
            .collect();
        let sign = |p: &Vec<[f64; 2]>| {
            (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0])
        };
        if !(polygons.iter().any(|p| sign(p) > 0.) && polygons.iter().any(|p| sign(p) < 0.)) {
            for tri in tris {
                push(&mut out, tri.map(|i| source.points[i]), color);
            }
            continue;
        }
        let (forward, backward): (Vec<_>, Vec<_>) =
            polygons.iter().cloned().partition(|p| sign(p) > 0.);
        let overlap = forward.overlay(&backward, OverlayRule::Intersect, FillRule::NonZero);
        interfaces.push((k, f64::from(f32::from_bits(h)), overlap));
        for (positive, rule) in [(true, FillRule::Positive), (false, FillRule::Negative)] {
            let shapes = polygons.simplify_shape(rule);
            for shape in shapes {
                let mut points = Vec::new();
                let mut holes = Vec::new();
                for ring in shape {
                    if !points.is_empty() {
                        holes.push(points.len());
                    }
                    points.extend(ring);
                }
                let xy: Vec<_> = points.iter().flatten().copied().collect();
                let indices = earcutr::earcut(&xy, &holes, 2).ok()?;
                if indices.is_empty() {
                    return None;
                }
                for t in indices.as_chunks::<3>().0 {
                    let mut p = [t[0], t[1], t[2]].map(|i| points[i]);
                    let [a, b, c] = p;
                    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                    if area == 0. {
                        continue;
                    }
                    if (area > 0.) != positive {
                        p.swap(1, 2);
                    }
                    push(
                        &mut out,
                        p.map(|xy| {
                            let mut p = [0.; 3];
                            p[k] = f32::from_bits(h);
                            p[u] = xy[0] as f32;
                            p[v] = xy[1] as f32;
                            p
                        }),
                        color,
                    );
                }
            }
        }
    }
    if interfaces.is_empty() || out.indices.len() > 150000 {
        return None;
    }
    let parts = solid::assembly(&out).or_else(|| repair::shells(&out))?;
    for (axis, height, overlap) in interfaces {
        if overlap.is_empty() {
            continue;
        }
        for above in [true, false] {
            let material = section(&parts, axis, height, above);
            if !overlap
                .overlay(&material, OverlayRule::Difference, FillRule::NonZero)
                .is_empty()
            {
                return None;
            }
        }
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(mesh: &mut Mesh, corners: [[f32; 3]; 4]) {
        for t in [[0, 1, 2], [0, 2, 3]] {
            push(mesh, t.map(|i| corners[i]), None);
        }
    }

    fn adjacent_boxes() -> Mesh {
        let mut mesh = Mesh::default();
        for x in [0., 1.] {
            let points = [
                [x, 0., 0.],
                [x + 1., 0., 0.],
                [x + 1., 1., 0.],
                [x, 1., 0.],
                [x, 0., 1.],
                [x + 1., 0., 1.],
                [x + 1., 1., 1.],
                [x, 1., 1.],
            ];
            for f in [
                [0, 3, 2, 1],
                [4, 5, 6, 7],
                [0, 1, 5, 4],
                [1, 2, 6, 5],
                [2, 3, 7, 6],
                [3, 0, 4, 7],
            ] {
                quad(&mut mesh, f.map(|i| points[i]));
            }
        }
        mesh
    }

    #[test]
    fn facing_partitions_have_material_on_both_sides() {
        assert_eq!(recover(&adjacent_boxes()).unwrap().len(), 1);
    }

    #[test]
    fn double_sided_sheet_extending_outside_the_boxes_survives() {
        let mut mesh = adjacent_boxes();
        let sheet = [[1., 1., 0.], [1., 2., 0.], [1., 2., 1.], [1., 1., 1.]];
        quad(&mut mesh, sheet);
        quad(&mut mesh, [sheet[3], sheet[2], sheet[1], sheet[0]]);
        assert!(recover(&mesh).is_none());
    }
}
