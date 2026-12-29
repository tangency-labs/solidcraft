//! Faces of a body saved before scx that the version of SolidCraft that saved it showed too wide.
//!
//! 0.75.0 scaled part of a ball unevenly with the trims of its round a whole turn too far apart
//! (#42759): the part was shown up to 7 times too large. scx puts such a face between its edges, at
//! its right size, so only the record still tells what the design looked like.

use solidcraft_solidcore_compat::record::{Brep, Curve2, Loop, OrientedEdge, Surface};

/// How much further than one turn two trims may lie apart, as a part of the turn: a whole turn is
/// what a face right round a pole has, written with rounding.
const ROUNDING: f64 = 1e-6;

/// Whether some face of `solid` jumps further than one whole turn of its surface from the end of
/// one edge to the start of the next. The two share a vertex, so there is a jump only along a pole or
/// over the seam, and never past one turn. A strip that winds round several times has none.
pub(super) fn past_a_turn(solid: &Brep) -> bool {
    solid.faces.iter().any(|f| {
        let (Surface::Spline { u_knots, v_knots, .. } | Surface::RationalSpline { u_knots, v_knots, .. }) = &f.surface else { return false };
        let (Some(u), Some(v)) = (width(u_knots), width(v_knots)) else { return false };
        f.loops.iter().any(|l| {
            let Loop::Edges { edges } = l else { return false };
            edges.iter().zip(edges.iter().cycle().skip(1)).any(|(one, next)| {
                let (Some([_, end]), Some([start, _])) = (ends(one), ends(next)) else { return false };
                [u, v].into_iter().zip(end.into_iter().zip(start)).any(|(turn, (a, b))| (a - b).abs() > turn * (1.0 + ROUNDING))
            })
        })
    })
}

/// How wide the parameters of a knot vector are.
fn width(knots: &[f64]) -> Option<f64> {
    knots.first().zip(knots.last()).map(|(a, b)| b - a).filter(|w| *w > 0.0)
}

/// Where the trim of `u` starts and ends in its face's parameters, along the loop; `None` where its
/// curve does not start and end at its first and last points.
fn ends(u: &OrientedEdge) -> Option<[[f64; 2]; 2]> {
    let place = |[x, y, w]: [f64; 3]| (w != 0.0).then(|| [x / w, y / w]);
    let (knots, poles, a, b) = match &u.pcurve {
        Curve2::Spline { knots, points } => (knots, points.len(), *points.first()?, *points.last()?),
        Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len(), place(*homogeneous.first()?)?, place(*homogeneous.last()?)?),
    };
    let degree = knots.len().checked_sub(poles)?.checked_sub(1)?;
    if knots.first()? != knots.get(degree)? || knots.last()? != knots.get(poles)? {
        return None;
    }
    Some(if u.forward { [a, b] } else { [b, a] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_solidcore_compat::record::Face;

    /// A face one turn wide in u (0 to 1), whose loop runs through `trims`: each edge's two ends in (u, v),
    /// and whether the loop runs along it.
    fn past(trims: &[([[f64; 2]; 2], bool)]) -> bool {
        let edges = trims
            .iter()
            .map(|(points, forward)| {
                let pcurve = Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: points.to_vec() };
                OrientedEdge { edge: 0, forward: *forward, pcurve }
            })
            .collect();
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let surface = Surface::Spline { u_knots: knots.clone(), v_knots: knots, points: vec![vec![[0.0; 3]; 2]; 2] };
        let face = Face { surface, nurbs: None, domain: [[0.0, 1.0]; 2], loops: vec![Loop::Edges { edges }] };
        past_a_turn(&Brep { tolerance: 1e-5, regions: vec![], shells: vec![], faces: vec![face], edges: vec![], vertices: vec![] })
    }

    /// The round of half a ball from pole to pole, as 0.75.0 saved it (#42759): its sides 1.25 turns
    /// apart. The same quarter turn wide, a whole turn wide, and a strip that winds round 5 times
    /// without a jump, are faces there can be.
    #[test]
    fn only_a_jump_past_a_whole_turn_is_one() {
        let round = |wide: f64| past(&[([[wide, 0.0], [wide, 0.5]], true), ([[wide, 0.5], [wide, 1.0]], true), ([[0.0, 0.0], [0.0, 1.0]], false)]);
        assert!(round(1.25));
        assert!(!round(0.25));
        assert!(!round(1.0));
        let strip = [
            ([[0.0, 0.0], [5.0, 0.8]], true),
            ([[5.0, 0.8], [5.0, 0.9]], true),
            ([[0.0, 0.1], [5.0, 0.9]], false),
            ([[0.0, 0.0], [0.0, 0.1]], false),
        ];
        assert!(!past(&strip));
    }
}
