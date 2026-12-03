//! SolidCraft cable and hose routes: the maths `route.check` measures with. A route's tube —
//! the tessellation its clearance to the parts around it is measured on — is a feature's
//! maths on plain values (the anchors' points): it lives here, on plain numbers with no
//! dependency, not in the engine and not in the kernel, which computes on bodies.

/// The tube of `radius` around `route`, with `sides` to its cross-section polygon, as triangle
/// buffers in the route's coordinates: a prism along each span, with caps over the anchors.
/// The polygon sits inside the round surface by its chord, `radius * (1 - cos(pi / sides))`,
/// which a caller measuring distances takes off again; a bend's outside is chorded across,
/// short of a round cable's reach at the bend. Winding is not read: distance queries do not
/// see it. A span of no length adds nothing; the caps of its neighbours cover the anchor.
///
/// # Errors
///
/// A message for a `radius` that is not finite and above 0, or `sides` outside 3…256.
pub fn tube(route: &[[f64; 3]], radius: f64, sides: usize) -> Result<(Vec<[f64; 3]>, Vec<[u32; 3]>), String> {
    if !radius.is_finite() || radius <= 0.0 {
        return Err(format!("route tube: radius {radius}"));
    }
    if !(3..=256).contains(&sides) {
        return Err(format!("route tube: {sides} sides"));
    }
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let len = |a: [f64; 3]| dot(a, a).sqrt();
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    for pair in route.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let along = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let span = len(along);
        if span < 1e-9 {
            continue;
        }
        let axis = [along[0] / span, along[1] / span, along[2] / span];
        // Any direction across the axis completes its frame.
        let across = if axis[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let side = cross(axis, across);
        let width = len(side);
        if width < 1e-9 {
            continue;
        }
        let u = [side[0] / width, side[1] / width, side[2] / width];
        let v = cross(axis, u);
        let ring = |centre: [f64; 3], positions: &mut Vec<[f64; 3]>| {
            for k in 0..sides {
                let angle = 2.0 * std::f64::consts::PI * k as f64 / sides as f64;
                let (c, s) = (radius * angle.cos(), radius * angle.sin());
                positions.push([centre[0] + u[0] * c + v[0] * s, centre[1] + u[1] * c + v[1] * s, centre[2] + u[2] * c + v[2] * s]);
            }
        };
        let base = positions.len() as u32;
        ring(a, &mut positions);
        ring(b, &mut positions);
        for k in 0..sides {
            let next = (k + 1) % sides;
            let (ra, rb) = (base + k as u32, base + sides as u32 + k as u32);
            let (na, nb) = (base + next as u32, base + sides as u32 + next as u32);
            triangles.push([ra, rb, nb]);
            triangles.push([ra, nb, na]);
        }
        positions.push(a);
        let cap = positions.len() as u32 - 1;
        for k in 0..sides {
            triangles.push([cap, base + k as u32, base + ((k + 1) % sides) as u32]);
        }
        positions.push(b);
        let cap = positions.len() as u32 - 1;
        for k in 0..sides {
            triangles.push([cap, base + sides as u32 + ((k + 1) % sides) as u32, base + sides as u32 + k as u32]);
        }
    }
    Ok((positions, triangles))
}

#[cfg(test)]
mod tests {
    use super::tube;

    fn len(a: [f64; 3]) -> f64 {
        (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
    }

    /// One span of four sides: two rings and two cap centres, four side quads and two cap
    /// fans; every ring vertex sits on its end's circle.
    #[test]
    fn one_span_makes_two_rings_and_two_caps() {
        let (positions, triangles) = tube(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], 2.0, 4).unwrap();
        assert_eq!(positions.len(), 2 * 4 + 2);
        assert_eq!(triangles.len(), 4 * 4);
        for v in &positions[..4] {
            assert!((len(*v) - 2.0).abs() < 1e-12, "{v:?}");
        }
    }

    /// A span of no length adds nothing: its neighbours' caps cover the anchor.
    #[test]
    fn a_span_of_no_length_adds_nothing() {
        let with = tube(&[[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], 2.0, 8).unwrap();
        let without = tube(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], 2.0, 8).unwrap();
        assert_eq!(with.0.len(), without.0.len());
        assert_eq!(with.1.len(), without.1.len());
    }

    #[test]
    fn a_bad_radius_or_side_count_is_refused() {
        assert!(tube(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], 0.0, 8).is_err());
        assert!(tube(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], 2.0, 2).is_err());
    }
}
