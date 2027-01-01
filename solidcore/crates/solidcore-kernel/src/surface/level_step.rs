//! A step between two parallel flat tops, read from its riser's plane and the planes beside it.

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The lower top of a step and how far it is below the higher one, given the riser's faces'
/// planes (`risers`, normal and offset), the flat faces beside them (`beside`, face, outward
/// normal and offset) and the points of the risers' corners. `None` unless the risers lie on one
/// plane, exactly two of the faces beside it that are square to it face the same way at two
/// heights (more than `tol` apart), and the risers reach no further than from the one to the
/// other.
pub fn level_step(
    risers: &[([f64; 3], f64)],
    beside: &[(usize, [f64; 3], f64)],
    corners: &[[f64; 3]],
    tol: f64,
) -> Option<(usize, f64)> {
    let same_way = |a: [f64; 3], b: [f64; 3]| dot(a, b) > 1.0 - 1e-9;
    let &(n, d) = risers.first()?;
    if !risers
        .iter()
        .all(|&(m, e)| same_way(n, m) && (d - e).abs() <= tol)
    {
        return None;
    }
    let square: Vec<_> = beside
        .iter()
        .filter(|(_, m, _)| dot(*m, n).abs() < 1e-9)
        .collect();
    let mut pairs = square.iter().flat_map(|&&low| {
        square
            .iter()
            .filter(move |high| same_way(low.1, high.1) && high.2 - low.2 > tol)
            .map(move |high| (low, high.2))
    });
    let ((low, up, from), to) = pairs.next()?;
    if pairs.next().is_some() {
        return None;
    }
    let within = corners
        .iter()
        .all(|&p| (from - tol..=to + tol).contains(&dot(up, p)));
    within.then_some((low, to - from))
}

/// Whether one of the planes `others` (normal and offset) is the plane `top`: facing the same way,
/// the offsets no more than `tol` apart.
pub fn any_level(top: ([f64; 3], f64), others: &[([f64; 3], f64)], tol: f64) -> bool {
    others
        .iter()
        .any(|&(n, d)| dot(n, top.0) > 1.0 - 1e-9 && (d - top.1).abs() <= tol)
}
