//! Whether round bores of one feature are one hole or several, and whether a bore's wall goes the
//! whole way round: what a hole callout reads of the copies a pattern or mirror makes. The
//! relation of two bores is solidcore's ([`solidcore::geom::bore_copies::relate`]); the wall is
//! read from the record's loops (an edge along the axis that bounds the wall once is where a part's
//! end or another bore cut it). Ops adapts plain numbers and walks the record.

use solidcore::geom::bore_copies as k;
use solidcore::Vec3;
use solidcore_record::brep::{Brep, Curve, Loop};

pub use k::Relation;

/// A round bore: a point on its axis, the unit axis, the radius, and for a blind one the floor and
/// the start on the axis (none: through).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bore {
    /// A point on the axis.
    pub origin: [f64; 3],
    /// The axis direction (unit).
    pub axis: [f64; 3],
    /// The radius.
    pub radius: f64,
    /// A blind bore's floor and start, on the axis.
    pub ends: Option<[[f64; 3]; 2]>,
}

fn vec3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

/// How `a` and `b` stand to each other ([`Relation`]).
#[must_use]
pub fn relate(a: &Bore, b: &Bore) -> Relation {
    let kernel = |b: &Bore| k::Bore {
        origin: vec3(b.origin),
        axis: vec3(b.axis),
        radius: b.radius,
        ends: b.ends.map(|[f, s]| [vec3(f), vec3(s)]),
    };
    k::relate(&kernel(a), &kernel(b))
}

/// Whether the directions `a` and `b` lie along one line, either sense, to `tolerance` in
/// `1 - |cos|`.
#[must_use]
pub fn along_one_line(a: [f64; 3], b: [f64; 3], tolerance: f64) -> bool {
    k::along_one_line(vec3(a), vec3(b), tolerance)
}

/// `1.0` where `a` and `b` point the same way (or across), `-1.0` against each other.
#[must_use]
pub fn sense(a: [f64; 3], b: [f64; 3]) -> f64 {
    k::sense(vec3(a), vec3(b))
}

/// How far `p` is from `origin` along the unit `axis`, signed.
#[must_use]
pub fn level(origin: [f64; 3], axis: [f64; 3], p: [f64; 3]) -> f64 {
    vec3(p).distance_along(vec3(origin), vec3(axis))
}

/// How far `p` is from the line through `origin` along the unit `axis`.
#[must_use]
pub fn across(origin: [f64; 3], axis: [f64; 3], p: [f64; 3]) -> f64 {
    k::distance_from_axis(vec3(origin), vec3(axis), vec3(p))
}

/// The lowest and highest [`level`] of the vertices bounding the `faces` of `record`: how far along
/// `axis` from `origin` a bore's wall reaches, as far as its edges' ends say (the rim of a wall on
/// a curved face bulges past them). `None` for a face not in the record or faces with no edge.
#[must_use]
pub fn wall_span(
    record: &Brep,
    faces: &[usize],
    origin: [f64; 3],
    axis: [f64; 3],
) -> Option<[f64; 2]> {
    let mut span: Option<[f64; 2]> = None;
    for e in used_edges(record, faces)? {
        for v in record.edges.get(e as usize)?.vertices {
            let t = level(origin, axis, record.vertices.get(v as usize)?.point);
            span = Some(span.map_or([t, t], |[lo, hi]| [lo.min(t), hi.max(t)]));
        }
    }
    span
}

/// Each use of an edge by the `faces`' loops, an edge once per use. `None` for a face not in the
/// record.
fn used_edges(record: &Brep, faces: &[usize]) -> Option<Vec<u32>> {
    let mut used = Vec::new();
    for f in faces {
        for l in &record.faces.get(*f)?.loops {
            if let Loop::Edges { edges } = l {
                used.extend(edges.iter().map(|e| e.edge));
            }
        }
    }
    Some(used)
}

/// Whether the wall made of the `faces` of `record` (cylinders about a line along `axis`, of one
/// radius: one face, or the pieces a tangent bore split it into) goes the whole way round: no edge
/// along the axis bounds it once. The one seam of a whole cylinder is an edge both of whose uses are
/// on the wall, as is the edge where two pieces meet; a part's end or another bore cutting the wall
/// leaves a straight edge along the axis with the cutting face on its other side. Rims on any
/// surface are not asked about. `None` for a face or edge not in the record.
#[must_use]
pub fn wall_is_whole(record: &Brep, faces: &[usize], axis: [f64; 3]) -> Option<bool> {
    let used = used_edges(record, faces)?;
    for &e in &used {
        let edge = record.edges.get(e as usize)?;
        let Curve::Line { start, end } = &edge.curve else {
            continue;
        };
        let uses = used.iter().filter(|u| **u == e).count();
        if uses == 1 && k::along_one_line(vec3(*end) - vec3(*start), vec3(axis), 1.0e-9) {
            return Some(false);
        }
    }
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_numbers_read_as_the_kernel_reads_them() {
        let at = |x: f64| Bore {
            origin: [x, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            radius: 3.0,
            ends: None,
        };
        assert_eq!(relate(&at(0.0), &at(0.0)), Relation::Same);
        assert_eq!(relate(&at(0.0), &at(4.0)), Relation::RunTogether);
        assert_eq!(relate(&at(0.0), &at(7.0)), Relation::Apart);
        assert!(along_one_line([0.0, 0.0, 2.0], [0.0, 0.0, -1.0], 1e-9));
        assert_eq!(sense([0.0, 0.0, 1.0], [0.0, 0.0, -2.0]), -1.0);
    }
}
