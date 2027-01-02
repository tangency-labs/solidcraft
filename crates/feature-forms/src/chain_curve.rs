//! Which points a set of cage edges strings into one chain, and in which order, for Edit by Curve,
//! Fit to circle and Slide Edge. The curve of Edit by Curve through the chain, the circle of a ring
//! and the points' places on them are the kernel's.
use super::symmetry::Symmetry;
use super::{Result, bad};
use cad_values::Vec3;
use solidcraft_kernel::form_services::form_cage;
use std::collections::{BTreeMap, BTreeSet};

pub use solidcraft_kernel::form_services::form_cage::{ChainCurve, MAX_CURVE_HANDLES, RingCircle, off_circle};

/// The points of a chain of edges in order. A closed chain goes on from its last point to its
/// first, which is listed once.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chain {
    pub points: Vec<usize>,
    pub closed: bool,
}

/// String `edges` of the cage `faces` into one chain. An open chain starts at the end with the
/// lower point; a closed one at its lowest point, toward the lower of that point's two
/// neighbours.
///
/// Refused in words for no edges, an edge the cage does not have, an edge given twice, edges
/// that branch (three or more at one point) and edges that are more than one chain.
pub fn chain_of(faces: &[Vec<usize>], edges: &[[usize; 2]]) -> Result<Chain> {
    if edges.is_empty() {
        return Err(bad("select the edges of one chain"));
    }
    let cage: BTreeSet<[usize; 2]> =
        faces.iter().flat_map(|face| face.iter().zip(face.iter().cycle().skip(1)).map(|(&a, &b)| [a.min(b), a.max(b)])).collect();
    let mut given = BTreeSet::new();
    let mut beside: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &[a, b] in edges {
        if a == b || !cage.contains(&[a.min(b), a.max(b)]) {
            return Err(bad("a selected edge is not an edge of the Form"));
        }
        if !given.insert([a.min(b), a.max(b)]) {
            return Err(bad("an edge is selected twice"));
        }
        beside.entry(a).or_default().push(b);
        beside.entry(b).or_default().push(a);
    }
    if let Some((point, _)) = beside.iter().find(|(_, others)| others.len() > 2) {
        return Err(bad(&format!("the selected edges branch at point {point}: select one chain of edges, each point on at most two of them")));
    }
    let ends: Vec<usize> = beside.iter().filter(|(_, others)| others.len() == 1).map(|(&point, _)| point).collect();
    let closed = ends.is_empty();
    let start = ends.first().or_else(|| beside.keys().next()).copied().ok_or_else(|| bad("select the edges of one chain"))?;
    let mut points = vec![start];
    let mut before = None;
    let mut at = start;
    // Every step takes one edge, and a chain has no more edges than were given.
    for _ in 0..edges.len() {
        let others = beside.get(&at).map(Vec::as_slice).unwrap_or_default();
        let mut onward = others.iter().copied().filter(|&other| Some(other) != before);
        // From the start of a closed chain both ways lead on: take the lower.
        let next = if before.is_none() { others.iter().copied().min() } else { onward.next() };
        let Some(next) = next.filter(|&next| next != start) else { break };
        points.push(next);
        (before, at) = (Some(at), next);
    }
    // One open chain has one point more than edges and two ends; a closed one as many points
    // as edges. Anything else is several chains.
    let whole = if closed { points.len() == edges.len() } else { ends.len() == 2 && points.len() == edges.len() + 1 };
    if !whole {
        return Err(bad("the selected edges are more than one chain: select edges that join end to end"));
    }
    Ok(Chain { points, closed })
}

/// Where the Form's symmetry takes each point of `chain`, as places in the chain: `image[i]` is
/// the place of the partner of the chain's point `i`. A chain that holds no partner of any of
/// its points (one side of the symmetry, with or without points on the plane or axis) has each
/// point in its own place, and so has every chain of a Form without symmetry.
///
/// A chain that holds the partner of every point and the image of every edge is its own image:
/// its curve gets handles that are images of each other. Refused in words when it holds
/// partners without being its own image, which has no such handles.
pub fn chain_image(chain: &Chain, symmetry: Option<&Symmetry>) -> Result<Vec<usize>> {
    let own: Vec<usize> = (0..chain.points.len()).collect();
    let Some(symmetry) = symmetry else { return Ok(own) };
    let places: BTreeMap<usize, usize> = chain.points.iter().enumerate().map(|(place, &point)| (point, place)).collect();
    let mut partners = false;
    for &point in &chain.points {
        partners |= symmetry.orbit(point)?.iter().any(|copy| *copy != point && places.contains_key(copy));
    }
    if !partners {
        return Ok(own);
    }
    let refused = || {
        bad(if symmetry.circular.is_some() {
            "the chain has points in several sectors of the symmetry but is not its own image under a turn: select the edges of one sector, the others follow"
        } else {
            "the chain has points on both sides of the symmetry but is not its own mirror image: select the edges of one side, the other side follows"
        })
    };
    let image = chain
        .points
        .iter()
        .map(|&point| Ok(places.get(&symmetry.image(point)?).copied()))
        .collect::<Result<Option<Vec<usize>>>>()?
        .ok_or_else(refused)?;
    // The image of every edge is an edge: neighbours go onto neighbours.
    let count = image.len();
    let beside = |a: usize, b: usize| a.abs_diff(b) == 1 || (chain.closed && a.abs_diff(b) + 1 == count);
    let edges = if chain.closed { count } else { count.saturating_sub(1) };
    if image.iter().zip(image.iter().cycle().skip(1)).take(edges).all(|(&a, &b)| beside(a, b)) { Ok(image) } else { Err(refused()) }
}

/// The handles a curve starts with on a chain of `points` points: 5 on an open chain and 6 on a
/// closed one, or one for each point of a shorter chain. Where the chain is its own `image`
/// under the Form's symmetry ([`chain_image`]) and that number has no places that are images of
/// each other, the nearest number below it that has, else above it.
pub fn default_handles(points: usize, closed: bool, image: &[usize]) -> usize {
    let usual = points.min(if closed { 6 } else { 5 });
    let takes = |handles: &usize| form_cage::chain_curve_stations(points, closed, *handles, Some(image)).is_ok();
    (0..=usual).rev().chain(usual..=points.min(MAX_CURVE_HANDLES)).find(takes).unwrap_or(usual)
}

/// The smooth curve of `handles` handles nearest the chain's `points` (least squares), with
/// handles that are images of each other where the chain is its own `image` ([`chain_image`]).
/// The chain's points stay as they are.
pub fn fitted(points: &[Vec3], closed: bool, handles: usize, image: &[usize]) -> Result<ChainCurve> {
    form_cage::fitted_chain_curve(points, closed, handles, Some(image)).map_err(|error| bad(&error.to_string()))
}

/// The smooth curve through `handles`, and where the chain's `points` go with it: each by as
/// much as the curve has moved at its place along the chain from the curve through `rest`, or
/// with `on_curve` onto the curve at that place. `rest` are the handles of the curve the chain
/// lies along as it is: those of [`fitted`], made images of each other where the Form has
/// symmetry.
pub fn through(points: &[Vec3], closed: bool, image: &[usize], rest: &[Vec3], handles: &[Vec3], on_curve: bool) -> Result<ChainCurve> {
    form_cage::chain_curve_through(points, closed, Some(image), rest, handles, on_curve).map_err(|error| bad(&error.to_string()))
}

/// The circle that the points of a closed chain go onto, evenly spaced: the one nearest them, or
/// with `diameter` (mm) that size about the same centre.
pub fn ring_circle(points: &[Vec3], diameter: Option<f64>) -> Result<RingCircle> {
    form_cage::ring_circle(points, diameter).map_err(|error| bad(&error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip of three quads over the points 0..4 and 4..8, and beside it a single quad.
    fn faces() -> Vec<Vec<usize>> {
        vec![vec![0, 1, 5, 4], vec![1, 2, 6, 5], vec![2, 3, 7, 6], vec![8, 9, 11, 10]]
    }
    fn refusal(edges: &[[usize; 2]]) -> String {
        chain_of(&faces(), edges).unwrap_err().to_string()
    }

    #[test]
    fn edges_in_any_order_and_direction_make_one_chain_from_its_lower_end() {
        let chain = chain_of(&faces(), &[[2, 3], [1, 0], [2, 1]]).unwrap();
        assert_eq!(chain, Chain { points: vec![0, 1, 2, 3], closed: false });
        // Around a corner, and from the lower of its two ends: 3 before 4.
        let chain = chain_of(&faces(), &[[5, 4], [7, 6], [6, 5], [3, 7]]).unwrap();
        assert_eq!(chain, Chain { points: vec![3, 7, 6, 5, 4], closed: false });
        assert_eq!(chain_of(&faces(), &[[6, 2]]).unwrap(), Chain { points: vec![2, 6], closed: false });
    }

    #[test]
    fn a_ring_of_edges_is_a_closed_chain_from_its_lowest_point_toward_the_lower_neighbour() {
        // The rim of the first two quads: 0 1 2 6 5 4. From 0 the neighbours are 1 and 4.
        let chain = chain_of(&faces(), &[[5, 6], [4, 0], [1, 2], [2, 6], [0, 1], [4, 5]]).unwrap();
        assert_eq!(chain, Chain { points: vec![0, 1, 2, 6, 5, 4], closed: true });
        let chain = chain_of(&faces(), &[[10, 11], [9, 8], [11, 9], [8, 10]]).unwrap();
        assert_eq!(chain, Chain { points: vec![8, 9, 11, 10], closed: true });
    }

    #[test]
    fn what_is_not_one_chain_is_refused_in_words() {
        assert_eq!(refusal(&[]), "subdivision: select the edges of one chain");
        // 0-2 is a diagonal of no face, 0-0 no edge, 40-41 no points of the cage.
        for edge in [[0, 2], [0, 0], [40, 41]] {
            assert_eq!(refusal(&[[0, 1], edge]), "subdivision: a selected edge is not an edge of the Form");
        }
        assert_eq!(refusal(&[[0, 1], [1, 0]]), "subdivision: an edge is selected twice");
        assert_eq!(
            refusal(&[[0, 1], [1, 2], [1, 5]]),
            "subdivision: the selected edges branch at point 1: select one chain of edges, each point on at most two of them"
        );
        let several = "subdivision: the selected edges are more than one chain: select edges that join end to end";
        // Two open chains; an open chain and a ring; two rings.
        assert_eq!(refusal(&[[0, 1], [2, 3]]), several);
        assert_eq!(refusal(&[[0, 1], [8, 9], [9, 11], [11, 10], [10, 8]]), several);
        assert_eq!(refusal(&[[0, 1], [1, 5], [5, 4], [4, 0], [8, 9], [9, 11], [11, 10], [10, 8]]), several);
    }

    #[test]
    fn a_curve_starts_with_five_handles_or_six_around_and_no_more_than_points() {
        let own = |points: usize| (0..points).collect::<Vec<_>>();
        assert_eq!([2, 4, 5, 6, 400].map(|points| default_handles(points, false, &own(points))), [2, 4, 5, 5, 5]);
        assert_eq!([3, 5, 6, 7, 400].map(|points| default_handles(points, true, &own(points))), [3, 5, 6, 6, 6]);
    }

    /// A chain that is its own image starts with a number of handles that has places which are
    /// images of each other.
    #[test]
    fn a_chain_that_is_its_own_image_starts_with_handles_it_has_places_for() {
        let ends = |points: usize| (0..points).rev().collect::<Vec<_>>();
        let turned = |points: usize, steps: usize| (0..points).map(|i| (i + steps) % points).collect::<Vec<_>>();
        // End for end: five handles where the chain has a middle point, else four.
        assert_eq!([3, 4, 5, 6, 7, 8].map(|points| default_handles(points, false, &ends(points))), [3, 4, 5, 4, 5, 4]);
        // A ring of 8 mirrored between its points takes its six.
        let between: Vec<usize> = (0..8).map(|i| (9 - i) % 8).collect();
        assert_eq!(default_handles(8, true, &between), 6);
        // Sectors: four of them take 4 handles, not 6 or 5; three take 6; seven take 7, the
        // first number above 6 that they take; twenty take none, and the kernel refuses the 6.
        assert_eq!(default_handles(8, true, &turned(8, 2)), 4);
        assert_eq!(default_handles(9, true, &turned(9, 3)), 6);
        assert_eq!(default_handles(14, true, &turned(14, 2)), 7);
        assert_eq!(default_handles(40, true, &turned(40, 2)), 6);
    }

    fn mirror(partners: &[usize]) -> Symmetry {
        Symmetry { axis: 0, origin: 0.0, normal: None, partners: partners.to_vec(), circular: None }
    }

    /// Eight points around a ring, 1 and 5 on the mirror plane: 0 and 2, 3 and 7, 4 and 6 are
    /// partners, and so are two further points, 8 and 9.
    #[test]
    fn a_chain_is_its_own_mirror_image_or_on_one_side_or_refused() {
        let symmetry = mirror(&[2, 1, 0, 7, 6, 5, 4, 3, 9, 8]);
        let image = |points: &[usize], closed: bool| chain_image(&Chain { points: points.to_vec(), closed }, Some(&symmetry));
        let ring = [0, 1, 2, 3, 4, 5, 6, 7];
        assert_eq!(image(&ring, true).unwrap(), [2, 1, 0, 7, 6, 5, 4, 3]);
        assert_eq!(chain_image(&Chain { points: ring.to_vec(), closed: true }, None).unwrap(), ring);
        // One side, from one point on the plane to the other: every point in its own place.
        assert_eq!(image(&[1, 2, 3, 4, 5], false).unwrap(), [0, 1, 2, 3, 4]);
        assert_eq!(image(&[2, 3, 4, 8], false).unwrap(), [0, 1, 2, 3]);
        // Across the plane from 7 to 3: its own image, end for end.
        assert_eq!(image(&[7, 0, 1, 2, 3], false).unwrap(), [4, 3, 2, 1, 0]);
        // From 0 to 3: the partner of 0 is on it, the partner of 3 is not. The ring without its
        // edge from 7 to 0: every partner is on it, but the image of its edge 2-3 is the edge
        // it lacks.
        let refused = "subdivision: the chain has points on both sides of the symmetry but is not its own mirror image: select the edges of one side, the other side follows";
        for points in [&[0, 1, 2, 3][..], &ring] {
            assert_eq!(image(points, false).unwrap_err().to_string(), refused);
        }
        // Four sectors about an axis: each point's partner is two on around the ring.
        let circular = super::super::symmetry::Circular { point: Vec3::ZERO, direction: Vec3::Z, sectors: 4 };
        let symmetry = Symmetry { axis: 2, origin: 0.0, normal: None, partners: (0..8).map(|i| (i + 2) % 8).collect(), circular: Some(circular) };
        let image = |points: &[usize], closed: bool| chain_image(&Chain { points: points.to_vec(), closed }, Some(&symmetry));
        assert_eq!(image(&ring, true).unwrap(), [2, 3, 4, 5, 6, 7, 0, 1]);
        assert_eq!(image(&[0, 1], false).unwrap(), [0, 1]);
        assert_eq!(
            image(&[0, 1, 2, 3], false).unwrap_err().to_string(),
            "subdivision: the chain has points in several sectors of the symmetry but is not its own image under a turn: select the edges of one sector, the others follow"
        );
    }
}
