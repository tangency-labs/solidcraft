//! Merge Edge: two open rims become one, on one cage or across two. The kernel pairs the points
//! along the rims and places them (`cad_geom::cage_merge`); here the creases follow and a refusal
//! gets its words.
use super::{Cage, EdgeCrease, Result, SubdivisionError, VertexCrease, bad, key};
use cad_geom::cage_merge::{self as kernel, MAX_RIM, Unmerged};
use std::collections::{BTreeMap, BTreeSet};

pub use cad_geom::cage_merge::Keep;

/// A cage with two of its rims merged.
#[derive(Clone, Debug)]
pub struct Merged {
    pub cage: Cage,
    /// Where each point of the cage went. The two points of a merged pair went to the same point.
    pub map: BTreeMap<usize, usize>,
    /// The same for the points of the other cage, by their numbers there.
    pub other: BTreeMap<usize, usize>,
    /// The second rim as it was merged: given, or found on the other cage, in its numbers.
    pub second: Vec<[usize; 2]>,
    /// How many pairs of points became one point.
    pub pairs: usize,
    /// The largest distance between the two points of a pair before.
    pub gap: f64,
    /// Whether the piece of the second rim was turned over to face the same way as the first.
    pub flipped: bool,
}

impl Cage {
    /// Merge the rim of the open edges `second` into the rim of the open edges `first`.
    ///
    /// With `other`, the second rim is on that cage, which is in the same coordinates, and all of
    /// it joins this cage: its points come after this cage's. `second` then names edges of `other`;
    /// without it the nearest stretch of `other`'s openings with as many edges is taken. A pair of
    /// points goes where `keep` says and takes the place of its point on the first rim in the
    /// numbering; the points after a dropped one move up. Where both points or both edges of a
    /// pair have a crease, the larger sharpness stays, as for Weld.
    pub fn merge_rims(&self, other: Option<&Cage>, first: &[[usize; 2]], second: Option<&[[usize; 2]]>, keep: Keep) -> Result<Merged> {
        self.validate()?;
        // This cage's points keep their numbers in the union, the other's come after them.
        let own = self.points.len();
        // In the union a number past this cage's points would name a point of the other cage.
        if let Some(&edge) = first.iter().find(|edge| other.is_some() && edge.iter().any(|&v| v >= own)) {
            return Err(refused(Unmerged::NotOpen { edge }, own, false));
        }
        let union = other.map(|other| self.disjoint_union(other)).transpose()?;
        let source = union.as_ref().unwrap_or(self);
        let offset = if other.is_some() { own } else { 0 };
        let worded = |why| refused(why, own, other.is_some());
        let controls = kernel::Cage { points: &source.points, faces: &source.faces };
        // In the other cage's numbers when there is one, given or found.
        let second: Vec<[usize; 2]> = match (second, other) {
            (Some(edges), _) => edges.to_vec(),
            (None, None) => return Err(bad("select the edges of the second rim, or another Form to merge with")),
            (None, Some(_)) => {
                let found = kernel::nearest(controls, first, own).map_err(worded)?;
                found.into_iter().map(|edge| edge.map(|v| v.saturating_sub(own))).collect()
            }
        };
        let shifted: Vec<[usize; 2]> = second.iter().map(|edge| edge.map(|v| v.saturating_add(offset))).collect();
        let merged = kernel::merged(controls, first, &shifted, keep).map_err(worded)?;
        let to = |v: usize| merged.map.get(v).copied().ok_or_else(|| bad("missing merged point"));
        let mut creases = Sharpest::default();
        for crease in &source.edge_creases {
            creases.edge([to(crease.edge[0])?, to(crease.edge[1])?], crease.sharpness);
        }
        for crease in &source.vertex_creases {
            creases.vertex(to(crease.vertex)?, crease.sharpness);
        }
        let (edge_creases, vertex_creases) = creases.creases();
        let cage = Cage { points: merged.points, faces: merged.faces, edge_creases, vertex_creases };
        cage.validate()?;
        // Without another cage the source has only this cage's points, and the second map is empty.
        let went = |from: usize, to: usize| (from..to).filter_map(|v| Some((v - from, *merged.map.get(v)?))).collect();
        Ok(Merged {
            cage,
            map: went(0, own),
            other: went(own, source.points.len()),
            second,
            pairs: merged.pairs.len(),
            gap: merged.gap,
            flipped: merged.flipped,
        })
    }

    /// The runs of open edges among `edges`: each a stretch of one opening or a whole one, with
    /// its edges as given, in order along the opening. The run with the edge given first comes
    /// first. Edges that are not open, or not edges, are left out.
    pub fn rim_runs(&self, edges: &[[usize; 2]]) -> Result<Vec<Vec<[usize; 2]>>> {
        let controls = kernel::Cage { points: &self.points, faces: &self.faces };
        kernel::runs(controls, edges).map_err(|why| refused(why, self.points.len(), false))
    }

    /// The two halves of a run of open edges that closes like a zip when they merge: a stretch
    /// with two ends and an even number of edges, in order along the opening, around a middle
    /// point with three or more faces. The tip of a notch or of a slit is such a point. A point
    /// of the outline with one face or two is not: there the two halves are one straight rim, and
    /// merged they would fold it back onto itself.
    pub fn zip_halves<'a>(&self, run: &'a [[usize; 2]]) -> Option<[&'a [[usize; 2]]; 2]> {
        let (first, second) = run.split_at(run.len() / 2);
        let points: BTreeSet<usize> = run.iter().flatten().copied().collect();
        // A whole opening has as many points as edges and no middle.
        if first.len() != second.len() || points.len() != run.len() + 1 {
            return None;
        }
        let tip = first.last()?.iter().find(|point| second.first().is_some_and(|edge| edge.contains(point)))?;
        (self.faces.iter().filter(|face| face.contains(tip)).count() >= 3).then_some([first, second])
    }
}

/// Creases gathered onto the points of a joined cage: where two fall on one edge or on one point,
/// the larger sharpness stays. Weld and Merge Edge join creases this way.
#[derive(Default)]
pub(crate) struct Sharpest {
    edges: BTreeMap<(usize, usize), f64>,
    vertices: BTreeMap<usize, f64>,
}
impl Sharpest {
    pub(crate) fn edge(&mut self, [a, b]: [usize; 2], sharpness: f64) {
        self.edges.entry(key(a, b)).and_modify(|kept| *kept = kept.max(sharpness)).or_insert(sharpness);
    }
    pub(crate) fn vertex(&mut self, vertex: usize, sharpness: f64) {
        self.vertices.entry(vertex).and_modify(|kept| *kept = kept.max(sharpness)).or_insert(sharpness);
    }
    /// The creases of the edges and those of the points, each in the order of their points.
    pub(crate) fn creases(self) -> (Vec<EdgeCrease>, Vec<VertexCrease>) {
        let edges = self.edges.into_iter().map(|((a, b), sharpness)| EdgeCrease { edge: [a, b], sharpness }).collect();
        let vertices = self.vertices.into_iter().map(|(vertex, sharpness)| VertexCrease { vertex, sharpness }).collect();
        (edges, vertices)
    }
}

/// Why the kernel did not merge, in words. The points are numbered as before the merge, and a
/// merged pair goes by its point on the first rim. Points of the other cage come after the `own`
/// points of this one and are named by their numbers there.
fn refused(why: Unmerged, own: usize, other: bool) -> SubdivisionError {
    // "points 3 and 7", "point 2 of the other Form", or both joined.
    let points = |ids: &[usize]| {
        let listed = |ids: Vec<usize>, whose: &str| {
            let names: Vec<String> = ids.iter().map(usize::to_string).collect();
            match names.split_last() {
                Some((last, rest)) if !rest.is_empty() => Some(format!("points {} and {last}{whose}", rest.join(", "))),
                Some((only, _)) => Some(format!("point {only}{whose}")),
                None => None,
            }
        };
        let theirs = |v: &&usize| other && **v >= own;
        let own_points = listed(ids.iter().filter(|v| !theirs(v)).copied().collect(), "");
        let other_points = listed(ids.iter().filter(theirs).map(|v| v - own).collect(), " of the other Form");
        [own_points, other_points].into_iter().flatten().collect::<Vec<_>>().join(" and ")
    };
    let rim = |first: bool| if first { "first" } else { "second" };
    let edges = |count: usize| if count == 1 { "1 edge".to_owned() } else { format!("{count} edges") };
    SubdivisionError(match why {
        Unmerged::Layout => "the cage is not one valid surface with finite points".into(),
        Unmerged::Empty { first } => format!("the {} rim has no edges; select open edges for both rims", rim(first)),
        Unmerged::NotOpen { edge: [a, b] } => {
            format!("{} are not the two ends of an edge on an open rim; Merge Edge joins edges that have a face on one side only", points(&[a, b]))
        }
        Unmerged::Apart { first } => {
            format!("the edges of the {} rim are not one run along one opening; select edges that follow one another", rim(first))
        }
        Unmerged::TooLong { first } => format!("the {} rim has more than {MAX_RIM} edges", rim(first)),
        Unmerged::Shared { edge: [a, b] } => format!("the edge between {} is in both rims; an edge merges with another edge", points(&[a, b])),
        Unmerged::Ends { first_closed } => format!(
            "the {} rim is a whole opening and the {} rim is a stretch with two ends; merge two whole openings or two stretches",
            rim(first_closed),
            rim(!first_closed)
        ),
        Unmerged::Uneven { first, second } => format!(
            "the first rim has {} and the second has {}; the points are paired one to one, so both rims need the same number of edges: insert an edge \
             across the shorter rim, delete edges along the longer one, or bridge the two openings instead",
            edges(first),
            edges(second)
        ),
        Unmerged::Collapsed { points: [a, b] } => {
            format!("{} would become one point, but both are corners of one face, which would lose a side", points(&[a, b]))
        }
        Unmerged::Overlapping { edge: [a, b] } => {
            format!("the edge between {} would get a third face; the two rims lie too close along the surface to be merged", points(&[a, b]))
        }
        Unmerged::Doubled { corners } => {
            format!("two faces would end up with the same corners ({}); keep at least one more row of faces between the two rims", points(&corners))
        }
        Unmerged::Pinched { point: at } => format!("the surface would touch itself at {} only", points(&[at])),
        Unmerged::NoLength { edge: [a, b] } => format!(
            "{} would lie at the same place, and the edge between them would have no length; move one of them first, or put the merged points \
             somewhere else",
            points(&[a, b])
        ),
        Unmerged::NoArea { corners } => format!(
            "the face at {} would have no area, because its corners would lie on one line; put the merged points somewhere else, or move one of \
             them first",
            points(&corners)
        ),
        Unmerged::NoStretch { rims, .. } if rims.is_empty() => "the other Form has no open rim".into(),
        Unmerged::NoStretch { edges: wanted, closed, rims } => {
            let mut sizes: Vec<String> = rims.iter().map(usize::to_string).collect();
            sizes.dedup();
            let sizes = match sizes.split_last() {
                Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
                _ => sizes.concat(),
            };
            if closed {
                format!(
                    "the selected opening has {}, and the other Form has no opening with as many (its openings have {sizes}); the points are paired \
                     one to one: insert or delete edges until both have the same number, or bridge the two openings instead",
                    edges(wanted)
                )
            } else {
                format!(
                    "the selected stretch has {} with two ends and needs an opening of at least {}; the other Form's openings have {sizes}",
                    edges(wanted),
                    edges(wanted + 1)
                )
            }
        }
        Unmerged::TooMuchWork => "the rims are too long to search for the nearest stretch; give the edges of the second rim".into(),
    })
}

#[cfg(test)]
mod tests;
