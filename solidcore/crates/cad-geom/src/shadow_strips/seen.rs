//! One side of a face as seen along the view: its outline in the picture, and how high it lies
//! at each point of it.

use cad_values::Vec3;

use super::{Patch, Shape, View, around};
use crate::det;
use crate::vec_geom::{EPS, Vec3Geom as _};

/// A straight piece of an outline in the picture, its ends as `[x, y]`.
pub(super) type Edge = [[f64; 2]; 2];

/// A patch that can't be read: a number that is not finite, a direction, a radius or an
/// outward side that is degenerate, no loop or a loop of fewer than two corners, or a line
/// where a round face turns over that the outline crosses an odd number of times.
#[derive(Clone, Copy, Debug)]
pub(super) struct Unusable;

/// The part of a patch that faces one way along the view, seen along it.
pub(super) struct Seen {
    pub(super) face: usize,
    pub(super) solid: usize,
    /// 1.0 for the part that faces up, -1.0 for the part that faces down. A box has no facing
    /// of its own and keeps the side it was asked for.
    pub(super) side: f64,
    /// The surface, its directions made of length one. For a piece, the plane it lies in.
    pub(super) shape: Shape,
    /// It is one of the many pieces of a curved face.
    pub(super) piece: bool,
    pub(super) edges: Vec<Edge>,
    /// How high the two ends of each edge lie; none for a box.
    pub(super) rises: Vec<[f64; 2]>,
    /// The least `[x, y]` of the outline.
    pub(super) min: [f64; 2],
    /// The greatest `[x, y]` of the outline.
    pub(super) max: [f64; 2],
    /// No point of it lies lower along the view's `up`, neither of its outline nor of its
    /// surface there.
    pub(super) low: f64,
    /// No point of it lies higher.
    pub(super) high: f64,
    /// How far the outline may lie from the true edge.
    pub(super) error: f64,
}

impl Seen {
    /// The part of the patch that itself faces up (`side` 1.0) or down (-1.0); `Ok(None)`
    /// when nothing of it does.
    ///
    /// # Errors
    ///
    /// [`Unusable`] when the patch or the view can't be read. It may still cover others, so
    /// it must not be left out as if it faced neither way.
    pub(super) fn new(patch: &Patch, view: &View, side: f64) -> Result<Option<Seen>, Unusable> {
        // No loop at all is an outline that was not read, not a face that faces neither way.
        let short = patch.rings.is_empty() || patch.rings.iter().any(|ring| ring.len() < 2);
        if short || !(patch.is_finite() && view.is_finite() && side.is_finite()) {
            return Err(Unusable);
        }
        let mut shape = patch.shape;
        let edges_as_given = || {
            let edges = patch.rings.iter().flat_map(|ring| around(ring));
            edges.map(|(a, b)| [*a, *b]).collect()
        };
        if let Shape::Piece { normal, faces } = shape {
            // Its corners all lie in its plane, so any of them names it.
            let on = patch.rings.iter().flatten().next().ok_or(Unusable)?;
            let faces = faces.normalized().ok_or(Unusable)?.dot(view.up) * side;
            let normal = normal.normalized().ok_or(Unusable)?;
            // Edge on to the view it is a line there, and has no height.
            if faces <= EPS || normal.dot(view.up).abs() <= EPS {
                return Ok(None);
            }
            shape = Shape::Plane { normal, on: *on };
        }
        let piece = matches!(patch.shape, Shape::Piece { .. });
        let outline: Vec<[Vec3; 2]> = match &mut shape {
            // Its own normals say which way it faces, not the plane.
            Shape::Plane { .. } if piece => edges_as_given(),
            Shape::Plane { normal, .. } => {
                *normal = normal.normalized().ok_or(Unusable)?;
                if normal.dot(view.up) * side <= EPS {
                    return Ok(None);
                }
                edges_as_given()
            }
            Shape::Cylinder {
                origin,
                axis,
                radius,
                outward,
            } => {
                *axis = axis.normalized().ok_or(Unusable)?;
                if *radius <= EPS || outward.abs() != 1.0 {
                    return Err(Unusable);
                }
                let part = facing_part(
                    &patch.rings,
                    *origin,
                    *axis,
                    *radius,
                    *outward * side,
                    view.up,
                )?;
                let Some(part) = part else { return Ok(None) };
                part
            }
            Shape::Piece { .. } | Shape::Box => edges_as_given(),
        };
        let see = |p: Vec3| [p.dot(view.x), p.dot(view.y)];
        let (edges, rises): (Vec<Edge>, Vec<[f64; 2]>) = if matches!(shape, Shape::Box) {
            let edges = hull(outline.iter().flatten().map(|p| see(*p)).collect());
            (edges, Vec::new())
        } else {
            let lines = outline.iter();
            lines
                .map(|line| (line.map(see), line.map(|p| p.dot(view.up))))
                .unzip()
        };
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for &[x, y] in edges.iter().flatten() {
            min = [min[0].min(x), min[1].min(y)];
            max = [max[0].max(x), max[1].max(y)];
        }
        let (mut low, mut high) = outline
            .iter()
            .flatten()
            .map(|p| p.dot(view.up))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), h| {
                (low.min(h), high.max(h))
            });
        match shape {
            // A corner a little off a steep plane lies far above or below it.
            Shape::Plane { normal, on } => {
                for &at in edges.iter().flatten() {
                    let height = plane_height(normal, on, view, at);
                    (low, high) = (low.min(height), high.max(height));
                }
            }
            // A round face can bulge past its outline, by less than its radius.
            Shape::Cylinder { radius, .. } => (low, high) = (low - radius, high + radius),
            Shape::Piece { .. } | Shape::Box => {}
        }
        Ok((!edges.is_empty()).then_some(Seen {
            face: patch.face,
            solid: patch.solid,
            side,
            shape,
            piece,
            edges,
            rises,
            min,
            max,
            low,
            high,
            error: patch.error,
        }))
    }

    /// How high the surface lies along the view's `up` at a point of the picture. For a box,
    /// its top when asked for the side that faces up, its bottom for the other.
    pub(super) fn height(&self, view: &View, at: [f64; 2]) -> f64 {
        match self.shape {
            Shape::Plane { normal, on } => plane_height(normal, on, view, at),
            Shape::Cylinder {
                origin,
                axis,
                radius,
                outward,
            } => {
                // |from + t × rise| = radius, both taken square to the axis.
                let from = view.x * at[0] + view.y * at[1] - origin;
                let from = from - axis * from.dot(axis);
                let rise = view.up - axis * view.up.dot(axis);
                let (a, b) = (rise.len2(), from.dot(rise));
                // Taken from the point of the line nearest the axis: the squares of a point far
                // from the axis would lose the radius to rounding.
                let nearest = from - rise * (b / a);
                let root = det::sqrt((a * (radius * radius - nearest.len2())).max(0.0));
                (root * outward * self.side - b) / a
            }
            // A piece is kept as its plane, so this is a box.
            Shape::Piece { .. } | Shape::Box => {
                if self.side > 0.0 {
                    self.high
                } else {
                    self.low
                }
            }
        }
    }
}

/// How high the plane through `on` lies at a point of the picture.
fn plane_height(normal: Vec3, on: Vec3, view: &View, at: [f64; 2]) -> f64 {
    let base = view.x * at[0] + view.y * at[1];
    normal.dot(on - base) / normal.dot(view.up)
}

/// Whether a point of the picture lies inside the outline with these edges, by the even-odd
/// count of those beyond it in y.
pub(super) fn holds(edges: &[Edge], at: [f64; 2]) -> bool {
    let above = edges.iter().filter(|&&[a, b]| {
        (a[0] > at[0]) != (b[0] > at[0])
            && a[1] + (b[1] - a[1]) * (at[0] - a[0]) / (b[0] - a[0]) > at[1]
    });
    above.count() % 2 == 1
}

/// The outline of the part of a cylindrical face whose normal out of the material has a share
/// along `up`, of the sign `sign` gives it (`outward` times the side asked for). `None` where
/// the axis runs along `up`, so that no part has.
fn facing_part(
    rings: &[Vec<Vec3>],
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    sign: f64,
    up: Vec3,
) -> Result<Option<Vec<[Vec3; 2]>>, Unusable> {
    let Some(towards) = (up - axis * axis.dot(up)).normalized() else {
        return Ok(None);
    };
    let sideways = axis.cross(towards);
    // Positive on the wanted half; zero along the two straight lines where it turns over.
    let wanted = |p: Vec3| (p - origin).dot(towards) * sign;

    let mut part = Vec::new();
    // Where the outline crosses each turn-over line, by position along the axis.
    let mut left: Vec<(f64, Vec3)> = Vec::new();
    let mut right: Vec<(f64, Vec3)> = Vec::new();
    for ring in rings {
        // Each corner is classed once, so the two edges that meet there cannot disagree.
        // Near a turn-over line its class may be rounding noise. Either class gives nearly the
        // same area, and the loop still crosses the lines in pairs.
        let corners: Vec<(Vec3, f64)> = ring.iter().map(|&p| (p, wanted(p))).collect();
        for (&(p, at_p), &(q, at_q)) in around(&corners) {
            let (p_in, q_in) = (at_p > 0.0, at_q > 0.0);
            if p_in && q_in {
                part.push([p, q]);
            } else if p_in != q_in {
                let cut = p.lerp(q, at_p / (at_p - at_q));
                // The straight piece cuts the corner: move the crossing out to the true
                // radius, or the area near the turn-over line is lost.
                let off = (cut - origin).dot(sideways);
                let cut = cut + sideways * (radius.copysign(off) - off);
                part.push(if p_in { [p, cut] } else { [cut, q] });
                let line = if off > 0.0 { &mut left } else { &mut right };
                line.push(((cut - origin).dot(axis), cut));
            }
        }
    }
    // Along a turn-over line the face lies between each pair of crossings.
    for mut line in [left, right] {
        line.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (pairs, alone) = line.as_chunks::<2>();
        if !alone.is_empty() {
            return Err(Unusable);
        }
        part.extend(pairs.iter().map(|[a, b]| [a.1, b.1]));
    }
    Ok(Some(part))
}

/// The edges of the convex hull of some points of the picture; none for points on one line.
fn hull(mut points: Vec<[f64; 2]>) -> Vec<Edge> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    // Andrew's monotone chain: the lower side left to right, then the upper side back.
    let turn = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let chain = |points: &mut dyn Iterator<Item = &[f64; 2]>| {
        let mut side: Vec<[f64; 2]> = Vec::new();
        for &p in points {
            while let &[.., o, a] = side.as_slice()
                && turn(o, a, p) <= 0.0
            {
                side.pop();
            }
            side.push(p);
        }
        // The last point starts the other side.
        side.pop();
        side
    };
    let mut ring = chain(&mut points.iter());
    ring.extend(chain(&mut points.iter().rev()));
    if ring.len() < 3 {
        return Vec::new();
    }
    around(&ring).map(|(a, b)| [*a, *b]).collect()
}
