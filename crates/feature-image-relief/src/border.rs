//! The wall at the border of the surface an image lies on. The border's points stay, so the surface
//! still meets its neighbours, and where the image raises (or sinks) the surface right up to it, the
//! relief climbs from the border over the first row of triangles. The image itself asks for no small
//! triangles there (it may be level for a long way), so the border does: as fine as one of the
//! image's own steep walls takes, and coarser farther in. The climb is then a wall, not a wide slope.

use cad_geom::relief::border::BorderSizes;
use cad_values::Vec3;

use crate::picture::Level;
use crate::{GRADE, Relief};

/// A climb lower than this share of the resolution asks for nothing: it is within what the relief's
/// surface may lie off when its points are thinned. Not for an image of one level, whose border is
/// all that shows its height.
const LEAST: f64 = 0.05;

/// The most pieces a border is cut into.
const MOST_PIECES: f64 = 200_000.0;

/// The pieces of a border the image raises the surface along, each with the triangle side it asks.
#[derive(Default)]
pub(crate) struct Border(BorderSizes);

impl Border {
    /// The border `lines` (the straight pieces it is made of), for a relief laid as `r`, its steep
    /// walls' triangles at most `finer` times finer than the resolution; `detail`: the image has
    /// slopes of its own; `level` is what it has at a point of the border.
    pub(crate) fn new(lines: &[[Vec3; 2]], r: &Relief, finer: f64, detail: bool, level: impl Fn(Vec3) -> Option<Level>) -> Border {
        let least = if detail { LEAST * r.resolution } else { 0.0 };
        let climb = |p: Vec3| level(p).map_or(0.0, |l| l.climb(r));
        let side = |p: Vec3, q: Vec3| {
            let most = climb(p).max(climb(q));
            (most > least).then(|| r.resolution / (most / r.resolution).clamp(1.0, finer.max(1.0)))
        };
        Border(BorderSizes::new(lines, r.resolution, MOST_PIECES, side, GRADE))
    }

    /// Whether the image raises the surface nowhere along its border.
    pub(crate) fn is_level(&self) -> bool {
        self.0.is_level()
    }

    /// The longest triangle side asked at `p` (mm): growing with the distance from the nearest raised
    /// piece of the border. NaN when there is none.
    pub(crate) fn size(&self, p: Vec3) -> f64 {
        self.0.size(p)
    }
}
