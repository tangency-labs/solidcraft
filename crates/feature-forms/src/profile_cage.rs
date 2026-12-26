//! What Form Extrude and Form Revolve share on the way from a prepared source to an editable
//! cage: the chain's curves as cad-geom reads them, the cage as a Form saves it, and the words
//! of the refusals that read the same for either tool.
use super::pipe_network::{Chain, PathEdge};
use super::{Cage, EdgeCrease, Result, SubdivisionError, VertexCrease, bad};
use cad_geom::cage_profile::{Path, Piece, ProfileCage, Refused};
use std::collections::BTreeMap;

/// The sharpness that keeps an edge sharp, and a control where it is, at every level. A pipe's
/// flat ends take it too.
pub(crate) const SHARP: f64 = 10.0;
/// The most faces of a profile's cage: a new Form is shown at level 2, 16 quads to a face of
/// its cage, within the mesh budget.
pub const MAX_CAGE_FACES: usize = crate::MAX_FACES / 16;

/// The curves of `chain` in its order, from the prepared source's `edges`. `pieces` has the
/// smooth pieces of an edge under its key; an edge without any is a polyline. The chords between
/// the points of an edge lie at most `tolerance` from its curve.
pub(crate) fn paths<'a>(edges: &'a [PathEdge], chain: &Chain, pieces: &'a BTreeMap<String, Vec<Piece>>, tolerance: f64) -> Result<Vec<Path<'a>>> {
    let path = |&(edge, forward): &(usize, bool)| {
        let edge = edges.get(edge)?;
        Some(Path { points: &edge.points, pieces: pieces.get(&edge.key).map_or(&[], Vec::as_slice), tolerance, forward })
    };
    chain.edges.iter().map(path).collect::<Option<Vec<_>>>().ok_or_else(|| bad("the profile lost a source curve"))
}

/// The cage a Form saves: the sharp edges and the fixed controls of `built` fully sharp.
pub(crate) fn cage(built: ProfileCage) -> Result<Cage> {
    let edge_creases = built.creases.into_iter().map(|edge| EdgeCrease { edge, sharpness: SHARP }).collect();
    let vertex_creases = built.corners.into_iter().map(|vertex| VertexCrease { vertex, sharpness: SHARP }).collect();
    let cage = Cage { points: built.points, faces: built.faces, edge_creases, vertex_creases };
    cage.validate()?;
    Ok(cage)
}

/// The words of a refusal that names no tool. One that a tool words itself, or cannot meet,
/// reads as the last line here.
pub(crate) fn refusal(refused: Refused) -> SubdivisionError {
    match refused {
        Refused::Tangled => bad("the profile has too many sides beside one another to see whether it crosses itself: use fewer or simpler curves"),
        Refused::InwardCorner => {
            bad("closed ends need a profile without a sharp corner that turns inward: turn Close ends off and close the Form with Fill Hole")
        }
        Refused::Cap => bad("the ends of this profile cannot be closed with one grid of quads without folding: \
             try another number of segments, or turn Close ends off and close them with Fill Hole"),
        _ => bad("these curves make no profile for a Form"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    #[test]
    fn a_cage_keeps_its_sharp_edges_and_fixed_controls_fully_sharp() {
        // One quad with a sharp edge and a fixed corner.
        let points = vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
        let built = ProfileCage { points: points.clone(), faces: vec![vec![0, 1, 2, 3]], creases: vec![[0, 1]], corners: vec![2], around: 4 };
        let cage = cage(built.clone()).unwrap();
        assert_eq!((cage.points, cage.faces), (points, vec![vec![0, 1, 2, 3]]));
        assert_eq!(cage.edge_creases, [EdgeCrease { edge: [0, 1], sharpness: 10.0 }]);
        assert_eq!(cage.vertex_creases, [VertexCrease { vertex: 2, sharpness: 10.0 }]);
        // A cage that is none is refused: a control named twice, a face of two controls.
        let twice = ProfileCage { corners: vec![2, 2], ..built.clone() };
        assert!(super::cage(twice).unwrap_err().to_string().contains("duplicate vertex crease"));
        let thin = ProfileCage { faces: vec![vec![0, 1]], ..built };
        assert!(super::cage(thin).is_err());
    }

    #[test]
    fn a_chain_reads_its_curves_in_its_order_with_their_pieces() {
        let edge =
            |key: &str, x: f64| PathEdge { key: key.into(), points: vec![Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 0.0, 0.0)], tangents: [None; 2] };
        let edges = [edge("a", 0.0), edge("b", 1.0)];
        let chain = |edges: &[(usize, bool)]| Chain { key: "profile".into(), edges: edges.to_vec(), nodes: [0, 0], closed: false };
        let pieces = BTreeMap::from([("b".to_owned(), vec![Piece { last: 1, tangents: [Vec3::X, Vec3::X] }])]);
        let read = paths(&edges, &chain(&[(1, false), (0, true)]), &pieces, 0.25).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!((read[0].points, read[0].forward, read[0].pieces.len(), read[0].tolerance), (edges[1].points.as_slice(), false, 1, 0.25));
        assert_eq!((read[1].points, read[1].forward, read[1].pieces.len()), (edges[0].points.as_slice(), true, 0));
        let lost = paths(&edges, &chain(&[(0, true), (2, true)]), &pieces, 0.0).map(|paths| paths.len());
        assert!(lost.unwrap_err().to_string().contains("lost a source curve"));
    }

    #[test]
    fn refusals_that_name_no_tool_read_the_same_for_each() {
        let message = |refused| refusal(refused).to_string();
        assert!(message(Refused::Tangled).contains("too many sides beside one another"));
        assert!(message(Refused::InwardCorner).contains("corner that turns inward") && message(Refused::InwardCorner).contains("Fill Hole"));
        assert!(message(Refused::Cap).contains("without folding") && message(Refused::Cap).contains("another number of segments"));
        // What a tool words itself has no words of its own here.
        assert_eq!(message(Refused::Settings), "subdivision: these curves make no profile for a Form");
    }
}
