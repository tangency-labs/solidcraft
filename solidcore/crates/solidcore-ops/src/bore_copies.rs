//! Whether round bores of one feature are one hole or several, and how a hole's faces are bounded:
//! what a hole callout reads of the copies a pattern or mirror makes. The relation of two bores is
//! solidcore's ([`solidcore::geom::bore_copies::relate`]); how a face is bounded is read from the
//! record's loops ([`face_loops`]). Ops adapts plain numbers and walks the record.

use solidcore::geom::bore_copies as k;
use solidcore::Vec3;
use solidcore_record::brep::{Brep, Loop};

pub use k::{Relation, PARALLEL_DEG};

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

/// `Some(1.0)` where the directions `a` and `b` are parallel to [`PARALLEL_DEG`] and point the
/// same way, `Some(-1.0)` where they point against each other, `None` where they are not parallel
/// or either is zero ([`k::along`]).
#[must_use]
pub fn along(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    k::along(vec3(a), vec3(b))
}

/// How far `p` is from `origin` along the unit `axis`, signed.
#[must_use]
pub fn level(origin: [f64; 3], axis: [f64; 3], p: [f64; 3]) -> f64 {
    vec3(p).distance_along(vec3(origin), vec3(axis))
}

/// How far `p` is from the line through `origin` along `axis` ([`k::across`]).
#[must_use]
pub fn across(origin: [f64; 3], axis: [f64; 3], p: [f64; 3]) -> f64 {
    k::across(vec3(origin), vec3(axis), vec3(p))
}

/// How far along and out from an axis the vertices bounding some faces reach ([`extent`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    /// The lowest and highest [`level`] of the vertices.
    pub span: [f64; 2],
    /// The farthest any of them is from the axis ([`across`]).
    pub reach: f64,
}

/// How far along `axis` from `origin`, and how far out from that line, the vertices bounding the
/// `faces` of `record` reach: a bore's wall, a counterbore's or a countersink's, as far as its
/// edges' ends say (the rim of a wall on a curved face bulges past them). `None` for a face not in
/// the record or faces with no edge.
#[must_use]
pub fn extent(record: &Brep, faces: &[usize], origin: [f64; 3], axis: [f64; 3]) -> Option<Extent> {
    let mut out: Option<Extent> = None;
    for e in used_edges(record, faces)? {
        for v in record.edges.get(e as usize)?.vertices {
            let p = record.vertices.get(v as usize)?.point;
            let (t, r) = (level(origin, axis, p), across(origin, axis, p));
            out = Some(match out {
                None => Extent {
                    span: [t, t],
                    reach: r,
                },
                Some(x) => Extent {
                    span: [x.span[0].min(t), x.span[1].max(t)],
                    reach: x.reach.max(r),
                },
            });
        }
    }
    out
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

/// How face `face` of `record` is bounded, as one hole's faces `group` see it: for each closed
/// boundary of it, how many runs of edges (edges in a row against one face) run against another
/// face of `group` and against a face outside it (or no face), and whether a seam (an edge whose
/// every use is on `face`) closes it, sorted. A loop that crosses the face's own seam is cut there
/// into its boundaries (a cylinder's one loop is its two rims), each of them closed where the seam
/// is. A run counts once however many edges it has, so neither a vertex that only splits an edge
/// (where a neighbour's own seam crosses it) nor where the face's own seam lies changes anything.
/// Two holes whose faces are bounded alike, face for face, meet the rest of the part alike: a
/// part's end, a chamfer or another cut that notches one adds a run against a face outside the
/// group to a boundary, or joins two, whatever the surface that cut it. `None` for a face, edge or
/// use not in the record.
#[must_use]
pub fn face_loops(record: &Brep, face: usize, group: &[usize]) -> Option<Vec<[usize; 3]>> {
    let mut out = Vec::new();
    for l in &record.faces.get(face)?.loops {
        // Each edge: `None` along a seam, else `(0 in the group or 1 outside, the face beside it)`.
        let mut marks: Vec<Option<(usize, Option<usize>)>> = Vec::new();
        if let Loop::Edges { edges } = l {
            for u in edges {
                let edge = record.edges.get(u.edge as usize)?;
                let others: Vec<usize> = edge
                    .uses
                    .iter()
                    .map(|x| x.face as usize)
                    .filter(|f| *f != face)
                    .collect();
                marks.push(if others.is_empty() && edge.uses.len() > 1 {
                    None
                } else {
                    Some(
                        match others.iter().copied().filter(|f| group.contains(f)).min() {
                            Some(g) => (0, Some(g)),
                            None => (1, others.iter().copied().min()),
                        },
                    )
                });
            }
        }
        // Start just after a seam, so no boundary is cut where the loop's list begins.
        let seamed = marks.iter().any(Option::is_none);
        if let Some(k) = marks.iter().position(Option::is_none) {
            marks.rotate_left(k + 1);
        }
        let mut chains: Vec<Vec<(usize, Option<usize>)>> = vec![Vec::new()];
        for m in marks {
            match (m, chains.last_mut()) {
                (None, _) => chains.push(Vec::new()),
                (Some(run), Some(chain)) if chain.last() != Some(&run) => chain.push(run),
                _ => {}
            }
        }
        for mut chain in chains.into_iter().filter(|c| !c.is_empty()) {
            if chain.len() > 1 && chain.first() == chain.last() {
                chain.pop();
            }
            let mut counts = [0usize, 0, usize::from(seamed)];
            for (k, _) in chain {
                if let Some(c) = counts.get_mut(k) {
                    *c += 1;
                }
            }
            out.push(counts);
        }
    }
    out.sort_unstable();
    Some(out)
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
        assert_eq!(along([0.0, 0.0, 2.0], [0.0, 0.0, -1.0]), Some(-1.0));
        assert_eq!(along([0.0, 0.0, 1.0], [0.0, 0.0, 3.0]), Some(1.0));
        assert_eq!(along([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]), None);
        assert_eq!(
            across([1.0, 0.0, 0.0], [0.0, 0.0, 2.0], [4.0, 4.0, 9.0]),
            5.0
        );
    }
}
