//! Bevel Edge for a Form's cage: which creases the band keeps, and the words of a refusal. The
//! band is the kernel's.
use super::{Cage, EdgeCrease, Result, bad, key};
use solidcraft_kernel::form_services::form_cage::{self, BevelRefusal, MIN_BEVEL_WIDTH};
use std::collections::{BTreeMap, BTreeSet};

/// The smallest band width in millimetres: the kernel's bound, for the panel's own check.
pub const MIN_WIDTH: f64 = MIN_BEVEL_WIDTH;

const CHAIN: &str = "select at least three connected edges, a closed loop or a chain that reaches the open boundary";

fn words(refusal: BevelRefusal) -> String {
    match refusal {
        BevelRefusal::OpenEdge([a, b]) => format!("edge {a}-{b} is on the Form's open boundary; Bevel Edge needs a face on both sides of an edge"),
        BevelRefusal::Lone([a, b]) => format!("edge {a}-{b} ends inside the Form at both ends, which leaves no room for a band; {CHAIN}"),
        BevelRefusal::Stranded(point) => {
            format!("point {point} lies between two edges that both end inside the Form, which leaves no room for a band; {CHAIN}")
        }
        BevelRefusal::NoDirection(point) => {
            format!("the band has no direction to grow in at point {point}: an edge there has no length or runs along the beveled edge")
        }
        BevelRefusal::TooWide { limit } if limit < MIN_BEVEL_WIDTH => "the faces beside the selected edges are too narrow for a band".into(),
        BevelRefusal::TooWide { limit } => {
            format!("a band of this width does not fit beside the selected edges; the largest width that fits is {limit} mm")
        }
    }
}

impl Cage {
    /// Bevel Edge: lay a band two faces wide along `edges`, with a new edge at `width` (mm,
    /// measured square to the edge) on each side of every one of them. The surface then turns
    /// along the edge in a round that is tighter the narrower the band is.
    ///
    /// Every point keeps its number and place, every face its number, and the new points and
    /// faces come after them. A chain that ends inside the Form closes in a point there; one that
    /// reaches the open boundary ends square on it. Where three or more beveled edges meet inside
    /// the Form, each also gets a point on it beside the meeting point, and quads close the corner.
    ///
    /// A crease on a beveled edge goes: the band takes its place. A crease on another edge at a
    /// beveled point stays, on the part of the edge beyond the band and on the new edge across
    /// the band, so it still reaches the point; where several such edges share one new edge, it
    /// gets the sharpest of their creases. Sharp points stay.
    pub fn bevel_edges(&self, edges: &[[usize; 2]], width: f64) -> Result<Self> {
        self.validate()?;
        let bevel = form_cage::bevel_edges(&self.points, &self.faces, edges, width)
            .map_err(|error| bad(&error.to_string()))?
            .map_err(|refusal| bad(&words(refusal)))?;
        let beveled: BTreeSet<_> = edges.iter().map(|&[a, b]| key(a, b)).collect();
        // Where the edge from a beveled point toward a neighbour ends now, by (point, neighbour).
        let mut ends = BTreeMap::new();
        for placed in &bevel.placed {
            for &far in &placed.toward {
                ends.insert((placed.origin, far), placed.point);
            }
        }
        let mut creases: Vec<EdgeCrease> = Vec::new();
        let mut slots = BTreeMap::new();
        let mut crease = |a: usize, b: usize, sharpness: f64| match slots.get(&key(a, b)).and_then(|&slot: &usize| creases.get_mut(slot)) {
            Some(known) => known.sharpness = known.sharpness.max(sharpness),
            None => {
                slots.insert(key(a, b), creases.len());
                creases.push(EdgeCrease { edge: [a, b], sharpness });
            }
        };
        for &EdgeCrease { edge: [a, b], sharpness } in &self.edge_creases {
            if beveled.contains(&key(a, b)) {
                continue;
            }
            let (near, far) = (ends.get(&(a, b)).copied(), ends.get(&(b, a)).copied());
            crease(near.unwrap_or(a), far.unwrap_or(b), sharpness);
            if let Some(near) = near {
                crease(a, near, sharpness);
            }
            if let Some(far) = far {
                crease(b, far, sharpness);
            }
        }
        Self { points: bevel.cage.points, faces: bevel.cage.faces, edge_creases: creases, vertex_creases: self.vertex_creases.clone() }.finish_edit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexCrease;
    use cad_values::Vec3;

    /// A flat sheet of `across` by `up` square faces of 10 mm: point `i + j * (across + 1)` at
    /// (10 i, 10 j, 0).
    fn sheet(across: usize, up: usize) -> Cage {
        let row = across + 1;
        let points = (0..=up).flat_map(|j| (0..=across).map(move |i| Vec3::new(10.0 * i as f64, 10.0 * j as f64, 0.0))).collect();
        let faces =
            (0..up).flat_map(|j| (0..across).map(move |i| vec![i + j * row, i + 1 + j * row, i + 1 + (j + 1) * row, i + (j + 1) * row])).collect();
        Cage { points, faces, edge_creases: Vec::new(), vertex_creases: Vec::new() }
    }
    fn creased(mut cage: Cage, creases: &[([usize; 2], f64)]) -> Cage {
        cage.edge_creases = creases.iter().map(|&(edge, sharpness)| EdgeCrease { edge, sharpness }).collect();
        cage
    }
    /// The creases of `cage`, each edge from its lower point, in order.
    fn creases(cage: &Cage) -> Vec<([usize; 2], f64)> {
        let mut creases: Vec<_> = cage.edge_creases.iter().map(|c| ([c.edge[0].min(c.edge[1]), c.edge[0].max(c.edge[1])], c.sharpness)).collect();
        creases.sort_by_key(|crease| crease.0);
        creases
    }
    fn refusal(cage: &Cage, edges: &[[usize; 2]], width: f64) -> String {
        cage.bevel_edges(edges, width).unwrap_err().to_string()
    }

    #[test]
    fn a_bevel_keeps_points_and_faces_and_drops_the_crease_it_replaces() {
        // The seam x = 10 of a sheet of 2 by 2 faces, points 1, 4 and 7, with a band of 2 mm: the
        // new points 9 to 14 stand at x = 8 and x = 12 on the three lines y = 0, 10 and 20.
        let mut source = creased(sheet(2, 2), &[([1, 4], 3.0), ([4, 3], 2.0), ([4, 5], 1.0), ([0, 1], 4.0), ([5, 8], 2.5)]);
        source.vertex_creases.push(VertexCrease { vertex: 4, sharpness: 1.0 });
        let cage = source.bevel_edges(&[[1, 4], [7, 4]], 2.0).unwrap();
        assert_eq!((cage.points.len(), cage.faces.len()), (15, 8));
        assert_eq!(&cage.points[..9], &source.points[..]);
        assert_eq!(
            cage.points[9..].iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>(),
            [[8.0, 0.0, 0.0], [12.0, 0.0, 0.0], [8.0, 10.0, 0.0], [12.0, 10.0, 0.0], [12.0, 20.0, 0.0], [8.0, 20.0, 0.0]]
        );
        assert!(cage.faces.iter().all(|face| face.len() == 4));
        // The crease on the beveled edge 1-4 went. The creases on 3-4 and 4-5 lie on both parts
        // of their edges, and so does the one on the rim edge 0-1. The crease on 5-8 is as it was.
        assert_eq!(creases(&cage), [([0, 9], 4.0), ([1, 9], 4.0), ([3, 11], 2.0), ([4, 11], 2.0), ([4, 12], 1.0), ([5, 8], 2.5), ([5, 12], 1.0)]);
        assert_eq!(cage.vertex_creases, source.vertex_creases);
    }

    #[test]
    fn creases_follow_edges_that_move_to_a_new_point() {
        // A chain that turns at the middle point 4, from point 1 to point 5. Outside the turn the
        // edges to points 3 and 7 both end at the new point 12 at (8, 12): each keeps its crease,
        // and the new edge 4-12 gets the sharper one.
        let cage = creased(sheet(2, 2), &[([3, 4], 2.0), ([7, 4], 5.0)]).bevel_edges(&[[1, 4], [4, 5]], 2.0).unwrap();
        assert_eq!([cage.points[12].x, cage.points[12].y], [8.0, 12.0]);
        assert_eq!(creases(&cage), [([3, 12], 2.0), ([4, 12], 5.0), ([7, 12], 5.0)]);
        // Two seams of a sheet of 3 by 2 faces, x = 10 and x = 20. The edge 5-6 between them has
        // a new point near each end, 17 at x = 13 and 18 at x = 17, and three parts.
        let cage = creased(sheet(3, 2), &[([5, 6], 2.0)]).bevel_edges(&[[1, 5], [5, 9], [2, 6], [6, 10]], 3.0).unwrap();
        assert_eq!([cage.points[17].x, cage.points[18].x], [13.0, 17.0]);
        assert_eq!(creases(&cage), [([5, 17], 2.0), ([6, 18], 2.0), ([17, 18], 2.0)]);
        // A chain end inside the Form: the last edge is gone, and its crease with it.
        let cage = creased(sheet(2, 2), &[([1, 4], 3.0)]).bevel_edges(&[[1, 4]], 2.0).unwrap();
        assert_eq!((cage.points.len(), cage.faces.len()), (11, 5));
        assert!(cage.edge_creases.is_empty() && !cage.edges().unwrap().contains(&[1, 4]));
        // Three beveled edges meet at the middle point 4, from points 1, 3 and 5. The creased
        // edge from point 7 now ends at the new point 17 at (10, 12), on the band's rim. Four
        // faces close the corner around point 4, and none of their edges joins it to point 17:
        // the crease ends at the band.
        let cage = creased(sheet(2, 2), &[([4, 7], 2.0), ([4, 5], 1.0)]).bevel_edges(&[[1, 4], [3, 4], [4, 5]], 2.0).unwrap();
        assert_eq!((cage.points.len(), cage.faces.len()), (21, 13));
        assert_eq!([cage.points[17].x, cage.points[17].y], [10.0, 12.0]);
        assert_eq!(creases(&cage), [([7, 17], 2.0)]);
    }

    #[test]
    fn refusals_say_what_is_wrong_and_what_fits() {
        let cage = sheet(4, 2);
        for (edges, width, said) in [
            (&[[0, 1]][..], 1.0, "edge 0-1 is on the Form's open boundary; Bevel Edge needs a face on both sides of an edge"),
            (
                &[[6, 7]],
                1.0,
                "edge 6-7 ends inside the Form at both ends, which leaves no room for a band; select at least three connected edges, a closed loop or a chain that reaches the open boundary",
            ),
            (
                &[[6, 7], [7, 8]],
                1.0,
                "point 7 lies between two edges that both end inside the Form, which leaves no room for a band; select at least three connected edges, a closed loop or a chain that reaches the open boundary",
            ),
            // The new points slide on edges of 10 mm.
            (&[[2, 7], [7, 12]], 10.0, "a band of this width does not fit beside the selected edges; the largest width that fits is 9.999 mm"),
            (&[[2, 7], [7, 12]], 0.0, "bevel width must be at least 0.001 mm"),
            (&[[2, 12]], 1.0, "select distinct existing cage edges to bevel"),
        ] {
            assert!(refusal(&cage, edges, width).ends_with(said), "{}", refusal(&cage, edges, width));
        }
        assert!(cage.bevel_edges(&[[2, 7], [7, 12]], 9.999).is_ok());
        // Faces 10 um wide have no width to name.
        let mut narrow = sheet(2, 2);
        for id in [0, 3, 6] {
            narrow.points[id].x = 9.9995;
        }
        assert!(refusal(&narrow, &[[1, 4], [4, 7]], 0.001).ends_with("the faces beside the selected edges are too narrow for a band"));
        // The kernel's tests have the cages that leave the band no direction at a point; the
        // words are checked on their own.
        assert_eq!(
            words(BevelRefusal::NoDirection(1)),
            "the band has no direction to grow in at point 1: an edge there has no length or runs along the beveled edge"
        );
    }
}
