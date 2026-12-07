//! The wall at the border of the surface an image lies on. The border's points stay, so the surface
//! still meets its neighbours, and where the image raises (or sinks) the surface right up to it, the
//! relief climbs from the border over the first row of triangles. The image itself asks for no small
//! triangles there (it may be level for a long way), so the border does: as fine as one of the
//! image's own steep walls takes, and coarser farther in. The climb is then a wall, not a wide slope.

use cad_values::Vec3;
use solidcraft_geom::Mesh;
use solidcraft_geom::compare::TriangleTree;

use crate::picture::Level;
use crate::{GRADE, Relief};

/// A climb lower than this share of the resolution asks for nothing: it is within what the relief's
/// surface may lie off when its points are thinned.
const LEAST: f64 = 0.05;

/// The most pieces a border is cut into.
const MOST_PIECES: f64 = 200_000.0;

/// The pieces of a border the image raises the surface along, each with the triangle side it asks.
#[derive(Default)]
pub(crate) struct Border {
    pieces: Option<TriangleTree>,
    sides: Vec<f64>,
}

impl Border {
    /// The border `lines` (the straight pieces it is made of), for a relief laid as `r`, its steep
    /// walls' triangles at most `finer` times finer than the resolution; `level` is what the image
    /// has at a point of it.
    pub(crate) fn new(lines: &[[Vec3; 2]], r: &Relief, finer: f64, level: impl Fn(Vec3) -> Option<Level>) -> Border {
        let long = |[a, b]: &[Vec3; 2]| {
            let d = *b - *a;
            (d.x * d.x + d.y * d.y + d.z * d.z).sqrt()
        };
        let step = r.resolution.max(lines.iter().map(long).sum::<f64>() / MOST_PIECES);
        let climb = |p: Vec3| level(p).map_or(0.0, |l| l.climb(r));
        let (mut mesh, mut sides) = (Mesh::default(), Vec::new());
        for line in lines {
            let [a, b] = *line;
            let n = (long(line) / step).ceil().max(1.0);
            if !n.is_finite() {
                continue;
            }
            let at = |k: f64| a + (b - a) * (k / n);
            for k in 0..n as usize {
                let (p, q) = (at(k as f64), at(k as f64 + 1.0));
                let most = climb(p).max(climb(q));
                let Ok(first) = u32::try_from(mesh.positions.len()) else { break };
                if most > LEAST * r.resolution {
                    mesh.positions.extend([p, q]);
                    mesh.triangles.push([first, first + 1, first + 1]);
                    sides.push(r.resolution / (most / r.resolution).clamp(1.0, finer.max(1.0)));
                }
            }
        }
        Border { pieces: (!sides.is_empty()).then(|| TriangleTree::new(&mesh)), sides }
    }

    /// Whether the image raises the surface nowhere along its border.
    pub(crate) fn is_level(&self) -> bool {
        self.pieces.is_none()
    }

    /// The longest triangle side asked at `p` (mm): growing with the distance from the nearest raised
    /// piece of the border. NaN when there is none.
    pub(crate) fn size(&self, p: Vec3) -> f64 {
        let nearest = self.pieces.as_ref().and_then(|t| t.nearest(p));
        nearest.and_then(|(far, piece)| Some(self.sides.get(piece as usize)? + GRADE * far)).unwrap_or(f64::NAN)
    }
}
